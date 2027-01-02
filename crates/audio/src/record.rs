//! Recording. An [`Input`] keeps a device open and metered; takes start and stop on it at once.
//!
//! The audio callback only copies into a lock-free ring. One worker thread owns the device,
//! writes the disk and does anything that can block, so neither sound nor window ever waits.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{BufferSize, ErrorKind, I24, SampleFormat, SizedSample, StreamConfig};

use crate::playback::Meter;
use crate::rate::RateGuard;
use crate::{TakeWriter, clock_nanos};

/// Samples kept for whoever listens; only a fraction is ever waiting.
const TAP: usize = 1 << 17;
/// A device that sends nothing for this long is taken to be gone.
const STALLED: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct InputSettings {
    /// Id, or part of a name. `None` is the system's choice.
    pub device: Option<String>,
    /// `None` keeps the rate the device is at.
    pub rate: Option<u32>,
    /// Which of the device's inputs to record, counted from 0; empty for all.
    pub channels: Vec<usize>,
    pub buffer: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InputFormat {
    pub device: String,
    /// The device's stable id.
    pub id: String,
    pub format: String,
    pub rate: u32,
    /// Channels in a take, unless its parts say otherwise.
    pub channels: u16,
    /// How many inputs the device has.
    pub inputs: u16,
}

#[derive(Debug, Clone)]
pub struct Take {
    pub path: PathBuf,
    pub input: InputFormat,
    pub frames: u64,
    /// When the first sample was captured, on the clock shared with playback.
    pub started: i64,
    /// Frames replaced by silence because the disk writer fell behind.
    pub lost_frames: u64,
    /// Glitches the driver itself reported.
    pub xruns: u32,
    pub callback_frames: u32,
    pub peak_dbfs: Vec<f64>,
    /// Every sample was exactly zero. On macOS this usually means microphone access is denied.
    pub digital_silence: bool,
    pub device_lost: bool,
}

impl Take {
    pub fn seconds(&self) -> f64 {
        self.frames as f64 / self.input.rate as f64
    }
}

/// One file of a take.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Part {
    pub path: PathBuf,
    /// Which of the device's inputs go into it, counted from 0; empty for those the input was opened with.
    pub channels: Vec<usize>,
}

#[derive(Debug)]
pub enum Event {
    Ready(InputFormat),
    /// One for each part, all of the same moment.
    Finished(Vec<Take>),
    /// The input is closed. Any take was finished first.
    Failed(String),
}

enum Command {
    Start(Vec<Part>, Option<u64>),
    Stop,
}

struct Shared {
    lost_frames: AtomicU64,
    xruns: AtomicU32,
    callback_frames: AtomicU32,
    lost: AtomicBool,
    /// When frame 0 of the stream was captured.
    origin: AtomicI64,
    /// VU and peak of the first two recorded channels.
    levels: [[AtomicU32; 2]; 2],
    /// Highest sample of each of the device's inputs since it was last asked for.
    peaks: [AtomicU32; 64],
    /// The same sound once more, for hearing it at once. Whoever listens holds the lock.
    tap: Arc<Mutex<rtrb::Consumer<i32>>>,
    tapped: AtomicBool,
    recorded: AtomicU64,
    recording: AtomicBool,
}

/// How many frames the device delivers at once.
#[derive(Clone)]
pub(crate) struct BlockFrames(Arc<Shared>);

impl BlockFrames {
    pub fn get(&self) -> usize {
        self.0.callback_frames.load(Relaxed) as usize
    }
}

/// See [`Input::listen`].
pub struct Tap(Arc<Mutex<rtrb::Consumer<i32>>>);

impl Tap {
    /// Appends what has come in since: whole frames, all inputs in turns.
    pub fn read(&self, inputs: usize, out: &mut Vec<f32>) {
        let Ok(mut tap) = self.0.try_lock() else { return };
        let n = tap.slots();
        let Ok(chunk) = tap.read_chunk(n - n % inputs.max(1)) else { return };
        let (a, b) = chunk.as_slices();
        out.extend(a.iter().chain(b).map(|s| *s as f32 / 8_388_608.0));
        chunk.commit_all();
    }
}

pub struct Input {
    commands: Option<Sender<Command>>,
    events: Receiver<Event>,
    shared: Arc<Shared>,
}

impl Input {
    /// Returns at once; [`Event::Ready`] or [`Event::Failed`] follows.
    pub fn open(settings: InputSettings) -> Self {
        let (commands, orders) = channel();
        let (tell, events) = channel();
        let (tap, tapped) = rtrb::RingBuffer::new(TAP);
        let shared = Arc::new(Shared {
            tap: Arc::new(Mutex::new(tapped)),
            tapped: AtomicBool::new(false),
            lost_frames: AtomicU64::new(0),
            xruns: AtomicU32::new(0),
            callback_frames: AtomicU32::new(0),
            lost: AtomicBool::new(false),
            origin: AtomicI64::new(i64::MAX),
            levels: Default::default(),
            peaks: std::array::from_fn(|_| AtomicU32::new(0)),
            recorded: AtomicU64::new(0),
            recording: AtomicBool::new(false),
        });
        let s = shared.clone();
        std::thread::spawn(move || {
            if let Err(e) = work(&settings, &orders, &tell, &s, tap) {
                let _ = tell.send(Event::Failed(format!("{e:#}")));
            }
            s.recording.store(false, Relaxed);
        });
        Self { commands: Some(commands), events, shared }
    }

    pub(crate) fn block_frames(&self) -> BlockFrames {
        BlockFrames(self.shared.clone())
    }

    /// The incoming samples of all inputs, for a mixer. Only one can have them at a time.
    pub fn listen(&self) -> Tap {
        // What waited from before is old.
        let tap = self.tap();
        if let Ok(mut t) = tap.lock() && let n @ 1.. = t.slots() && let Ok(old) = t.read_chunk(n) { old.commit_all() }
        Tap(tap)
    }

    /// The incoming samples of all inputs, from the moment the lock is held.
    pub(crate) fn tap(&self) -> Arc<Mutex<rtrb::Consumer<i32>>> {
        self.shared.tapped.store(true, Relaxed);
        self.shared.tap.clone()
    }

    /// Begin a take, ending by itself after `frames` if given.
    pub fn start(&self, parts: Vec<Part>, frames: Option<u64>) {
        self.shared.recorded.store(0, Relaxed);
        self.shared.recording.store(true, Relaxed);
        self.send(Command::Start(parts, frames));
    }

    /// [`Event::Finished`] follows once the file is complete.
    pub fn stop(&self) {
        self.send(Command::Stop);
    }

    fn send(&self, c: Command) {
        let _ = self.commands.as_ref().unwrap().send(c);
    }

    pub fn poll(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    pub fn wait(&self, time: Duration) -> Result<Event> {
        self.events.recv_timeout(time).context("the sound device did not answer")
    }

    pub fn recorded_frames(&self) -> u64 {
        self.shared.recorded.load(Relaxed)
    }

    /// The highest sample of one of the device's inputs since the last call.
    pub fn peak(&self, channel: usize) -> f32 {
        self.shared.peaks.get(channel).map_or(0.0, |p| f32::from_bits(p.swap(0, Relaxed)))
    }

    /// Per channel: the VU level now and the highest sample since the last call.
    pub fn levels(&self) -> [(f32, f32); 2] {
        std::array::from_fn(|i| {
            let [vu, peak] = &self.shared.levels[i];
            (f32::from_bits(vu.load(Relaxed)), f32::from_bits(peak.swap(0, Relaxed)))
        })
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        // The worker ends when it can't be told anything more. Give it time to complete a file,
        // but don't wait on a device that hangs while closing.
        self.commands = None;
        let deadline = Instant::now() + Duration::from_secs(3);
        while self.shared.recording.load(Relaxed) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

struct Writing {
    files: Vec<File>,
    left: Option<u64>,
    started: i64,
    lost_before: u64,
    xruns_before: u32,
}

struct File {
    writer: TakeWriter,
    path: PathBuf,
    channels: Vec<usize>,
    peaks: Vec<u32>,
}

impl Writing {
    fn finish(self, input: &InputFormat, shared: &Shared) -> Result<Vec<Take>> {
        let (started, lost_before, xruns_before) = (self.started, self.lost_before, self.xruns_before);
        let one = |f: File| {
            let frames = f.writer.finish().with_context(|| format!("finishing {}", f.path.display()))?;
            Ok(Take {
                path: f.path,
                input: InputFormat { channels: f.channels.len() as u16, ..input.clone() },
                frames,
                started,
                lost_frames: shared.lost_frames.load(Relaxed) - lost_before,
                xruns: shared.xruns.load(Relaxed) - xruns_before,
                callback_frames: shared.callback_frames.load(Relaxed),
                digital_silence: f.peaks.iter().all(|p| *p == 0),
                peak_dbfs: f.peaks.iter().map(|p| 20.0 * (*p as f64 / 8_388_608.0).log10()).collect(),
                device_lost: shared.lost.load(Relaxed),
            })
        };
        self.files.into_iter().map(one).collect()
    }

    /// `sound` has whole frames of `all` channels.
    fn write(&mut self, sound: &[i32], all: usize) -> Result<()> {
        let mut own = Vec::new();
        for f in &mut self.files {
            own.clear();
            for frame in sound.chunks_exact(all) {
                for (c, peak) in f.channels.iter().zip(&mut f.peaks) {
                    own.push(frame[*c]);
                    *peak = (*peak).max(frame[*c].unsigned_abs());
                }
            }
            f.writer.write(&own).with_context(|| format!("can't write {}", f.path.display()))?;
        }
        Ok(())
    }
}

fn work(settings: &InputSettings, orders: &Receiver<Command>, tell: &Sender<Event>, shared: &Arc<Shared>, tap: rtrb::Producer<i32>) -> Result<()> {
    if let Some(id) = settings.device.as_deref().filter(|d| crate::asio::is(Some(d))) {
        let (to, made) = std::sync::mpsc::channel();
        let (s, gone) = (shared.clone(), shared.clone());
        let make = move |info: &crate::asio::Info| -> crate::asio::Hear {
            let all = usize::from(info.inputs);
            let (tx, rx) = rtrb::RingBuffer::new(info.rate as usize * all * 4);
            let _ = to.send(rx);
            let age = (f64::from(info.parts[0]) / f64::from(info.rate) * 1e9) as i64;
            let mut take = catch(all, info.rate, tx, tap, s, whole);
            Box::new(move |input| take(input, age))
        };
        let joined = crate::asio::listen(id, make, move |n| match n {
            crate::asio::News::Gap => { gone.xruns.fetch_add(1, Relaxed); }
            crate::asio::News::Lost(_) => gone.lost.store(true, Relaxed),
        })?;
        let all = usize::from(joined.info.inputs);
        let picked = pick(settings, all)?;
        let input = InputFormat { device: joined.info.name.clone(), id: joined.info.id.clone(), format: "ASIO".into(), rate: joined.info.rate, channels: picked.len() as u16, inputs: all as u16 };
        return run(input, picked, made.recv()?, orders, tell, shared);
    }
    crate::check_responding()?;
    let device = crate::find(settings.device.as_deref(), true)?;
    let ranges: Vec<_> = device.supported_input_configs()?.collect();
    let rate = match settings.rate {
        Some(r) => r,
        None => device.default_input_config()?.sample_rate(),
    };
    let at_rate = |r: &&cpal::SupportedStreamConfigRange| (r.min_sample_rate()..=r.max_sample_rate()).contains(&rate);
    let all = crate::channels_of(ranges.iter().filter(at_rate).map(|r| r.channels()), crate::normal_channels(&device, true)) as usize;
    ensure!(all > 0, "the device can't record at {rate} Hz");
    // 32-bit float holds a 24-bit sample exactly, so F32 loses nothing where I24 isn't offered.
    let format = [SampleFormat::I24, SampleFormat::I32, SampleFormat::F32]
        .into_iter()
        .find(|f| ranges.iter().any(|r| at_rate(&r) && r.sample_format() == *f && r.channels() as usize == all))
        .ok_or_else(|| anyhow!("device offers no 24-bit capable format"))?;
    let picked = pick(settings, all)?;

    let _restore = RateGuard::switch(&device, rate)?;
    let buffer_size = settings.buffer.map_or(BufferSize::Default, BufferSize::Fixed);
    let config = StreamConfig { channels: all as u16, sample_rate: rate, buffer_size };
    let (tx, rx) = rtrb::RingBuffer::new(rate as usize * all * 4); // 4 seconds
    let stream = match format {
        SampleFormat::I24 => open::<I24>(&device, config, tx, tap, shared, |s| s.inner())?,
        SampleFormat::I32 => open::<i32>(&device, config, tx, tap, shared, |s| s >> 8)?,
        _ => open::<f32>(&device, config, tx, tap, shared, whole)?,
    };
    stream.play()?;
    let input = InputFormat {
        device: device.description()?.name().to_owned(),
        id: device.id()?.to_string(),
        format: format.to_string(),
        rate,
        channels: picked.len() as u16,
        inputs: all as u16,
    };

    run(input, picked, rx, orders, tell, shared)
}

fn whole(s: f32) -> i32 {
    (s as f64 * 8_388_608.0).round().clamp(-8_388_608.0, 8_388_607.0) as i32
}

/// The inputs that are wanted, of all there are.
fn pick(settings: &InputSettings, all: usize) -> Result<Vec<usize>> {
    let picked: Vec<usize> = match settings.channels.as_slice() {
        [] => (0..all).collect(),
        c => c.iter().copied().filter(|c| *c < all).collect(),
    };
    ensure!(!picked.is_empty(), "the device has only {all} inputs");
    Ok(picked)
}

/// Writes files and tells levels, as long as the stream delivers.
fn run(input: InputFormat, picked: Vec<usize>, mut rx: rtrb::Consumer<i32>, orders: &Receiver<Command>, tell: &Sender<Event>, shared: &Arc<Shared>) -> Result<()> {
    let (all, rate) = (input.inputs as usize, input.rate);
    let mut ready = false;
    let mut read = 0u64;
    let mut heard = Instant::now();
    let mut meters = [Meter::new(rate), Meter::new(rate)];
    let mut take: Option<Writing> = None;
    let mut kept: Vec<i32> = Vec::new();
    let mut closing = false;
    loop {
        // Everything captured before a Stop still belongs to the take, so read first, then obey.
        let n = rx.slots();
        let n = n - n % all;
        if n > 0 {
            heard = Instant::now();
            if !ready {
                ready = true;
                let _ = tell.send(Event::Ready(input.clone()));
            }
            let chunk = rx.read_chunk(n)?;
            let (a, b) = chunk.as_slices();
            kept.clear();
            kept.extend_from_slice(a);
            kept.extend_from_slice(b);
            chunk.commit_all();
            let frames = (n / all) as u64;
            for f in kept.chunks_exact(all) {
                meters[0].feed(f[picked[0]] as f32 / 8_388_608.0);
                meters[1].feed(f[picked[1.min(picked.len() - 1)]] as f32 / 8_388_608.0);
            }
            for (c, out) in shared.peaks.iter().enumerate().take(all) {
                let most = kept.iter().skip(c).step_by(all).map(|s| s.unsigned_abs()).max().unwrap_or(0);
                out.fetch_max((most as f32 / 8_388_608.0).to_bits(), Relaxed); // ordered like the floats
            }
            for (m, out) in meters.iter_mut().zip(&shared.levels) {
                out[0].store(m.vu().to_bits(), Relaxed);
                out[1].fetch_max(m.take_peak().to_bits(), Relaxed);
            }
            if let Some(t) = &mut take {
                let use_frames = t.left.map_or(frames, |l| l.min(frames));
                if let Err(e) = t.write(&kept[..use_frames as usize * all], all) {
                    // Most likely a full disk. What was written before is a valid file.
                    if let Ok(done) = take.take().unwrap().finish(&input, shared) {
                        let _ = tell.send(Event::Finished(done));
                    }
                    bail!("recording stopped, {e:#}");
                }
                shared.recorded.fetch_add(use_frames, Relaxed);
                if let Some(l) = &mut t.left {
                    *l -= use_frames;
                }
            }
            read += frames;
        }
        if heard.elapsed() > if ready { STALLED } else { STALLED * 4 } {
            shared.lost.store(true, Relaxed);
        }
        let lost = shared.lost.load(Relaxed);
        let full = take.as_ref().is_some_and(|t| t.left == Some(0));
        let order = match orders.try_recv() {
            Ok(o) => Some(o),
            Err(TryRecvError::Disconnected) => {
                closing = true;
                None
            }
            Err(TryRecvError::Empty) => None,
        };
        if (lost || full || closing || matches!(order, Some(Command::Stop)))
            && let Some(t) = take.take()
        {
            let done = t.finish(&input, shared)?;
            shared.recording.store(false, Relaxed);
            let _ = tell.send(Event::Finished(done));
        }
        ensure!(!lost, "\"{}\" was disconnected or stopped responding", input.device);
        if closing {
            return Ok(());
        }
        if let Some(Command::Start(parts, left)) = order {
            let mut files = Vec::new();
            for Part { path, channels } in parts {
                let channels = if channels.is_empty() { picked.clone() } else { channels };
                if let Some(c) = channels.iter().find(|c| **c >= all) {
                    bail!("\"{}\" has no input {}", input.device, c + 1);
                }
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
                }
                let writer = TakeWriter::create(&path, channels.len() as u16, rate).with_context(|| format!("creating {}", path.display()))?;
                files.push(File { writer, path, peaks: vec![0; channels.len()], channels });
            }
            take = Some(Writing {
                files,
                left,
                started: shared.origin.load(Relaxed) + (read as f64 / rate as f64 * 1e9) as i64,
                lost_before: shared.lost_frames.load(Relaxed),
                xruns_before: shared.xruns.load(Relaxed),
            });
        }
        if n == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn open<T: SizedSample + Send + 'static>(
    device: &cpal::Device,
    config: StreamConfig,
    tx: rtrb::Producer<i32>,
    tap: rtrb::Producer<i32>,
    shared: &Arc<Shared>,
    to_i24: fn(T) -> i32,
) -> Result<cpal::Stream> {
    let errors = shared.clone();
    let mut take = catch(config.channels as usize, config.sample_rate, tx, tap, shared.clone(), to_i24);
    Ok(device.build_input_stream(
        config,
        move |input: &[T], info: &cpal::InputCallbackInfo| {
            let t = info.timestamp();
            take(input, t.callback.duration_since(t.capture).as_nanos() as i64);
        },
        move |e: cpal::Error| match e.kind() {
            ErrorKind::Xrun => {
                errors.xruns.fetch_add(1, Relaxed);
            }
            ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated => {
                errors.lost.store(true, Relaxed);
            }
            _ => eprintln!("audio device: {e}"),
        },
        None,
    )?)
}

/// Takes what the device brings, and how many nanoseconds ago it was heard.
fn catch<T: Copy + 'static>(channels: usize, rate: u32, mut tx: rtrb::Producer<i32>, mut tap: rtrb::Producer<i32>, data: Arc<Shared>, to_i24: fn(T) -> i32) -> impl FnMut(&[T], i64) + Send + 'static {
    let rate = rate as f64;
    let mut frames = 0u64;
    let mut owed = 0usize;
    move |input, age| {
        let origin = clock_nanos() - age - (frames as f64 / rate * 1e9) as i64;
        // A callback can run late but never early, so trust the earliest, and follow the
        // device's own clock slowly.
        let old = data.origin.load(Relaxed);
        data.origin.store(if origin < old { origin } else { old + (origin - old) / 200 }, Relaxed);
        frames += (input.len() / channels) as u64;
        data.callback_frames.store((input.len() / channels) as u32, Relaxed);

        if data.tapped.load(Relaxed) && tap.slots() >= input.len() && let Ok(chunk) = tap.write_chunk_uninit(input.len()) {
            chunk.fill_from_iter(input.iter().map(|s| to_i24(*s)));
        }

        // Sound that didn't fit earlier is made up with silence, so that what follows stays
        // in time. Only whole frames, so channels never swap.
        let fill = owed.min(tx.slots());
        let fill = fill - fill % channels;
        if fill > 0 && let Ok(chunk) = tx.write_chunk_uninit(fill) {
            chunk.fill_from_iter(std::iter::repeat_n(0, fill));
            owed -= fill;
        }
        let n = if owed > 0 { 0 } else { input.len().min(tx.slots()) };
        let n = n - n % channels;
        if let Ok(chunk) = tx.write_chunk_uninit(n) {
            chunk.fill_from_iter(input[..n].iter().map(|s| to_i24(*s)));
        }
        owed += input.len() - n;
        data.lost_frames.fetch_add(((input.len() - n) / channels) as u64, Relaxed);
    }
}

/// Record a set time from a device, start to finish.
pub fn record(settings: InputSettings, duration: Duration, path: &Path) -> Result<Take> {
    let input = Input::open(settings);
    let rate = match input.wait(Duration::from_secs(25))? {
        Event::Ready(f) => f.rate,
        Event::Failed(e) => bail!(e),
        Event::Finished(_) => bail!("nothing was recorded"),
    };
    input.start(vec![Part { path: path.to_owned(), channels: Vec::new() }], Some((duration.as_secs_f64() * rate as f64) as u64));
    match input.wait(duration + Duration::from_secs(10))? {
        Event::Finished(mut t) => t.pop().context("nothing was recorded"),
        Event::Failed(e) => bail!(e),
        Event::Ready(_) => bail!("the device restarted"),
    }
}
