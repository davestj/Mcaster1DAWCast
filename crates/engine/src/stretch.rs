// SPDX-License-Identifier: GPL-3.0-or-later
//! Sound made longer, shorter, higher or lower. The stretching (WSOLA) is from Mcaster1MovieMate: short pieces are laid
//! over each other closer together or further apart, each moved a little to where it continues the one before best.

use std::f64::consts::PI;

/// Length of an overlap, and how far a piece may be moved, in seconds.
const HOP: f64 = 0.025;
const SEARCH: f64 = 0.012;
/// Frames to each side, and places between two frames, that changing the pitch looks at.
const REACH: usize = 16;
const FINE: usize = 512;

/// `frames` long, and `cents` higher. What is `round` goes on with its beginning behind its end.
pub fn fit(sound: &[[f32; 2]], frames: usize, cents: i32, round: bool, rate: u32) -> Vec<[f32; 2]> {
    if sound.is_empty() || frames == 0 { return vec![[0.0; 2]; frames] }
    let ratio = 2f64.powf(f64::from(cents) / 1_200.0);
    // Stretched first, then played faster or slower.
    let between = (frames as f64 * ratio).round().max(1.0) as usize;
    let get = |n: i64| -> [f32; 2] {
        if round { sound[n.rem_euclid(sound.len() as i64) as usize] } else { usize::try_from(n).ok().and_then(|n| sound.get(n)).copied().unwrap_or_default() }
    };
    let long = if between == sound.len() { sound.to_vec() } else { hits_kept(sound, &get, between, rate) };
    if cents == 0 { return long }
    let step = long.len() as f64 / frames as f64;
    let cut = (1.0 / step).min(1.0) * 0.95;
    let sets: Vec<[f32; 2 * REACH]> = (0..=FINE).map(|p| {
        let set: [f64; 2 * REACH] = std::array::from_fn(|i| {
            let x = i as f64 - (REACH - 1) as f64 - p as f64 / FINE as f64;
            let y = PI * cut * x;
            (if y == 0.0 { 1.0 } else { y.sin() / y }) * (x / REACH as f64 * PI / 2.0).cos().powi(2)
        });
        let all: f64 = set.iter().sum();
        set.map(|v| (v / all) as f32)
    }).collect();
    let all = long.len() as i64;
    let at = |n: i64| if round { long[n.rem_euclid(all) as usize] } else if (0..all).contains(&n) { long[n as usize] } else { [0.0; 2] };
    (0..frames).map(|n| {
        let place = n as f64 * step;
        let whole = place.floor();
        let set = &sets[((place - whole) * FINE as f64).round() as usize];
        let first = whole as i64 - (REACH as i64 - 1);
        set.iter().enumerate().fold([0.0f32; 2], |sum, (i, w)| {
            let f = at(first + i as i64);
            [sum[0] + f[0] * w, sum[1] + f[1] * w]
        })
    }).collect()
}

/// Frames before a hit where its piece begins, in which the one before it goes silent.
const LEAD: usize = 96;

/// Where drums and plucked notes begin, a little ahead of each.
fn hits(sound: &[[f32; 2]], rate: u32) -> Vec<usize> {
    const STEP: usize = 256;
    let apart = rate as usize / 16;
    // Differences between frames show a hit better than the sound, in which a bass may hide it.
    let sharp: Vec<f32> = sound.windows(2).map(|w| (w[1][0] - w[0][0]).abs().max((w[1][1] - w[0][1]).abs())).collect();
    let power: Vec<f32> = sharp.chunks(STEP).map(|c| c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).collect();
    let most = power.iter().fold(0.0f32, |m, v| m.max(*v));
    let mut all: Vec<usize> = Vec::new();
    for n in 1..power.len() {
        let before = power[n.saturating_sub(6)..n].iter().sum::<f32>() / n.min(6) as f32;
        if power[n] < most * 0.004 || power[n] < before * 5.0 { continue }
        let from = (n - 1) * STEP;
        let part = &sharp[from..((n + 1) * STEP).min(sharp.len())];
        let top = part.iter().fold(0.0f32, |m, v| m.max(*v));
        let at = (from + part.iter().position(|v| *v > top * 0.3).unwrap_or(0)).saturating_sub(LEAD);
        if at >= LEAD * 4 && all.last().is_none_or(|l| at - l.min(&at) >= apart) && at + LEAD * 4 < sound.len() { all.push(at) }
    }
    all
}

/// Every hit stays as it is and comes at its time; only what rings between them is stretched.
fn hits_kept(sound: &[[f32; 2]], get: &dyn Fn(i64) -> [f32; 2], to: usize, rate: u32) -> Vec<[f32; 2]> {
    let places = hits(sound, rate);
    if places.is_empty() { return stretch(get, sound.len(), to, rate) }
    let by = to as f64 / sound.len() as f64;
    let mut out = vec![[0.0f32; 2]; to];
    let edges: Vec<usize> = [0].into_iter().chain(places).chain([sound.len()]).collect();
    for w in edges.windows(2) {
        let (from, end) = (w[0], w[1]);
        // The hit itself has to be on time, and not the quiet moment before it.
        let new = |n: usize| if n == 0 { 0 } else if n == sound.len() { to } else { (((n + LEAD) as f64 * by) as usize).saturating_sub(LEAD) };
        let (first, last) = (new(from), (new(end) + LEAD).min(to));
        // Behind its end it goes back the way it came, as the next hit must not be heard early.
        let piece = |n: i64| {
            let n = from + usize::try_from(n).unwrap_or(0);
            sound[if n < end { n } else { (2 * end - 1).saturating_sub(n).max(from) }]
        };
        let made = stretch(&piece, end - from, new(end) - first, rate);
        let tail = (last - first).saturating_sub(made.len());
        let rest = (0..tail).map(|n| made[made.len() - 1 - n.min(made.len() - 1)]);
        let all = made.iter().copied().chain(rest).collect::<Vec<_>>();
        let long = all.len();
        for (n, f) in all.into_iter().enumerate() {
            let curve = |done: usize| (done as f32 / LEAD as f32 * std::f32::consts::FRAC_PI_2).sin().powi(2);
            let mut v = if from > 0 && n < LEAD { curve(n) } else { 1.0 };
            if last < to && long - n <= LEAD { v *= curve(long - n) }
            let o = &mut out[first + n];
            *o = [o[0] + f[0] * v, o[1] + f[1] * v];
        }
    }
    out
}

fn stretch(get: &dyn Fn(i64) -> [f32; 2], from: usize, to: usize, rate: u32) -> Vec<[f32; 2]> {
    let (hop, search) = ((HOP * f64::from(rate)) as usize, (SEARCH * f64::from(rate)) as i64);
    let (speed, coarse) = (from as f64 / to as f64, i64::from(rate / 12_000).max(1));
    let fade: Vec<f32> = (0..hop).map(|i| (0.5 - 0.5 * (PI * (i as f64 + 0.5) / hop as f64).cos()) as f32).collect();
    // The middle of a piece has to be heard at the right time, as its ends can't both be; only the first begins with the
    // sound itself, to leave nothing out.
    let ideal = |piece: usize| if piece == 0 { 0 } else { (((piece + 1) as f64 * hop as f64 * speed - hop as f64).max(0.0)).round() as i64 };
    let mono = |n: i64| { let f = get(n); f[0] + f[1] };
    let mut out: Vec<[f32; 2]> = (0..hop as i64).map(get).collect();
    let (mut last, mut piece) = (0i64, 1);
    let mut follows = vec![0.0f32; hop];
    let mut around = Vec::new();
    while out.len() < to {
        let (wanted, next) = (ideal(piece), last + hop as i64);
        let (low, high) = ((wanted - search).max(0), wanted + search);
        follows.iter_mut().enumerate().for_each(|(i, v)| *v = mono(next + i as i64));
        around.clear();
        around.extend((low..=high + hop as i64).map(mono));
        let alike = |at: i64, step: usize| {
            let here = &around[(at - low) as usize..][..hop];
            let (mut both, mut energy) = (0.0f32, 1e-9f32);
            for (v, f) in here.iter().step_by(step).zip(follows.iter().step_by(step)) {
                both += v * f;
                energy += v * v;
            }
            both / energy.sqrt()
        };
        let pick = |places: &mut dyn Iterator<Item = i64>, step: usize| {
            let far = |p: i64| p.abs_diff(wanted);
            // In silence all are alike; then the nearest is right.
            let better = |a: (f32, i64), b: (f32, i64)| if b.0 > a.0 || b.0 == a.0 && far(b.1) < far(a.1) { b } else { a };
            places.map(|p| (alike(p, step), p)).reduce(better).map_or(wanted, |b| b.1)
        };
        let rough = pick(&mut (low..=high).step_by(coarse as usize), coarse as usize);
        let at = pick(&mut ((rough - coarse).max(low)..=(rough + coarse).min(high)), (coarse as usize / 2).max(1));
        out.extend(fade.iter().enumerate().map(|(i, f)| {
            let (a, b) = (get(next + i as i64), get(at + i as i64));
            [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f]
        }));
        (last, piece) = (at, piece + 1);
    }
    out.truncate(to);
    out
}

/// What loop makers write into WAV files: beats of a loop that wants to follow the tempo.
pub fn loop_beats(path: &std::path::Path) -> Option<u32> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    let mut head = [0; 12];
    f.read_exact(&mut head).ok()?;
    if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" { return None }
    loop {
        let mut head = [0; 8];
        f.read_exact(&mut head).ok()?;
        let [a, b, c, d, size @ ..] = head;
        let size = u32::from_le_bytes(size);
        if [a, b, c, d] != *b"acid" {
            f.seek(SeekFrom::Current(i64::from(size) + i64::from(size % 2))).ok()?;
            continue;
        }
        let mut body = [0; 24];
        f.read_exact(&mut body).ok()?;
        let int = |at: usize| u32::from_le_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]]);
        // Bit 0: a single hit, played as it is.
        return Some(int(12)).filter(|beats| int(0) & 1 == 0 && (1..=1_024).contains(beats));
    }
}

/// How many beats a sound probably has: as its name says ("funk 96bpm.wav"), or the count that is nearest to the tempo.
pub fn guess_beats(name: &str, seconds: f64, tempo: f64) -> u32 {
    let name = name.to_lowercase();
    let said = name.match_indices("bpm").find_map(|(at, _)| {
        let digits = |s: &str| s.parse::<f64>().ok().filter(|b| (40.0..=240.0).contains(b));
        let before = name[..at].trim_end_matches([' ', '_', '-']);
        let from = before.rfind(|c: char| !c.is_ascii_digit() && c != '.').map_or(0, |i| i + before[i..].chars().next().map_or(1, char::len_utf8));
        digits(&before[from..]).or_else(|| {
            let after = name[at + 3..].trim_start_matches([' ', '_', '-']);
            digits(&after[..after.find(|c: char| !c.is_ascii_digit()).unwrap_or(after.len())])
        })
    });
    if let Some(bpm) = said {
        let beats = seconds * bpm / 60.0;
        if beats >= 0.9 && (beats - beats.round()).abs() < 0.12 { return beats.round() as u32 }
    }
    let far = |beats: u32| (f64::from(beats) * 60.0 / seconds.max(0.01) / tempo).log2().abs();
    (0..=9).map(|n| 1u32 << n).min_by(|a, b| far(*a).total_cmp(&far(*b))).unwrap_or(4)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn tone(hertz: f64, frames: usize) -> Vec<[f32; 2]> {
        (0..frames).map(|i| { let v = (i as f64 * 2.0 * PI * hertz / f64::from(RATE)).sin() as f32 * 0.5; [v, v * -0.5] }).collect()
    }

    fn hertz(s: &[[f32; 2]]) -> f64 {
        let ups: Vec<usize> = s.windows(2).enumerate().filter(|(_, w)| w[0][0] < 0.0 && w[1][0] >= 0.0).map(|w| w.0).collect();
        (ups.len() - 1) as f64 * f64::from(RATE) / (ups[ups.len() - 1] - ups[0]) as f64
    }

    #[test]
    fn length_and_pitch_change_on_their_own() {
        for (by, cents) in [(0.5, 0), (1.25, 0), (2.0, 0), (1.0, 700), (1.0, -1_200), (0.8, 300), (1.3, 1_200)] {
            for pitch in [110.0, 440.0, 3_000.0] {
                let frames = (48_000.0 * by) as usize;
                let out = fit(&tone(pitch, 48_000), frames, cents, true, RATE);
                assert_eq!(out.len(), frames);
                let want = pitch * 2f64.powf(f64::from(cents) / 1_200.0);
                let got = hertz(&out);
                assert!((got / want - 1.0).abs() < 0.012, "{pitch} Hz, {by} long, {cents} cents: {got}, not {want}");
                for part in out.chunks_exact(4_800) {
                    let level = (part.iter().map(|s| s[0] * s[0]).sum::<f32>() / 4_800.0).sqrt();
                    assert!((level - 0.3535).abs() < 0.04, "{pitch} Hz, {by} long, {cents} cents: level {level}");
                }
                assert!(out.iter().all(|f| (f[1] + 0.5 * f[0]).abs() < 1e-5), "both sides stay together");
            }
        }
    }

    #[test]
    fn beats_stay_on_the_beat() {
        // A hit on each of 16 beats at 100 beats a minute, played at other tempos.
        let beat = 28_800;
        let hits: Vec<[f32; 2]> = (0..16 * beat).map(|i| { let t = (i % beat) as f32 / 48_000.0; [(t * 1_200.0).sin() * (-t * 60.0).exp(); 2] }).collect();
        for bpm in [70.0, 92.0, 128.0, 174.0] {
            let new = 60.0 / bpm * 48_000.0;
            let out = fit(&hits, (16.0 * new) as usize, 0, true, RATE);
            for n in 1..16 {
                let due = (f64::from(n) * new) as usize;
                let near = &out[due - 1_500..due + 1_500];
                // Heard once only.
                let others = out[due + 3_000..due + 9_000].iter().fold(0.0f32, |m, f| m.max(f[0].abs()));
                // What is stretched rings as much longer.
                let rings = (-60.0 * 3_000.0 / 48_000.0 / (new as f32 / beat as f32).max(1.0)).exp();
                assert!(others < rings * 1.5, "{bpm}: beat {n} has an echo of {others}");
                let top = near.iter().fold(0.0f32, |m, f| m.max(f[0].abs()));
                let first = near.iter().position(|f| f[0].abs() > top * 0.4).unwrap() as i64 - 1_500;
                assert!(first.abs() < 60 && top > 0.85, "{bpm}: beat {n} is {first} frames off, {top}");
            }
        }
    }

    #[test]
    fn the_number_of_beats_is_found() {
        assert_eq!(guess_beats("Funk_96bpm.wav", 10.0, 120.0), 16);
        assert_eq!(guess_beats("bpm 140 bass.wav", 6.857, 90.0), 16);
        assert_eq!(guess_beats("drums.wav", 4.0, 120.0), 8);
        assert_eq!(guess_beats("drums.wav", 4.6, 120.0), 8);
        assert_eq!(guess_beats("é 999bpm.wav", 2.0, 120.0), 4);
    }

    #[test]
    fn tags_of_loops_are_read() {
        let file = |name: &str, flags: u32, beats: u32, cut: usize| {
            let mut all = b"RIFF\0\0\0\0WAVEfmt \x03\0\0\0abc\0data\x02\0\0\0xyacid\x18\0\0\0".to_vec();
            all.extend(flags.to_le_bytes());
            all.extend([60, 0, 0, 0x80, 0, 0, 0, 0]);
            all.extend(beats.to_le_bytes());
            all.extend([4, 0, 4, 0]);
            all.extend(120f32.to_le_bytes());
            all.truncate(all.len() - cut);
            let path = std::env::temp_dir().join(format!("dawcast-acid-{}-{name}", std::process::id()));
            std::fs::write(&path, all).unwrap();
            let found = loop_beats(&path);
            std::fs::remove_file(path).unwrap();
            found
        };
        assert_eq!([file("a", 2, 8, 0), file("b", 1, 8, 0), file("c", 0, 0, 0), file("d", 0, 8, 10), file("e", 0, 8, 60)], [Some(8), None, None, None, None]);
    }
}
