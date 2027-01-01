//! MIDI keyboards: every one that is connected, also those plugged in later.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use midir::{Ignore, MidiInput, MidiInputConnection};

use crate::clock_nanos;

/// A key struck, or let go if the velocity is 0. The pedal is already taken into account. From 128 on it is the pitch
/// wheel, with the upper half of its place in `key` and the lower one in `velocity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Struck {
    /// On the clock that recording and playback share.
    pub at: i64,
    pub key: u8,
    pub velocity: u8,
    /// For this track only; from a keyboard, for all that listen.
    pub track: Option<usize>,
}

/// A key is heard for at least this long, even if the sound is only just being opened.
const SHORTEST: i64 = 60_000_000;
/// Nobody wants to hear a key this long after it was struck.
const STALE: i64 = 2_000_000_000;
/// The wheel at rest.
pub const REST: (u8, u8) = (128 | 64, 0);
/// More than this waits only if nobody listens.
const MOST: usize = 256;

#[derive(Default)]
struct State {
    names: Vec<String>,
    /// Ones not to be used.
    off: BTreeSet<String>,
    pedal: Pedal,
    waiting: Vec<Struck>,
    /// Everything since recording began.
    take: Option<Vec<Struck>>,
    /// When a keyboard was last touched.
    touched: Option<i64>,
}

type Wake = Box<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    stop: AtomicBool,
    wake: OnceLock<Wake>,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn hear(&self, message: &[u8]) {
        let at = clock_nanos();
        let mut s = self.state();
        for (key, velocity) in s.pedal.hear(message) {
            let struck = Struck { at, key, velocity, track: None };
            if let Some(take) = &mut s.take {
                take.push(struck);
            }
            s.wait(struck);
        }
        drop(s);
        if let Some(wake) = self.wake.get() {
            wake();
        }
    }
}

impl State {
    fn wait(&mut self, struck: Struck) {
        self.touched = Some(struck.at);
        // Of a turning wheel, only the newest place is to be heard.
        if struck.key >= 128 && self.waiting.last().is_some_and(|w| w.key >= 128 && w.track == struck.track) {
            self.waiting.pop();
        }
        if self.waiting.len() >= MOST {
            self.waiting.clear();
        }
        self.waiting.push(struck);
    }
}

/// Keys that are down or held by the pedal.
struct Pedal {
    down: [bool; 128],
    held: [bool; 128],
    pressed: bool,
    wheel: (u8, u8),
}

impl Default for Pedal {
    fn default() -> Self {
        Self { down: [false; 128], held: [false; 128], pressed: false, wheel: REST }
    }
}

impl Pedal {
    /// Keys struck and let go by a MIDI message, on any channel.
    fn hear(&mut self, message: &[u8]) -> Vec<(u8, u8)> {
        let &[status, a, b] = message else { return Vec::new() };
        let key = a as usize & 127;
        match (status & 0xF0, a, b) {
            (0x90, _, 1..) => {
                let mut all = Vec::new();
                if self.held[key] || self.down[key] {
                    all.push((a & 127, 0));
                }
                (self.down[key], self.held[key]) = (true, false);
                all.push((a & 127, b & 127));
                all
            }
            (0x80 | 0x90, ..) if self.down[key] => {
                self.down[key] = false;
                self.held[key] = self.pressed;
                if self.pressed { Vec::new() } else { vec![(a & 127, 0)] }
            }
            (0xB0, 64, _) => {
                self.pressed = b >= 64;
                if self.pressed { Vec::new() } else { Self::empty(&mut self.held) }
            }
            (0xE0, ..) => {
                self.wheel = (128 | b & 127, a & 127);
                vec![self.wheel]
            }
            // All sound off, all notes off.
            (0xB0, 120 | 123, _) => self.release(),
            _ => Vec::new(),
        }
    }

    fn release(&mut self) -> Vec<(u8, u8)> {
        self.pressed = false;
        let mut all = Self::empty(&mut self.down);
        all.extend(Self::empty(&mut self.held));
        all
    }

    fn empty(keys: &mut [bool; 128]) -> Vec<(u8, u8)> {
        (0..128).filter(|k| std::mem::take(&mut keys[*k as usize])).map(|k| (k, 0)).collect()
    }
}

/// Keys from all keyboards and from the screen. Clones share everything; the last one ends it.
#[derive(Clone, Default)]
pub struct Keyboards {
    shared: Arc<Shared>,
    watching: Option<Arc<Watch>>,
}

struct Watch(Arc<Shared>);

impl Drop for Watch {
    fn drop(&mut self) {
        self.0.stop.store(true, Relaxed);
    }
}

impl Keyboards {
    /// Connect to whatever is there, now and later. To be called on the main thread: macOS tells of new devices there.
    pub fn watch(&mut self, off: &[String]) {
        self.set_off(off);
        let first = MidiInput::new("Mcaster1DAWCast");
        if let Err(e) = &first {
            eprintln!("MIDI: {e}");
        }
        let shared = self.shared.clone();
        self.watching = Some(Arc::new(Watch(shared.clone())));
        std::thread::Builder::new().name("keyboards".into()).spawn(move || {
            let _first = first;
            let mut open: Vec<(String, MidiInputConnection<()>)> = Vec::new();
            while !shared.stop.load(Relaxed) {
                look(&shared, &mut open);
                std::thread::sleep(Duration::from_secs(1));
            }
        }).expect("a thread");
    }

    /// Names of the connected ones.
    pub fn names(&self) -> Vec<String> {
        self.shared.state().names.clone()
    }

    /// Whether one is connected and in use.
    pub fn ready(&self) -> bool {
        let s = self.shared.state();
        s.names.iter().any(|n| !s.off.contains(n))
    }

    pub fn set_off(&self, off: &[String]) {
        self.shared.state().off = off.iter().cloned().collect();
    }

    /// Call this whenever a key is struck. Only the first one counts.
    pub fn on_touch(&self, wake: impl Fn() + Send + Sync + 'static) {
        let _ = self.shared.wake.set(Box::new(wake));
    }

    /// How long ago a key was last struck or let go.
    pub fn touched(&self) -> Option<Duration> {
        let at = self.shared.state().touched?;
        Some(Duration::from_nanos((clock_nanos() - at).max(0) as u64))
    }

    /// Strike a key on the screen, or let it go.
    pub fn play(&self, track: usize, key: u8, velocity: u8) {
        self.shared.state().wait(Struck { at: clock_nanos(), key, velocity, track: Some(track) });
    }

    /// As if this had come from a keyboard, for tests.
    pub fn message(&self, message: &[u8]) {
        self.shared.hear(message);
    }

    /// Everything to be heard now. A key struck a moment ago isn't let go yet.
    pub fn take(&self) -> Vec<Struck> {
        let mut s = self.shared.state();
        let now = clock_nanos();
        let all = std::mem::take(&mut s.waiting);
        let (mut given, mut fresh): (Vec<Struck>, Vec<u8>) = (Vec::new(), Vec::new());
        for k in all {
            if k.key >= 128 {
                given.push(k);
            } else if k.velocity == 0 && fresh.contains(&k.key) {
                s.waiting.push(Struck { at: k.at.max(now + SHORTEST), ..k });
            } else if k.at > now {
                s.waiting.push(k);
            } else if k.velocity == 0 || now - k.at < STALE {
                if k.velocity > 0 {
                    fresh.push(k.key);
                }
                given.push(k);
            }
        }
        given
    }

    /// Forget what nobody has heard.
    pub fn clear(&self) {
        self.shared.state().waiting.clear();
    }

    pub fn start_take(&self) {
        let mut s = self.shared.state();
        let (key, velocity) = s.pedal.wheel;
        let turned = (s.pedal.wheel != REST).then(|| Struck { at: clock_nanos(), key, velocity, track: None });
        s.take = Some(turned.into_iter().collect());
    }

    /// Every key since `start_take`.
    pub fn end_take(&self) -> Vec<Struck> {
        self.shared.state().take.take().unwrap_or_default()
    }
}

fn look(shared: &Arc<Shared>, open: &mut Vec<(String, MidiInputConnection<()>)>) {
    let Ok(input) = MidiInput::new("Mcaster1DAWCast") else { return };
    let ports: Vec<_> = input.ports().into_iter().filter_map(|p| Some((plain(&input.port_name(&p).ok()?), p))).collect();
    // Linux has one that only passes on what programs send.
    let ports: Vec<_> = ports.into_iter().filter(|(n, _)| !n.starts_with("Midi Through")).collect();
    let off = {
        let mut s = shared.state();
        s.names = ports.iter().map(|p| p.0.clone()).collect();
        s.off.clone()
    };
    let before = open.len();
    open.retain(|(name, _)| !off.contains(name) && ports.iter().any(|p| p.0 == *name));
    if open.len() < before {
        // Its keys can't be let go any more.
        let mut s = shared.state();
        let at = clock_nanos();
        let mut last = s.pedal.release();
        if std::mem::replace(&mut s.pedal.wheel, REST) != REST {
            last.push(REST);
        }
        for (key, velocity) in last {
            s.wait(Struck { at, key, velocity, track: None });
        }
    }
    for (name, port) in ports {
        if off.contains(&name) || open.iter().any(|o| o.0 == name) {
            continue;
        }
        let Ok(mut input) = MidiInput::new("Mcaster1DAWCast") else { continue };
        input.ignore(Ignore::All);
        let to = shared.clone();
        match input.connect(&port, "keys", move |_, message, _| to.hear(message), ()) {
            Ok(c) => open.push((name, c)),
            // Such as one that another program has taken for itself.
            Err(e) => eprintln!("MIDI: {name}: {e}"),
        }
    }
}

/// Linux adds numbers that change each time.
fn plain(name: &str) -> String {
    match name.rsplit_once(' ') {
        Some((n, number)) if number.split_once(':').is_some_and(|(a, b)| [a, b].iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))) => n.into(),
        _ => name.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(k: &Keyboards) -> Vec<(u8, u8)> {
        k.take().iter().map(|s| (s.key, s.velocity)).collect()
    }

    #[test]
    fn the_pedal_holds_keys() {
        let k = Keyboards::default();
        k.start_take();
        for m in [[0x90, 60, 100], [0xB0, 64, 127], [0x80, 60, 0], [0x93, 64, 80], [0x93, 64, 0], [0xE0, 0, 64]] {
            k.message(&m);
        }
        assert_eq!(heard(&k), [(60, 100), (64, 80), REST]);
        // Struck again while held: let go first.
        k.message(&[0x90, 60, 50]);
        assert_eq!(heard(&k), [(60, 0), (60, 50)]);
        k.message(&[0xB0, 64, 0]);
        assert_eq!(heard(&k), [(64, 0)], "60 is still down");
        k.message(&[0x80, 60, 0]);
        k.message(&[0x80, 60, 0]);
        assert_eq!(heard(&k), [(60, 0)]);
        assert_eq!(k.end_take().len(), 7);
        assert!(k.end_take().is_empty());
        // Only the wheel's last place is heard, but all are recorded, and a new recording begins where it is.
        k.start_take();
        for v in [70, 80, 90] {
            k.message(&[0xE0, 5, v]);
        }
        assert_eq!(heard(&k), [(128 | 90, 5)]);
        assert_eq!(k.end_take().len(), 3);
        k.start_take();
        assert_eq!(k.end_take().len(), 1);
    }

    #[test]
    fn a_quick_tap_is_heard() {
        let k = Keyboards::default();
        k.play(2, 60, 90);
        k.play(2, 60, 0);
        assert_eq!(k.take().iter().map(|s| (s.track, s.velocity)).collect::<Vec<_>>(), [(Some(2), 90)]);
        assert!(k.take().is_empty());
        std::thread::sleep(Duration::from_millis(70));
        assert_eq!(heard(&k), [(60, 0)]);
        assert_eq!((plain("Keys:Keys MIDI 1 24:0"), plain("Volt 2")), ("Keys:Keys MIDI 1".into(), "Volt 2".into()));
    }

    /// Through the system, from another connection: a keyboard that comes and goes.
    #[test]
    #[cfg(target_os = "macos")]
    fn keyboards_come_and_go() {
        use midir::os::unix::VirtualOutput;
        let name = format!("Mcaster1DAWCast test {}", std::process::id());
        let mut k = Keyboards::default();
        k.watch(&[]);
        let until = |done: &dyn Fn() -> bool| {
            let begun = std::time::Instant::now();
            while !done() {
                assert!(begun.elapsed().as_secs() < 10);
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let mut port = midir::MidiOutput::new("test").unwrap().create_virtual(&name).unwrap();
        until(&|| k.names().contains(&name));
        std::thread::sleep(Duration::from_millis(300));
        k.clear();
        port.send(&[0x90, 61, 99]).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(heard(&k), [(61, 99)]);
        drop(port);
        until(&|| !k.names().contains(&name));
        until(&|| heard(&k) == [(61, 0)]);
    }
}
