// SPDX-License-Identifier: GPL-3.0-or-later
//! The encoder and decoder of macOS, in AudioToolbox.
#![allow(unsafe_code)]

use std::collections::VecDeque;
use std::ffi::c_void;
use std::ptr::{null, null_mut};

use codec::{Error, Info, Mode, Packet, Settings, Sink, error};

use crate::Profile;
use crate::adts::specific_config;

const fn code(text: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*text)
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Description {
    rate: f64,
    format: u32,
    flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels: u32,
    bits: u32,
    reserved: u32,
}

impl Description {
    fn pcm(rate: f64, channels: u32) -> Self {
        Self {
            rate,
            format: code(b"lpcm"),
            // Float, packed.
            flags: 1 | 8,
            bytes_per_packet: 4 * channels,
            frames_per_packet: 1,
            bytes_per_frame: 4 * channels,
            channels,
            bits: 32,
            reserved: 0,
        }
    }
}

/// An `AudioBufferList` with one buffer.
#[repr(C)]
struct Buffers {
    count: u32,
    /// The buffer has a pointer, so in C it starts at a multiple of 8.
    padding: u32,
    channels: u32,
    size: u32,
    data: *mut c_void,
}

// As in the headers of Apple.
const _: () = {
    assert!(std::mem::offset_of!(Buffers, data) == 16 && size_of::<Buffers>() == 24);
    assert!(size_of::<Description>() == 40 && size_of::<PacketDescription>() == 16);
};

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PacketDescription {
    offset: i64,
    frames: u32,
    size: u32,
}

type Handle = *mut c_void;
type Input =
    extern "C" fn(Handle, *mut u32, *mut Buffers, *mut *mut PacketDescription, *mut c_void) -> i32;

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioFormatGetProperty(
        id: u32,
        n: u32,
        s: *const c_void,
        size: *mut u32,
        d: *mut c_void,
    ) -> i32;
    fn AudioConverterNew(from: *const Description, to: *const Description, c: *mut Handle) -> i32;
    fn AudioConverterDispose(c: Handle) -> i32;
    fn AudioConverterSetProperty(c: Handle, id: u32, size: u32, data: *const c_void) -> i32;
    fn AudioConverterGetProperty(c: Handle, id: u32, size: *mut u32, data: *mut c_void) -> i32;
    fn AudioConverterFillComplexBuffer(
        c: Handle,
        input: Input,
        user: *mut c_void,
        packets: *mut u32,
        out: *mut Buffers,
        descriptions: *mut PacketDescription,
    ) -> i32;
    fn AudioFileStreamOpen(
        user: *mut c_void,
        property: extern "C" fn(*mut c_void, Handle, u32, *mut u32),
        packets: extern "C" fn(*mut c_void, u32, u32, *const c_void, *mut PacketDescription),
        hint: u32,
        stream: *mut Handle,
    ) -> i32;
    fn AudioFileStreamParseBytes(s: Handle, size: u32, data: *const c_void, flags: u32) -> i32;
    fn AudioFileStreamGetPropertyInfo(s: Handle, id: u32, size: *mut u32, w: *mut u8) -> i32;
    fn AudioFileStreamGetProperty(s: Handle, id: u32, size: *mut u32, data: *mut c_void) -> i32;
    fn AudioFileStreamClose(s: Handle) -> i32;
}

/// Our own answer from an input function: nothing more for now.
const LATER: i32 = i32::from_be_bytes(*b"mc1w");

/// An `AudioConverterRef`.
struct Converter(Handle);

impl Converter {
    fn new(from: &Description, to: &Description) -> Result<Self, Error> {
        let mut handle = null_mut();
        // SAFETY: valid descriptions, and a place for the result.
        let status = unsafe { AudioConverterNew(from, to, &mut handle) };
        if status != 0 || handle.is_null() {
            return error(format!("AAC: macOS cannot convert this format ({status})"));
        }
        Ok(Self(handle))
    }

    fn set(&self, id: &[u8; 4], value: u32) -> i32 {
        // SAFETY: these properties are one UInt32.
        unsafe { AudioConverterSetProperty(self.0, code(id), 4, (&raw const value).cast()) }
    }

    /// At most `N` numbers, and 0 for those that are missing.
    fn get<const N: usize>(&self, id: &[u8; 4]) -> [u32; N] {
        let mut value = [0; N];
        let mut size = 4 * N as u32;
        // SAFETY: `size` is the size of `value`.
        unsafe {
            AudioConverterGetProperty(self.0, code(id), &mut size, value.as_mut_ptr().cast())
        };
        value
    }
}

impl Drop for Converter {
    fn drop(&mut self) {
        // SAFETY: made by `AudioConverterNew` and disposed of once.
        unsafe { AudioConverterDispose(self.0) };
    }
}

/// What the encoder still has to read.
#[derive(Default)]
struct Pcm {
    waiting: Vec<f32>,
    /// What the converter reads now. Must stay until it asks again.
    current: Vec<f32>,
    channels: usize,
    ended: bool,
}

extern "C" fn give_pcm(
    _: Handle,
    packets: *mut u32,
    buffers: *mut Buffers,
    _: *mut *mut PacketDescription,
    user: *mut c_void,
) -> i32 {
    // SAFETY: `user` is the `Pcm` that `Encoder::pull` passed and does not touch
    // meanwhile; the others are valid during the call.
    let (packets, buffers, pcm) =
        unsafe { (&mut *packets, &mut *buffers, &mut *user.cast::<Pcm>()) };
    let samples = (pcm.waiting.len() / pcm.channels).min(*packets as usize);
    pcm.current.clear();
    pcm.current
        .extend(pcm.waiting.drain(..samples * pcm.channels));
    *packets = samples as u32;
    buffers.channels = pcm.channels as u32;
    buffers.size = 4 * pcm.current.len() as u32;
    buffers.data = pcm.current.as_mut_ptr().cast();
    if samples == 0 && !pcm.ended { LATER } else { 0 }
}

pub struct Encoder {
    converter: Converter,
    pcm: Box<Pcm>,
    samples: u32,
    delay: u32,
    headers: Vec<Vec<u8>>,
    out: Vec<u8>,
}

// SAFETY: a converter may be used from any thread, one at a time.
unsafe impl Send for Encoder {}

impl Encoder {
    pub fn new(profile: Profile, settings: &Settings) -> Result<Self, Error> {
        let rate = f64::from(settings.sample_rate);
        let channels = u32::from(settings.channels);
        if !matches!(channels, 1 | 2) {
            return error("AAC: takes 1 or 2 channels");
        }
        let format = match profile {
            Profile::Lc => b"aac ",
            Profile::He => b"aach",
            Profile::HeV2 => b"aacp",
        };
        let mut to = Description {
            rate,
            format: code(format),
            channels,
            ..Default::default()
        };
        let mut size = size_of::<Description>() as u32;
        // SAFETY: `fmti` fills in a description of this size.
        let status = unsafe {
            AudioFormatGetProperty(code(b"fmti"), 0, null(), &mut size, (&raw mut to).cast())
        };
        if status != 0 {
            return error(format!("AAC: macOS does not know this format ({status})"));
        }
        let converter = Converter::new(&Description::pcm(rate, channels), &to)?;
        let mode = match settings.mode {
            Mode::Cbr => 0,
            Mode::Abr => 1,
            Mode::Vbr => 2,
        };
        // Not every profile has all of these; the bitrate decides.
        converter.set(b"acbf", mode);
        converter.set(b"cdqu", 0x7f);
        let bitrate = settings.bitrate_kbps * 1000;
        if converter.set(b"brat", bitrate) != 0 || converter.get(b"brat") != [bitrate] {
            return error(format!(
                "AAC: {} kbps does not fit {} Hz with {channels} channels",
                settings.bitrate_kbps, settings.sample_rate
            ));
        }
        let mut cookie = [0u8; 256];
        let mut size = cookie.len() as u32;
        // SAFETY: `size` is the size of `cookie`.
        let status = unsafe {
            AudioConverterGetProperty(
                converter.0,
                code(b"cmgc"),
                &mut size,
                cookie.as_mut_ptr().cast(),
            )
        };
        let config = cookie.get(..size as usize).and_then(specific_config);
        let Some(config) = config.filter(|_| status == 0) else {
            return error("AAC: the encoder has no configuration");
        };
        let [largest] = converter.get(b"xops");
        let [delay, _] = converter.get(b"prim");
        Ok(Self {
            headers: vec![config.to_vec()],
            pcm: Box::new(Pcm {
                channels: channels as usize,
                ..Pcm::default()
            }),
            samples: to.frames_per_packet,
            delay,
            out: vec![0; largest.max(8192) as usize],
            converter,
        })
    }

    /// Apple Lossless with 16 or 24 bits. Its header is what MP4 files call `alac`.
    pub fn lossless(settings: &Settings, bits: u32) -> Result<Self, Error> {
        let (rate, channels) = (f64::from(settings.sample_rate), u32::from(settings.channels));
        if !matches!(channels, 1 | 2) || !matches!(bits, 16 | 24) {
            return error("ALAC: takes 1 or 2 channels with 16 or 24 bits");
        }
        let to = Description {
            rate,
            format: code(b"alac"),
            flags: if bits == 16 { 1 } else { 3 },
            frames_per_packet: 4096,
            channels,
            ..Default::default()
        };
        let converter = Converter::new(&Description::pcm(rate, channels), &to)?;
        let mut cookie = [0u8; 256];
        let mut size = cookie.len() as u32;
        // SAFETY: `size` is the size of `cookie`.
        let status = unsafe { AudioConverterGetProperty(converter.0, code(b"cmgc"), &mut size, cookie.as_mut_ptr().cast()) };
        // Older systems put it into atoms; what counts are the 24 bytes that start with the size of a packet.
        let size = size as usize;
        let at = (0..size.saturating_sub(23)).find(|i| cookie[*i..].starts_with(&[0, 0, 0x10, 0]));
        let Some(header) = at.filter(|_| status == 0).and_then(|i| cookie.get(i..i + 24)) else {
            return error("ALAC: the encoder has no configuration");
        };
        let [largest] = converter.get(b"xops");
        Ok(Self {
            headers: vec![header.to_vec()],
            pcm: Box::new(Pcm { channels: channels as usize, ..Pcm::default() }),
            samples: to.frames_per_packet,
            delay: 0,
            out: vec![0; largest.max(40_000) as usize],
            converter,
        })
    }

    fn pull(&mut self, sink: Sink<'_>) -> Result<(), Error> {
        loop {
            let mut packets = 1;
            let mut description = PacketDescription::default();
            let mut buffers = Buffers {
                count: 1,
                padding: 0,
                channels: self.pcm.channels as u32,
                size: self.out.len() as u32,
                data: self.out.as_mut_ptr().cast(),
            };
            // SAFETY: room for one packet in `out`, whose size is given, and
            // `pcm` stays in its box while the converter lives.
            let status = unsafe {
                AudioConverterFillComplexBuffer(
                    self.converter.0,
                    give_pcm,
                    (&raw mut *self.pcm).cast(),
                    &mut packets,
                    &mut buffers,
                    &mut description,
                )
            };
            if status != 0 && status != LATER {
                return error(format!("AAC: encoding failed ({status})"));
            }
            if packets > 0
                && let Some(data) = self.out.get(..buffers.size as usize)
            {
                sink(Packet {
                    data,
                    samples: self.samples,
                });
            }
            if packets == 0 || status == LATER {
                return Ok(());
            }
        }
    }
}

impl codec::Encoder for Encoder {
    /// The AudioSpecificConfig, which RTMP and MP4 need.
    fn headers(&self) -> &[Vec<u8>] {
        &self.headers
    }

    fn delay(&self) -> u32 {
        self.delay
    }

    fn encode(&mut self, pcm: &[f32], sink: Sink<'_>) -> Result<(), Error> {
        self.pcm.waiting.extend(pcm);
        self.pull(sink)
    }

    fn finish(&mut self, sink: Sink<'_>) -> Result<(), Error> {
        self.pcm.ended = true;
        self.pull(sink)
    }
}

/// Filled by the parser, emptied by the converter.
#[derive(Default)]
struct Parsed {
    packets: VecDeque<Vec<u8>>,
    current: Vec<u8>,
    description: PacketDescription,
    format: Option<Description>,
    cookie: Vec<u8>,
}

extern "C" fn on_property(user: *mut c_void, stream: Handle, id: u32, _: *mut u32) {
    if id != code(b"redy") {
        return;
    }
    // SAFETY: `user` is the `Parsed` that `Decoder::decode` does not touch
    // while it parses.
    let parsed = unsafe { &mut *user.cast::<Parsed>() };
    let property = |id: &[u8; 4]| -> Vec<u8> {
        let mut size = 0;
        // SAFETY: first the size is asked for, and then as much is read.
        unsafe {
            if AudioFileStreamGetPropertyInfo(stream, code(id), &mut size, null_mut()) != 0 {
                return Vec::new();
            }
            let mut data = vec![0u8; size as usize];
            if AudioFileStreamGetProperty(stream, code(id), &mut size, data.as_mut_ptr().cast())
                != 0
            {
                return Vec::new();
            }
            data.truncate(size as usize);
            data
        }
    };
    // The best format comes first: AAC+ v2 before AAC+ before its core.
    let list = property(b"flst");
    if list.len() >= size_of::<Description>() {
        // SAFETY: long enough, and any bits make a valid `Description`.
        parsed.format = Some(unsafe { list.as_ptr().cast::<Description>().read_unaligned() });
    }
    parsed.cookie = property(b"mgic");
}

extern "C" fn on_packets(
    user: *mut c_void,
    _: u32,
    count: u32,
    data: *const c_void,
    descriptions: *mut PacketDescription,
) {
    if descriptions.is_null() {
        return;
    }
    // SAFETY: as above; `count` descriptions, which point into `data`.
    unsafe {
        let parsed = &mut *user.cast::<Parsed>();
        for d in std::slice::from_raw_parts(descriptions, count as usize) {
            let start = data.cast::<u8>().add(d.offset as usize);
            let packet = std::slice::from_raw_parts(start, d.size as usize);
            parsed.packets.push_back(packet.to_vec());
        }
    }
}

extern "C" fn give_packet(
    _: Handle,
    packets: *mut u32,
    buffers: *mut Buffers,
    descriptions: *mut *mut PacketDescription,
    user: *mut c_void,
) -> i32 {
    // SAFETY: as in `give_pcm`, with the `Parsed` of the decoder.
    let (packets, buffers, parsed) =
        unsafe { (&mut *packets, &mut *buffers, &mut *user.cast::<Parsed>()) };
    let Some(packet) = parsed.packets.pop_front() else {
        *packets = 0;
        buffers.size = 0;
        return LATER;
    };
    parsed.current = packet;
    *packets = 1;
    buffers.size = parsed.current.len() as u32;
    buffers.data = parsed.current.as_mut_ptr().cast();
    parsed.description = PacketDescription {
        offset: 0,
        frames: 0,
        size: buffers.size,
    };
    if !descriptions.is_null() {
        // SAFETY: a valid place for the pointer; the description is in the box.
        unsafe { *descriptions = &raw mut parsed.description };
    }
    0
}

/// Takes ADTS in pieces of any size.
pub struct Decoder {
    stream: Handle,
    parsed: Box<Parsed>,
    converter: Option<Converter>,
    info: Option<Info>,
}

// SAFETY: parser and converter may be used from any thread, one at a time.
unsafe impl Send for Decoder {}

impl Decoder {
    pub fn new() -> Result<Self, Error> {
        let mut parsed = Box::<Parsed>::default();
        let mut stream = null_mut();
        // SAFETY: `parsed` stays in its box while the stream is open.
        let status = unsafe {
            AudioFileStreamOpen(
                (&raw mut *parsed).cast(),
                on_property,
                on_packets,
                code(b"adts"),
                &mut stream,
            )
        };
        if status != 0 {
            return error(format!("AAC: the parser did not start ({status})"));
        }
        Ok(Self {
            stream,
            parsed,
            converter: None,
            info: None,
        })
    }

    fn start(&mut self) -> Result<(), Error> {
        let Some(from) = self.parsed.format else {
            return Ok(());
        };
        let converter = Converter::new(&from, &Description::pcm(from.rate, from.channels))?;
        let cookie = &self.parsed.cookie;
        if !cookie.is_empty() {
            // SAFETY: pointer and size of `cookie`.
            unsafe {
                AudioConverterSetProperty(
                    converter.0,
                    code(b"dmgc"),
                    cookie.len() as u32,
                    cookie.as_ptr().cast(),
                )
            };
        }
        self.info = Some(Info {
            sample_rate: from.rate as u32,
            channels: from.channels as u16,
        });
        self.converter = Some(converter);
        Ok(())
    }
}

impl codec::Decoder for Decoder {
    fn decode(&mut self, data: &[u8], out: &mut Vec<f32>) -> Result<(), Error> {
        // SAFETY: pointer and size of `data`.
        let status = unsafe {
            AudioFileStreamParseBytes(self.stream, data.len() as u32, data.as_ptr().cast(), 0)
        };
        if status != 0 {
            return error(format!("AAC: this is not an ADTS stream ({status})"));
        }
        if self.converter.is_none() {
            self.start()?;
        }
        let (Some(converter), Some(info)) = (&self.converter, self.info) else {
            return Ok(());
        };
        let channels = usize::from(info.channels);
        loop {
            const SAMPLES: usize = 2048;
            let start = out.len();
            out.resize(start + SAMPLES * channels, 0.0);
            let mut samples = SAMPLES as u32;
            let mut buffers = Buffers {
                count: 1,
                padding: 0,
                channels: info.channels.into(),
                size: 4 * (SAMPLES * channels) as u32,
                data: out[start..].as_mut_ptr().cast(),
            };
            // SAFETY: room for `samples` in `out`, and `parsed` is in its box.
            let status = unsafe {
                AudioConverterFillComplexBuffer(
                    converter.0,
                    give_packet,
                    (&raw mut *self.parsed).cast(),
                    &mut samples,
                    &mut buffers,
                    null_mut(),
                )
            };
            out.truncate(start + (samples as usize).min(SAMPLES) * channels);
            if status == LATER || (status == 0 && samples == 0) {
                return Ok(());
            }
            if status != 0 {
                return error(format!("AAC: a frame is damaged ({status})"));
            }
        }
    }

    fn info(&self) -> Option<Info> {
        self.info
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: made by `AudioFileStreamOpen` and closed once.
        unsafe { AudioFileStreamClose(self.stream) };
    }
}
