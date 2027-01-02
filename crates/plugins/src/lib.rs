// SPDX-License-Identifier: GPL-3.0-or-later
//! All of our own effects in one file, which is a VST3 and on macOS also an Audio Unit. Ids come from those of the effects, so
//! they never change: songs in other programs are kept with them.
#![allow(non_snake_case, non_upper_case_globals)]

#[cfg(target_os = "macos")]
mod au;
pub mod bundle;
mod engine;
mod face;
#[cfg_attr(target_os = "macos", path = "mac.rs")]
#[cfg_attr(target_os = "linux", path = "x11.rs")]
#[cfg_attr(windows, path = "win.rs")]
mod window;
mod view;
mod vst;

#[cfg(target_os = "macos")]
pub use au::audio_unit;
pub use engine::{BLOCK, Core, Engine};
pub use face::Touch;
#[cfg(target_os = "macos")]
#[doc(hidden)]
pub use window::trial;
use mc1::About;

pub const MAKER: &str = "Mcaster1";

/// FNV-1a, spelled out because it may never change.
const fn hash(text: &str) -> u64 {
    let (bytes, mut h, mut i) = (text.as_bytes(), 0xcbf2_9ce4_8422_2325u64, 0);
    while i < bytes.len() {
        h = (h ^ bytes[i] as u64).wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }
    h
}

/// The four words of the VST3 class.
pub fn class(about: &About) -> [u32; 4] {
    let h = hash(about.id);
    [0x4D43_3146, 0x5845_4646, (h >> 32) as u32, h as u32]
}

/// The four letters by which an Audio Unit is known.
pub fn letters(about: &About) -> [u8; 4] {
    const OF: &[u8; 62] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut h = hash(about.id);
    std::array::from_fn(|_| {
        let letter = OF[(h % 62) as usize];
        h /= 62;
        letter
    })
}

/// Of the maker, for Audio Units.
pub const MAKER_LETTERS: [u8; 4] = *b"Mcs1";

/// Seconds in which sound may go on after the input has ended.
fn tail(about: &About) -> f64 {
    match about.kind {
        mc1::Kind::Reverb | mc1::Kind::Studio | mc1::Kind::Delay | mc1::Kind::Guitar => 10.0,
        _ => 0.0,
    }
}

/// What somebody typed or a program shows, as a value.
fn read(unit: mc1::Unit, text: &str) -> Option<f32> {
    let text = text.trim();
    if let mc1::Unit::Choice(of) = unit
        && let Some(n) = of.iter().position(|c| c.eq_ignore_ascii_case(text))
    {
        return Some(n as f32);
    }
    let text = if unit == mc1::Unit::File {
        if text.eq_ignore_ascii_case("none") { return Some(0.0) }
        text.trim_start_matches("File").trim_start()
    } else { text };
    let end = text.find(|c: char| !(c.is_ascii_digit() || "+-.".contains(c))).unwrap_or(text.len());
    let v: f32 = text[..end].parse().ok()?;
    let kilo = unit == mc1::Unit::Hz && text[end..].trim_start().to_lowercase().starts_with('k');
    Some(if kilo { v * 1_000.0 } else { v })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::collections::HashSet;

    use super::*;

    /// If this fails, songs of users would lose their effects.
    #[test]
    fn ids_never_change() {
        assert_eq!(hash("a"), 0xaf63_dc4c_8601_ec8c, "as published for FNV-1a");
        assert_eq!(mc1::all().map(class).collect::<HashSet<_>>().len(), mc1::all().count());
        assert_eq!(mc1::all().map(letters).collect::<HashSet<_>>().len(), mc1::all().count());
    }

    #[test]
    fn values_are_read_as_they_are_shown() {
        for a in mc1::all() {
            for p in a.params {
                for v in [p.low, p.normal, p.high] {
                    let back = read(p.unit, &p.unit.show(v)).unwrap();
                    assert!((p.place(back) - p.place(v)).abs() < 0.03, "{} {}: {v} {back}", a.id, p.name);
                }
            }
        }
    }
}
