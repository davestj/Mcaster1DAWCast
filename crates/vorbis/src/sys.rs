// SPDX-License-Identifier: GPL-3.0-or-later
//! From `vorbis/codec.h`, `vorbis/vorbisenc.h` and `ogg/ogg.h`.

use std::ffi::{c_char, c_int, c_long, c_uchar};

/// A structure of the library that we never look into. The largest has 192
/// bytes on 64-bit systems.
#[repr(C, align(16))]
pub struct Opaque([u8; 512]);

impl Opaque {
    pub fn new() -> Box<Self> {
        Box::new(Self([0; 512]))
    }
}

#[repr(C)]
pub struct OggPacket {
    pub packet: *mut c_uchar,
    pub bytes: c_long,
    pub b_o_s: c_long,
    pub e_o_s: c_long,
    pub granulepos: i64,
    pub packetno: i64,
}

impl OggPacket {
    pub fn empty() -> Self {
        Self {
            packet: std::ptr::null_mut(),
            bytes: 0,
            b_o_s: 0,
            e_o_s: 0,
            granulepos: -1,
            packetno: 0,
        }
    }
}

type P = *mut Opaque;

unsafe extern "C" {
    pub fn vorbis_info_init(vi: P);
    pub fn vorbis_info_clear(vi: P);
    pub fn vorbis_comment_init(vc: P);
    pub fn vorbis_comment_add_tag(vc: P, tag: *const c_char, contents: *const c_char);
    pub fn vorbis_comment_clear(vc: P);
    pub fn vorbis_block_init(v: P, vb: P) -> c_int;
    pub fn vorbis_block_clear(vb: P) -> c_int;
    pub fn vorbis_dsp_clear(v: P);

    pub fn vorbis_encode_init(
        vi: P,
        channels: c_long,
        rate: c_long,
        max: c_long,
        nominal: c_long,
        min: c_long,
    ) -> c_int;
    pub fn vorbis_encode_init_vbr(vi: P, channels: c_long, rate: c_long, quality: f32) -> c_int;
    pub fn vorbis_analysis_init(v: P, vi: P) -> c_int;
    pub fn vorbis_analysis_headerout(
        v: P,
        vc: P,
        identification: *mut OggPacket,
        comments: *mut OggPacket,
        code: *mut OggPacket,
    ) -> c_int;
    pub fn vorbis_analysis_buffer(v: P, samples: c_int) -> *mut *mut f32;
    pub fn vorbis_analysis_wrote(v: P, samples: c_int) -> c_int;
    pub fn vorbis_analysis_blockout(v: P, vb: P) -> c_int;
    pub fn vorbis_analysis(vb: P, op: *mut OggPacket) -> c_int;
    pub fn vorbis_bitrate_addblock(vb: P) -> c_int;
    pub fn vorbis_bitrate_flushpacket(v: P, op: *mut OggPacket) -> c_int;

    pub fn vorbis_synthesis_headerin(vi: P, vc: P, op: *mut OggPacket) -> c_int;
    pub fn vorbis_synthesis_init(v: P, vi: P) -> c_int;
    pub fn vorbis_synthesis(vb: P, op: *mut OggPacket) -> c_int;
    pub fn vorbis_synthesis_blockin(v: P, vb: P) -> c_int;
    pub fn vorbis_synthesis_pcmout(v: P, pcm: *mut *mut *mut f32) -> c_int;
    pub fn vorbis_synthesis_read(v: P, samples: c_int) -> c_int;
}
