//! A plugin as the editor sees it.

use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};

use crate::wire::*;
use crate::{Format, HOST};
use dawcast_core::{Moment, Parameter, Strike};

/// Large plugins take their time to start.
const LOADING: Duration = Duration::from_secs(40);
/// A plugin that keeps the sound waiting for longer is given up.
const STUCK: Duration = Duration::from_secs(3);

static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

/// Use another program as the host than the running one, which must call `host_if_asked`.
pub fn use_host(program: impl Into<PathBuf>) {
    let _ = PROGRAM.set(program.into());
}

pub fn program() -> std::io::Result<PathBuf> {
    PROGRAM.get().cloned().map_or_else(std::env::current_exe, Ok)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Loading,
    Ready,
    /// It could not be loaded, or has crashed.
    Failed(String),
}

struct Known {
    status: Status,
    latency: u32,
    /// How many times it has reported to be ready.
    readies: u64,
    state: Vec<u8>,
    states: u64,
    edited: bool,
    window: bool,
    pictured: Option<bool>,
    complaint: Option<String>,
    choices: Vec<(String, String)>,
    parameters: Arc<Vec<Parameter>>,
}

struct Common {
    known: Mutex<Known>,
    news: Condvar,
}

/// One plugin in a process of its own. Dropping it ends that process.
pub struct Remote {
    child: Mutex<Child>,
    orders: Mutex<ChildStdin>,
    /// Held from a block's question to its answer.
    sound: Mutex<Receiver<Vec<u8>>>,
    common: Arc<Common>,
    /// How long it may take to answer.
    patience: Duration,
}

impl Remote {
    /// Returns at once; the plugin loads meanwhile. Without a state it starts as its maker set it.
    pub fn start(format: Format, id: &str, name: &str, rate: f64, state: &[u8]) -> Result<Self> {
        Self::launch(Load { format, id: id.into(), name: name.into(), instrument: false, offline: false, rate, state: state.to_vec() })
    }

    /// The same for a plugin that plays notes.
    pub fn start_instrument(format: Format, id: &str, name: &str, rate: f64, state: &[u8]) -> Result<Self> {
        Self::launch(Load { format, id: id.into(), name: name.into(), instrument: true, offline: false, rate, state: state.to_vec() })
    }

    /// The same, with everything there is to say.
    pub fn launch(load: Load) -> Result<Self> {
        let program = program()?;
        let log = std::env::var_os("DAWCAST_PLUGIN_LOG").is_some();
        let mut child = Command::new(program)
            .arg(HOST)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(if log { Stdio::inherit() } else { Stdio::null() })
            .spawn()
            .context("the plugin's process can't be started")?;
        let (orders, mut answers) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let known = Known {
            status: Status::Loading,
            latency: 0,
            readies: 0,
            state: load.state.clone(),
            states: 0,
            edited: false,
            window: false,
            pictured: None,
            complaint: None,
            choices: Vec::new(),
            parameters: Arc::default(),
        };
        let common = Arc::new(Common { known: Mutex::new(known), news: Condvar::new() });
        let (to, sound) = channel();
        let ours = common.clone();
        std::thread::Builder::new().name("plugin".into()).spawn(move || {
            while let Ok((tag, body)) = receive(&mut answers) {
                hear(&ours, &to, tag, body);
            }
            ours.fail("it stopped unexpectedly");
        })?;
        let remote = Self { child: Mutex::new(child), orders: Mutex::new(orders), sound: Mutex::new(sound), common, patience: if load.offline { LOADING } else { STUCK } };
        remote.tell(LOAD, &serde_json::to_vec(&load)?);
        Ok(remote)
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.common.known.lock().unwrap()
    }

    /// If it's gone, the listening thread finds out.
    fn tell(&self, tag: u8, body: &[u8]) {
        let _ = send(&mut *self.orders.lock().unwrap(), tag, body);
    }

    fn wait<T>(&self, time: Duration, mut done: impl FnMut(&mut Known) -> Option<T>) -> Result<T> {
        let mut result = None;
        let waiting = |k: &mut Known| {
            result = done(k);
            result.is_none() && !matches!(k.status, Status::Failed(_))
        };
        let (known, _) = self.common.news.wait_timeout_while(self.known(), time, waiting).unwrap();
        match (result, &known.status) {
            (Some(r), _) => Ok(r),
            (None, Status::Failed(e)) => bail!("{e}"),
            (None, _) => Err(anyhow!("it doesn't answer")),
        }
    }

    pub fn status(&self) -> Status {
        self.known().status.clone()
    }

    /// Id and name of every effect in its file, if there are several. Known once it is ready.
    pub fn choices(&self) -> Vec<(String, String)> {
        self.known().choices.clone()
    }

    /// What can be turned from outside. Known once it is ready.
    pub fn parameters(&self) -> Arc<Vec<Parameter>> {
        self.known().parameters.clone()
    }

    /// Turns parameters by their numbers, from 0 to 1, for the sound that comes next. Not before it is ready.
    pub fn turn(&self, turns: &[(u32, f32)]) {
        if !turns.is_empty() {
            self.tell(TURN, &turn_bytes(turns));
        }
    }

    pub fn latency(&self) -> usize {
        self.known().latency as usize
    }

    /// Wait until it is loaded, then have it forget all sound so far. Returns its latency.
    pub fn prepare(&self, rate: f64) -> Result<usize> {
        self.wait(LOADING, |k| (k.readies > 0).then_some(()))?;
        let _quiet = self.sound.lock().unwrap();
        let before = self.known().readies;
        self.tell(PREPARE, &rate.to_le_bytes());
        self.wait(self.patience * 2, |k| (k.readies > before).then_some(k.latency as usize))
    }

    /// Process interleaved stereo in place. False, and nothing changed, if it can't.
    pub fn process(&self, sound: &mut [f32], at: Moment) -> bool {
        self.play(sound, at, &[])
    }

    /// The same, with notes for an instrument, in order.
    pub fn play(&self, sound: &mut [f32], at: Moment, notes: &[Strike]) -> bool {
        let answers = self.sound.lock().unwrap();
        if self.known().status != Status::Ready {
            return false;
        }
        self.tell(SOUND, &[moment_bytes(&at), note_bytes(notes), bytes(sound)].concat());
        match answers.recv_timeout(self.patience) {
            Ok(new) if new.len() == sound.len() * 4 => {
                sound.iter_mut().zip(samples(&new)).for_each(|(s, n)| *s = n);
                true
            }
            _ => {
                self.common.fail("it stopped answering");
                self.stop();
                false
            }
        }
    }

    pub fn show(&self) {
        // Windows lets only the program in front hand that place on.
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(self.process_id());
        }
        self.tell(SHOW, &[]);
    }

    pub fn hide(&self) {
        self.tell(HIDE, &[]);
    }

    pub fn window_open(&self) -> bool {
        self.known().window
    }

    /// Its settings right now.
    pub fn state(&self) -> Result<Vec<u8>> {
        let before = self.known().states;
        self.tell(ASK_STATE, &[]);
        self.wait(STUCK, |k| (k.states > before).then(|| k.state.clone()))
    }

    /// Settings changed in its window since last asked.
    pub fn edited(&self) -> Option<Vec<u8>> {
        let mut k = self.known();
        std::mem::take(&mut k.edited).then(|| k.state.clone())
    }

    /// Something it couldn't do, told once.
    pub fn complaint(&self) -> Option<String> {
        self.known().complaint.take()
    }

    /// Photograph its open window, for tests.
    pub fn picture(&self, file: &Path) -> Result<bool> {
        self.wait(LOADING, |k| k.window.then_some(()))?;
        self.known().pictured = None;
        self.tell(PICTURE, file.to_string_lossy().as_bytes());
        self.wait(LOADING, |k| k.pictured)
    }

    pub fn process_id(&self) -> u32 {
        self.child.lock().unwrap().id()
    }

    fn stop(&self) {
        let mut child = self.child.lock().unwrap();
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Common {
    fn fail(&self, why: &str) {
        let mut k = self.known.lock().unwrap();
        // The first reason is the true one.
        if !matches!(k.status, Status::Failed(_)) {
            k.status = Status::Failed(why.into());
        }
        k.window = false;
        self.news.notify_all();
    }
}

fn hear(common: &Common, sound: &Sender<Vec<u8>>, tag: u8, body: Vec<u8>) {
    if tag == SOUND {
        let _ = sound.send(body);
        return;
    }
    let text = || String::from_utf8_lossy(&body).into_owned();
    if tag == FAILED {
        return common.fail(&text());
    }
    let mut k = common.known.lock().unwrap();
    match tag {
        READY => {
            k.latency = body.try_into().map_or(0, u32::from_le_bytes);
            k.readies += 1;
            if k.status == Status::Loading {
                k.status = Status::Ready;
            }
        }
        STATE => {
            k.states += 1;
            k.state = body;
        }
        EDITED => (k.edited, k.state) = (true, body),
        OPENED => k.window = true,
        CLOSED => k.window = false,
        CHOICES => k.choices = serde_json::from_slice(&body).unwrap_or_default(),
        PARAMETERS => k.parameters = Arc::new(serde_json::from_slice(&body).unwrap_or_default()),
        PICTURED => k.pictured = Some(body == [1]),
        NO_WINDOW => k.complaint = Some(text()),
        _ => {}
    }
    common.news.notify_all();
}
