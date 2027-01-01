// SPDX-License-Identifier: GPL-3.0-or-later
//! Compares this codec with others, using raw little-endian samples:
//! `raw encode <16|24> <channels> <rate> <quality>` or `raw decode`, stdin to stdout.

use std::error::Error;
use std::io::{Read, Write};

use codec::{Mode, Settings};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut data = Vec::new();
    std::io::stdin().read_to_end(&mut data)?;
    let out = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["encode", bits, channels, rate, quality] => {
            let bits: u32 = bits.parse()?;
            let size = bits as usize / 8;
            let shift = 32 - bits;
            let sample = |b: &[u8]| {
                let value = b.iter().rev().fold(0u32, |v, b| v << 8 | u32::from(*b));
                (value << shift) as i32 >> shift
            };
            let pcm: Vec<i32> = data.chunks_exact(size).map(sample).collect();
            let settings = Settings {
                sample_rate: rate.parse()?,
                channels: channels.parse()?,
                bitrate_kbps: 0,
                mode: Mode::Cbr,
                quality: quality.parse()?,
            };
            flac::file(&settings, bits, &pcm)?
        }
        ["decode"] => {
            let (stream, pcm) = flac::read_file(&data)?;
            let size = stream.bits as usize / 8;
            pcm.iter()
                .flat_map(|s| s.to_le_bytes().into_iter().take(size))
                .collect()
        }
        _ => return Err("raw encode <bits> <channels> <rate> <quality> | raw decode".into()),
    };
    std::io::stdout().write_all(&out)?;
    Ok(())
}
