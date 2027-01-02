use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use anyhow::Result;
use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{BufferSize, SampleFormat, StreamConfig};

use crate::clock_nanos;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct OutputSettings {
    /// Id, or part of a name. `None` is the system's choice.
    pub device: Option<String>,
    pub buffer: Option<u32>,
}

/// The way for finished sound to an output.
pub struct Feed {
    out: rtrb::Producer<f32>,
    clock: Option<Arc<Clock>>,
    room: usize,
    /// Frames to keep ready, at most.
    target: usize,
    /// Frames it is best filled with at a time.
    pub block: usize,
    /// Gaps so far.
    gaps: u64,
}

impl Feed {
    pub fn new(out: rtrb::Producer<f32>, block: usize) -> Self {
        let room = out.buffer().capacity() / 2;
        Self { out, clock: None, room, target: room, block, gaps: 0 }
    }

    /// Whether so many frames are wanted now. After a gap, more is kept ready.
    pub fn wants(&mut self, frames: usize) -> bool {
        let gaps = self.clock.as_ref().map_or(0, |c| c.underrun_frames.load(Relaxed));
        if gaps > self.gaps {
            (self.gaps, self.target) = (gaps, (self.target + self.block * 2).min(self.room));
        }
        let free = self.out.slots() / 2;
        self.room - free + frames <= self.target && frames <= free
    }

    pub fn keeps_little(&self) -> bool {
        self.target < self.room
    }

    /// Only what `wants` has asked for finds room.
    pub fn push(&mut self, sound: Vec<f32>) {
        if let Ok(chunk) = self.out.write_chunk_uninit(sound.len()) {
            chunk.fill_from_iter(sound);
        }
    }
}

/// Seconds of finished sound kept ready. Short, because a fader is heard only after it.
const READY: f64 = 0.12;

/// Stereo output that doubles as the master clock: video follows what is actually being heard.
pub struct Playback {
    stream: Stream,
    /// The device was closed while it played.
    lost: Arc<AtomicBool>,
    clock: Arc<Clock>,
    opened: Instant,
    pub rate: u32,
}

enum Stream {
    System(cpal::Stream),
    /// Past the mixer of Windows.
    Direct { _joined: crate::asio::Joined },
}

struct Clock {
    /// Wall time minus media time, in nanoseconds. One value, so reads can never tear.
    offset: AtomicI64,
    started: AtomicBool,
    /// Whether the device has ever asked for sound.
    asked: AtomicBool,
    underrun_frames: AtomicU64,
    buffered_frames: AtomicU32,
    /// Nanoseconds from the device's request to the ear.
    latency: AtomicU64,
    gain: AtomicU32,
    levels: [[AtomicU32; 2]; 2],
}

impl Playback {
    /// Open an output, or the system's choice if the one asked for isn't there. Interleaved stereo goes into the feed.
    /// `live` keeps as little ready as the device allows, for someone who plays along on a keyboard.
    pub fn open(gain: f32, settings: &OutputSettings, live: bool) -> Result<(Self, Feed)> {
        if let Some(id) = settings.device.as_deref().filter(|d| crate::asio::is(Some(d))) { return Self::open_direct(gain, id, live) }
        // Not every device takes the small buffer that is best.
        if live && settings.buffer.is_none() && let Ok(found) = Self::open_as(gain, settings, true, true) {
            return Ok(found);
        }
        Self::open_as(gain, settings, live, false)
    }

    fn open_direct(gain: f32, id: &str, live: bool) -> Result<(Self, Feed)> {
        let (to, made) = std::sync::mpsc::channel();
        let lost = Arc::new(AtomicBool::new(false));
        let gone = lost.clone();
        let make = move |info: &crate::asio::Info| -> crate::asio::Fill {
            let (clock, feed, mut fill) = sound(gain, info.rate, 2, Some(info.block), live, true);
            let late = Duration::from_secs_f64(f64::from(info.parts[1]) / f64::from(info.rate));
            let _ = to.send((clock, feed));
            Box::new(move |out| fill(out, late))
        };
        let joined = crate::asio::play(id, make, move |n| if let crate::asio::News::Lost(_) = n { gone.store(true, Relaxed) })?;
        let (clock, feed) = made.recv()?;
        let rate = joined.info.rate;
        Ok((Self { stream: Stream::Direct { _joined: joined }, lost, clock, rate, opened: Instant::now() }, feed))
    }

    fn open_as(gain: f32, settings: &OutputSettings, live: bool, small: bool) -> Result<(Self, Feed)> {
        crate::check_responding()?;
        let device = match &settings.device {
            Some(id) => crate::find(Some(id), false).or_else(|_| crate::find(None, false))?,
            None => crate::find(None, false)?,
        };
        let default = device.default_output_config()?;
        let (rate, channels) = (default.sample_rate(), default.channels() as usize);
        anyhow::ensure!(
            device.supported_output_configs()?.any(|c| c.sample_format() == SampleFormat::F32),
            "output device has no float format"
        );
        // About 5 ms.
        let quick = (rate / 188).next_power_of_two();
        let buffer_size = settings.buffer.or(small.then_some(quick)).map_or(BufferSize::Default, BufferSize::Fixed);
        let (clock, feed, mut fill) = sound(gain, rate, channels, settings.buffer, live, small);
        let stream = device.build_output_stream(
            StreamConfig { channels: channels as u16, sample_rate: rate, buffer_size },
            move |out: &mut [f32], info: &cpal::OutputCallbackInfo| {
                let t = info.timestamp();
                fill(out, t.playback.duration_since(t.callback));
            },
            |e| eprintln!("audio output: {e}"),
            None,
        )?;
        Ok((Self { stream: Stream::System(stream), lost: Arc::default(), clock, rate, opened: Instant::now() }, feed))
    }

    pub fn play(&self) -> Result<()> {
        if let Stream::System(s) = &self.stream { s.play()? }
        Ok(())
    }

    /// Media time being heard right now, in seconds; `None` until sound has started.
    pub fn position(&self) -> Option<f64> {
        self.clock.started.load(Relaxed).then(|| {
            (clock_nanos() - self.clock.offset.load(Relaxed)) as f64 / 1e9
        })
    }

    /// The device was opened, but never asks for sound: usually the system's sound service has locked up.
    pub fn dead(&self) -> bool {
        self.lost.load(Relaxed) || !self.clock.asked.load(Relaxed) && self.opened.elapsed() > Duration::from_secs(4)
    }

    /// When the first sample was heard, on the clock shared with recording.
    pub fn started(&self) -> Option<i64> {
        self.clock.started.load(Relaxed).then(|| self.clock.offset.load(Relaxed))
    }

    pub fn set_gain(&self, gain: f32) {
        self.clock.gain.store(gain.to_bits(), Relaxed);
    }

    /// Sound decoded and waiting, in milliseconds.
    pub fn buffered_ms(&self) -> f64 {
        self.clock.buffered_frames.load(Relaxed) as f64 * 1000.0 / self.rate as f64
    }

    /// From mixing a sound to hearing it, in milliseconds.
    pub fn delay_ms(&self) -> f64 {
        self.buffered_ms() + self.clock.latency.load(Relaxed) as f64 / 1e6
    }

    /// Per channel: the VU level now and the highest sample since the last call, before volume.
    pub fn levels(&self) -> [(f32, f32); 2] {
        std::array::from_fn(|i| {
            let [vu, peak] = &self.clock.levels[i];
            (f32::from_bits(vu.load(Relaxed)), f32::from_bits(peak.swap(0, Relaxed)))
        })
    }

    pub fn underrun_frames(&self) -> u64 {
        self.clock.underrun_frames.load(Relaxed)
    }
}

/// The clock, the way in, and what fills the device's buffer: with its frames, and the time until they are heard.
fn sound(gain: f32, rate: u32, channels: usize, buffer: Option<u32>, live: bool, small: bool) -> (Arc<Clock>, Feed, impl FnMut(&mut [f32], Duration) + Send + 'static) {
    // About 5 ms.
    let quick = (rate / 188).next_power_of_two();
    let clock = Arc::new(Clock {
        offset: AtomicI64::new(0),
        started: AtomicBool::new(false),
        asked: AtomicBool::new(false),
        underrun_frames: AtomicU64::new(0),
        buffered_frames: AtomicU32::new(0),
        latency: AtomicU64::new(0),
        gain: AtomicU32::new(gain.to_bits()),
        levels: Default::default(),
    });
    // At least a few of the device's own buffers, if a large one was asked for.
    let room = ((rate as f64 * READY) as usize).max(buffer.unwrap_or(0) as usize * 4);
    let (out, mut rx) = rtrb::RingBuffer::<f32>::new(room * 2);
    let c = clock.clone();
    let mut played = 0u64;
    let mut meters = [Meter::new(rate), Meter::new(rate)];
    let (target, block) = if live {
        let asked = buffer.unwrap_or(quick) as usize;
        let block = (asked / 2).clamp(64, 512);
        (if small || buffer.is_some() { asked + block * 2 } else { room / 4 }, block)
    } else {
        (room, 512)
    };
    let preroll = target * 2 / 3;
    let fill = move |out: &mut [f32], latency: Duration| {
        c.asked.store(true, Relaxed);
        let frames = out.len() / channels;
        let waiting = rx.slots() / 2;
        // Start with a little in hand, so a busy moment just after Play isn't heard.
        let primed = c.started.load(Relaxed) || waiting >= preroll || rx.is_abandoned();
        let ready = if primed { frames.min(waiting) } else { 0 };
        c.latency.store(latency.as_nanos() as u64, Relaxed);
        c.buffered_frames.store(waiting as u32, Relaxed);
        let gain = f32::from_bits(c.gain.load(Relaxed));
        out.fill(0.0);
        if let Ok(chunk) = rx.read_chunk(ready * 2) {
            for (i, s) in chunk.into_iter().enumerate() {
                meters[i % 2].feed(s);
                if i % 2 < channels {
                    out[i / 2 * channels + i % 2] = s * gain;
                }
            }
        }
        for (m, out) in meters.iter_mut().zip(&c.levels) {
            (ready..frames).for_each(|_| m.feed(0.0));
            out[0].store(m.vu().to_bits(), Relaxed);
            out[1].fetch_max(m.take_peak().to_bits(), Relaxed); // ordered like the floats, as none is negative
        }
        if ready > 0 {
            let heard_at = clock_nanos() + latency.as_nanos() as i64;
            let media = (played as f64 / rate as f64 * 1e9) as i64;
            c.offset.store(heard_at - media, Relaxed);
            c.started.store(true, Relaxed);
        }
        // Running out at the end is not a fault.
        if ready < frames && c.started.load(Relaxed) && !rx.is_abandoned() {
            c.underrun_frames.fetch_add((frames - ready) as u64, Relaxed);
        }
        played += ready as u64;
    };
    let feed = Feed { out, clock: Some(clock.clone()), room, target, block, gaps: 0 };
    (clock, feed, fill)
}

/// A VU meter's movement: it averages the sound and takes 300 ms to reach a steady level.
pub(crate) struct Meter {
    average: f32,
    peak: f32,
    step: f32,
}

impl Meter {
    pub fn new(rate: u32) -> Self {
        // One pole that covers 99% of the way in 300 ms.
        Self { average: 0.0, peak: 0.0, step: 1.0 - 0.01f32.powf(1.0 / (0.3 * rate as f32)) }
    }

    pub fn feed(&mut self, sample: f32) {
        let level = sample.abs();
        self.average += (level - self.average) * self.step;
        self.peak = self.peak.max(level);
    }

    /// Scaled so that a steady tone reads its own peak level.
    pub fn vu(&self) -> f32 {
        self.average * std::f32::consts::FRAC_PI_2
    }

    pub fn take_peak(&mut self) -> f32 {
        std::mem::take(&mut self.peak)
    }
}

#[cfg(test)]
mod tests {
    use super::Meter;

    fn tone(m: &mut Meter, seconds: f32, level: f32) {
        for i in 0..(48_000.0 * seconds) as usize {
            m.feed(level * (i as f32 * 1000.0 / 48_000.0 * std::f32::consts::TAU).sin());
        }
    }

    #[test]
    fn meter_has_vu_ballistics() {
        let mut m = Meter::new(48_000);
        tone(&mut m, 0.3, 0.5);
        assert!((m.vu() - 0.495).abs() < 0.005, "99% after 300 ms, got {}", m.vu());
        assert!((m.take_peak() - 0.5).abs() < 0.001);
        tone(&mut m, 0.3, 0.0);
        assert!(m.vu() < 0.01, "falls as fast as it rises");
        tone(&mut m, 0.01, 1.0);
        assert!(m.vu() < 0.25 && m.take_peak() > 0.99, "a click shows on the peak lamp, not the needle");
    }
}
