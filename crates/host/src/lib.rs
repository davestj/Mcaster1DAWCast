//! Hosting for third-party audio effects: Audio Units on macOS, VST3 everywhere.
//!
//! Plugins are other people's native code, so each runs in a process of its own: this program,
//! started again as a host. A crash ends that process and nothing else.

#[cfg(target_os = "macos")]
mod au;
mod find;
mod host;
mod message;
mod module;
mod remote;
mod vst;
mod window;
mod wire;

pub use find::list;
use find::split_id;
use dawcast_core::{Moment, Parameter, Strike};
pub use dawcast_core::PluginFormat as Format;
pub use remote::{Remote, Status, use_host};
pub use wire::Load;

/// Largest block a plugin is asked to process at once.
pub const MAX_BLOCK: usize = 512;

/// The argument that makes a program a plugin host.
pub const HOST: &str = "--plugin-host";

/// An installed plugin.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub format: Format,
    /// Audio Unit code, or path of a VST3 bundle. One of several effects in a bundle has `|` and its class id added.
    pub id: String,
    pub maker: String,
    pub name: String,
    /// It plays notes; otherwise it is an effect.
    pub instrument: bool,
    /// What it is for, such as "Reverb", as far as it can be told.
    pub kind: &'static str,
}

/// To be called first thing in `main`: when started as a plugin host, it never returns.
pub fn host_if_asked() {
    if std::env::args().nth(1).as_deref() == Some(HOST) {
        match std::env::args().nth(2) {
            Some(file) => host::describe(&file),
            None => host::run(),
        }
    }
}

/// The notes of a part of the sound, counted from its beginning.
fn notes_in(notes: &[Strike], from: usize, frames: usize) -> Vec<Strike> {
    let inside = notes.iter().filter(|n| (from..from + frames).contains(&(n.frame as usize)));
    inside.map(|n| Strike { frame: n.frame - from as u32, ..*n }).collect()
}

/// What an instrument is still sounding, which has to end before a new start.
struct Held {
    keys: [bool; 128],
    bent: bool,
    loud: bool,
}

impl Held {
    const NOTHING: Self = Self { keys: [false; 128], bent: false, loud: false };

    fn notes(&mut self, notes: &[Strike]) {
        for n in notes {
            match n.bend() {
                Some(b) => self.bent = b != 0.0,
                None => self.keys[n.key as usize & 127] = n.velocity > 0,
            }
        }
    }

    fn sound(&mut self, left: &[f32], right: &[f32]) {
        self.loud = left.iter().chain(right).any(|s| s.abs() > 1e-4);
    }

    fn sounds(&self) -> bool {
        self.loud || self.bent || self.keys.contains(&true)
    }

    fn release(&self) -> Vec<Strike> {
        let wheel = self.bent.then(|| Strike::wheel(0, 0.0));
        wheel.into_iter().chain((0..128).filter(|k| self.keys[*k as usize]).map(|key| Strike { frame: 0, key, velocity: 0 })).collect()
    }
}

/// Lets all keys go and runs an instrument unheard until it is silent. Resetting alone leaves echoes in some.
fn fade_out<T>(audio: &mut T, held: impl Fn(&mut T) -> &mut Held, mut run: impl FnMut(&mut T, &mut [f32], &mut [f32], &[Strike]) -> anyhow::Result<()>) -> anyhow::Result<()> {
    let begun = std::time::Instant::now();
    let mut notes = held(audio).release();
    while held(audio).sounds() && begun.elapsed() < std::time::Duration::from_millis(200) {
        let mut silence = [[0.0; MAX_BLOCK]; 2];
        let [l, r] = &mut silence;
        run(audio, l, r, &std::mem::take(&mut notes))?;
    }
    Ok(())
}

/// A stereo effect or an instrument inside the host. Sound is processed on one thread; all else, on the main one.
trait Effect {
    /// Delay the plugin adds, in samples, which the mixer has to make up for.
    fn latency(&self) -> u32;
    /// Id and name of everything the same file offers, if there is more than this.
    fn choices(&self) -> Vec<(String, String)> {
        Vec::new()
    }
    /// Forget all sound so far and be ready for more at this rate.
    fn prepare(&self, rate: f64) -> anyhow::Result<()>;
    /// Process both channels in place. Any length; split into blocks internally. Notes are in order.
    fn process(&self, left: &mut [f32], right: &mut [f32], at: Moment, notes: &[Strike]) -> anyhow::Result<()>;
    fn state(&self) -> anyhow::Result<Vec<u8>>;
    fn restore(&self, state: &[u8]) -> anyhow::Result<()>;
    /// Called often on the main thread, to pass on what the sound part has to say to the window.
    fn idle(&self) {}
    /// Everything that can be turned from outside.
    fn parameters(&self) -> Vec<Parameter> {
        Vec::new()
    }
    /// Turns something, from 0 to 1. Called where sound is processed.
    fn turn(&self, _id: u32, _value: f32) {}
    /// Whether settings may have changed since last asked.
    fn touched(&self) -> bool;
    /// Put the plugin's own editor into a view (macOS), an X11 window (Linux) or a window (Windows).
    fn open(&self, parent: *mut std::ffi::c_void) -> anyhow::Result<()>;
    fn close(&self);
    /// Size the editor has or wants, in points.
    fn size(&self) -> Option<(f64, f64)>;
}
