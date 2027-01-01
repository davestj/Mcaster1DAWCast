// SPDX-License-Identifier: GPL-3.0-or-later
//! Vorbis driver over libvorbis, the reference codec.
#![allow(unsafe_code)]

mod sys;

use std::ffi::{CString, c_int, c_long};

use codec::{Error, Info, Mode, Packet, Settings, Sink, error};
use sys::{OggPacket, Opaque};

/// The four structures point at each other, so they stay in one place.
struct State {
    info: Box<Opaque>,
    comment: Box<Opaque>,
    dsp: Box<Opaque>,
    block: Box<Opaque>,
    /// `dsp` and `block` are in use.
    running: bool,
}

impl State {
    fn new() -> Self {
        let mut state = Self {
            info: Opaque::new(),
            comment: Opaque::new(),
            dsp: Opaque::new(),
            block: Opaque::new(),
            running: false,
        };
        // SAFETY: both have room for the structure that is set up in them.
        unsafe {
            sys::vorbis_info_init(&mut *state.info);
            sys::vorbis_comment_init(&mut *state.comment);
        }
        state
    }
}

impl Drop for State {
    fn drop(&mut self) {
        // SAFETY: only what was set up is cleared, once, in the documented order.
        unsafe {
            if self.running {
                sys::vorbis_block_clear(&mut *self.block);
                sys::vorbis_dsp_clear(&mut *self.dsp);
            }
            sys::vorbis_comment_clear(&mut *self.comment);
            sys::vorbis_info_clear(&mut *self.info);
        }
    }
}

/// # Safety
/// `packet` must have been filled by the library just before.
unsafe fn bytes(packet: &OggPacket) -> &[u8] {
    if packet.packet.is_null() || packet.bytes <= 0 {
        return &[];
    }
    // SAFETY: the caller vouches for pointer and size.
    unsafe { std::slice::from_raw_parts(packet.packet, packet.bytes as usize) }
}

pub struct Encoder {
    state: State,
    channels: usize,
    headers: Vec<Vec<u8>>,
    granule: i64,
}

// SAFETY: libvorbis keeps all state in the structures, which only this value has.
unsafe impl Send for Encoder {}

impl Encoder {
    /// For VBR, `quality` is 0 to 10.
    pub fn new(settings: &Settings, tags: &[(String, String)]) -> Result<Self, Error> {
        if !matches!(settings.channels, 1 | 2) {
            return error("Vorbis: takes 1 or 2 channels");
        }
        let mut state = State::new();
        let channels = c_long::from(settings.channels);
        let rate = settings.sample_rate as c_long;
        let bitrate = settings.bitrate_kbps as c_long * 1000;
        // SAFETY: `info` was set up by `State::new`.
        let result = unsafe {
            let info = &mut *state.info;
            match settings.mode {
                Mode::Vbr => {
                    let quality = f32::from(settings.quality.min(10)) / 10.0;
                    sys::vorbis_encode_init_vbr(info, channels, rate, quality)
                }
                Mode::Abr => sys::vorbis_encode_init(info, channels, rate, -1, bitrate, -1),
                Mode::Cbr => {
                    sys::vorbis_encode_init(info, channels, rate, bitrate, bitrate, bitrate)
                }
            }
        };
        if result != 0 {
            return error(format!(
                "Vorbis: {} kbps does not fit {} Hz with {} channels",
                settings.bitrate_kbps, settings.sample_rate, settings.channels
            ));
        }
        for (name, value) in tags {
            if let (Ok(name), Ok(value)) =
                (CString::new(name.as_str()), CString::new(value.as_str()))
            {
                // SAFETY: both end with a zero, and the library copies them.
                unsafe {
                    sys::vorbis_comment_add_tag(&mut *state.comment, name.as_ptr(), value.as_ptr());
                }
            }
        }
        let mut packets = [OggPacket::empty(), OggPacket::empty(), OggPacket::empty()];
        let [a, b, c] = &mut packets;
        // SAFETY: `info` is ready, and the others are set up here in the
        // documented order.
        let result = unsafe {
            let started = sys::vorbis_analysis_init(&mut *state.dsp, &mut *state.info);
            sys::vorbis_block_init(&mut *state.dsp, &mut *state.block);
            state.running = true;
            started | sys::vorbis_analysis_headerout(&mut *state.dsp, &mut *state.comment, a, b, c)
        };
        if result != 0 {
            return error(format!("Vorbis: the encoder did not start ({result})"));
        }
        // SAFETY: the call above filled all three.
        let headers = packets
            .iter()
            .map(|p| unsafe { bytes(p) }.to_vec())
            .collect();
        Ok(Self {
            state,
            channels: settings.channels.into(),
            headers,
            granule: 0,
        })
    }

    fn send(&mut self, sink: Sink<'_>) {
        let state = &mut self.state;
        let mut packet = OggPacket::empty();
        // SAFETY: the encoder loop of the documentation. A packet is copied by
        // `sink` before the next call can change it.
        unsafe {
            while sys::vorbis_analysis_blockout(&mut *state.dsp, &mut *state.block) == 1 {
                sys::vorbis_analysis(&mut *state.block, std::ptr::null_mut());
                sys::vorbis_bitrate_addblock(&mut *state.block);
                while sys::vorbis_bitrate_flushpacket(&mut *state.dsp, &mut packet) == 1 {
                    let samples = (packet.granulepos - self.granule).max(0) as u32;
                    self.granule = self.granule.max(packet.granulepos);
                    sink(Packet {
                        data: bytes(&packet),
                        samples,
                    });
                }
            }
        }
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
        for part in pcm.chunks(1024 * self.channels) {
            let samples = part.len() / self.channels;
            // No samples would mean the end.
            if samples == 0 {
                continue;
            }
            // SAFETY: the library gives one buffer for each channel with room for
            // `samples` values.
            unsafe {
                let buffers = sys::vorbis_analysis_buffer(&mut *self.state.dsp, samples as c_int);
                for c in 0..self.channels {
                    let buffer = std::slice::from_raw_parts_mut(*buffers.add(c), samples);
                    let channel = part.iter().skip(c).step_by(self.channels);
                    for (to, from) in buffer.iter_mut().zip(channel) {
                        *to = *from;
                    }
                }
                sys::vorbis_analysis_wrote(&mut *self.state.dsp, samples as c_int);
            }
            self.send(sink);
        }
        Ok(())
    }

    fn finish(&mut self, sink: Sink<'_>) -> Result<(), Error> {
        // SAFETY: 0 marks the end.
        unsafe { sys::vorbis_analysis_wrote(&mut *self.state.dsp, 0) };
        self.send(sink);
        Ok(())
    }
}

pub struct Decoder {
    state: State,
    headers: u8,
    info: Option<Info>,
}

// SAFETY: as for the encoder.
unsafe impl Send for Decoder {}

impl Default for Decoder {
    fn default() -> Self {
        Self {
            state: State::new(),
            headers: 0,
            info: None,
        }
    }
}

impl codec::Decoder for Decoder {
    fn decode(&mut self, data: &[u8], out: &mut Vec<f32>) -> Result<(), Error> {
        let state = &mut self.state;
        let mut packet = OggPacket::empty();
        // The library reads it only, although the type says otherwise.
        packet.packet = data.as_ptr().cast_mut();
        packet.bytes = data.len() as c_long;
        packet.b_o_s = (self.headers == 0).into();
        packet.packetno = self.headers.into();
        if self.headers < 3 {
            // SAFETY: both structures are set up, and `packet` describes `data`.
            let result = unsafe {
                sys::vorbis_synthesis_headerin(&mut *state.info, &mut *state.comment, &mut packet)
            };
            if result != 0 {
                return error(format!("Vorbis: bad header ({result})"));
            }
            if self.headers == 0
                && let Some(&[channels, a, b, c, d]) =
                    data.get(11..16).and_then(|h| <&[u8; 5]>::try_from(h).ok())
            {
                self.info = Some(Info {
                    sample_rate: u32::from_le_bytes([a, b, c, d]),
                    channels: channels.into(),
                });
            }
            self.headers += 1;
            if self.headers == 3 {
                // SAFETY: all three headers were good, so `info` is complete.
                unsafe {
                    if sys::vorbis_synthesis_init(&mut *state.dsp, &mut *state.info) != 0 {
                        self.headers = 0;
                        return error("Vorbis: the decoder did not start");
                    }
                    sys::vorbis_block_init(&mut *state.dsp, &mut *state.block);
                    state.running = true;
                }
            }
            return Ok(());
        }
        let channels = self.info.map_or(0, |i| usize::from(i.channels));
        // SAFETY: the decoder loop of the documentation. `pcm` holds one buffer
        // with `samples` values for each channel until `read` is called.
        unsafe {
            if sys::vorbis_synthesis(&mut *state.block, &mut packet) != 0 {
                return error("Vorbis: a packet is damaged");
            }
            sys::vorbis_synthesis_blockin(&mut *state.dsp, &mut *state.block);
            loop {
                let mut pcm = std::ptr::null_mut();
                let samples = sys::vorbis_synthesis_pcmout(&mut *state.dsp, &mut pcm);
                if samples <= 0 {
                    return Ok(());
                }
                for i in 0..samples as usize {
                    for c in 0..channels {
                        out.push(*(*pcm.add(c)).add(i));
                    }
                }
                sys::vorbis_synthesis_read(&mut *state.dsp, samples);
            }
        }
    }

    fn info(&self) -> Option<Info> {
        self.info
    }
}
