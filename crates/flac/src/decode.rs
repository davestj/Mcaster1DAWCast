// SPDX-License-Identifier: GPL-3.0-or-later
//! Decodes everything that RFC 9639 allows for up to 8 channels and 32 bits.
//! Input is not trusted: damage gives an error and never a panic.

use codec::{Error, Info, error};

use crate::bits::{Reader, crc8, crc16};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamInfo {
    pub info: Info,
    pub bits: u32,
}

impl StreamInfo {
    /// From the 34 bytes of a STREAMINFO block, without the header of the block.
    pub fn parse(block: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(block.get(10..).unwrap_or_default());
        let fields = (|| Some((r.get(20)?, r.get(3)?, r.get(5)?)))();
        match fields {
            Some((sample_rate, channels, bits)) if sample_rate > 0 && bits >= 3 => Ok(Self {
                info: Info {
                    sample_rate,
                    channels: channels as u16 + 1,
                },
                bits: bits + 1,
            }),
            _ => error("FLAC: bad STREAMINFO"),
        }
    }
}

/// Decodes one frame at the start of `data` and appends its samples, interleaved.
/// Returns the size of the frame in bytes.
pub fn frame(stream: &StreamInfo, data: &[u8], out: &mut Vec<i32>) -> Result<usize, Error> {
    let mut r = Reader::new(data);
    let short = || Error("FLAC: the frame is cut off".into());
    if r.get(15).ok_or_else(short)? != 0xfff8 >> 1 {
        return error("FLAC: no frame here");
    }
    r.get(1).ok_or_else(short)?;
    let size = r.get(4).ok_or_else(short)?;
    let rate = r.get(4).ok_or_else(short)?;
    let assignment = r.get(4).ok_or_else(short)?;
    let depth = r.get(3).ok_or_else(short)?;
    r.get(1).ok_or_else(short)?;
    let lead = (r.get(8).ok_or_else(short)? as u8).leading_ones();
    if lead == 1 || lead > 7 {
        return error("FLAC: bad frame number");
    }
    for _ in 1..lead {
        r.get(8).ok_or_else(short)?;
    }
    let size = match size {
        1 => 192,
        2..=5 => 144 << size,
        6 => r.get(8).ok_or_else(short)? + 1,
        7 => r.get(16).ok_or_else(short)? + 1,
        8..=15 => 1 << size,
        _ => return error("FLAC: bad block size"),
    } as usize;
    match rate {
        12 => r.get(8),
        13 | 14 => r.get(16),
        15 => return error("FLAC: bad sample rate"),
        _ => Some(0),
    }
    .ok_or_else(short)?;
    let bits = match depth {
        0 => stream.bits,
        1 => 8,
        2 => 12,
        4 => 16,
        5 => 20,
        6 => 24,
        7 => 32,
        _ => return error("FLAC: bad sample size"),
    };
    let head = r.position();
    if r.get(8).ok_or_else(short)? != u32::from(crc8(&data[..head])) {
        return error("FLAC: the frame header is damaged");
    }

    let channels = match assignment {
        0..=7 => assignment as usize + 1,
        8..=10 => 2,
        _ => return error("FLAC: bad channel assignment"),
    };
    if channels != usize::from(stream.info.channels) {
        return error("FLAC: the number of channels changed");
    }
    let mut decoded = Vec::with_capacity(channels);
    for c in 0..channels {
        let side = matches!((assignment, c), (8 | 10, 1) | (9, 0));
        decoded.push(subframe(&mut r, size, bits + u32::from(side))?);
    }
    r.align();
    let end = r.position();
    let sum = r.get(16).ok_or_else(short)?;
    if sum != u32::from(crc16(&data[..end])) {
        return error("FLAC: the frame is damaged");
    }

    if let [a, b] = decoded.as_mut_slice() {
        for (a, b) in a.iter_mut().zip(b) {
            match assignment {
                8 => *b = *a - *b,
                9 => *a += *b,
                10 => {
                    let sum = *a << 1 | *b & 1;
                    (*a, *b) = ((sum + *b) >> 1, (sum - *b) >> 1);
                }
                _ => {}
            }
        }
    }
    out.reserve(size * channels);
    for i in 0..size {
        out.extend(decoded.iter().map(|channel| channel[i] as i32));
    }
    Ok(end + 2)
}

fn subframe(r: &mut Reader<'_>, size: usize, bits: u32) -> Result<Vec<i64>, Error> {
    subframe_or_end(r, size, bits).unwrap_or_else(|| error("FLAC: the frame is cut off or damaged"))
}

/// `None` where the data ends too early.
fn subframe_or_end(r: &mut Reader<'_>, size: usize, bits: u32) -> Option<Result<Vec<i64>, Error>> {
    let head = r.get(8)?;
    let wasted = if head & 1 == 1 { r.unary()? + 1 } else { 0 };
    if head >> 7 != 0 || wasted >= bits {
        return Some(error("FLAC: bad subframe"));
    }
    let bits = bits - wasted;
    let mut pcm = Vec::with_capacity(size);
    let sample = |r: &mut Reader<'_>| -> Option<i64> {
        // A side channel of 32-bit sound has 33 bits.
        if bits == 33 {
            let high = i64::from(r.signed(32)?);
            return Some(high << 1 | i64::from(r.get(1)?));
        }
        r.signed(bits).map(i64::from)
    };
    match head >> 1 {
        0 => {
            let value = sample(r)?;
            pcm.resize(size, value);
        }
        1 => {
            for _ in 0..size {
                pcm.push(sample(r)?);
            }
        }
        kind @ (8..=12 | 32..=63) => {
            let order = if kind < 32 { kind - 8 } else { kind - 31 } as usize;
            if order > size {
                return Some(error("FLAC: bad predictor"));
            }
            for _ in 0..order {
                pcm.push(sample(r)?);
            }
            let mut factors: Vec<i64> = Vec::new();
            let mut shift = 0;
            if kind < 32 {
                factors.extend([&[][..], &[1], &[2, -1], &[3, -3, 1], &[4, -6, 4, -1]][order]);
            } else {
                let precision = r.get(4)? + 1;
                shift = r.signed(5)?;
                if precision == 16 || shift < 0 {
                    return Some(error("FLAC: bad predictor"));
                }
                for _ in 0..order {
                    factors.push(r.signed(precision)?.into());
                }
            }
            if !residual(r, &mut pcm, &factors, shift as u32, size)? {
                return Some(error("FLAC: bad residual"));
            }
        }
        _ => return Some(error("FLAC: unknown subframe")),
    }
    for s in &mut pcm {
        *s <<= wasted;
    }
    Some(Ok(pcm))
}

/// `Some(false)` if the data makes no sense.
fn residual(
    r: &mut Reader<'_>,
    pcm: &mut Vec<i64>,
    factors: &[i64],
    shift: u32,
    size: usize,
) -> Option<bool> {
    let method = r.get(2)?;
    let order = r.get(4)?;
    if method > 1 || !size.is_multiple_of(1 << order) || size >> order < factors.len() {
        return Some(false);
    }
    let width = 4 + method;
    let escape = (1 << width) - 1;
    for part in 1..=1usize << order {
        let k = r.get(width)?;
        let raw = if k == escape { Some(r.get(5)?) } else { None };
        while pcm.len() < (size >> order) * part {
            let value = match raw {
                Some(bits) => i64::from(r.signed(bits)?),
                None => {
                    let folded = u64::from(r.unary()?) << k | u64::from(r.get(k)?);
                    (folded >> 1) as i64 ^ -((folded & 1) as i64)
                }
            };
            let before = pcm.iter().rev().zip(factors);
            let sum = before.fold(0i64, |sum, (s, f)| sum.wrapping_add(s.wrapping_mul(*f)));
            let sample = value.wrapping_add(sum >> shift);
            // 33 bits is the most that any valid stream needs.
            if !(-(1 << 32)..1 << 32).contains(&sample) {
                return Some(false);
            }
            pcm.push(sample);
        }
    }
    Some(true)
}
