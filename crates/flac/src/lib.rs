// SPDX-License-Identifier: GPL-3.0-or-later
//! FLAC (RFC 9639), encoder and decoder. No C code: a lossless format has only
//! one right result, so this can be checked bit for bit.
//!
//! [`Encoder`] and [`Decoder`] speak FLAC in Ogg, which is what Icecast and
//! Mcaster1DNAS relay. [`file`] and [`read_file`] are for plain `.flac` files.

mod bits;
mod decode;
mod encode;

pub use decode::StreamInfo;

use codec::{Error, Info, Settings, Sink, error};

const MARK: &[u8] = b"\x7fFLAC\x01\x00";

fn scale(bits: u32) -> f32 {
    (1u32 << (bits - 1)) as f32
}

/// To whole numbers. Without dither: that belongs to the last step of the mixer.
fn whole(pcm: &[f32], bits: u32) -> Vec<i32> {
    let scale = scale(bits);
    let to = |s: &f32| (s * scale).round().clamp(-scale, scale - 1.0) as i32;
    pcm.iter().map(to).collect()
}

pub struct Encoder {
    inner: encode::Encoder,
    bits: u32,
    headers: Vec<Vec<u8>>,
}

impl Encoder {
    pub fn new(settings: &Settings, bits: u32, tags: &[(String, String)]) -> Result<Self, Error> {
        let inner = encode::Encoder::new(settings, bits, tags)?;
        let [info, comments] = inner.metadata() else {
            return error("FLAC: no metadata");
        };
        let first = [MARK, &[0, 1], b"fLaC", info].concat();
        let headers = vec![first, comments.clone()];
        Ok(Self {
            inner,
            bits,
            headers,
        })
    }
}

impl codec::Encoder for Encoder {
    fn headers(&self) -> &[Vec<u8>] {
        &self.headers
    }

    fn delay(&self) -> u32 {
        0
    }

    fn encode(&mut self, pcm: &[f32], sink: Sink<'_>) -> Result<(), Error> {
        self.inner.encode(&whole(pcm, self.bits), sink);
        Ok(())
    }

    fn finish(&mut self, sink: Sink<'_>) -> Result<(), Error> {
        self.inner.finish(sink);
        Ok(())
    }
}

#[derive(Default)]
pub struct Decoder {
    stream: Option<StreamInfo>,
    pcm: Vec<i32>,
}

impl codec::Decoder for Decoder {
    fn decode(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<(), Error> {
        if packet.starts_with(b"\x7fFLAC") {
            // Mark, header count, "fLaC", header of the block, block.
            self.stream = Some(StreamInfo::parse(packet.get(17..).unwrap_or_default())?);
            return Ok(());
        }
        let Some(stream) = &self.stream else {
            return error("FLAC: sound before the header");
        };
        // Other metadata. A frame starts with 0xff.
        if packet.first() != Some(&0xff) {
            return Ok(());
        }
        self.pcm.clear();
        decode::frame(stream, packet, &mut self.pcm)?;
        let scale = scale(stream.bits);
        out.extend(self.pcm.iter().map(|s| *s as f32 / scale));
        Ok(())
    }

    fn info(&self) -> Option<Info> {
        self.stream.map(|s| s.info)
    }
}

/// A whole `.flac` file from samples of `bits` bits.
pub fn file(settings: &Settings, bits: u32, pcm: &[i32]) -> Result<Vec<u8>, Error> {
    let mut encoder = encode::Encoder::new(settings, bits, &[])?;
    let mut out = b"fLaC".to_vec();
    out.extend(encoder.metadata().concat());
    let mut add = |p: codec::Packet<'_>| out.extend(p.data);
    encoder.encode(pcm, &mut add);
    encoder.finish(&mut add);
    // The number of samples: 36 bits after rate, channels and bits.
    let samples = (pcm.len() / usize::from(settings.channels)) as u64;
    out[21] |= (samples >> 32) as u8 & 0x0f;
    out[22..26].copy_from_slice(&(samples as u32).to_be_bytes());
    Ok(out)
}

/// The samples of a whole `.flac` file.
pub fn read_file(data: &[u8]) -> Result<(StreamInfo, Vec<i32>), Error> {
    if !data.starts_with(b"fLaC") {
        return error("FLAC: not a FLAC file");
    }
    let mut stream = None;
    let mut at = 4;
    loop {
        let Some([kind, a, b, c]) = data
            .get(at..at + 4)
            .and_then(|h| <[u8; 4]>::try_from(h).ok())
        else {
            return error("FLAC: the file is cut off");
        };
        let end = at + 4 + u32::from_be_bytes([0, a, b, c]) as usize;
        if kind & 0x7f == 0 {
            stream = Some(StreamInfo::parse(
                data.get(at + 4..end).unwrap_or_default(),
            )?);
        }
        at = end;
        if kind & 0x80 != 0 {
            break;
        }
    }
    let Some(stream) = stream else {
        return error("FLAC: no STREAMINFO");
    };
    let mut pcm = Vec::new();
    while at < data.len() {
        at += decode::frame(&stream, &data[at..], &mut pcm)?;
    }
    Ok((stream, pcm))
}
