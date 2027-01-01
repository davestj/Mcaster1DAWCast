// SPDX-License-Identifier: GPL-3.0-or-later
//! Opus driver over libopus, the reference codec, with the headers of
//! RFC 7845. Always 48 kHz.
#![allow(unsafe_code)]

use std::ffi::{c_int, c_uchar, c_void};

use codec::{Error, Info, Mode, Packet, Settings, Sink, error};

type Handle = *mut c_void;

unsafe extern "C" {
    fn opus_encoder_create(rate: i32, channels: c_int, application: c_int, e: *mut c_int)
    -> Handle;
    fn opus_encoder_ctl(h: Handle, request: c_int, ...) -> c_int;
    fn opus_encode_float(h: Handle, pcm: *const f32, n: c_int, out: *mut c_uchar, max: i32) -> i32;
    fn opus_encoder_destroy(h: Handle);
    fn opus_decoder_create(rate: i32, channels: c_int, e: *mut c_int) -> Handle;
    fn opus_decode_float(
        h: Handle,
        data: *const c_uchar,
        size: i32,
        pcm: *mut f32,
        n: c_int,
        fec: c_int,
    ) -> c_int;
    fn opus_decoder_destroy(h: Handle);
}

const RATE: u32 = 48_000;
/// 20 ms, the best size for music.
const FRAME: usize = 960;
/// 120 ms, the longest packet there is.
const LONGEST: usize = 5760;

pub struct Encoder {
    opus: Handle,
    channels: usize,
    delay: u32,
    headers: Vec<Vec<u8>>,
    waiting: Vec<f32>,
}

// SAFETY: libopus keeps all state in the handle, which only this value has.
unsafe impl Send for Encoder {}

impl Encoder {
    pub fn new(settings: &Settings, tags: &[(String, String)]) -> Result<Self, Error> {
        if settings.sample_rate != RATE || !matches!(settings.channels, 1 | 2) {
            return error("Opus: takes 48000 Hz and 1 or 2 channels");
        }
        let channels = settings.channels;
        let mut problem = 0;
        const AUDIO: c_int = 2049;
        // SAFETY: plain numbers and a valid place for the result.
        let opus =
            unsafe { opus_encoder_create(RATE as i32, channels.into(), AUDIO, &mut problem) };
        if opus.is_null() || problem != 0 {
            return error(format!("Opus: the encoder did not start ({problem})"));
        }
        let mut encoder = Self {
            opus,
            channels: channels.into(),
            delay: 0,
            headers: Vec::new(),
            waiting: Vec::new(),
        };
        let vbr = c_int::from(settings.mode != Mode::Cbr);
        // For "ABR" the bitrate may change only as much as a buffer can take.
        let constrained = c_int::from(settings.mode == Mode::Abr);
        for (request, value) in [
            (4002, settings.bitrate_kbps as c_int * 1000),
            (4006, vbr),
            (4020, constrained),
            // Complexity: the best.
            (4010, 10),
            // Bits of each sample that count.
            (4036, 24),
        ] {
            // SAFETY: these requests take one `opus_int32`.
            let result = unsafe { opus_encoder_ctl(opus, request, value) };
            if result != 0 {
                return error(format!(
                    "Opus: setting {request} = {value} refused ({result})"
                ));
            }
        }
        let mut delay: i32 = 0;
        // SAFETY: OPUS_GET_LOOKAHEAD takes a pointer to one `opus_int32`.
        unsafe { opus_encoder_ctl(opus, 4027, &raw mut delay) };
        encoder.delay = delay as u32;

        let mut head = b"OpusHead\x01".to_vec();
        head.push(channels as u8);
        head.extend((delay as u16).to_le_bytes());
        head.extend(RATE.to_le_bytes());
        head.extend([0, 0, 0]);
        let tags = [b"OpusTags".to_vec(), codec::comments(tags)].concat();
        encoder.headers = vec![head, tags];
        Ok(encoder)
    }

    /// `samples` is how much of the frame is sound.
    fn frame(&self, frame: &[f32], samples: u32, sink: Sink<'_>) -> Result<(), Error> {
        let mut out = [0; 4000];
        debug_assert_eq!(frame.len(), FRAME * self.channels);
        // SAFETY: `frame` has 960 samples per channel and `out` has its length.
        let size = unsafe {
            opus_encode_float(
                self.opus,
                frame.as_ptr(),
                FRAME as c_int,
                out.as_mut_ptr(),
                out.len() as i32,
            )
        };
        match usize::try_from(size).ok().and_then(|n| out.get(..n)) {
            Some(data) => sink(Packet { data, samples }),
            None => return error(format!("Opus: encoding failed ({size})")),
        }
        Ok(())
    }
}

impl codec::Encoder for Encoder {
    fn headers(&self) -> &[Vec<u8>] {
        &self.headers
    }

    fn delay(&self) -> u32 {
        self.delay
    }

    fn encode(&mut self, pcm: &[f32], sink: Sink<'_>) -> Result<(), Error> {
        self.waiting.extend(pcm);
        let size = FRAME * self.channels;
        let whole = self.waiting.len() / size * size;
        for frame in self.waiting[..whole].chunks_exact(size) {
            self.frame(frame, FRAME as u32, sink)?;
        }
        self.waiting.drain(..whole);
        Ok(())
    }

    fn finish(&mut self, sink: Sink<'_>) -> Result<(), Error> {
        // Silence pushes out what the encoder still holds. It is not counted, so
        // a player cuts it off.
        let mut left = self.waiting.len() / self.channels + self.delay as usize;
        let mut rest = std::mem::take(&mut self.waiting);
        rest.resize(left.div_ceil(FRAME) * FRAME * self.channels, 0.0);
        for frame in rest.chunks_exact(FRAME * self.channels) {
            let samples = left.min(FRAME);
            left -= samples;
            self.frame(frame, samples as u32, sink)?;
        }
        Ok(())
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: made by `opus_encoder_create` and destroyed once.
        unsafe { opus_encoder_destroy(self.opus) };
    }
}

pub struct Decoder {
    opus: Handle,
    channels: u16,
    delay: u32,
    gain: f32,
    tags: bool,
}

// SAFETY: as for the encoder.
unsafe impl Send for Decoder {}

impl Decoder {
    /// From the `OpusHead` packet.
    pub fn new(head: &[u8]) -> Result<Self, Error> {
        let (Some(b"OpusHead"), Some(&[version, channels, a, b, _, _, _, _, c, d, family])) = (
            head.get(..8),
            head.get(8..19).and_then(|h| <&[u8; 11]>::try_from(h).ok()),
        ) else {
            return error("Opus: bad header");
        };
        if version >> 4 != 0 || family != 0 || !matches!(channels, 1 | 2) {
            return error("Opus: only mono and stereo are supported");
        }
        let mut problem = 0;
        // SAFETY: plain numbers and a valid place for the result.
        let opus = unsafe { opus_decoder_create(RATE as i32, channels.into(), &mut problem) };
        if opus.is_null() || problem != 0 {
            return error(format!("Opus: the decoder did not start ({problem})"));
        }
        Ok(Self {
            opus,
            channels: channels.into(),
            delay: u16::from_le_bytes([a, b]).into(),
            gain: 10f32.powf(f32::from(i16::from_le_bytes([c, d])) / 256.0 / 20.0),
            tags: false,
        })
    }
}

impl codec::Decoder for Decoder {
    fn decode(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<(), Error> {
        if packet.starts_with(b"OpusHead") {
            return Ok(());
        }
        if !self.tags && packet.starts_with(b"OpusTags") {
            self.tags = true;
            return Ok(());
        }
        let channels = usize::from(self.channels);
        let start = out.len();
        out.resize(start + LONGEST * channels, 0.0);
        // SAFETY: `packet` has its length, and `out` has room for 5760 samples
        // per channel from `start`.
        let samples = unsafe {
            opus_decode_float(
                self.opus,
                packet.as_ptr(),
                packet.len() as i32,
                out[start..].as_mut_ptr(),
                LONGEST as c_int,
                0,
            )
        };
        out.truncate(start + samples.max(0) as usize * channels);
        if samples < 0 {
            return error(format!("Opus: a packet is damaged ({samples})"));
        }
        for s in &mut out[start..] {
            *s *= self.gain;
        }
        Ok(())
    }

    fn info(&self) -> Option<Info> {
        Some(Info {
            sample_rate: RATE,
            channels: self.channels,
        })
    }

    fn delay(&self) -> u32 {
        self.delay
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: made by `opus_decoder_create` and destroyed once.
        unsafe { opus_decoder_destroy(self.opus) };
    }
}
