//! The other side of `Remote`: a process that holds one plugin and its window.

use std::fs::File;
use std::io::stdin;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};

#[cfg(target_os = "macos")]
use crate::au::AudioUnitPlugin;
use crate::vst::Vst3Plugin;
use crate::window::{Screen, Window};
use crate::wire::*;
use crate::{Effect, Format, MAX_BLOCK};
use dawcast_core::Moment;

type Out = Arc<Mutex<File>>;

/// Plugins expect their sound on another thread than their window.
struct Shared(Box<dyn Effect>);
// SAFETY: only `process` is called off the main thread. It shares no more with the rest than
// what is behind locks, and what the plugin formats themselves allow to be called at once.
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

fn say(out: &Out, tag: u8, body: &[u8]) {
    if send(&mut *out.lock().unwrap(), tag, body).is_err() {
        quit(); // nobody is listening
    }
}

/// Ends without the plugin's own clean-up, in which many crash.
fn quit() -> ! {
    #[cfg(unix)]
    unsafe {
        libc::_exit(0)
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        TerminateProcess(GetCurrentProcess(), 0);
        unreachable!()
    }
}

/// Our way to the editor. Plugins print to standard output; that goes where errors go from now on.
#[cfg(unix)]
fn claim_output() -> File {
    use std::os::fd::FromRawFd;
    unsafe {
        let own = libc::dup(1);
        libc::dup2(2, 1);
        File::from_raw_fd(own)
    }
}

#[cfg(windows)]
fn claim_output() -> File {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::System::Console::*;
    unsafe {
        let own = GetStdHandle(STD_OUTPUT_HANDLE);
        SetStdHandle(STD_OUTPUT_HANDLE, GetStdHandle(STD_ERROR_HANDLE));
        File::from_raw_handle(own)
    }
}

/// Prints what a VST3 file offers. Its code has to be loaded for that, so this is done in a process of its own.
pub fn describe(file: &str) -> ! {
    let mut out = claim_output();
    match crate::vst::describe(file) {
        Ok(card) => {
            let _ = serde_json::to_writer(&mut out, &card);
        }
        Err(e) => eprintln!("{e:#}"),
    }
    quit()
}

pub fn run() -> ! {
    let out = Arc::new(Mutex::new(claim_output()));
    let effect = Arc::new(OnceLock::new());
    let (tx, orders) = channel();
    let (out2, effect2) = (out.clone(), effect.clone());
    std::thread::spawn(move || listen(&out2, &effect2, &tx));
    if let Err(e) = main_loop(&out, &effect, &orders) {
        say(&out, FAILED, format!("{e:#}").as_bytes());
    }
    quit()
}

/// Sound is answered right here; the rest is for the main thread.
fn listen(out: &Out, effect: &OnceLock<Shared>, orders: &Sender<(u8, Vec<u8>)>) {
    #[cfg(target_os = "macos")]
    unsafe {
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(class: u32, priority: i32) -> i32;
        }
        pthread_set_qos_class_self_np(0x21, 0); // as urgent as what the user sees and hears
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::*;
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    }
    let mut input = stdin().lock();
    let mut sides = [Vec::new(), Vec::new()];
    while let Ok((tag, body)) = receive(&mut input) {
        if let Some(effect) = effect.get().filter(|_| tag == TURN) {
            turns(&body).for_each(|(id, value)| effect.0.turn(id, value.clamp(0.0, 1.0)));
            continue;
        }
        let Some(effect) = effect.get().filter(|_| tag == SOUND) else {
            let _ = orders.send((tag, body));
            continue;
        };
        sides.iter_mut().for_each(Vec::clear);
        let Some((at, rest)) = body.split_first_chunk() else { quit() };
        let Some((strikes, sound)) = notes(rest) else { quit() };
        for (i, s) in samples(sound).enumerate() {
            sides[i % 2].push(s);
        }
        let [left, right] = &mut sides;
        if let Err(e) = effect.0.process(left, right, moment(at), &strikes) {
            say(out, FAILED, format!("{e:#}").as_bytes());
            quit();
        }
        let both: Vec<f32> = left.iter().zip(right.iter()).flat_map(|(l, r)| [*l, *r]).collect();
        say(out, SOUND, &bytes(&both));
    }
    quit() // the editor is gone
}

fn ready(out: &Out, effect: &Shared) {
    say(out, READY, &effect.0.latency().to_le_bytes());
}

fn main_loop(out: &Out, shared: &OnceLock<Shared>, orders: &Receiver<(u8, Vec<u8>)>) -> Result<()> {
    let mut screen = Screen::new()?;
    let (tag, body) = orders.recv()?;
    ensure!(tag == LOAD, "nothing to load");
    let load: Load = serde_json::from_slice(&body)?;
    let effect: Box<dyn Effect> = match load.format {
        #[cfg(target_os = "macos")]
        Format::Au => Box::new(AudioUnitPlugin::load(&load.id, load.rate, load.instrument, load.offline)?),
        Format::Mc1 => bail!("our own effects need no process"),
        Format::Vst3 => Box::new(Vst3Plugin::load(&load.id, load.rate, load.instrument, load.offline)?),
        #[cfg(not(target_os = "macos"))]
        Format::Au => bail!("Audio Units work on macOS only"),
    };
    if !load.state.is_empty() {
        effect.restore(&load.state)?;
    }
    // Some only find out that they can't work, or how late they are, when they do.
    let mut silence = [[0.0; MAX_BLOCK]; 2];
    let [l, r] = &mut silence;
    effect.process(l, r, Moment::default(), &[])?;
    effect.prepare(load.rate)?;
    let effect = shared.get_or_init(|| Shared(effect));
    let mut state = effect.0.state().unwrap_or_default();
    effect.0.touched();
    say(out, CHOICES, &serde_json::to_vec(&effect.0.choices())?);
    say(out, PARAMETERS, &serde_json::to_vec(&effect.0.parameters())?);
    ready(out, effect);

    let mut window: Option<Window> = None;
    let mut away = false;
    let mut looked = Instant::now();
    let mut latency = effect.0.latency();
    loop {
        while let Ok((tag, body)) = orders.try_recv() {
            match tag {
                PREPARE => {
                    let rate = body.try_into().map(f64::from_le_bytes).ok().context("bad rate")?;
                    effect.0.prepare(rate)?;
                    ready(out, effect);
                }
                ASK_STATE => {
                    state = effect.0.state().unwrap_or(state);
                    say(out, STATE, &state);
                }
                SHOW => {
                    if window.is_none() {
                        match screen.open(&load.name, &*effect.0) {
                            Ok(w) => window = Some(w),
                            Err(e) => {
                                say(out, NO_WINDOW, format!("{e:#}").as_bytes());
                                continue;
                            }
                        }
                    }
                    if let Some(w) = &window {
                        away = false;
                        w.present();
                        looked = Instant::now();
                        say(out, OPENED, &[]);
                    }
                }
                HIDE => {
                    if let Some(w) = &window {
                        w.hide();
                        away = false;
                    }
                }
                PICTURE => {
                    let done = window.as_ref().is_some_and(|w| w.picture(&String::from_utf8_lossy(&body)));
                    say(out, PICTURED, &[done as u8]);
                }
                _ => bail!("unknown order {tag}"),
            }
        }

        effect.0.idle();
        if let Some(w) = &window {
            let look = looked.elapsed() > Duration::from_millis(400);
            let closed = !away && !w.visible();
            if look || closed {
                looked = Instant::now();
                if effect.0.touched()
                    && let Ok(now) = effect.0.state()
                    && now != state
                {
                    state = now;
                    say(out, EDITED, &state);
                }
                if effect.0.latency() != latency {
                    latency = effect.0.latency();
                    ready(out, effect);
                }
                // The window belongs to Mcaster1DAWCast: it goes away with it when another app comes up.
                let ours = Window::ours_in_front();
                if ours == away && !closed {
                    away = !ours;
                    if away { w.hide() } else { w.unhide() }
                }
            }
            if closed {
                effect.0.close();
                window = None;
                say(out, CLOSED, &[]);
            } else if let Some(size) = effect.0.size() {
                w.fit(size);
            }
        }

        let nap = if window.is_some() { 0.01 } else { 0.03 };
        screen.rest(nap);
    }
}
