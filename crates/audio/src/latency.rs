//! Measures how far recordings land from where they belong, with an output connected to an input.

use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};

use crate::{Event, Input, InputSettings, OutputSettings, Playback, Take};

#[derive(Debug)]
pub struct RoundTrip {
    /// How late sound still is after the delays the devices own up to. Add it to a take's lead.
    pub late_ms: f64,
    pub take: Take,
}

/// Seconds into the playback at which the test sound comes.
const AT: f64 = 0.4;

/// A short rising sweep: unlike a click or a steady tone it can match in only one place.
fn sweep(rate: u32) -> Vec<f32> {
    let n = (rate as f64 * 0.05) as usize;
    (0..n)
        .map(|i| {
            let x = i as f64 / n as f64;
            let phase = std::f64::consts::TAU * 0.05 * (500.0 * x + 2750.0 * x * x);
            (phase.sin() * (std::f64::consts::PI * x).sin() * 0.25) as f32
        })
        .collect()
}

/// Play a quiet blip and record it at the same time. The file at `scratch` is removed again.
pub fn round_trip(input: InputSettings, output: &OutputSettings, scratch: &std::path::Path) -> Result<RoundTrip> {
    let input = Input::open(input);
    let format = match input.wait(Duration::from_secs(25))? {
        Event::Ready(f) => f,
        Event::Failed(e) => bail!(e),
        Event::Finished(_) => bail!("nothing was recorded"),
    };
    let (playback, mut sound) = Playback::open(1.0, output, false)?;
    input.start(vec![crate::Part { path: scratch.to_owned(), channels: Vec::new() }], None);
    let blip = sweep(playback.rate);
    let lead = (AT * playback.rate as f64) as usize;
    let whole = (0.9 * playback.rate as f64) as usize;
    let samples: Vec<f32> = (0..whole).flat_map(|i| [i.checked_sub(lead).and_then(|i| blip.get(i)).copied().unwrap_or(0.0); 2]).collect();
    let mut rest = samples.chunks(sound.block * 2).peekable();
    playback.play()?;
    let begun = Instant::now();
    while playback.position().is_none_or(|p| p < AT + 0.45) {
        ensure!(begun.elapsed() < Duration::from_secs(10), "the output never started");
        while rest.peek().is_some_and(|b| sound.wants(b.len() / 2)) {
            sound.push(rest.next().unwrap().to_vec());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let heard = playback.started().unwrap();
    input.stop();
    let take = match input.wait(Duration::from_secs(5))? {
        Event::Finished(mut t) => t.pop().context("nothing was recorded")?,
        Event::Failed(e) => bail!(e),
        Event::Ready(_) => bail!("the device restarted"),
    };
    let bytes = std::fs::read(&take.path);
    let _ = std::fs::remove_file(&take.path);
    let data = &bytes?[crate::wav::HEADER_LEN as usize..];
    let step = take.input.channels as usize * 3;
    let expected = (heard - take.started) as f64 / 1e9 + AT;
    let mut best = (0.0f64, 0.0f64);
    for c in 0..take.input.channels as usize {
        let sound: Vec<f32> = data
            .chunks_exact(step)
            .map(|f| (i32::from_le_bytes([0, f[c * 3], f[c * 3 + 1], f[c * 3 + 2]]) >> 8) as f32 / 8_388_608.0)
            .collect();
        let (at, likeness) = locate(&sound, &sweep(format.rate));
        if likeness > best.1 {
            best = (at as f64 / format.rate as f64, likeness);
        }
    }
    ensure!(
        best.1 > 0.5,
        "the test sound didn't come back; connect an output to an input (best match {:.0}% at {:.3} s of {:.3} s, expected near {expected:.3} s, {} lost, {} missed by the output)",
        best.1 * 100.0,
        best.0,
        take.seconds(),
        take.lost_frames,
        playback.underrun_frames(),
    );
    Ok(RoundTrip { late_ms: (best.0 - expected) * 1000.0, take })
}

/// Take three readings and give the middle one, but only if they agree.
pub fn calibrate(input: &InputSettings, output: &OutputSettings) -> Result<f64> {
    let mut late = Vec::new();
    for i in 0..3 {
        let scratch = std::env::temp_dir().join(format!("dawcast-calibrate-{}-{i}.wav", std::process::id()));
        late.push(round_trip(input.clone(), output, &scratch)?.late_ms);
    }
    late.sort_by(f64::total_cmp);
    ensure!(late[2] - late[0] < 1.0, "the delay keeps changing ({:.1} to {:.1} ms), so it can't be corrected", late[0], late[2]);
    Ok(late[1])
}

/// Where `what` fits best in `sound`, and how alike they are there, from 0 to 1.
fn locate(sound: &[f32], what: &[f32]) -> (usize, f64) {
    let score = |at: usize, step: usize| {
        let (mut both, mut a2, mut b2) = (0.0f64, 1e-9f64, 0.0f64);
        for (a, b) in sound[at..].iter().zip(what).step_by(step) {
            both += (*a * *b) as f64;
            a2 += (*a * *a) as f64;
            b2 += (*b * *b) as f64;
        }
        (both / (a2 * b2).sqrt()).abs()
    };
    let last = sound.len().saturating_sub(what.len());
    // Rough search first. The sweep stays under 6 kHz, so a few samples' step can't skip a peak.
    let near = (0..last).step_by(2).map(|i| (i, score(i, 5))).max_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |b| b.0);
    (near.saturating_sub(8)..(near + 9).min(last.max(1)))
        .map(|i| (i, score(i, 1)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap_or((0, 0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_sweep_to_the_sample() {
        let what = sweep(48_000);
        let mut sound: Vec<f32> = (0..48_000).map(|i| (i as f32 * 0.7).sin() * 0.01).collect();
        sound.iter_mut().skip(12_345).zip(&what).for_each(|(s, w)| *s -= w * 0.3); // quiet and inverted
        let (at, likeness) = locate(&sound, &what);
        assert_eq!(at, 12_345);
        assert!(likeness > 0.9, "{likeness}");
        assert!(locate(&vec![0.0; 48_000], &what).1 < 0.1);
    }
}
