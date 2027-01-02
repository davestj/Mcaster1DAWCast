// SPDX-License-Identifier: GPL-3.0-or-later
//! Every kind of file we write.

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};

use anyhow::{Context, Result, ensure};
use codec::{Mode, Settings};
use dawcast_core::Project;

use crate::tags::{Written, atom};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Wav,
    Aiff,
    Flac,
    Alac,
    Mp3,
    M4a,
    Opus,
    Vorbis,
    Aac,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    Int16,
    Int24,
    Float32,
}

impl Depth {
    pub fn bits(self) -> u32 {
        match self {
            Self::Int16 => 16,
            Self::Int24 => 24,
            Self::Float32 => 32,
        }
    }
}

impl Format {
    pub const ALL: &[Self] = &[
        Self::Wav,
        Self::Aiff,
        Self::Flac,
        // The encoder is a part of macOS.
        #[cfg(target_os = "macos")]
        Self::Alac,
        Self::Mp3,
        Self::M4a,
        Self::Opus,
        Self::Vorbis,
        Self::Aac,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Wav => "WAV",
            Self::Aiff => "AIFF",
            Self::Flac => "FLAC",
            Self::Alac => "M4A lossless (ALAC)",
            Self::Mp3 => "MP3",
            Self::M4a => "M4A (AAC)",
            Self::Opus => "Ogg Opus",
            Self::Vorbis => "Ogg Vorbis",
            Self::Aac => "AAC, raw stream",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Self::Wav => "For mastering and other editors. Nothing is lost.",
            Self::Aiff => "Like WAV, for older Mac programs. Nothing is lost.",
            Self::Flac => "About half the size of WAV. Nothing is lost.",
            Self::Alac => "Like FLAC, for Apple devices. Nothing is lost.",
            Self::Mp3 => "Plays everywhere. The usual choice for podcasts.",
            Self::M4a => "Sounds better than MP3 at the same size. For Apple and the web.",
            Self::Opus => "Best sound at small sizes. For the web and chat.",
            Self::Vorbis => "For games and older web players.",
            Self::Aac => "For streaming servers. Has no place for tags.",
        }
    }

    pub fn ending(self) -> &'static str {
        match self {
            Self::Wav => "wav",
            Self::Aiff => "aiff",
            Self::Flac => "flac",
            Self::Alac | Self::M4a => "m4a",
            Self::Mp3 => "mp3",
            Self::Opus => "opus",
            Self::Vorbis => "ogg",
            Self::Aac => "aac",
        }
    }

    /// Sizes of a sample; empty where a bit rate counts instead.
    pub fn depths(self) -> &'static [Depth] {
        match self {
            Self::Wav => &[Depth::Int16, Depth::Int24, Depth::Float32],
            Self::Aiff | Self::Flac | Self::Alac => &[Depth::Int16, Depth::Int24],
            _ => &[],
        }
    }

    pub fn bit_rates(self) -> &'static [u32] {
        match self {
            Self::Mp3 => &[96, 128, 160, 192, 256, 320],
            Self::M4a | Self::Aac | Self::Vorbis => &[96, 128, 160, 192, 256, 320],
            Self::Opus => &[48, 64, 96, 128, 160, 192, 256],
            _ => &[],
        }
    }

    pub fn rates(self) -> &'static [u32] {
        match self {
            Self::Opus => &[48_000],
            Self::Mp3 | Self::M4a | Self::Aac | Self::Vorbis => &[44_100, 48_000],
            _ => &[44_100, 48_000, 88_200, 96_000],
        }
    }

    pub fn has_tags(self) -> bool {
        self != Self::Aac
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub format: Format,
    pub depth: Depth,
    pub kbps: u32,
    pub rate: u32,
    /// How loud the whole is made, in LUFS. `None` leaves it as it is.
    pub loudness: Option<f64>,
    /// Without a loudness: turn the whole down if something would be cut off.
    pub safe: bool,
}

impl Target {
    pub fn new(format: Format) -> Self {
        let mut t = Self { format, depth: Depth::Int24, kbps: 192, rate: 48_000, loudness: None, safe: false };
        t.fit();
        t
    }

    /// Whether what is too loud is cut off in such a file.
    pub fn cuts(&self) -> bool {
        self.format.depths().is_empty() || self.depth != Depth::Float32
    }

    /// Takes over what fits when the format changes.
    pub fn fit(&mut self) {
        let f = self.format;
        if !f.depths().is_empty() && !f.depths().contains(&self.depth) {
            self.depth = Depth::Int24;
        }
        if !f.bit_rates().is_empty() && !f.bit_rates().contains(&self.kbps) {
            self.kbps = 192;
        }
        if !f.rates().contains(&self.rate) {
            self.rate = 48_000;
        }
    }
}

/// Noise of two steps, which turns rounding errors into an even hiss.
struct Dither(u32);

impl Dither {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32
    }

    fn round(&mut self, sample: f32, full: f32) -> i32 {
        let noise = f64::from(self.next() - self.next());
        (f64::from(sample) * f64::from(full) + noise).round().clamp(-f64::from(full), f64::from(full) - 1.0) as i32
    }
}

enum Kind {
    Pcm { big: bool },
    Flac { sum: Box<md5::Context> },
    Mp3 { first: u64 },
    Adts(aac::Adts),
    Ogg(ogg::Writer),
    Mp4 { data: u64, sizes: Vec<u32>, each: u32 },
}

pub struct Output {
    out: BufWriter<File>,
    kind: Kind,
    encoder: Option<Box<dyn codec::Encoder>>,
    target: Target,
    tags: Written,
    dither: Dither,
    frames: u64,
}

fn bad(e: codec::Error) -> anyhow::Error {
    anyhow::anyhow!("{e}")
}

impl Output {
    /// `frames` is the exact length to come.
    pub fn new(file: File, target: &Target, p: &Project, frames: u64) -> Result<Self> {
        let f = target.format;
        ensure!(f.rates().contains(&target.rate), "{} can't have {} Hz", f.name(), target.rate);
        ensure!(f.depths().is_empty() || f.depths().contains(&target.depth), "{} can't have {} bits", f.name(), target.depth.bits());
        let tags = Written::new(p)?;
        let mode = match f { Format::Mp3 => Mode::Cbr, Format::Opus => Mode::Vbr, _ => Mode::Abr };
        let settings = Settings { sample_rate: target.rate, channels: 2, bitrate_kbps: target.kbps, mode, quality: 8 };
        let bits = target.depth.bits();
        let mut out = BufWriter::new(file);
        let mut ogg = |e: &dyn codec::Encoder| -> Result<Kind> {
            // A new number for every file, so that they can follow each other in a stream.
            let serial = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_micros() as u32);
            let (mut w, mut head) = (ogg::Writer::new(serial, target.rate), Vec::new());
            w.headers(e.headers(), &mut head);
            out.write_all(&head)?;
            Ok(Kind::Ogg(w))
        };
        let (kind, encoder): (Kind, Option<Box<dyn codec::Encoder>>) = match f {
            Format::Opus => {
                let e = opus::Encoder::new(&settings, &tags.comments(true)).map_err(bad)?;
                (ogg(&e)?, Some(Box::new(e)))
            }
            Format::Vorbis => {
                let e = vorbis::Encoder::new(&settings, &tags.comments(true)).map_err(bad)?;
                (ogg(&e)?, Some(Box::new(e)))
            }
            Format::Wav => {
                out.write_all(&wav(frames, target, &tags)?)?;
                (Kind::Pcm { big: false }, None)
            }
            Format::Aiff => {
                out.write_all(&aiff(frames, target, &tags)?)?;
                (Kind::Pcm { big: true }, None)
            }
            Format::Flac => {
                let e = flac::Encoder::new(&settings, bits, &tags.comments(false)).map_err(bad)?;
                let [head, comments] = codec::Encoder::headers(&e) else { anyhow::bail!("FLAC has no header") };
                // Behind the mark of Ogg: "fLaC" and the first block.
                let mut head = head[9..].to_vec();
                let total = head.len() - 34 + 13;
                head[total] |= (frames >> 32) as u8 & 15;
                head[total + 1..total + 5].copy_from_slice(&(frames as u32).to_be_bytes());
                out.write_all(&head)?;
                let picture = tags.flac_picture();
                out.write_all(&[if picture.is_some() { 4 } else { 0x84 }])?;
                out.write_all(&comments[1..])?;
                out.write_all(&picture.unwrap_or_default())?;
                (Kind::Flac { sum: Box::new(md5::Context::new()) }, Some(Box::new(e)))
            }
            Format::Mp3 => {
                let id3 = tags.id3();
                out.write_all(&id3)?;
                let e = mp3::Encoder::for_file(&settings).map_err(bad)?;
                (Kind::Mp3 { first: id3.len() as u64 }, Some(Box::new(e)))
            }
            Format::Aac => {
                let e = aac::Encoder::new(aac::Profile::Lc, &settings).map_err(bad)?;
                let adts = aac::Adts::new(codec::Encoder::headers(&e).first().map_or(&[], |h| h)).map_err(bad)?;
                (Kind::Adts(adts), Some(Box::new(e)))
            }
            Format::M4a | Format::Alac => {
                let head = atom(b"ftyp", &[b"M4A \0\0\x02\0M4A mp42isom"]);
                out.write_all(&head)?;
                out.write_all(b"\0\0\0\0mdat")?;
                let (e, each): (Box<dyn codec::Encoder>, u32) = match f {
                    Format::M4a => (Box::new(aac::Encoder::new(aac::Profile::Lc, &settings).map_err(bad)?), 1024),
                    #[cfg(target_os = "macos")]
                    _ => (Box::new(aac::Encoder::lossless(&settings, bits).map_err(bad)?), 4096),
                    #[cfg(not(target_os = "macos"))]
                    _ => anyhow::bail!("ALAC can only be written on a Mac"),
                };
                (Kind::Mp4 { data: head.len() as u64, sizes: Vec::new(), each }, Some(e))
            }
        };
        Ok(Self { out, kind, encoder, target: target.clone(), tags, dither: Dither(0x9E37_79B9), frames })
    }

    /// Left and right in turn, at the rate of the target.
    pub fn write(&mut self, sound: &[f32]) -> Result<()> {
        let (depth, whole) = (self.target.depth, !self.target.format.depths().is_empty());
        let full = if depth == Depth::Int16 { 32768.0 } else { 8_388_608.0 };
        if let Kind::Pcm { big } = self.kind {
            for s in sound {
                // The bytes that count, lowest first.
                let (mut b, n) = match depth {
                    Depth::Float32 => (s.to_le_bytes(), 4),
                    Depth::Int16 => (self.dither.round(*s, full).to_le_bytes(), 2),
                    Depth::Int24 => (self.dither.round(*s, full).to_le_bytes(), 3),
                };
                if big {
                    b[..n].reverse();
                }
                self.out.write_all(&b[..n])?;
            }
            return Ok(());
        }
        let mut exact = Vec::new();
        let sound = if whole {
            let n = depth.bits() as usize / 8;
            for s in sound {
                let v = self.dither.round(*s, full);
                if let Kind::Flac { sum } = &mut self.kind {
                    sum.consume(&v.to_le_bytes()[..n]);
                }
                exact.push(v as f32 / full);
            }
            &exact
        } else {
            sound
        };
        self.encode(|e, sink| e.encode(sound, sink))
    }

    fn encode(&mut self, work: impl FnOnce(&mut dyn codec::Encoder, codec::Sink<'_>) -> Result<(), codec::Error>) -> Result<()> {
        let encoder = self.encoder.as_mut().context("there is no encoder")?;
        let (out, kind, mut problem) = (&mut self.out, &mut self.kind, Ok(()));
        work(encoder.as_mut(), &mut |p| {
            let mut one = || -> Result<()> {
                match kind {
                    Kind::Ogg(w) => {
                        let mut pages = Vec::new();
                        w.packet(p.data, p.samples, &mut pages);
                        return Ok(out.write_all(&pages)?);
                    }
                    Kind::Adts(a) => out.write_all(&a.header(p.data.len()).map_err(bad)?)?,
                    Kind::Mp4 { sizes, .. } => sizes.push(p.data.len() as u32),
                    _ => {}
                }
                Ok(out.write_all(p.data)?)
            };
            if problem.is_ok() {
                problem = one();
            }
        })
        .map_err(bad)?;
        problem
    }

    pub fn finish(mut self) -> Result<()> {
        if self.encoder.is_some() {
            self.encode(|e, sink| e.finish(sink))?;
        }
        let end = self.out.stream_position()?;
        match &mut self.kind {
            Kind::Pcm { big: false } => {
                // An odd number of bytes can't happen: frames have 4, 6 or 8.
                let extra = wav_tags(&self.tags);
                self.out.write_all(&extra)?;
            }
            Kind::Pcm { big: true } => self.out.write_all(&aiff_tags(&self.tags))?,
            Kind::Flac { sum } => {
                self.out.seek(SeekFrom::Start(26))?;
                self.out.write_all(&sum.clone().finalize().0)?;
            }
            Kind::Mp3 { first } => {
                if let Some(frame) = self.encoder.as_mut().and_then(|e| e.first_again()) {
                    self.out.seek(SeekFrom::Start(*first))?;
                    self.out.write_all(&frame)?;
                }
            }
            Kind::Ogg(w) => {
                let mut pages = Vec::new();
                w.finish(&mut pages);
                self.out.write_all(&pages)?;
            }
            Kind::Adts(_) => {}
            Kind::Mp4 { data, sizes, each } => {
                let encoder = self.encoder.as_ref().context("there is no encoder")?;
                let config = encoder.headers().first().context("there is no configuration")?;
                let about = About { target: &self.target, config, delay: encoder.delay(), each: *each, frames: self.frames, sizes, data: *data + 8 };
                let index = about.index(&self.tags)?;
                self.out.write_all(&index)?;
                self.out.seek(SeekFrom::Start(*data))?;
                self.out.write_all(&u32::try_from(end - *data).context("it is too long for an M4A file")?.to_be_bytes())?;
            }
        }
        self.out.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        Ok(())
    }
}

fn chunk(name: &[u8; 4], content: &[u8], big: bool) -> Vec<u8> {
    let size = content.len() as u32;
    let size = if big { size.to_be_bytes() } else { size.to_le_bytes() };
    [name, &size[..], content, &vec![0; content.len() % 2]].concat()
}

fn wav_tags(tags: &Written) -> Vec<u8> {
    let id3 = tags.id3();
    let id3 = if id3.is_empty() { id3 } else { chunk(b"id3 ", &id3, false) };
    [tags.info(), id3].concat()
}

fn aiff_tags(tags: &Written) -> Vec<u8> {
    let id3 = tags.id3();
    if id3.is_empty() { id3 } else { chunk(b"ID3 ", &id3, true) }
}

/// Size of the sound and of the whole file behind the first 8 bytes.
fn sizes(frames: u64, frame: u32, rest: usize, kind: &str) -> Result<(u32, u32)> {
    let data = u32::try_from(frames * u64::from(frame)).ok();
    data.and_then(|d| Some((d, d.checked_add(rest as u32)?))).with_context(|| format!("it is too long for {kind} file"))
}

fn wav(frames: u64, t: &Target, tags: &Written) -> Result<Vec<u8>> {
    let frame = t.depth.bits() / 4;
    let (data, all) = sizes(frames, frame, 36 + wav_tags(tags).len(), "a WAV")?;
    let kind: u16 = if t.depth == Depth::Float32 { 3 } else { 1 };
    let mut h = b"RIFF".to_vec();
    h.extend(all.to_le_bytes());
    h.extend(b"WAVEfmt \x10\0\0\0");
    h.extend([kind, 2].iter().flat_map(|v| v.to_le_bytes()));
    h.extend([t.rate, t.rate * frame].iter().flat_map(|v| v.to_le_bytes()));
    h.extend([frame as u16, t.depth.bits() as u16].iter().flat_map(|v| v.to_le_bytes()));
    h.extend(b"data");
    h.extend(data.to_le_bytes());
    Ok(h)
}

fn aiff(frames: u64, t: &Target, tags: &Written) -> Result<Vec<u8>> {
    let (data, all) = sizes(frames, t.depth.bits() / 4, 4 + 26 + 16 + aiff_tags(tags).len(), "an AIFF")?;
    let mut h = b"FORM".to_vec();
    h.extend(all.to_be_bytes());
    h.extend(b"AIFFCOMM\0\0\0\x12\0\x02");
    h.extend((frames as u32).to_be_bytes());
    h.extend((t.depth.bits() as u16).to_be_bytes());
    // The rate as a number of 80 bits, whose first digit is at the top.
    let shift = t.rate.leading_zeros();
    h.extend((16383 + 31 - shift as u16).to_be_bytes());
    h.extend((u64::from(t.rate << shift) << 32).to_be_bytes());
    h.extend(b"SSND");
    h.extend((data + 8).to_be_bytes());
    h.extend([0; 8]);
    Ok(h)
}

struct About<'a> {
    target: &'a Target,
    config: &'a [u8],
    delay: u32,
    /// Frames in a packet.
    each: u32,
    frames: u64,
    sizes: &'a [u32],
    /// Where the first packet is.
    data: u64,
}

impl About<'_> {
    /// The `moov` box: everything about the sound.
    fn index(&self, tags: &Written) -> Result<Vec<u8>> {
        const CHUNK: usize = 32;
        let long = "it is too long for an M4A file";
        let (rate, n) = (self.target.rate, self.sizes.len() as u32);
        let length = u32::try_from(self.frames).context(long)?;
        let coded = n.checked_mul(self.each).context(long)?;
        let be = |v: &[u32]| -> Vec<u8> { v.iter().flat_map(|v| v.to_be_bytes()).collect() };
        // Turned by nothing.
        let matrix = be(&[0x1_0000, 0, 0, 0, 0x1_0000, 0, 0, 0, 0x4000_0000]);
        let lossless = self.target.format == Format::Alac;
        let inner = if lossless {
            atom(b"alac", &[&[0; 4], self.config])
        } else {
            let bytes: u64 = self.sizes.iter().map(|s| u64::from(*s)).sum();
            let average = (bytes * 8 * u64::from(rate) / u64::from(coded.max(1))) as u32;
            let part = |tag: u8, content: &[u8]| [&[tag, 0x80, 0x80, 0x80, content.len() as u8], content].concat();
            let about = [&[0x40, 0x15, 0, 0x18, 0][..], &be(&[average, average]), &part(5, self.config)].concat();
            atom(b"esds", &[&[0; 4], &part(3, &[&[0, 1, 0][..], &part(4, &about), &part(6, &[2])].concat())])
        };
        let bits = if lossless { self.target.depth.bits() as u16 } else { 16 };
        let entry = atom(if lossless { b"alac" } else { b"mp4a" }, &[&[0, 0, 0, 0, 0, 0, 0, 1], &[0; 8], &[0, 2], &bits.to_be_bytes(), &[0; 4], &(rate << 16).to_be_bytes(), &inner]);
        // The last packet of a lossless file is only as long as its sound.
        let rest = if lossless { length - (n.saturating_sub(1) * self.each).min(length) } else { self.each };
        let times = if n > 1 { be(&[0, 2, n - 1, self.each, 1, rest]) } else { be(&[0, 1, n, rest]) };
        let mut at = self.data;
        let mut places = Vec::new();
        for c in self.sizes.chunks(CHUNK) {
            places.push(u32::try_from(at).context(long)?);
            at += c.iter().map(|s| u64::from(*s)).sum::<u64>();
        }
        let (whole, left) = (n / CHUNK as u32, n % CHUNK as u32);
        let mut groups = Vec::new();
        if whole > 0 {
            groups.extend([1, CHUNK as u32, 1]);
        }
        if left > 0 {
            groups.extend([whole + 1, left, 1]);
        }
        let table = atom(b"stbl", &[
            &atom(b"stsd", &[&be(&[0, 1]), &entry]),
            &atom(b"stts", &[&times]),
            &atom(b"stsc", &[&be(&[0, groups.len() as u32 / 3]), &be(&groups)]),
            &atom(b"stsz", &[&be(&[0, 0, n]), &be(self.sizes)]),
            &atom(b"stco", &[&be(&[0, places.len() as u32]), &be(&places)]),
        ]);
        let source = atom(b"dinf", &[&atom(b"dref", &[&be(&[0, 1]), &atom(b"url ", &[&[0, 0, 0, 1]])])]);
        let media = if lossless { length } else { coded };
        let mdia = atom(b"mdia", &[
            // Language: undetermined.
            &atom(b"mdhd", &[&be(&[0, 0, 0, rate, media, 0x55C4_0000])]),
            &atom(b"hdlr", &[&[0; 8], b"soun", &[0; 12], b"Sound\0"]),
            &atom(b"minf", &[&atom(b"smhd", &[&[0; 8]]), &source, &table]),
        ]);
        let trak = atom(b"trak", &[
            &atom(b"tkhd", &[&be(&[7, 0, 0, 1, 0, length, 0, 0, 0, 0x0100_0000]), &matrix, &[0; 8]]),
            // What the encoder puts before the sound is left out.
            &atom(b"edts", &[&atom(b"elst", &[&be(&[0, 1, length, self.delay, 0x1_0000])])]),
            &mdia,
        ]);
        let head = atom(b"mvhd", &[&be(&[0, 0, 0, rate, length, 0x1_0000, 0x0100_0000, 0, 0]), &matrix, &[0; 24], &be(&[2])]);
        Ok(atom(b"moov", &[&head, &trak, &tags.itunes()]))
    }
}
