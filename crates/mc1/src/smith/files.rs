// SPDX-License-Identifier: GPL-3.0-or-later
//! Captures of amps and answers of cabinets that the user has as files. They lie in two folders, and a value names one
//! by a number made from its file name, so it travels with projects, presets and hosts like every other value.

use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The highest number: a knob's place still tells all of them apart.
pub const MOST: f32 = 1_048_575.0;
/// Seconds of a cabinet that are used.
const LONG: f64 = 0.085;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    /// Of Neural Amp Modeler.
    Amps,
    Cabinets,
}

static BASE: OnceLock<PathBuf> = OnceLock::new();

/// The program tells where its data is. Plugins in other hosts find it themselves.
pub fn set_base(to: PathBuf) {
    let _ = BASE.set(to);
}

fn base() -> &'static Path {
    BASE.get_or_init(|| {
        const NAME: &str = "Mcaster1DAWCaster";
        if let Some(h) = std::env::var_os("DAWCAST_HOME") { return h.into() }
        let programs = std::env::var_os("ProgramW6432").or_else(|| std::env::var_os("ProgramFiles")).filter(|_| cfg!(windows));
        let shared = programs.map(|p| PathBuf::from(p).join("Mcaster1").join(NAME)).filter(|p| p.is_dir());
        shared.unwrap_or_else(|| std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default().join(NAME))
    })
}

impl Sort {
    pub fn folder(self) -> PathBuf {
        base().join(match self { Self::Amps => "Amp captures", Self::Cabinets => "Cabinets" })
    }

    fn ending(self) -> &'static str {
        match self { Self::Amps => "nam", Self::Cabinets => "wav" }
    }

    pub fn fits(self, file: &Path) -> bool {
        file.extension().is_some_and(|e| e.eq_ignore_ascii_case(self.ending()))
    }

    /// Number, name and place of every file, by name.
    pub fn all(self) -> Vec<(u32, String, PathBuf)> {
        let mut all = Vec::new();
        for f in std::fs::read_dir(self.folder()).into_iter().flatten().flatten().map(|f| f.path()).filter(|f| self.fits(f)) {
            let Some(name) = f.file_name().and_then(|n| n.to_str()) else { continue };
            // What macOS leaves beside files on other disks.
            if name.starts_with('.') { continue }
            all.push((number(name), f.file_stem().and_then(|n| n.to_str()).unwrap_or(name).to_string(), f));
        }
        all.sort_by_key(|f| f.1.to_lowercase());
        all
    }

    pub fn find(self, number: u32) -> Option<PathBuf> {
        self.all().into_iter().find(|f| f.0 == number).map(|f| f.2)
    }

    /// Copies a file into the folder and gives its number.
    pub fn take(self, file: &Path) -> std::io::Result<u32> {
        let name = file.file_name().ok_or(std::io::ErrorKind::InvalidInput)?;
        std::fs::create_dir_all(self.folder())?;
        let to = self.folder().join(name);
        if to != file { std::fs::copy(file, &to)?; }
        Ok(number(&name.to_string_lossy()))
    }
}

/// From 1 to [`MOST`]; 0 means no file. Capitals don't count, as on most disks.
pub fn number(name: &str) -> u32 {
    let hash = name.to_lowercase().bytes().fold(0x811c_9dc5u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
    (hash ^ (hash >> 20)) % MOST as u32 + 1
}

/// The left side of a WAV file, and its rate.
fn wav(all: &[u8]) -> Option<(Vec<f32>, f64)> {
    let word = |at: usize| Some(u32::from_le_bytes(all.get(at..at + 4)?.try_into().ok()?));
    let half = |at: usize| Some(usize::from(u16::from_le_bytes(all.get(at..at + 2)?.try_into().ok()?)));
    if all.get(..4)? != b"RIFF" || all.get(8..12)? != b"WAVE" { return None }
    let (mut at, mut format) = (12, None);
    while let Some(long) = word(at + 4) {
        let (name, from) = (all.get(at..at + 4)?, at + 8);
        if name == b"fmt " {
            let kind = half(from)?;
            format = Some((if kind == 0xfffe { half(from + 24)? } else { kind }, half(from + 2)?.max(1), f64::from(word(from + 4)?), half(from + 14)?));
        } else if name == b"data" {
            let (kind, sides, rate, bits) = format?;
            let data = &all[from..from.saturating_add(long as usize).min(all.len())];
            let read: fn(&[u8]) -> f32 = match (kind, bits) {
                (1, 16) => |b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32_768.0,
                (1, 24) => |b| i32::from_le_bytes([0, b[0], b[1], b[2]]) as f32 / 2_147_483_648.0,
                (1, 32) => |b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0,
                (3, 32) => |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                (3, 64) => |b| f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as f32,
                _ => return None,
            };
            return Some((data.chunks_exact(sides * bits / 8).map(read).collect(), rate)).filter(|w| w.1 >= 8_000.0);
        }
        at = from.checked_add(long as usize)?.checked_add(long as usize & 1)?;
    }
    None
}

/// What a cabinet answers to a click, at this rate, from its first sound on.
pub fn answer(file: &Path, rate: f64) -> Option<Vec<f32>> {
    // Ten seconds of the largest kind; anything longer is a song.
    if std::fs::metadata(file).ok()?.len() > 32_000_000 { return None }
    let (mut all, from) = wav(&std::fs::read(file).ok()?)?;
    let top = all.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    if !top.is_finite() || top < 1e-6 { return None }
    let first = all.iter().position(|v| v.abs() > top * 0.02)?.saturating_sub(4);
    all.drain(..first);
    all.truncate((LONG * from) as usize);
    let fade = all.len() / 8;
    let end = all.len();
    for (n, v) in all[end - fade..].iter_mut().enumerate() { *v *= 1.0 - (n + 1) as f32 / fade as f32 }
    if from == rate { return Some(all) }
    let (step, cut) = (from / rate, (rate / from).min(1.0));
    let reach = 16.0 / cut;
    Some((0..(end as f64 / step) as usize).map(|n| {
        let place = n as f64 * step;
        let (low, high) = ((place - reach).ceil().max(0.0) as usize, ((place + reach) as usize).min(end.saturating_sub(1)));
        (low..=high).map(|i| {
            let x = (i as f64 - place) * cut;
            let sinc = if x == 0.0 { 1.0 } else { (PI * x).sin() / (PI * x) };
            f64::from(all[i]) * sinc * (x / 16.0 * PI / 2.0).cos().powi(2)
        }).sum::<f64>() as f32
    }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_survive_the_way_through_hosts() {
        let p = crate::smith::ABOUT.params[crate::smith::at::CAPTURE];
        for n in (1..=MOST as u32).step_by(997).chain([MOST as u32]) {
            let v = p.value(f64::from(p.place(n as f32)) as f32);
            assert_eq!(v, n as f32);
        }
        assert_eq!(number("My Amp.NAM"), number("my amp.nam"));
        assert_ne!(number("a.nam"), number("b.nam"));
    }

    #[test]
    fn waves_of_all_kinds_are_read_the_same() {
        let make = |kind: u16, bits: u16, data: Vec<u8>| {
            let mut w = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0".to_vec();
            for v in [kind, 2] { w.extend(v.to_le_bytes()) }
            for v in [44_100u32, 0] { w.extend(v.to_le_bytes()) }
            for v in [2 * bits / 8, bits] { w.extend(v.to_le_bytes()) }
            w.extend(b"data");
            w.extend((data.len() as u32).to_le_bytes());
            w.extend(data);
            w
        };
        let sound = [0.5f32, -0.25, 0.125];
        let both = |f: &dyn Fn(f32) -> Vec<u8>| sound.iter().flat_map(|v| [f(*v), f(0.9)].concat()).collect::<Vec<u8>>();
        let all = [
            make(1, 16, both(&|v| ((v * 32_768.0) as i16).to_le_bytes().to_vec())),
            make(1, 24, both(&|v| ((v * 8_388_608.0) as i32).to_le_bytes()[..3].to_vec())),
            make(1, 32, both(&|v| ((f64::from(v) * 2_147_483_648.0) as i32).to_le_bytes().to_vec())),
            make(3, 32, both(&|v| v.to_le_bytes().to_vec())),
            make(3, 64, both(&|v| f64::from(v).to_le_bytes().to_vec())),
        ];
        for w in all { assert_eq!(wav(&w), Some((sound.to_vec(), 44_100.0))) }
        assert_eq!(wav(b"RIFF\0\0\0\0WAVEfmt "), None);
    }
}
