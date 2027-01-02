//! Hearing an input while playing or singing: from the device, through effects, to the output,
//! with as little in hand as the devices allow. Recording is not touched by any of it.

use std::f32::consts::FRAC_1_SQRT_2;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Result, ensure};
use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{BufferSize, SampleFormat, StreamConfig};

use crate::{Input, InputFormat, OutputSettings};

/// Frames that go through the effects at a time, at most.
const BLOCK: usize = 512;

/// One track that is heard.
#[derive(Debug, Clone, PartialEq)]
pub struct Heard {
    /// Which of the device's inputs, counted from 0. One is heard in the middle; of more, the first two.
    pub inputs: Vec<usize>,
    /// Its volume on the left and right.
    pub sides: [f32; 2],
}

struct Shared {
    stop: AtomicBool,
    sides: Mutex<Vec<[f32; 2]>>,
    gaps: AtomicU64,
    /// Seconds from the input to the ear, without what effects add.
    delay: AtomicU32,
}

/// Runs until dropped.
pub struct Hearing {
    shared: Arc<Shared>,
    problems: Receiver<String>,
}

impl Hearing {
    /// `effects` gets the number of a track and its stereo sound at the input's rate, on a thread of its own.
    /// Before anything is heard it is called once with no sound, to get ready.
    pub fn start(input: &Input, format: &InputFormat, tracks: Vec<Heard>, output: &OutputSettings, effects: impl FnMut(usize, &mut [f32]) + Send + 'static) -> Self {
        let sides = Mutex::new(tracks.iter().map(|t| t.sides).collect());
        let shared = Arc::new(Shared { stop: AtomicBool::new(false), sides, gaps: AtomicU64::new(0), delay: AtomicU32::new(0) });
        let (report, problems) = channel();
        let blocks = input.block_frames();
        let (s, tap, format, output) = (shared.clone(), input.tap(), format.clone(), output.clone());
        std::thread::spawn(move || {
            if let Err(e) = work(&s, &tap, &blocks, &format, &tracks, &output, effects) {
                let _ = report.send(format!("{e:#}"));
            }
        });
        Self { shared, problems }
    }

    /// New volumes, reached without a click.
    pub fn set_sides(&self, sides: impl Iterator<Item = [f32; 2]>) {
        for (old, new) in self.shared.sides.lock().unwrap().iter_mut().zip(sides) {
            *old = new;
        }
    }

    pub fn problem(&self) -> Option<String> {
        self.problems.try_recv().ok()
    }

    /// How often the output had nothing to play.
    pub fn gaps(&self) -> u64 {
        self.shared.gaps.load(Relaxed)
    }

    /// From the input to the output in milliseconds, once known, without what effects add.
    pub fn delay_ms(&self) -> Option<f32> {
        Some(f32::from_bits(self.shared.delay.load(Relaxed)) * 1000.0).filter(|d| *d > 0.0)
    }
}

impl Drop for Hearing {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
    }
}

fn work(shared: &Arc<Shared>, tap: &Mutex<rtrb::Consumer<i32>>, blocks: &crate::record::BlockFrames, format: &InputFormat, tracks: &[Heard], output: &OutputSettings, mut effects: impl FnMut(usize, &mut [f32])) -> Result<()> {
    hurry();
    // Waits for the one before, if that is still finishing.
    let mut tap = tap.lock().unwrap_or_else(|e| e.into_inner());
    let (mut tx, rx) = rtrb::RingBuffer::<f32>::new(format.rate as usize / 2 * 2);
    effects(0, &mut []);
    let lost = Arc::new(Mutex::new(None::<String>));
    let _stream = if let Some(id) = output.device.as_deref().filter(|d| crate::asio::is(Some(d))) {
        let (from, blocks, s, gone) = (format.rate, blocks.clone(), shared.clone(), lost.clone());
        let make = move |info: &crate::asio::Info| -> crate::asio::Fill {
            let mut fill = play(Follow::new(rx, from, info.rate), 2, blocks, s);
            let late = Duration::from_secs_f64(f64::from(info.parts[1]) / f64::from(info.rate));
            Box::new(move |out| fill(out, late))
        };
        let tell = move |n| if let crate::asio::News::Lost(why) = n { *gone.lock().unwrap() = Some(why) };
        (None, Some(crate::asio::play(id, make, tell)?))
    } else {
        crate::check_responding()?;
        let device = match &output.device {
            Some(id) => crate::find(Some(id), false).or_else(|_| crate::find(None, false))?,
            None => crate::find(None, false)?,
        };
        let default = device.default_output_config()?;
        let (rate, channels) = (default.sample_rate(), default.channels() as usize);
        ensure!(device.supported_output_configs()?.any(|c| c.sample_format() == SampleFormat::F32), "output device has no float format");
        let mut fill = play(Follow::new(rx, format.rate, rate), channels, blocks.clone(), shared.clone());
        let stream = device.build_output_stream(
            StreamConfig { channels: channels as u16, sample_rate: rate, buffer_size: output.buffer.map_or(BufferSize::Default, BufferSize::Fixed) },
            move |out: &mut [f32], info: &cpal::OutputCallbackInfo| {
                let t = info.timestamp();
                fill(out, t.playback.duration_since(t.callback));
            },
            |e| eprintln!("hearing the input: {e}"),
            None,
        )?;
        stream.play()?;
        (Some(stream), None)
    };

    // What came in while nobody listened is old.
    let old = tap.slots();
    tap.read_chunk(old)?.commit_all();
    let all = format.inputs as usize;
    let mut now: Vec<Option<[f32; 2]>> = vec![None; tracks.len()];
    while !shared.stop.load(Relaxed) {
        if let Some(why) = lost.lock().unwrap().take() { anyhow::bail!("the output was closed, because {why}") }
        let frames = (tap.slots() / all).min(BLOCK);
        if frames == 0 {
            std::thread::sleep(Duration::from_micros(300));
            continue;
        }
        let input: Vec<f32> = tap.read_chunk(frames * all)?.into_iter().map(|s| s as f32 / 8_388_608.0).collect();
        let sides = shared.sides.lock().unwrap().clone();
        let mut sum = vec![0.0f32; frames * 2];
        for (t, track) in tracks.iter().enumerate() {
            let mut sound = pick(&input, all, &track.inputs);
            effects(t, &mut sound);
            let was = now[t].replace(sides[t]).unwrap_or([0.0; 2]);
            for (i, (o, s)) in sum.chunks_mut(2).zip(sound.chunks(2)).enumerate() {
                let part = (i + 1) as f32 / frames as f32;
                for c in 0..2 {
                    o[c] += s[c] * (was[c] + (sides[t][c] - was[c]) * part);
                }
            }
        }
        // Without room the output has stopped; there is no use in keeping old sound for it.
        if tx.slots() >= sum.len() {
            tx.write_chunk_uninit(sum.len())?.fill_from_iter(sum);
        }
    }
    Ok(())
}

/// Fills the output's buffer with what `follow` has; its second value is the time until that is heard.
fn play(mut follow: Follow, channels: usize, blocks: crate::record::BlockFrames, s: Arc<Shared>) -> impl FnMut(&mut [f32], Duration) + Send + 'static {
    move |out, late| {
        let frames = out.len() / channels;
        let incoming = blocks.get();
        follow.fill(frames, incoming, |i, sample| {
            let f = &mut out[i * channels..(i + 1) * channels];
            f.fill(0.0);
            f.iter_mut().zip(sample).for_each(|(o, s)| *o = s.clamp(-1.0, 1.0));
        });
        s.gaps.store(follow.gaps, Relaxed);
        // What came in at once had to be waited for as well.
        let waiting = (follow.usual + incoming as f64) / follow.from as f64;
        if follow.running {
            s.delay.store((waiting as f32 + late.as_secs_f32()).to_bits(), Relaxed);
        }
    }
}

/// Ask the system to wake this thread on time.
pub fn hurry() {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(class: u32, relative: i32) -> i32;
        }
        const USER_INTERACTIVE: u32 = 0x21;
        // SAFETY: changes only the calling thread; if refused, it goes on as before.
        unsafe { pthread_set_qos_class_self_np(USER_INTERACTIVE, 0) };
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{AvSetMmThreadCharacteristicsW, GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
        let name: Vec<u16> = "Pro Audio\0".encode_utf16().collect();
        let mut task = 0;
        // SAFETY: both change only the calling thread; the name ends with a zero and outlives the call.
        unsafe {
            if AvSetMmThreadCharacteristicsW(name.as_ptr(), &mut task).is_null() { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL); }
        }
    }
}

/// Stereo out of the device's inputs, as loud as the recording of them will be.
fn pick(input: &[f32], all: usize, inputs: &[usize]) -> Vec<f32> {
    let get = |f: &[f32], c: usize| f.get(c).copied().unwrap_or(0.0);
    let one = |f: &[f32]| match inputs {
        [] => [0.0; 2],
        [c] => [get(f, *c) * FRAC_1_SQRT_2; 2],
        [l, r, ..] => [get(f, *l), get(f, *r)],
    };
    input.chunks_exact(all).flat_map(one).collect()
}

/// Reads one device's sound at another's pace. Two clocks never agree exactly, so it reads a
/// little faster or slower to keep the same amount waiting: up to half a percent, not to be heard.
struct Follow {
    rx: rtrb::Consumer<f32>,
    from: u32,
    ratio: f64,
    /// Four frames around the place being read, and how far between the middle two that is.
    near: [[f32; 2]; 4],
    part: f64,
    /// Frames to have waiting when the output asks for more.
    aim: f64,
    /// Frames that are waiting, on average.
    usual: f64,
    running: bool,
    gaps: u64,
    /// Takes out what the output's rate can't hold.
    low: Option<[LowPass; 2]>,
}

impl Follow {
    fn new(rx: rtrb::Consumer<f32>, from: u32, to: u32) -> Self {
        let low = (from > to).then(|| [1.306_563, 0.541_196].map(|q| LowPass::new(0.42 * to as f64 / from as f64, q)));
        Self { rx, from, ratio: from as f64 / to as f64, near: [[0.0; 2]; 4], part: 0.0, aim: 0.0, usual: 0.0, running: false, gaps: 0, low }
    }

    /// `incoming` is how many frames the input delivers at once.
    fn fill(&mut self, frames: usize, incoming: usize, mut out: impl FnMut(usize, [f32; 2])) {
        let waiting = self.rx.slots() / 2;
        let need = frames as f64 * self.ratio;
        // Enough for this turn, for sound that comes a little late, and 1.5 ms more.
        let least = need + 4.0 + self.from as f64 * 0.0015;
        self.aim = self.aim.max(least);
        if !self.running {
            if (waiting as f64) < self.aim.max(incoming as f64) {
                (0..frames).for_each(|i| out(i, [0.0; 2]));
                return;
            }
            // Begin with just that much.
            let extra = waiting - self.aim as usize;
            if let Ok(c) = self.rx.read_chunk(extra * 2) {
                c.commit_all();
            }
            (self.running, self.usual) = (true, self.aim);
        }
        self.usual += ((self.rx.slots() / 2) as f64 - self.usual) * 0.02;
        // Far too much is waiting after a hold-up: skip it, or the delay would stay.
        if self.usual > self.aim * 3.0 + incoming as f64 {
            let extra = (self.usual - self.aim) as usize;
            if let Ok(c) = self.rx.read_chunk((extra * 2).min(self.rx.slots() / 2 * 2)) {
                c.commit_all();
            }
            self.usual = self.aim;
        }
        let off = (self.usual - self.aim) / self.aim;
        let step = self.ratio * (1.0 + (off * 0.01).clamp(-0.005, 0.005));
        for i in 0..frames {
            self.part += step;
            while self.part >= 1.0 {
                let Ok(c) = self.rx.read_chunk(2) else {
                    // Ran dry: keep a little more in hand from now on.
                    self.gaps += 1;
                    self.aim = (self.aim + self.from as f64 * 0.002).min(self.from as f64 * 0.1);
                    (self.running, self.part, self.near) = (false, 0.0, [[0.0; 2]; 4]);
                    (i..frames).for_each(|i| out(i, [0.0; 2]));
                    return;
                };
                let mut f = c.into_iter();
                let mut f = [f.next().unwrap(), f.next().unwrap()];
                self.low.iter_mut().flatten().for_each(|l| f = l.run(f));
                self.near.rotate_left(1);
                self.near[3] = f;
                self.part -= 1.0;
            }
            let t = self.part as f32;
            let n = &self.near;
            out(i, [0, 1].map(|c| {
                let (a, b, d, e) = (n[0][c], n[1][c], n[2][c], n[3][c]);
                let (c1, c2, c3) = (0.5 * (d - a), a - 2.5 * b + 2.0 * d - 0.5 * e, 0.5 * (e - a) + 1.5 * (b - d));
                ((c3 * t + c2) * t + c1) * t + b
            }));
        }
    }
}

/// A second-order low-pass filter; the frequency is a part of the sampling rate.
struct LowPass {
    k: [f64; 5],
    s: [[f64; 2]; 2],
}

impl LowPass {
    fn new(frequency: f64, q: f64) -> Self {
        let (sin, cos) = (std::f64::consts::TAU * frequency).sin_cos();
        let alpha = sin / (2.0 * q);
        let a = 1.0 + alpha;
        Self { k: [(1.0 - cos) / 2.0 / a, (1.0 - cos) / a, (1.0 - cos) / 2.0 / a, -2.0 * cos / a, (1.0 - alpha) / a], s: [[0.0; 2]; 2] }
    }

    fn run(&mut self, f: [f32; 2]) -> [f32; 2] {
        let k = &self.k;
        std::array::from_fn(|c| {
            let (x, s) = (f[c] as f64, &mut self.s[c]);
            let y = k[0] * x + s[0];
            s[0] = k[1] * x - k[3] * y + s[1];
            s[1] = k[2] * x - k[4] * y;
            y as f32
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tone from a device with one clock to a device with another, for `seconds`.
    fn through(from: u32, to: u32, drift: f64, tone: f64, seconds: f64) -> (Vec<f32>, Follow) {
        let (mut tx, rx) = rtrb::RingBuffer::<f32>::new(1 << 16);
        let mut follow = Follow::new(rx, from, to);
        let (incoming, outgoing) = (256usize, 512usize);
        let (mut time_in, mut time_out, mut n) = (0.0, 0.0011, 0u64);
        let mut heard = Vec::new();
        while time_out < seconds {
            if time_in <= time_out {
                let block = (0..incoming).flat_map(|i| [(((n + i as u64) as f64 / from as f64 * tone).fract() * std::f64::consts::TAU).sin() as f32 * 0.5; 2]);
                tx.write_chunk_uninit(incoming * 2).unwrap().fill_from_iter(block);
                n += incoming as u64;
                time_in += incoming as f64 / from as f64 * (1.0 + drift);
            } else {
                follow.fill(outgoing, incoming, |_, s| heard.push(s[0]));
                time_out += outgoing as f64 / to as f64;
            }
        }
        (heard, follow)
    }

    #[test]
    fn two_clocks_stay_together_without_gaps_or_growing_delay() {
        for (from, to, drift) in [(48_000, 48_000, 0.0), (44_100, 48_000, 0.0003), (192_000, 48_000, -0.0003), (48_000, 44_100, 0.0003)] {
            let (heard, f) = through(from, to, drift, 440.0, 60.0);
            assert!(f.gaps <= 3, "{from} to {to}: {} gaps", f.gaps);
            let ms = f.usual / from as f64 * 1000.0;
            assert!(ms < 25.0, "{from} to {to}: {ms} ms waiting");
            // The last ten seconds are one unbroken tone of the right height and pitch.
            let end = &heard[heard.len() - 10 * to as usize..];
            let most = end.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!((most - 0.5).abs() < 0.01, "{from} to {to}: {most}");
            let jump = end.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
            let steepest = 0.5 * std::f32::consts::TAU * 440.0 / to as f32;
            assert!(jump < steepest * 1.05, "{from} to {to}: jumps by {jump}, a tone by {steepest}");
            let turns = end.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as f64 / 10.0;
            assert!((turns - 440.0).abs() < 1.0, "{from} to {to}: {turns} Hz");
        }
    }

    #[test]
    fn what_the_output_cannot_hold_is_taken_out() {
        let level = |tone: f64| {
            let (heard, _) = through(192_000, 48_000, 0.0, tone, 3.0);
            heard[heard.len() - 48_000..].iter().fold(0.0f32, |m, s| m.max(s.abs()))
        };
        assert!(level(10_000.0) > 0.45, "{}", level(10_000.0));
        assert!(level(43_000.0) < 0.05, "{}", level(43_000.0)); // would fold to 5 kHz
    }

    #[test]
    fn inputs_are_as_loud_as_their_recording() {
        let sound = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6];
        assert_eq!(pick(&sound, 3, &[2, 0]), [0.3, 0.1, 0.6, 0.4]);
        assert_eq!(pick(&sound, 3, &[1]), [0.2 * FRAC_1_SQRT_2; 2].into_iter().chain([0.5 * FRAC_1_SQRT_2; 2]).collect::<Vec<_>>());
        assert_eq!(pick(&sound, 3, &[7]), [0.0; 4]);
    }
}
