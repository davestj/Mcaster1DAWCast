// SPDX-License-Identifier: GPL-3.0-or-later
//! The side in Encoder2.

use std::collections::VecDeque;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread::{self, JoinHandle};

use crate::{HELLO, IDLE, MOST_FRAMES, RATES, SOUND, TITLE, folder, system, text};

/// Seconds of sound that wait at most. Players send some of it ahead.
const MOST: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Player {
    id: u64,
    pub name: String,
    pub title: Option<String>,
}

#[derive(Default)]
struct State {
    /// The last one is heard.
    players: Vec<Player>,
    next: u64,
    /// How many want the sound.
    readers: usize,
    sound: VecDeque<(u32, Vec<f32>)>,
    waiting: usize,
    lost: u64,
    rate: u32,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    stop: AtomicBool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Waits for players until it is dropped.
pub struct Hub {
    shared: Arc<Shared>,
    folder: PathBuf,
    thread: Option<JoinHandle<()>>,
}

/// There is one for the whole program.
static HUB: Mutex<Weak<Hub>> = Mutex::new(Weak::new());

impl Hub {
    pub fn get() -> Result<Arc<Self>, String> {
        let mut hub = HUB.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(hub) = hub.upgrade() {
            return Ok(hub);
        }
        let folder = folder().ok_or("there is no settings folder")?;
        let new = Arc::new(Self::open_at(&folder)?);
        *hub = Arc::downgrade(&new);
        Ok(new)
    }

    pub fn open_at(folder: &Path) -> Result<Self, String> {
        let mut listener = system::Listener::new(folder)?;
        let shared = Arc::<Shared>::default();
        let all = shared.clone();
        let thread = thread::Builder::new()
            .name("players".into())
            .spawn(move || {
                while let Ok(pipe) = listener.accept() {
                    if all.stop.load(Relaxed) {
                        break;
                    }
                    let shared = all.clone();
                    // Ends when the player goes, or with its next message after
                    // `stop`.
                    let _ = thread::Builder::new()
                        .name("player".into())
                        .spawn(move || serve(pipe, &shared));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            shared,
            folder: folder.to_owned(),
            thread: Some(thread),
        })
    }

    /// The one that is heard.
    pub fn player(&self) -> Option<Player> {
        self.shared.lock().players.last().cloned()
    }

    /// Sound is only kept while somebody wants it.
    pub fn attach(&self) {
        self.shared.lock().readers += 1;
    }

    pub fn detach(&self) {
        let mut state = self.shared.lock();
        state.readers = state.readers.saturating_sub(1);
        if state.readers == 0 {
            state.sound.clear();
            state.waiting = 0;
        }
    }

    /// Appends sound with two channels, and says which rate it has. After a
    /// change, the rest comes with the next call.
    pub fn read(&self, out: &mut Vec<f32>) -> u32 {
        let mut state = self.shared.lock();
        if let Some((rate, _)) = state.sound.front() {
            state.rate = *rate;
        }
        while let Some((_, part)) = {
            let rate = state.rate;
            state.sound.pop_front_if(|part| part.0 == rate)
        } {
            state.waiting -= part.len();
            out.extend(part);
        }
        if state.rate == 0 { 48_000 } else { state.rate }
    }

    /// Samples lost since the last call.
    pub fn lost(&self) -> u64 {
        std::mem::take(&mut self.shared.lock().lost)
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
        // Wakes the thread.
        if system::connect(&self.folder).is_ok()
            && let Some(thread) = self.thread.take()
        {
            let _ = thread.join();
        }
    }
}

fn serve(mut pipe: impl Read, shared: &Shared) {
    let mut hello = [0; HELLO.len()];
    if pipe.read_exact(&mut hello).is_err() || hello != *HELLO {
        return;
    }
    let Ok(name) = text(&mut pipe) else { return };
    let id = {
        let mut state = shared.lock();
        state.next += 1;
        let id = state.next;
        let title = None;
        state.players.push(Player { id, name, title });
        id
    };
    // The end of the player is no mistake.
    let _ = listen(&mut pipe, id, shared);
    shared.lock().players.retain(|player| player.id != id);
}

fn listen(pipe: &mut impl Read, id: u64, shared: &Shared) -> io::Result<()> {
    let damaged = || io::Error::from(io::ErrorKind::InvalidData);
    let mut bytes = Vec::new();
    while !shared.stop.load(Relaxed) {
        let mut kind = [0];
        pipe.read_exact(&mut kind)?;
        match kind[0] {
            IDLE => {}
            TITLE => {
                let title = Some(text(pipe)?);
                let mut state = shared.lock();
                if let Some(player) = state.players.iter_mut().find(|p| p.id == id) {
                    player.title = title;
                }
            }
            SOUND => {
                let mut number = || {
                    let mut bytes = [0; 4];
                    pipe.read_exact(&mut bytes)?;
                    io::Result::Ok(u32::from_le_bytes(bytes))
                };
                let (rate, frames) = (number()?, number()?);
                if !RATES.contains(&rate) || frames > MOST_FRAMES {
                    return Err(damaged());
                }
                bytes.resize(frames as usize * 8, 0);
                pipe.read_exact(&mut bytes)?;
                let mut state = shared.lock();
                if state.readers == 0 || state.players.last().is_none_or(|p| p.id != id) {
                    continue;
                }
                let samples = bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_le_bytes(*b));
                let part: Vec<f32> = samples
                    .map(|s| if s.is_finite() { s } else { 0.0 })
                    .collect();
                if state.waiting + part.len() > MOST * 2 * rate as usize {
                    state.lost += part.len() as u64 / 2;
                } else {
                    state.waiting += part.len();
                    state.sound.push_back((rate, part));
                }
            }
            _ => return Err(damaged()),
        }
    }
    Ok(())
}
