// SPDX-License-Identifier: GPL-3.0-or-later
//! Sound straight to and from a device's own driver on Windows, past the system's mixer, for the shortest delay.
//!
//! From Mcaster1Tuner; added here: several outputs at once, which are mixed. The app calls these devices ASIO.
//!
//! One thread owns the driver, as drivers expect. The input and the outputs use the same one, so what comes in can
//! go out in the same block. The sample rate and the block size are those set in the driver's own window; neither
//! is ever changed here.
#![cfg_attr(not(windows), allow(dead_code))]

mod abi;
#[cfg(test)]
mod fake;
#[cfg(windows)]
mod system;

use std::cell::UnsafeCell;
use std::ffi::{c_char, c_void};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering::*};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};

use abi::{BufferInfo, Callbacks, ChannelInfo, Format, OK, This, YES, about};

/// Device ids that belong here start with this.
pub const PREFIX: &str = "asio:";
/// Drivers can be slow to load, and some wait for the device.
const PATIENCE: Duration = Duration::from_secs(12);
const MOST_INPUTS: i32 = 64;

/// An installed driver, which may or may not have its device connected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Driver {
    pub id: String,
    pub name: String,
}

pub fn drivers() -> Vec<Driver> {
    #[cfg(test)]
    return fake::drivers();
    #[cfg(all(windows, not(test)))]
    return system::drivers();
    #[cfg(not(any(windows, test)))]
    Vec::new()
}

pub fn is(query: Option<&str>) -> bool {
    query.is_some_and(|q| q.starts_with(PREFIX))
}

/// By id, or by a part of the name after the prefix.
fn find(query: &str) -> Result<Driver> {
    let part = query.trim_start_matches(PREFIX).to_lowercase();
    let mut all = drivers();
    let at = all
        .iter()
        .position(|d| d.id.eq_ignore_ascii_case(query))
        .or_else(|| {
            all.iter()
                .position(|d| d.name.to_lowercase().contains(&part))
        })
        .context("this device's driver is not installed")?;
    Ok(all.swap_remove(at))
}

/// A driver that is running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub id: String,
    pub name: String,
    pub inputs: u16,
    /// Of these the first two are used.
    pub outputs: u16,
    pub rate: u32,
    /// Samples in a block.
    pub block: u32,
    /// From the input to the output, in samples, as the driver reports it.
    pub delay: u32,
    /// Its two parts: until the input is here, and from here to the output.
    pub parts: [u32; 2],
}

/// How many may play at once: the song, the guitar and the keyboard.
const OUTPUTS: usize = 3;

/// What was found out about drivers that were opened: inputs, outputs and rate.
static KNOWN: Mutex<Vec<(String, u16, u16, u32)>> = Mutex::new(Vec::new());

/// Inputs, outputs and rate of a driver, if it was ever open.
pub fn known(id: &str) -> Option<(u16, u16, u32)> {
    KNOWN.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|k| k.0 == id).map(|k| (k.1, k.2, k.3))
}

static CHANGED: AtomicBool = AtomicBool::new(false);

/// Whether the driver was closed since the last call because its settings were changed.
pub fn changed() -> bool {
    CHANGED.swap(false, SeqCst)
}

/// Something the user of a side should know. Never sent from the driver's own thread.
pub enum News {
    /// Sound was lost.
    Gap,
    /// The driver was closed, and why.
    Lost(String),
}

type Tell = Box<dyn Fn(News) + Send>;
/// Gets every input, interleaved.
pub type Hear = Box<dyn FnMut(&[f32]) + Send>;
/// Fills left and right in turn.
pub type Fill = Box<dyn FnMut(&mut [f32]) + Send>;

enum Work {
    Input(Hear),
    Output(Fill),
}

type Make = Box<dyn FnOnce(&Info) -> Work + Send>;

enum Ask {
    Join {
        query: String,
        input: bool,
        make: Make,
        tell: Tell,
        reply: Sender<Result<(Info, u64)>>,
    },
    Leave {
        ticket: u64,
        done: Sender<()>,
    },
    Panel,
    Close(Sender<()>),
}

/// One side in use. Dropping it ends that, and closes the driver if the other side is not in use.
pub struct Joined {
    pub info: Info,
    ticket: u64,
}

impl Drop for Joined {
    fn drop(&mut self) {
        let (done, wait) = mpsc::channel();
        ask(Ask::Leave {
            ticket: self.ticket,
            done,
        });
        let _ = wait.recv_timeout(PATIENCE);
    }
}

/// Listen to a device. `make` gets what the device is like, and returns what takes the sound on the driver's
/// thread, where it must not wait for anything.
pub fn listen(
    query: &str,
    make: impl FnOnce(&Info) -> Hear + Send + 'static,
    tell: impl Fn(News) + Send + 'static,
) -> Result<Joined> {
    join(
        query,
        true,
        Box::new(|i| Work::Input(make(i))),
        Box::new(tell),
    )
}

/// Play on a device, as `listen`.
pub fn play(
    query: &str,
    make: impl FnOnce(&Info) -> Fill + Send + 'static,
    tell: impl Fn(News) + Send + 'static,
) -> Result<Joined> {
    join(
        query,
        false,
        Box::new(|i| Work::Output(make(i))),
        Box::new(tell),
    )
}

fn join(query: &str, input: bool, make: Make, tell: Tell) -> Result<Joined> {
    let (reply, answer) = mpsc::channel();
    ask(Ask::Join {
        query: query.to_owned(),
        input,
        make,
        tell,
        reply,
    });
    let (info, ticket) = answer
        .recv_timeout(PATIENCE)
        .map_err(|_| anyhow!("its driver is not responding"))??;
    Ok(Joined { info, ticket })
}

/// The driver in use, if any.
pub fn running() -> Option<Info> {
    NOW.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Open the driver's own settings window, where the block size and the rate are set.
pub fn open_panel() {
    if running().is_some() {
        ask(Ask::Panel);
    }
}

/// Close the driver before the program ends: some hang or hold on to the device otherwise.
pub fn close() {
    if running().is_some() {
        let (done, wait) = mpsc::channel();
        ask(Ask::Close(done));
        let _ = wait.recv_timeout(Duration::from_secs(4));
    }
}

static NOW: Mutex<Option<Info>> = Mutex::new(None);

fn ask(what: Ask) {
    static HOST: OnceLock<Mutex<Sender<Ask>>> = OnceLock::new();
    let host = HOST.get_or_init(|| {
        let (send, inbox) = mpsc::channel();
        std::thread::spawn(move || host(inbox));
        Mutex::new(send)
    });
    let _ = host.lock().unwrap_or_else(|e| e.into_inner()).send(what);
}

/// What the driver has said, for the thread that owns it.
struct Said {
    reset: AtomicBool,
    gaps: AtomicU32,
    /// As bits.
    rate: AtomicU64,
}

static SAID: Said = Said {
    reset: AtomicBool::new(false),
    gaps: AtomicU32::new(0),
    rate: AtomicU64::new(0),
};

/// What the driver's thread works with. The queues bring a new user of a side, and take the old one away to be
/// dropped elsewhere.
struct Running {
    driver: This,
    block: usize,
    inputs: Vec<(Format, [*mut c_void; 2])>,
    outputs: Vec<(Format, [*mut c_void; 2])>,
    heard: Vec<f32>,
    filled: Vec<f32>,
    hear: Option<Hear>,
    fill: [Option<Fill>; OUTPUTS],
    part: Vec<f32>,
    new: rtrb::Consumer<(usize, Option<Work>)>,
    old: rtrb::Producer<Work>,
    tell_ready: bool,
}

struct Slot(UnsafeCell<Running>);

static CURRENT: AtomicPtr<Slot> = AtomicPtr::new(null_mut());
/// Set while the driver's thread is in `switch`.
static INSIDE: AtomicBool = AtomicBool::new(false);

extern "C" fn switch(half: i32, _: i32) {
    if INSIDE.swap(true, SeqCst) {
        // Called again before the last block was done.
        SAID.gaps.fetch_add(1, Relaxed);
        return;
    }
    let slot = CURRENT.load(SeqCst);
    if !slot.is_null() {
        // Only one caller gets here at a time, and `Session::close` waits for it before the slot is freed.
        unsafe { (*(*slot).0.get()).work(half as usize & 1) };
    }
    INSIDE.store(false, SeqCst);
}

extern "C" fn switch_timed(_: *mut c_void, half: i32, direct: i32) -> *mut c_void {
    switch(half, direct);
    null_mut()
}

extern "C" fn rate_changed(rate: f64) {
    SAID.rate.store(rate.to_bits(), Relaxed);
}

extern "C" fn message(what: i32, value: i32, _: *mut c_void, _: *mut f64) -> i32 {
    match what {
        about::SUPPORTED => {
            use about::*;
            [ENGINE_VERSION, RESET, RESYNC, LATENCIES, OVERLOAD].contains(&value) as i32
        }
        about::ENGINE_VERSION => 2,
        about::RESET => {
            SAID.reset.store(true, Relaxed);
            YES
        }
        about::RESYNC | about::OVERLOAD => {
            SAID.gaps.fetch_add(1, Relaxed);
            YES
        }
        about::LATENCIES => YES,
        _ => 0,
    }
}

static CALLBACKS: Callbacks = Callbacks {
    switch,
    rate_changed,
    message,
    switch_timed,
};

impl Running {
    fn work(&mut self, half: usize) {
        while let Ok((side, work)) = self.new.pop() {
            let old = if side == 0 {
                self.hear.take().map(Work::Input)
            } else {
                self.fill[side - 1].take().map(Work::Output)
            };
            // There is always room: `Session` empties it before adding to the other queue.
            if let Some(old) = old
                && let Err(rtrb::PushError::Full(old)) = self.old.push(old)
            {
                std::mem::forget(old);
            }
            match work {
                Some(Work::Input(h)) => self.hear = Some(h),
                Some(Work::Output(f)) => self.fill[side - 1] = Some(f),
                None => {}
            }
        }
        if let Some(hear) = &mut self.hear {
            let wide = self.inputs.len();
            for (n, (format, halves)) in self.inputs.iter().enumerate() {
                let heard = &mut self.heard;
                // The driver made room for a block.
                unsafe { format.read(halves[half], self.block, |i, v| heard[i * wide + n] = v) };
            }
            hear(&self.heard);
        }
        self.filled.fill(0.0);
        for fill in self.fill.iter_mut().flatten() {
            fill(&mut self.part);
            self.filled.iter_mut().zip(&self.part).for_each(|(a, b)| *a += b);
        }
        let one = self.outputs.len() == 1;
        for (n, (format, halves)) in self.outputs.iter().enumerate() {
            let filled = &self.filled;
            let value = |i: usize| {
                if one {
                    0.5 * (filled[2 * i] + filled[2 * i + 1])
                } else {
                    filled[2 * i + n]
                }
            };
            unsafe { format.write(halves[half], self.block, value) };
        }
        if self.tell_ready {
            unsafe { ((*(*self.driver).table).output_ready)(self.driver) };
        }
    }
}

struct User {
    ticket: u64,
    tell: Tell,
}

/// An open driver.
struct Session {
    info: Info,
    driver: This,
    slot: *mut Slot,
    new: rtrb::Producer<(usize, Option<Work>)>,
    old: rtrb::Consumer<Work>,
    /// The input, then the outputs.
    users: [Option<User>; 1 + OUTPUTS],
}

/// Calls one of the driver's functions.
macro_rules! call {
    ($driver:expr, $name:ident $(, $arg:expr)*) => {
        unsafe { ((*(*$driver).table).$name)($driver $(, $arg)*) }
    };
}

/// The driver's own words about what went wrong, or else ours for the code.
fn why(driver: This, code: i32) -> String {
    let mut room = [0 as c_char; 256];
    call!(driver, error_message, room.as_mut_ptr());
    let own: Vec<u8> = room
        .iter()
        .map(|c| *c as u8)
        .take_while(|c| *c != 0)
        .collect();
    let own = String::from_utf8_lossy(&own).trim().to_owned();
    if !own.is_empty() {
        return own;
    }
    match code {
        -1000 => "it is not connected".into(),
        -999 => "it is not working properly".into(),
        -995 => "it has no clock. Check its clock source".into(),
        -994 => "there is not enough memory".into(),
        _ => format!("error {code}"),
    }
}

/// Lets go of a driver that did not get as far as a session.
struct Loaded(This, bool);

impl Drop for Loaded {
    fn drop(&mut self) {
        if !self.0.is_null() {
            if self.1 {
                call!(self.0, dispose);
            }
            call!(self.0, release);
        }
    }
}

impl Session {
    fn open(d: Driver) -> Result<Self> {
        let mut loaded = Loaded(load(d.id.trim_start_matches(PREFIX))?, false);
        let driver = loaded.0;
        ensure!(call!(driver, init, window()) != 0, "{}", why(driver, -1000));
        let check = |code: i32| match code {
            OK => Ok(()),
            bad => Err(anyhow!(why(driver, bad))),
        };
        let (mut ins, mut outs) = (0, 0);
        check(call!(driver, channels, &mut ins, &mut outs))?;
        ensure!(ins > 0 || outs > 0, "it has no inputs or outputs");
        let mut rate = 0.0;
        check(call!(driver, rate, &mut rate))?;
        ensure!(
            rate.is_finite() && rate >= 8000.0,
            "it has not been given a sample rate. Set one in its own settings"
        );
        let (mut least, mut most, mut block, mut step) = (0, 0, 0, 0);
        check(call!(
            driver,
            buffer_size,
            &mut least,
            &mut most,
            &mut block,
            &mut step
        ))?;
        ensure!(
            (1..=65_536).contains(&block),
            "its block size makes no sense ({block})"
        );

        let mut formats = Vec::new();
        let mut buffers = Vec::new();
        for (is_input, count) in [(1, ins.min(MOST_INPUTS)), (0, outs.min(2))] {
            for channel in 0..count {
                let mut c = ChannelInfo {
                    channel,
                    is_input,
                    is_active: 0,
                    group: 0,
                    sample: -1,
                    name: [0; 32],
                };
                check(call!(driver, channel, &mut c))?;
                formats.push(Format::from_code(c.sample).with_context(|| {
                    format!(
                        "it uses a sample format that is not supported ({})",
                        c.sample
                    )
                })?);
                buffers.push(BufferInfo {
                    is_input,
                    channel,
                    halves: [null_mut(); 2],
                });
            }
        }
        SAID.reset.store(false, Relaxed);
        SAID.gaps.store(0, Relaxed);
        SAID.rate.store(rate.to_bits(), Relaxed);
        check(call!(
            driver,
            create,
            buffers.as_mut_ptr(),
            buffers.len() as i32,
            block,
            &CALLBACKS
        ))?;
        loaded.1 = true;
        let mut sides = [Vec::new(), Vec::new()];
        for (b, f) in buffers.iter().zip(formats) {
            for half in b.halves {
                ensure!(!half.is_null(), "it gave no memory for the sound");
                // Nothing left over is heard.
                unsafe { half.cast::<u8>().write_bytes(0, block as usize * f.bytes()) };
            }
            sides[(b.is_input == 0) as usize].push((f, b.halves));
        }
        let (mut before, mut after) = (0, 0);
        call!(driver, latencies, &mut before, &mut after);
        let info = Info {
            id: d.id,
            name: d.name,
            inputs: ins.min(MOST_INPUTS) as u16,
            outputs: outs.min(i32::from(u16::MAX)) as u16,
            rate: rate.round() as u32,
            block: block as u32,
            delay: before.max(0) as u32 + after.max(0) as u32,
            parts: [before.max(0) as u32, after.max(0) as u32],
        };
        {
            let mut all = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
            all.retain(|k| k.0 != info.id);
            all.push((info.id.clone(), info.inputs, info.outputs, info.rate));
        }
        let (new, inbox) = rtrb::RingBuffer::new(16);
        let (trash, old) = rtrb::RingBuffer::new(32);
        let [inputs, outputs] = sides;
        let slot = Box::into_raw(Box::new(Slot(UnsafeCell::new(Running {
            driver,
            block: block as usize,
            heard: vec![0.0; block as usize * inputs.len()],
            filled: vec![0.0; block as usize * 2],
            inputs,
            outputs,
            hear: None,
            fill: [const { None }; OUTPUTS],
            part: vec![0.0; block as usize * 2],
            new: inbox,
            old: trash,
            tell_ready: call!(driver, output_ready) == OK,
        }))));
        // From here `close` cleans up.
        loaded.0 = null_mut();
        let session = Self {
            info,
            driver,
            slot,
            new,
            old,
            users: [const { None }; 1 + OUTPUTS],
        };
        CURRENT.store(slot, SeqCst);
        let begun = call!(driver, start);
        if begun != OK {
            let why = why(driver, begun);
            session.close("");
            bail!(why);
        }
        *NOW.lock().unwrap_or_else(|e| e.into_inner()) = Some(session.info.clone());
        Ok(session)
    }

    fn send(&mut self, side: usize, work: Option<Work>) -> Result<()> {
        while self.old.pop().is_ok() {}
        self.new
            .push((side, work))
            .map_err(|_| anyhow!("its driver stopped asking for sound"))
    }

    /// Tells whoever still uses it why, unless there is nothing to say.
    fn close(mut self, why: &str) {
        *NOW.lock().unwrap_or_else(|e| e.into_inner()) = None;
        call!(self.driver, stop);
        CURRENT.store(null_mut(), SeqCst);
        let clock = Instant::now();
        while INSIDE.load(SeqCst) && clock.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(1));
        }
        call!(self.driver, dispose);
        call!(self.driver, release);
        // If its thread is stuck inside, the memory has to stay.
        if !INSIDE.load(SeqCst) {
            drop(unsafe { Box::from_raw(self.slot) });
        }
        while self.old.pop().is_ok() {}
        for u in self.users.iter().flatten() {
            (u.tell)(News::Lost(why.to_owned()));
        }
    }

    /// Why it has to be opened again, if it does.
    fn over(&self) -> Option<&'static str> {
        let rate = f64::from_bits(SAID.rate.load(Relaxed));
        if SAID.reset.load(Relaxed) {
            Some("its settings were changed")
        } else if rate.round() as u32 != self.info.rate {
            Some("its sample rate was changed")
        } else {
            None
        }
    }
}

/// Owns the driver, whoever uses it.
fn host(inbox: Receiver<Ask>) {
    #[cfg(windows)]
    system::prepare();
    let mut session: Option<Session> = None;
    let mut tickets = 0;
    loop {
        #[cfg(windows)]
        system::take_messages();
        let over = session.as_ref().and_then(Session::over);
        if let Some(why) = over
            && let Some(s) = session.take()
        {
            CHANGED.store(true, SeqCst);
            s.close(why);
        }
        if let Some(s) = &session
            && SAID.gaps.swap(0, Relaxed) > 0
        {
            for u in s.users.iter().flatten() {
                (u.tell)(News::Gap);
            }
        }
        let wait = if session.is_some() { 10 } else { 100 };
        match inbox.recv_timeout(Duration::from_millis(wait)) {
            Ok(Ask::Join {
                query,
                input,
                make,
                tell,
                reply,
            }) => {
                tickets += 1;
                let done = enter(&mut session, &query, input, make, tell, tickets);
                if session
                    .as_ref()
                    .is_some_and(|s| s.users.iter().all(Option::is_none))
                    && let Some(s) = session.take()
                {
                    s.close("");
                }
                let joined = done.is_ok();
                // Whoever asked may have given up waiting.
                if reply.send(done.map(|i| (i, tickets))).is_err() && joined {
                    leave(&mut session, tickets);
                }
            }
            Ok(Ask::Leave { ticket, done }) => {
                leave(&mut session, ticket);
                let _ = done.send(());
            }
            Ok(Ask::Panel) => {
                if let Some(s) = &session {
                    call!(s.driver, panel);
                }
            }
            Ok(Ask::Close(done)) => {
                if let Some(s) = session.take() {
                    s.close("the app is closing");
                }
                let _ = done.send(());
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn enter(
    session: &mut Option<Session>,
    query: &str,
    input: bool,
    make: Make,
    tell: Tell,
    ticket: u64,
) -> Result<Info> {
    let d = find(query)?;
    if let Some(s) = session.take_if(|s| s.info.id != d.id || s.over().is_some()) {
        // The input is what the app is for, so it goes first.
        if s.info.id != d.id && !input && s.users[0].is_some() {
            let name = s.info.name.clone();
            *session = Some(s);
            bail!(
                "only one direct device can be used at a time, and the input uses {name}. Choose the same one for both"
            );
        }
        let why = s.over().unwrap_or("another direct device was chosen");
        s.close(why);
    }
    let name = d.name.clone();
    if session.is_none() {
        *session = Some(Session::open(d).with_context(|| name.clone())?);
    }
    let Some(s) = session else {
        bail!("{name} is not open");
    };
    let some = if input { s.info.inputs } else { s.info.outputs };
    ensure!(
        some > 0,
        "{name} has no {}",
        if input { "inputs" } else { "outputs" }
    );
    let side = if input { 0 } else { 1 + s.users[1..].iter().position(Option::is_none).with_context(|| format!("{name} is already used by too many"))? };
    let work = make(&s.info);
    s.send(side, Some(work))?;
    s.users[side] = Some(User { ticket, tell });
    Ok(s.info.clone())
}

fn leave(session: &mut Option<Session>, ticket: u64) {
    let Some(s) = session else { return };
    let Some(side) = s
        .users
        .iter()
        .position(|u| u.as_ref().is_some_and(|u| u.ticket == ticket))
    else {
        return;
    };
    s.users[side] = None;
    if s.users.iter().all(Option::is_none) {
        if let Some(s) = session.take() {
            s.close("");
        }
    } else {
        let _ = s.send(side, None);
    }
}

fn load(class: &str) -> Result<This> {
    #[cfg(test)]
    return fake::load(class);
    #[cfg(all(windows, not(test)))]
    return system::load(class);
    #[cfg(not(any(windows, test)))]
    bail!("{class} can only be used on Windows")
}

fn window() -> *mut c_void {
    #[cfg(windows)]
    return system::window();
    #[cfg(not(windows))]
    null_mut()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    use super::fake::{ALIVE, BLOCK, PANELS, PLAYED, SAY, STARTS, sound, turn};
    use super::*;

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let clock = Instant::now();
        while !done() {
            assert!(
                clock.elapsed() < Duration::from_secs(10),
                "waited for {what}"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    type Heard = Arc<Mutex<Vec<f32>>>;
    type Told = Arc<Mutex<Vec<String>>>;

    fn tell(told: &Told) -> impl Fn(News) + Send + 'static {
        let told = told.clone();
        move |n| {
            told.lock().unwrap().push(match n {
                News::Gap => "gap".into(),
                News::Lost(why) => why,
            })
        }
    }

    fn hear(query: &str) -> Result<(Joined, Heard, Told)> {
        let (heard, told) = (Heard::default(), Told::default());
        let to = heard.clone();
        let joined = listen(
            query,
            move |_| Box::new(move |x: &[f32]| to.lock().unwrap().extend(x)),
            tell(&told),
        )?;
        Ok((joined, heard, told))
    }

    fn sing(query: &str, left: f32) -> Result<(Joined, Told)> {
        let told = Told::default();
        let fill = move |out: &mut [f32]| {
            out.chunks_mut(2)
                .for_each(|f| f.copy_from_slice(&[left, -0.5]));
        };
        Ok((play(query, move |_| Box::new(fill), tell(&told))?, told))
    }

    fn gone() {
        assert_eq!((ALIVE.load(SeqCst), running()), (0, None));
        assert!(CURRENT.load(SeqCst).is_null());
    }

    #[test]
    fn every_input_arrives_whole() {
        let _turn = turn();
        for (id, wide) in [("asio:{1}", 2), ("asio:{2}", 3)] {
            let (joined, heard, told) = hear(id).unwrap();
            assert_eq!(
                (joined.info.inputs, joined.info.rate, joined.info.block),
                (wide, 48_000, 64)
            );
            assert_eq!(running().as_ref(), Some(&joined.info));
            until("sound", || heard.lock().unwrap().len() > 20_000);
            drop(joined);
            gone();
            let heard = heard.lock().unwrap();
            let first = (0..997)
                .find(|f| (heard[0] - sound(*f, 0)).abs() < 1e-5)
                .unwrap();
            for (n, frame) in heard.chunks_exact(wide as usize).enumerate() {
                for (c, v) in frame.iter().enumerate() {
                    assert!(
                        (v - sound(first + n as u64, c)).abs() < 1e-5,
                        "frame {n}, channel {c}"
                    );
                }
            }
            assert!(told.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn both_sides_share_one_driver() {
        let _turn = turn();
        let starts = STARTS.load(SeqCst);
        let (input, heard, told) = hear("asio:{1}").unwrap();
        until("sound", || !heard.lock().unwrap().is_empty());
        // Nothing is heard until something plays, not even what was in the driver's memory.
        assert!(PLAYED.lock().unwrap().iter().all(|f| *f == [0.0; 2]));
        for level in [0.25, 0.125] {
            let (output, _) = sing("asio:one", level).unwrap();
            until("playing", || {
                PLAYED.lock().unwrap().last() == Some(&[level, -0.5])
            });
            drop(output);
            until("quiet", || PLAYED.lock().unwrap().last() == Some(&[0.0; 2]));
        }
        let before = heard.lock().unwrap().len();
        until("more sound", || heard.lock().unwrap().len() > before + 1000);
        assert_eq!(
            STARTS.load(SeqCst),
            starts + 1,
            "the driver went on all the time"
        );
        assert!(told.lock().unwrap().is_empty());
        // Whichever side is left keeps it open.
        let (output, _) = sing("asio:{1}", 0.25).unwrap();
        drop(input);
        assert!(running().is_some());
        drop(output);
        gone();
        // One speaker gets both sides.
        let (output, _) = sing("asio:{2}", 0.25).unwrap();
        until("one speaker", || {
            PLAYED.lock().unwrap().last() == Some(&[-0.125, 0.0])
        });
        drop(output);
        gone();
    }

    #[test]
    fn a_change_of_settings_opens_it_again() {
        let _turn = turn();
        for (say, why) in [(about::RESET, "settings"), (-1, "sample rate")] {
            let (joined, _, told) = hear("asio:{1}").unwrap();
            let (output, also) = sing("asio:{1}", 0.1).unwrap();
            // Sound that was lost is no reason to.
            SAY.store(about::OVERLOAD, SeqCst);
            until("a gap", || {
                told.lock().unwrap().first().is_some_and(|t| t == "gap")
            });
            // The same rate again is no change.
            SAY.store(-1, SeqCst);
            std::thread::sleep(Duration::from_millis(60));
            assert!(running().is_some());
            fake::RATE.store(if say == -1 { 96_000 } else { 48_000 }, SeqCst);
            SAY.store(say, SeqCst);
            until("the news", || {
                [&told, &also]
                    .iter()
                    .all(|t| t.lock().unwrap().last().unwrap().contains(why))
            });
            assert_eq!(ALIVE.load(SeqCst), 0);
            let (again, heard, _) = hear("asio:{1}").unwrap();
            assert_eq!(again.info.rate, fake::RATE.load(SeqCst));
            // What is left of the last time does not close this one.
            drop((joined, output));
            until("sound", || !heard.lock().unwrap().is_empty());
            drop(again);
            gone();
        }
    }

    #[test]
    fn the_input_goes_first() {
        let _turn = turn();
        let (output, told) = sing("asio:{2}", 0.1).unwrap();
        let (input, ..) = hear("asio:{1}").unwrap();
        assert!(told.lock().unwrap()[0].contains("another"));
        drop(output);
        let no = sing("asio:{2}", 0.1).err().unwrap().to_string();
        assert!(no.contains("the input uses One"), "{no}");
        assert!(running().is_some());
        drop(input);
        gone();
    }

    #[test]
    fn problems_are_explained() {
        let _turn = turn();
        for (id, why) in [
            ("asio:{3}", "No rate: it has no clock"),
            ("asio:{4}", "Unplugged: plug it in"),
            ("asio:{5}", "Only out has no inputs"),
            ("asio:nothing", "not installed"),
        ] {
            let said = format!("{:#}", hear(id).err().unwrap());
            assert!(said.contains(why), "{said}");
            gone();
        }
        open_panel();
        let (input, _, told) = hear("asio:{1}").unwrap();
        let before = PANELS.load(SeqCst);
        open_panel();
        until("its window", || PANELS.load(SeqCst) == before + 1);
        close();
        assert_eq!(told.lock().unwrap().len(), 1);
        gone();
        drop(input);
    }

    #[test]
    fn several_outputs_are_heard_together() {
        let _turn = turn();
        let starts = STARTS.load(SeqCst);
        let (one, _) = sing("asio:{1}", 0.25).unwrap();
        let (two, _) = sing("asio:{1}", 0.125).unwrap();
        until("both", || PLAYED.lock().unwrap().last() == Some(&[0.375, -1.0]));
        drop(one);
        until("the other", || PLAYED.lock().unwrap().last() == Some(&[0.125, -0.5]));
        let more: Vec<_> = (0..2).map(|_| sing("asio:{1}", 0.0).unwrap()).collect();
        assert!(sing("asio:{1}", 0.0).is_err());
        assert_eq!(STARTS.load(SeqCst), starts + 1);
        drop((two, more));
        gone();
    }

    /// The whole way through the program: a song plays, the guitar is recorded and heard, all on one device.
    #[test]
    fn a_guitar_is_heard_and_recorded_while_a_song_plays() {
        let _turn = turn();
        let id = || Some("asio:{1}".to_string());
        let output = crate::OutputSettings { device: id(), buffer: None };
        let input = crate::Input::open(crate::InputSettings { device: id(), channels: vec![0, 1], ..Default::default() });
        let crate::Event::Ready(format) = input.wait(Duration::from_secs(5)).unwrap() else { panic!("not ready") };
        assert_eq!((format.rate, format.inputs, format.id.as_str()), (48_000, 2, "asio:{1}"));
        let (song, mut feed) = crate::Playback::open(1.0, &output, false).unwrap();
        song.play().unwrap();
        let heard = crate::Heard { inputs: vec![0, 1], sides: [1.0; 2] };
        let hearing = crate::Hearing::start(&input, &format, vec![heard], &output, |_, sound| sound.iter_mut().for_each(|s| *s *= 0.5));
        let path = std::env::temp_dir().join(format!("dawcast-asio-{}.wav", std::process::id()));
        input.start(vec![crate::Part { path: path.clone(), channels: vec![0] }], None);
        let clock = Instant::now();
        while clock.elapsed() < Duration::from_millis(1500) {
            while feed.wants(feed.block) { feed.push(vec![0.25; feed.block * 2]) }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(hearing.problem().is_none() && !song.dead() && song.position().unwrap() > 1.0);
        let delay = hearing.delay_ms().unwrap();
        println!("ASIO: {delay:.1} ms from the input to the output with blocks of {BLOCK}, {} gaps", hearing.gaps());
        input.stop();
        let crate::Event::Finished(takes) = input.wait(Duration::from_secs(5)).unwrap() else { panic!("no file") };
        assert!(takes[0].frames > 48_000 && takes[0].lost_frames == 0);
        // The steps of the guitar at half height on top of the song.
        let played = PLAYED.lock().unwrap();
        let end = &played[played.len() - 20_000..played.len() - 10_000];
        let (low, high) = end.iter().fold((9.0f32, -9.0f32), |(a, b), f| (a.min(f[0]), b.max(f[0])));
        // Between two clocks a sharp edge swings over a little.
        assert!((low - (0.25 - 0.243)).abs() < 0.05 && (high - (0.25 + 0.243)).abs() < 0.05, "{low} {high}");
        drop(played);
        // Another block size is set in the driver's own window: everything ends, and says so.
        changed();
        SAY.store(about::RESET, SeqCst);
        until("the end", || song.dead() && hearing.problem().is_some_and(|p| p.contains("settings")));
        assert!(changed() && !changed());
        drop((song, hearing, input));
        until("the end", || ALIVE.load(SeqCst) == 0);
        gone();
        let _ = std::fs::remove_file(path);
    }

    /// Joining and leaving over and over, as fast as it goes.
    #[test]
    fn it_can_be_opened_many_times() {
        let _turn = turn();
        let count = Arc::new(AtomicUsize::new(0));
        for n in 0..60 {
            let (input, ..) = hear("asio:{1}").unwrap();
            let count = count.clone();
            let fill = move |x: &mut [f32]| {
                assert_eq!(x.len(), 2 * BLOCK as usize);
                count.fetch_add(1, SeqCst);
            };
            let output = play("asio:{1}", move |_| Box::new(fill), |_| ()).unwrap();
            if n % 2 == 0 {
                drop(input);
                drop(output);
            } else {
                drop(output);
                drop(input);
            }
            gone();
        }
    }
}
