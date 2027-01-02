// SPDX-License-Identifier: GPL-3.0-or-later
//! The side in the player.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::thread;
use std::time::{Duration, Instant};

use rtrb::{Consumer, Producer, RingBuffer};

use crate::{HELLO, IDLE, RATES, SOUND, TITLE, folder, program_file, put_text, system};

const TICK: Duration = Duration::from_millis(10);
const RETRY: Duration = Duration::from_secs(1);
/// More than a second, even at high rates.
const ROOM: usize = 1 << 17;
/// Announces a new rate among the frames. No sound looks like this, because
/// `Tap` lets nothing through that is not a number.
const MARK: u32 = 0x7FC0_4D43;

/// Looked at once a second, on a thread of ours.
pub type Title = Box<dyn FnMut() -> Option<String> + Send>;

/// The end for the thread that plays. Never waits, locks or allocates.
pub struct Tap {
    ring: Producer<[f32; 2]>,
    rate: u32,
}

impl Tap {
    pub fn push(&mut self, rate: u32, frames: impl ExactSizeIterator<Item = [f32; 2]>) {
        // Without room, this block is left out.
        if frames.len() + 1 > self.ring.slots() {
            return;
        }
        if rate != self.rate {
            self.rate = rate;
            let _ = self.ring.push([f32::from_bits(MARK), f32::from_bits(rate)]);
        }
        for frame in frames {
            let good = frame.map(|s| if s.is_finite() { s } else { 0.0 });
            let _ = self.ring.push(good);
        }
    }
}

/// Keeps the connection until it is dropped.
pub struct Link {
    stop: Arc<AtomicBool>,
    connected: Arc<AtomicBool>,
}

impl Link {
    /// `name` is what the player is called.
    pub fn new(name: &str, title: Option<Title>) -> (Self, Tap) {
        Self::connect_to(&folder().unwrap_or_default(), name, title)
    }

    /// Whether Encoder2 is there and takes the sound.
    pub fn connected(&self) -> bool {
        self.connected.load(Relaxed)
    }

    pub fn connect_to(folder: &Path, name: &str, title: Option<Title>) -> (Self, Tap) {
        let (ring, frames) = RingBuffer::new(ROOM);
        let stop = Arc::<AtomicBool>::default();
        let connected = Arc::<AtomicBool>::default();
        let work = Work {
            frames,
            rate: 0,
            name: name.to_owned(),
            title,
            stop: stop.clone(),
            connected: connected.clone(),
        };
        let folder = folder.to_owned();
        // If there is no thread, the player still plays.
        let _ = thread::Builder::new()
            .name("encoder2 link".into())
            .spawn(move || work.run(&folder));
        (Self { stop, connected }, Tap { ring, rate: 0 })
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        // Not waited for, so that a player never hangs because of us.
        self.stop.store(true, Relaxed);
    }
}

struct Work {
    frames: Consumer<[f32; 2]>,
    rate: u32,
    name: String,
    title: Option<Title>,
    stop: Arc<AtomicBool>,
    connected: Arc<AtomicBool>,
}

impl Work {
    fn run(mut self, folder: &Path) {
        let mut data = Vec::new();
        while !self.stop.load(Relaxed) {
            // What was played before is no longer wanted.
            self.sound(&mut data);
            data.clear();
            if let Ok(mut pipe) = system::connect(folder) {
                self.connected.store(true, Relaxed);
                let _ = self.send(&mut pipe, &mut data);
                self.connected.store(false, Relaxed);
            }
            let start = Instant::now();
            while start.elapsed() < RETRY && !self.stop.load(Relaxed) {
                thread::sleep(TICK);
            }
        }
    }

    fn send(&mut self, pipe: &mut impl Write, data: &mut Vec<u8>) -> std::io::Result<()> {
        data.clear();
        data.extend(HELLO);
        put_text(&self.name, data);
        let mut told = String::new();
        let mut looked: Option<Instant> = None;
        let mut sent = Instant::now();
        while !self.stop.load(Relaxed) {
            if looked.is_none_or(|at| at.elapsed() > Duration::from_secs(1)) {
                looked = Some(Instant::now());
                if let Some(title) = self.title.as_mut().and_then(|title| title())
                    && title != told
                {
                    data.push(TITLE);
                    put_text(&title, data);
                    told = title;
                }
            }
            self.sound(data);
            if data.is_empty() && sent.elapsed() > Duration::from_millis(500) {
                data.push(IDLE);
            }
            if !data.is_empty() {
                pipe.write_all(data)?;
                sent = Instant::now();
                data.clear();
            }
            thread::sleep(TICK);
        }
        Ok(())
    }

    /// Takes everything out of the ring.
    fn sound(&mut self, data: &mut Vec<u8>) {
        let mut head = None;
        let mut count = 0u32;
        while let Ok([left, right]) = self.frames.pop() {
            if left.to_bits() == MARK {
                self.rate = right.to_bits();
                finish(&mut head, &mut count, data);
                continue;
            }
            if !RATES.contains(&self.rate) {
                continue;
            }
            if head.is_none() {
                data.push(SOUND);
                data.extend(self.rate.to_le_bytes());
                head = Some(data.len());
                data.extend([0; 4]);
            }
            data.extend(left.to_le_bytes());
            data.extend(right.to_le_bytes());
            count += 1;
            if count == 4096 {
                finish(&mut head, &mut count, data);
            }
        }
        finish(&mut head, &mut count, data);
    }
}

/// Writes how many frames there were.
fn finish(head: &mut Option<usize>, count: &mut u32, data: &mut [u8]) {
    if let Some(at) = head.take() {
        data[at..at + 4].copy_from_slice(&count.to_le_bytes());
    }
    *count = 0;
}

/// Starts Encoder2, unless it runs. Only works after it has been opened by hand
/// once, because that is how its place is known.
pub fn open_program() -> Result<(), String> {
    let folder = folder().ok_or("there is no settings folder")?;
    if system::connect(&folder).is_ok() {
        return Ok(());
    }
    let file = program_file().ok_or("there is no settings folder")?;
    let unknown = "open Mcaster1 DSP Encoder 2 by hand once, so that it can be found";
    let program = std::fs::read_to_string(file).map_err(|_| unknown)?;
    let program = Path::new(program.trim());
    if !program.is_absolute() || !program.is_file() {
        return Err(unknown.into());
    }
    let bundle = program
        .ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"));
    let mut command = match bundle.filter(|_| cfg!(target_os = "macos")) {
        // As if by a double click, so that it asks for its own permissions.
        Some(bundle) => {
            let mut open = Command::new("/usr/bin/open");
            open.arg(bundle).args(["--args", "--player"]);
            open
        }
        None => {
            let mut start = Command::new(program);
            start.arg("--player");
            start
        }
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|e| e.to_string())
}
