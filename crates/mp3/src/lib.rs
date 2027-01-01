// SPDX-License-Identifier: GPL-3.0-or-later
//! MP3 driver. The encoder core is LAME, the best one there is for MP3, and the
//! decoder core is mpg123, which works in floating point throughout.
#![allow(unsafe_code)]

mod frame;
mod sys;

pub use frame::{Header, Splitter};

use std::ffi::{c_int, c_long};

use codec::{Error, Info, Mode, Packet, Settings, Sink, error};

pub struct Encoder {
    lame: sys::Handle,
    channels: usize,
    delay: u32,
    sides: [Vec<f32>; 2],
    out: Vec<u8>,
    splitter: Splitter,
}

// SAFETY: LAME keeps all state in the handle, which only this value has.
unsafe impl Send for Encoder {}

impl Encoder {
    /// For VBR, `quality` is 0 (small) to 10 (best).
    pub fn new(settings: &Settings) -> Result<Self, Error> {
        Self::open(settings, false)
    }

    /// Starts with a frame that tells players the exact length. It is complete
    /// only at the end: see `first_again`.
    pub fn for_file(settings: &Settings) -> Result<Self, Error> {
        Self::open(settings, true)
    }

    fn open(settings: &Settings, file: bool) -> Result<Self, Error> {
        if !matches!(settings.channels, 1 | 2) {
            return error("MP3: takes 1 or 2 channels");
        }
        // SAFETY: takes nothing; null is checked next.
        let lame = unsafe { sys::lame_init() };
        if lame.is_null() {
            return error("MP3: LAME did not start");
        }
        let mut encoder = Self {
            lame,
            channels: settings.channels.into(),
            delay: 0,
            sides: Default::default(),
            out: Vec::new(),
            splitter: Splitter::default(),
        };
        let rate = settings.sample_rate as c_int;
        let kbps = settings.bitrate_kbps as c_int;
        // SAFETY: the handle is valid, and these only store numbers in it.
        let good = unsafe {
            sys::lame_set_write_id3tag_automatic(lame, 0);
            let mut results = vec![
                sys::lame_set_in_samplerate(lame, rate),
                sys::lame_set_out_samplerate(lame, rate),
                sys::lame_set_num_channels(lame, settings.channels.into()),
                // 1: joint stereo, 3: mono.
                sys::lame_set_mode(lame, if settings.channels == 1 { 3 } else { 1 }),
                // An "Info" frame is for files. In a stream it is a frame of silence.
                sys::lame_set_bWriteVbrTag(lame, c_int::from(file)),
                // The most careful one that has a use; 0 is only slower.
                sys::lame_set_quality(lame, 2),
            ];
            match settings.mode {
                Mode::Cbr => {
                    results.push(sys::lame_set_VBR(lame, 0));
                    results.push(sys::lame_set_brate(lame, kbps));
                }
                Mode::Abr => {
                    results.push(sys::lame_set_VBR(lame, 3));
                    results.push(sys::lame_set_VBR_mean_bitrate_kbps(lame, kbps));
                }
                Mode::Vbr => {
                    let quality = 9.0 - f32::from(settings.quality.min(10)) * 0.9;
                    results.push(sys::lame_set_VBR(lame, 4));
                    results.push(sys::lame_set_VBR_quality(lame, quality));
                }
            }
            results.push(sys::lame_init_params(lame));
            encoder.delay = sys::lame_get_encoder_delay(lame) as u32;
            results.iter().all(|r| *r >= 0)
        };
        if !good {
            return error("MP3: LAME does not take these settings");
        }
        Ok(encoder)
    }

    fn send(&mut self, bytes: c_int, sink: Sink<'_>) -> Result<(), Error> {
        let Some(data) = usize::try_from(bytes).ok().and_then(|n| self.out.get(..n)) else {
            return error(format!("MP3: LAME failed ({bytes})"));
        };
        self.splitter.push(data, |header, data| {
            sink(Packet {
                data,
                samples: header.samples,
            });
        });
        Ok(())
    }
}

impl codec::Encoder for Encoder {
    fn headers(&self) -> &[Vec<u8>] {
        &[]
    }

    fn delay(&self) -> u32 {
        self.delay
    }

    fn first_again(&mut self) -> Option<Vec<u8>> {
        let mut frame = vec![0; 2880];
        // SAFETY: the handle is valid and `frame` has its length.
        let size = unsafe { sys::lame_get_lametag_frame(self.lame, frame.as_mut_ptr(), frame.len()) };
        (1..=frame.len()).contains(&size).then(|| {
            frame.truncate(size);
            frame
        })
    }

    fn encode(&mut self, pcm: &[f32], sink: Sink<'_>) -> Result<(), Error> {
        for block in pcm.chunks(self.channels * 4608) {
            for (c, side) in self.sides.iter_mut().enumerate() {
                side.clear();
                side.extend(block.iter().skip(c % self.channels).step_by(self.channels));
            }
            let [left, right] = &self.sides;
            let samples = left.len().min(right.len());
            // The size that lame.h asks for, and room for held frames.
            self.out.resize(samples * 5 / 4 + 16_384, 0);
            // SAFETY: both sides have `samples` values and `out` has its length.
            let bytes = unsafe {
                sys::lame_encode_buffer_ieee_float(
                    self.lame,
                    left.as_ptr(),
                    right.as_ptr(),
                    samples as c_int,
                    self.out.as_mut_ptr(),
                    self.out.len() as c_int,
                )
            };
            self.send(bytes, sink)?;
        }
        Ok(())
    }

    fn finish(&mut self, sink: Sink<'_>) -> Result<(), Error> {
        self.out.resize(16_384, 0);
        // SAFETY: `out` has its length.
        let bytes = unsafe {
            sys::lame_encode_flush(self.lame, self.out.as_mut_ptr(), self.out.len() as c_int)
        };
        self.send(bytes, sink)
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: made by `lame_init` and closed once.
        unsafe { sys::lame_close(self.lame) };
    }
}

/// Takes pieces of any size.
pub struct Decoder {
    mpg: sys::Handle,
    info: Option<Info>,
    splitter: Splitter,
}

// SAFETY: as for the encoder.
unsafe impl Send for Decoder {}

impl Decoder {
    pub fn new() -> Result<Self, Error> {
        let mut problem = 0;
        // SAFETY: null asks for the best decoder of this processor.
        let mpg = unsafe { sys::mpg123_new(std::ptr::null(), &mut problem) };
        if mpg.is_null() {
            return error(format!("MP3: the decoder did not start ({problem})"));
        }
        let decoder = Self {
            mpg,
            info: None,
            splitter: Splitter::default(),
        };
        const ADD_FLAGS: c_int = 2;
        const QUIET: c_long = 0x20;
        const FORCE_FLOAT: c_long = 0x400;
        // SAFETY: the handle is valid.
        let result = unsafe {
            sys::mpg123_param2(mpg, ADD_FLAGS, QUIET | FORCE_FLOAT, 0.0)
                | sys::mpg123_open_feed(mpg)
        };
        if result != 0 {
            return error("MP3: the decoder does not take its settings");
        }
        Ok(decoder)
    }
}

impl codec::Decoder for Decoder {
    fn decode(&mut self, data: &[u8], out: &mut Vec<f32>) -> Result<(), Error> {
        let (mpg, info) = (self.mpg, &mut self.info);
        self.splitter.push(data, |header, frame| {
            *info = Some(Info {
                sample_rate: header.sample_rate,
                channels: header.channels,
            });
            let mut size = frame.len();
            loop {
                let mut pcm = [0f32; 1152 * 2];
                let mut done = 0;
                // SAFETY: `frame` has `size` bytes, and `pcm` has the room given.
                let result = unsafe {
                    sys::mpg123_decode(
                        mpg,
                        frame.as_ptr(),
                        size,
                        pcm.as_mut_ptr().cast(),
                        size_of_val(&pcm),
                        &mut done,
                    )
                };
                size = 0;
                out.extend(&pcm[..done / 4]);
                const NEW_FORMAT: c_int = -11;
                // Otherwise it wants more, or the frame is damaged. The next can be good.
                if result != NEW_FORMAT && (result != 0 || done == 0) {
                    break;
                }
            }
        });
        Ok(())
    }

    fn info(&self) -> Option<Info> {
        self.info
    }

    /// Of the filters in every MP3 decoder. What the encoder added is not known.
    fn delay(&self) -> u32 {
        529
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: made by `mpg123_new` and deleted once.
        unsafe { sys::mpg123_delete(self.mpg) };
    }
}
