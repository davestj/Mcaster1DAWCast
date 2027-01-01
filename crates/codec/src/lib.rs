// SPDX-License-Identifier: GPL-3.0-or-later
//! What every codec driver has in common. A driver turns samples into packets
//! and back; containers such as Ogg are not its concern. Samples are `f32`,
//! interleaved, from -1 to 1.

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

pub fn error<T>(text: impl Into<String>) -> Result<T, Error> {
    Err(Error(text.into()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Cbr,
    Abr,
    Vbr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub sample_rate: u32,
    pub channels: u16,
    pub bitrate_kbps: u32,
    pub mode: Mode,
    pub quality: u8,
}

/// One encoded frame, and how many samples per channel it stands for.
#[derive(Clone, Copy, Debug)]
pub struct Packet<'a> {
    pub data: &'a [u8],
    pub samples: u32,
}

pub type Sink<'a> = &'a mut dyn FnMut(Packet<'_>);

pub trait Encoder: Send {
    /// What a decoder needs before the first packet. Empty for MP3.
    fn headers(&self) -> &[Vec<u8>];

    /// Samples of silence at the start that the encoder adds.
    fn delay(&self) -> u32;

    fn encode(&mut self, pcm: &[f32], sink: Sink<'_>) -> Result<(), Error>;

    /// Encodes what is left. Nothing may follow.
    fn finish(&mut self, sink: Sink<'_>) -> Result<(), Error>;

    /// In a file, this takes the place of the first packet once all is encoded.
    fn first_again(&mut self) -> Option<Vec<u8>> {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub sample_rate: u32,
    pub channels: u16,
}

pub trait Decoder: Send {
    /// Takes headers and packets alike, in the order of the stream.
    fn decode(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<(), Error>;

    /// Known once the headers, or the first frame, are in.
    fn info(&self) -> Option<Info>;

    /// Samples per channel at the start that are not part of the sound.
    fn delay(&self) -> u32 {
        0
    }
}

/// Comments as Vorbis, Opus and FLAC write them. No framing bit.
pub fn comments(tags: &[(String, String)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut add = |text: &str| {
        out.extend((text.len() as u32).to_le_bytes());
        out.extend(text.as_bytes());
    };
    add(concat!("Mcaster1DAWCast ", env!("CARGO_PKG_VERSION")));
    let count = (tags.len() as u32).to_le_bytes();
    let mut list = Vec::new();
    for (name, value) in tags {
        let text = format!("{name}={value}");
        list.extend((text.len() as u32).to_le_bytes());
        list.extend(text.as_bytes());
    }
    out.extend(count);
    out.extend(list);
    out
}
