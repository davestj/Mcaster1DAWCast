// SPDX-License-Identifier: GPL-3.0-or-later
//! The interface of an ASIO driver, as Steinberg's kit describes it (`iasiodrv.h` and `asio.h`, version 2.3.5,
//! used under the GPL version 3), and the ways drivers write samples down.

use std::ffi::{c_char, c_void};

pub const OK: i32 = 0;
/// For questions asked with `asioMessage`.
pub const YES: i32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct BufferInfo {
    pub is_input: i32,
    pub channel: i32,
    /// The driver fills one while the other is worked on.
    pub halves: [*mut c_void; 2],
}

#[repr(C)]
pub struct ChannelInfo {
    pub channel: i32,
    pub is_input: i32,
    pub is_active: i32,
    pub group: i32,
    pub sample: i32,
    pub name: [c_char; 32],
}

/// None of these say which driver calls, so there can only be one.
#[repr(C)]
pub struct Callbacks {
    pub switch: extern "C" fn(half: i32, direct: i32),
    pub rate_changed: extern "C" fn(rate: f64),
    pub message: extern "C" fn(what: i32, value: i32, data: *mut c_void, opt: *mut f64) -> i32,
    pub switch_timed: extern "C" fn(time: *mut c_void, half: i32, direct: i32) -> *mut c_void,
}

/// What `asioMessage` can be about.
pub mod about {
    pub const SUPPORTED: i32 = 1;
    pub const ENGINE_VERSION: i32 = 2;
    pub const RESET: i32 = 3;
    pub const RESYNC: i32 = 5;
    pub const LATENCIES: i32 = 6;
    pub const OVERLOAD: i32 = 15;
}

pub type This = *mut Object;

/// A driver is a COM object: a pointer to its table of functions.
#[repr(C)]
pub struct Object {
    pub table: *const Table,
}

#[repr(C)]
pub struct Table {
    pub query: unsafe extern "system" fn(This, *const c_void, *mut *mut c_void) -> i32,
    pub add_ref: unsafe extern "system" fn(This) -> u32,
    pub release: unsafe extern "system" fn(This) -> u32,
    pub init: unsafe extern "system" fn(This, *mut c_void) -> i32,
    pub driver_name: unsafe extern "system" fn(This, *mut c_char),
    pub driver_version: unsafe extern "system" fn(This) -> i32,
    pub error_message: unsafe extern "system" fn(This, *mut c_char),
    pub start: unsafe extern "system" fn(This) -> i32,
    pub stop: unsafe extern "system" fn(This) -> i32,
    pub channels: unsafe extern "system" fn(This, *mut i32, *mut i32) -> i32,
    pub latencies: unsafe extern "system" fn(This, *mut i32, *mut i32) -> i32,
    pub buffer_size: unsafe extern "system" fn(This, *mut i32, *mut i32, *mut i32, *mut i32) -> i32,
    pub can_rate: unsafe extern "system" fn(This, f64) -> i32,
    pub rate: unsafe extern "system" fn(This, *mut f64) -> i32,
    /// Never called: other programs may be using the device.
    pub set_rate: unsafe extern "system" fn(This, f64) -> i32,
    pub clocks: unsafe extern "system" fn(This, *mut c_void, *mut i32) -> i32,
    pub set_clock: unsafe extern "system" fn(This, i32) -> i32,
    pub position: unsafe extern "system" fn(This, *mut c_void, *mut c_void) -> i32,
    pub channel: unsafe extern "system" fn(This, *mut ChannelInfo) -> i32,
    pub create: unsafe extern "system" fn(This, *mut BufferInfo, i32, i32, *const Callbacks) -> i32,
    pub dispose: unsafe extern "system" fn(This) -> i32,
    pub panel: unsafe extern "system" fn(This) -> i32,
    pub future: unsafe extern "system" fn(This, i32, *mut c_void) -> i32,
    pub output_ready: unsafe extern "system" fn(This) -> i32,
}

/// How a channel's samples are written, little end first as on every PC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    I16,
    /// Three bytes each.
    I24,
    I32,
    F32,
    F64,
    /// In the low bits of 32, as many as this.
    Low(u32),
}

impl Format {
    pub fn from_code(code: i32) -> Option<Self> {
        Some(match code {
            16 => Self::I16,
            17 => Self::I24,
            18 => Self::I32,
            19 => Self::F32,
            20 => Self::F64,
            24 => Self::Low(16),
            25 => Self::Low(18),
            26 => Self::Low(20),
            27 => Self::Low(24),
            _ => return None,
        })
    }

    pub fn bytes(self) -> usize {
        match self {
            Self::I16 => 2,
            Self::I24 => 3,
            Self::I32 | Self::F32 | Self::Low(_) => 4,
            Self::F64 => 8,
        }
    }

    /// Calls `each` with every sample, from -1 to 1.
    ///
    /// # Safety
    /// `from` must hold `count` samples of this format.
    pub unsafe fn read(self, from: *const c_void, count: usize, mut each: impl FnMut(usize, f32)) {
        let bytes = unsafe { std::slice::from_raw_parts(from.cast::<u8>(), count * self.bytes()) };
        for (n, b) in bytes.chunks_exact(self.bytes()).enumerate() {
            let four = || i32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            each(
                n,
                match self {
                    Self::I16 => i16::from_le_bytes([b[0], b[1]]) as f32 / 32_768.0,
                    Self::I24 => {
                        (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_608.0
                    }
                    Self::I32 => four() as f32 / 2_147_483_648.0,
                    Self::Low(bits) => four() as f32 / (1u32 << (bits - 1)) as f32,
                    Self::F32 => f32::from_bits(four() as u32),
                    Self::F64 => {
                        f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as f32
                    }
                },
            );
        }
    }

    /// # Safety
    /// `to` must have room for `count` samples of this format.
    pub unsafe fn write(self, to: *mut c_void, count: usize, value: impl Fn(usize) -> f32) {
        let bytes =
            unsafe { std::slice::from_raw_parts_mut(to.cast::<u8>(), count * self.bytes()) };
        for (n, b) in bytes.chunks_exact_mut(self.bytes()).enumerate() {
            let v = value(n);
            // Whole numbers go no further than the format can.
            let whole = |bits: u32| {
                let full = (1i64 << (bits - 1)) as f64;
                (v as f64 * full).round().clamp(-full, full - 1.0) as i32
            };
            match self {
                Self::I16 => b.copy_from_slice(&(whole(16) as i16).to_le_bytes()),
                Self::I24 => b.copy_from_slice(&whole(24).to_le_bytes()[..3]),
                Self::I32 => b.copy_from_slice(&whole(32).to_le_bytes()),
                Self::Low(bits) => b.copy_from_slice(&whole(bits).to_le_bytes()),
                Self::F32 => b.copy_from_slice(&v.to_le_bytes()),
                Self::F64 => b.copy_from_slice(&(v as f64).to_le_bytes()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_format_keeps_the_sound() {
        let sound = [0.0f32, 0.25, -0.25, 0.7, -1.0, 1.0, 1.5];
        for code in [16, 17, 18, 19, 20, 24, 25, 26, 27] {
            let f = Format::from_code(code).unwrap();
            let mut room = [0u64; 8];
            unsafe { f.write(room.as_mut_ptr().cast(), sound.len(), |n| sound[n]) };
            let mut heard = Vec::new();
            unsafe { f.read(room.as_ptr().cast(), sound.len(), |_, v| heard.push(v)) };
            for (a, b) in sound.iter().zip(&heard) {
                let whole = !matches!(f, Format::F32 | Format::F64);
                let a = if whole { a.min(1.0) } else { *a };
                assert!((a - b).abs() < 5e-5, "{f:?}: {a} became {b}");
            }
        }
        // Big end first, and one-bit sound.
        assert!(
            [0, 2, 3, 32, 40]
                .iter()
                .all(|c| Format::from_code(*c).is_none())
        );
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn layouts_match_the_kit() {
        assert_eq!(size_of::<BufferInfo>(), 24);
        assert_eq!(size_of::<ChannelInfo>(), 52);
        assert_eq!(size_of::<Callbacks>(), 32);
        assert_eq!(size_of::<Table>(), 24 * 8);
    }
}
