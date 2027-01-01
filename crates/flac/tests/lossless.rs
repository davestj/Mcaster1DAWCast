// SPDX-License-Identifier: GPL-3.0-or-later
#![allow(clippy::unwrap_used)]

use codec::{Mode, Settings};

fn settings(channels: u16, quality: u8) -> Settings {
    Settings {
        sample_rate: 48_000,
        channels,
        bitrate_kbps: 0,
        mode: Mode::Cbr,
        quality,
    }
}

/// The same numbers on every run.
struct Random(u64);

impl Random {
    fn next(&mut self) -> i64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as i64
    }

    fn below(&mut self, limit: i64) -> i32 {
        (self.next() % (2 * limit) - limit) as i32
    }
}

/// Everything that is hard: silence, extremes, noise, tones, and jumps between.
fn signals(bits: u32, channels: usize, samples: usize) -> Vec<(&'static str, Vec<i32>)> {
    let top = 1i64 << (bits - 1);
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let n = samples * channels;
    let tone = |i: usize| ((i / channels) as f64 * 0.05 + (i % channels) as f64).sin();
    vec![
        ("silence", vec![0; n]),
        ("constant", vec![-7; n]),
        ("noise", (0..n).map(|_| random.below(top)).collect()),
        ("quiet noise", (0..n).map(|_| random.below(3)).collect()),
        (
            "extremes",
            (0..n)
                .map(|i| if (i / channels).is_multiple_of(2) { -top } else { top - 1 } as i32)
                .collect(),
        ),
        (
            "opposite",
            (0..n)
                .map(|i| if i.is_multiple_of(2) { -top } else { top - 1 } as i32)
                .collect(),
        ),
        (
            "tone",
            (0..n)
                .map(|i| (tone(i) * (top - 1) as f64) as i32)
                .collect(),
        ),
        (
            "padded",
            (0..n)
                .map(|i| ((tone(i) * (top >> 8) as f64) as i32) << 7)
                .collect(),
        ),
        (
            "bursts",
            (0..n)
                .map(|i| {
                    if (i / 700).is_multiple_of(5) {
                        random.below(top)
                    } else {
                        0
                    }
                })
                .collect(),
        ),
    ]
}

#[test]
fn every_bit_comes_back() {
    for quality in 0..=8 {
        for (bits, channels) in [(16, 1), (16, 2), (24, 1), (24, 2)] {
            for samples in [4096 * 2 + 777, 1, 5, 16] {
                for (name, pcm) in signals(bits, channels, samples) {
                    let file = flac::file(&settings(channels as u16, quality), bits, &pcm).unwrap();
                    let (stream, back) = flac::read_file(&file).unwrap();
                    assert_eq!(stream.bits, bits);
                    assert!(
                        back == pcm,
                        "{name}, quality {quality}, {bits} bits, {channels} ch"
                    );
                }
            }
        }
    }
}

#[test]
fn more_effort_is_not_larger() {
    let (_, tone) = signals(16, 2, 48_000).remove(6);
    let size = |quality| flac::file(&settings(2, quality), 16, &tone).unwrap().len();
    assert!(size(8) <= size(5) && size(5) <= size(0));
    assert!(
        size(8) < tone.len() * 2 / 2,
        "{} of {}",
        size(8),
        tone.len() * 2
    );
}

#[test]
fn damage_is_an_error_and_not_a_panic() {
    let (_, pcm) = signals(16, 2, 5000).remove(8);
    let file = flac::file(&settings(2, 5), 16, &pcm).unwrap();
    let mut random = Random(7);
    for _ in 0..3000 {
        let mut bad = file.clone();
        // Not in the metadata, where a flip can be harmless.
        let at = file.len() / 8 + (random.next() as usize) % (file.len() * 7 / 8);
        bad[at] ^= 1 << (random.next() % 8);
        assert!(flac::read_file(&bad).is_err(), "byte {at}");
        let _ = flac::read_file(&file[..at]);
    }
}
