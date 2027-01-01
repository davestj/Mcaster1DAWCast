// SPDX-License-Identifier: GPL-3.0-or-later
// With an additional permission for fdk-aac: see LICENSE-EXCEPTION.md.
//! The encoder and decoder of fdk-aac, for Windows and Linux. It is not part of
//! the program: it is loaded from a file of its own when AAC is first used, and
//! without that file everything else still works.
#![allow(unsafe_code)]

use std::ffi::{c_int, c_short, c_uchar, c_uint, c_void};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::OnceLock;

use codec::{Error, Info, Packet, Settings, Sink, error};
use libloading::Library;

use crate::Profile;

type Handle = *mut c_void;

#[repr(C)]
struct EncoderInfo {
    most_bytes: c_uint,
    most_ancillary: c_uint,
    fill: c_uint,
    channels: c_uint,
    frame: c_uint,
    delay: c_uint,
    core_delay: c_uint,
    config: [c_uchar; 64],
    config_size: c_uint,
}

#[repr(C)]
struct Buffers {
    count: c_int,
    data: *mut *mut c_void,
    kinds: *mut c_int,
    sizes: *mut c_int,
    element_sizes: *mut c_int,
}

#[repr(C)]
struct InArgs {
    samples: c_int,
    ancillary: c_int,
}

#[repr(C)]
#[derive(Default)]
struct OutArgs {
    bytes: c_int,
    samples: c_int,
    ancillary: c_int,
    reservoir: c_int,
}

/// Only the start of the `CStreamInfo` that the library returns.
#[repr(C)]
struct StreamInfo {
    sample_rate: c_int,
    frame: c_int,
    channels: c_int,
}

struct Api {
    enc_open: unsafe extern "C" fn(*mut Handle, c_uint, c_uint) -> c_int,
    enc_close: unsafe extern "C" fn(*mut Handle) -> c_int,
    enc_set: unsafe extern "C" fn(Handle, c_int, c_uint) -> c_int,
    enc_get: unsafe extern "C" fn(Handle, c_int) -> c_uint,
    enc_info: unsafe extern "C" fn(Handle, *mut EncoderInfo) -> c_int,
    enc_encode: unsafe extern "C" fn(
        Handle,
        *const Buffers,
        *const Buffers,
        *const InArgs,
        *mut OutArgs,
    ) -> c_int,
    dec_open: unsafe extern "C" fn(c_int, c_uint) -> Handle,
    dec_close: unsafe extern "C" fn(Handle),
    dec_fill: unsafe extern "C" fn(Handle, *mut *mut c_uchar, *const c_uint, *mut c_uint) -> c_int,
    dec_frame: unsafe extern "C" fn(Handle, *mut c_short, c_int, c_uint) -> c_int,
    dec_info: unsafe extern "C" fn(Handle) -> *const StreamInfo,
    /// Must stay loaded while the functions are used.
    _library: Library,
}

const NAMES: &[&str] = if cfg!(windows) {
    // From vcpkg, and from MinGW.
    &["fdk-aac.dll", "libfdk-aac-2.dll"]
} else if cfg!(target_os = "macos") {
    &["libfdk-aac.2.dylib"]
} else {
    &["libfdk-aac.so.2"]
};

/// Full paths only. By name alone, Windows would also look in folders where
/// anybody can put a file.
fn places() -> Vec<PathBuf> {
    let mut places: Vec<PathBuf> = std::env::var_os("MC1ENC_FDK_AAC")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .into_iter()
        .collect();
    if let Ok(program) = std::env::current_exe()
        && let Some(folder) = program.parent()
    {
        places.extend(NAMES.iter().map(|name| folder.join(name)));
    }
    if cfg!(target_os = "linux") {
        // The package of the system, found by the loader.
        places.extend(NAMES.iter().map(PathBuf::from));
    }
    places
}

fn load() -> Result<Api, Error> {
    let mut problem = format!("AAC: {} is not in the folder of the program", NAMES[0]);
    for path in places() {
        if path.is_absolute() && !path.exists() {
            continue;
        }
        // SAFETY: a codec library, which does nothing when it is loaded.
        let library = match unsafe { Library::new(&path) } {
            Ok(library) => library,
            Err(e) => {
                problem = format!("AAC: {} cannot be loaded: {e}", path.display());
                continue;
            }
        };
        macro_rules! get {
            ($name:literal) => {
                // SAFETY: the types of the fields are those of the 2.0 headers.
                match unsafe { library.get(concat!($name, "\0").as_bytes()) } {
                    Ok(symbol) => *symbol,
                    Err(_) => return error(concat!("AAC: the library has no ", $name)),
                }
            };
        }
        return Ok(Api {
            enc_open: get!("aacEncOpen"),
            enc_close: get!("aacEncClose"),
            enc_set: get!("aacEncoder_SetParam"),
            enc_get: get!("aacEncoder_GetParam"),
            enc_info: get!("aacEncInfo"),
            enc_encode: get!("aacEncEncode"),
            dec_open: get!("aacDecoder_Open"),
            dec_close: get!("aacDecoder_Close"),
            dec_fill: get!("aacDecoder_Fill"),
            dec_frame: get!("aacDecoder_DecodeFrame"),
            dec_info: get!("aacDecoder_GetStreamInfo"),
            _library: library,
        });
    }
    error(problem)
}

fn api() -> Result<&'static Api, Error> {
    static API: OnceLock<Result<Api, Error>> = OnceLock::new();
    API.get_or_init(load).as_ref().map_err(Clone::clone)
}

pub struct Encoder {
    api: &'static Api,
    handle: Handle,
    channels: usize,
    /// Samples per channel in one packet.
    frame: usize,
    delay: u32,
    headers: Vec<Vec<u8>>,
    waiting: Vec<c_short>,
    out: Vec<u8>,
}

// SAFETY: the library keeps all state in the handle, which only this value has.
unsafe impl Send for Encoder {}

impl Encoder {
    /// Always a constant bitrate: the other modes of the library cannot be given
    /// a bitrate.
    pub fn new(profile: Profile, settings: &Settings) -> Result<Self, Error> {
        let api = api()?;
        if !matches!(settings.channels, 1 | 2) {
            return error("AAC: takes 1 or 2 channels");
        }
        let mut handle = null_mut();
        // SAFETY: a valid place for the handle. 0 modules means all.
        let status = unsafe { (api.enc_open)(&mut handle, 0, settings.channels.into()) };
        if status != 0 || handle.is_null() {
            return error(format!("AAC: the encoder did not start ({status:#x})"));
        }
        let mut encoder = Self {
            api,
            handle,
            channels: settings.channels.into(),
            frame: 0,
            delay: 0,
            headers: Vec::new(),
            waiting: Vec::new(),
            out: Vec::new(),
        };
        let object = match profile {
            Profile::Lc => 2,
            Profile::He => 5,
            Profile::HeV2 => 29,
        };
        const BITRATE: c_int = 0x0101;
        let bitrate = settings.bitrate_kbps * 1000;
        let refused = || {
            error(format!(
                "AAC: {} kbps does not fit {} Hz with {} channels",
                settings.bitrate_kbps, settings.sample_rate, settings.channels
            ))
        };
        for (parameter, value) in [
            (0x0100, object),
            (0x0103, settings.sample_rate),
            (0x0106, settings.channels.into()),
            // Constant bitrate.
            (0x0102, 0),
            (BITRATE, bitrate),
            // More work for better sound.
            (0x0200, 1),
            // No framing: `Adts` does that.
            (0x0300, 0),
            // Mentions AAC+ after the core, so that old players still work.
            (0x0302, 1),
        ] {
            // SAFETY: the handle is valid.
            if unsafe { (api.enc_set)(handle, parameter, value) } != 0 {
                return refused();
            }
        }
        // SAFETY: no buffers at all means: apply the settings.
        let status = unsafe {
            (api.enc_encode)(
                handle,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                null_mut(),
            )
        };
        // It changes a bitrate that it cannot reach without saying so.
        // SAFETY: the handle is valid.
        if status != 0 || unsafe { (api.enc_get)(handle, BITRATE) } != bitrate {
            return refused();
        }
        let mut info = EncoderInfo {
            most_bytes: 0,
            most_ancillary: 0,
            fill: 0,
            channels: 0,
            frame: 0,
            delay: 0,
            core_delay: 0,
            config: [0; 64],
            config_size: 0,
        };
        // SAFETY: a valid place for the structure.
        let status = unsafe { (api.enc_info)(handle, &mut info) };
        let Some(config) = info
            .config
            .get(..info.config_size as usize)
            .filter(|_| status == 0)
        else {
            return error("AAC: the encoder has no configuration");
        };
        encoder.headers = vec![config.to_vec()];
        encoder.frame = info.frame as usize;
        encoder.delay = info.delay;
        encoder.out = vec![0; (info.most_bytes as usize).max(8192)];
        Ok(encoder)
    }

    /// `false` at the end of the flush. No samples means: flush.
    fn frame(&mut self, pcm: &mut [c_short], sink: Sink<'_>) -> Result<bool, Error> {
        let flush = pcm.is_empty();
        let mut offered = pcm;
        loop {
            let mut from = offered.as_mut_ptr().cast::<c_void>();
            let mut to = self.out.as_mut_ptr().cast::<c_void>();
            let (mut from_kind, mut to_kind) = (0, 3);
            let mut from_size = size_of_val(offered) as c_int;
            let mut to_size = self.out.len() as c_int;
            let (mut from_element, mut to_element) = (2, 1);
            let input = Buffers {
                count: 1,
                data: &mut from,
                kinds: &mut from_kind,
                sizes: &mut from_size,
                element_sizes: &mut from_element,
            };
            let output = Buffers {
                count: 1,
                data: &mut to,
                kinds: &mut to_kind,
                sizes: &mut to_size,
                element_sizes: &mut to_element,
            };
            let samples = if flush { -1 } else { offered.len() as c_int };
            let mut result = OutArgs::default();
            // SAFETY: both descriptions name one buffer with its size, and all of
            // it lives until the call returns.
            let status = unsafe {
                (self.api.enc_encode)(
                    self.handle,
                    &input,
                    &output,
                    &InArgs {
                        samples,
                        ancillary: 0,
                    },
                    &mut result,
                )
            };
            const END: c_int = 0x80;
            if status == END {
                return Ok(false);
            }
            if status != 0 {
                return error(format!("AAC: encoding failed ({status:#x})"));
            }
            if let Some(data) = self.out.get(..result.bytes.max(0) as usize)
                && !data.is_empty()
            {
                sink(Packet {
                    data,
                    samples: self.frame as u32,
                });
            }
            let taken = (result.samples.max(0) as usize).min(offered.len());
            offered = &mut offered[taken..];
            if flush || offered.is_empty() {
                return Ok(true);
            }
            if taken == 0 && result.bytes == 0 {
                return error("AAC: the encoder takes no more sound");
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
        let whole = |s: &f32| (s * 32768.0).round().clamp(-32768.0, 32767.0) as c_short;
        self.waiting.extend(pcm.iter().map(whole));
        let size = self.frame * self.channels;
        let mut waiting = std::mem::take(&mut self.waiting);
        let end = waiting.len() / size * size;
        for part in waiting[..end].chunks_exact_mut(size) {
            self.frame(part, sink)?;
        }
        waiting.drain(..end);
        self.waiting = waiting;
        Ok(())
    }

    fn finish(&mut self, sink: Sink<'_>) -> Result<(), Error> {
        let mut rest = std::mem::take(&mut self.waiting);
        if !rest.is_empty() {
            self.frame(&mut rest, sink)?;
        }
        while self.frame(&mut [], sink)? {}
        Ok(())
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: made by `aacEncOpen` and closed once.
        unsafe { (self.api.enc_close)(&mut self.handle) };
    }
}

/// Takes ADTS in pieces of any size.
pub struct Decoder {
    api: &'static Api,
    handle: Handle,
    info: Option<Info>,
    pcm: Vec<c_short>,
}

// SAFETY: as for the encoder.
unsafe impl Send for Decoder {}

impl Decoder {
    pub fn new() -> Result<Self, Error> {
        let api = api()?;
        const ADTS: c_int = 2;
        // SAFETY: plain numbers; null is checked next.
        let handle = unsafe { (api.dec_open)(ADTS, 1) };
        if handle.is_null() {
            return error("AAC: the decoder did not start");
        }
        // The longest frame, with the most channels that the library gives.
        let pcm = vec![0; 2048 * 8];
        Ok(Self {
            api,
            handle,
            info: None,
            pcm,
        })
    }
}

impl codec::Decoder for Decoder {
    fn decode(&mut self, data: &[u8], out: &mut Vec<f32>) -> Result<(), Error> {
        // Small pieces always fit the buffer of the library.
        for part in data.chunks(1024) {
            let mut start = part.as_ptr().cast_mut();
            let size = part.len() as c_uint;
            let mut left = size;
            // SAFETY: one buffer and its size. The library only reads it.
            let status = unsafe { (self.api.dec_fill)(self.handle, &mut start, &size, &mut left) };
            if status != 0 || left != 0 {
                return error(format!("AAC: the decoder takes no data ({status:#x})"));
            }
            // More frames than that cannot be in one piece, even in a damaged one.
            for _ in 0..1024 {
                // SAFETY: `pcm` has its length.
                let status = unsafe {
                    (self.api.dec_frame)(
                        self.handle,
                        self.pcm.as_mut_ptr(),
                        self.pcm.len() as c_int,
                        0,
                    )
                };
                const MORE: c_int = 0x1002;
                if status == MORE {
                    break;
                }
                // A damaged frame is left out. The next can be good.
                if status != 0 {
                    continue;
                }
                // SAFETY: valid until the next call, and null is checked.
                let Some(info) = (unsafe { (self.api.dec_info)(self.handle).as_ref() }) else {
                    break;
                };
                let samples = (info.frame.max(0) * info.channels.max(0)) as usize;
                let Some(pcm) = self.pcm.get(..samples).filter(|pcm| !pcm.is_empty()) else {
                    continue;
                };
                self.info = Some(Info {
                    sample_rate: info.sample_rate as u32,
                    channels: info.channels as u16,
                });
                out.extend(pcm.iter().map(|s| f32::from(*s) / 32768.0));
            }
        }
        Ok(())
    }

    fn info(&self) -> Option<Info> {
        self.info
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: made by `aacDecoder_Open` and closed once.
        unsafe { (self.api.dec_close)(self.handle) };
    }
}
