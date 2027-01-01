// SPDX-License-Identifier: GPL-3.0-or-later
//! From `lame.h` (LAME 4.1) and `mpg123.h` (mpg123 1.34).

use std::ffi::{c_char, c_int, c_long, c_uchar, c_void};

pub type Handle = *mut c_void;

unsafe extern "C" {
    pub fn lame_init() -> Handle;
    pub fn lame_set_in_samplerate(h: Handle, v: c_int) -> c_int;
    pub fn lame_set_num_channels(h: Handle, v: c_int) -> c_int;
    pub fn lame_set_out_samplerate(h: Handle, v: c_int) -> c_int;
    pub fn lame_set_brate(h: Handle, v: c_int) -> c_int;
    pub fn lame_set_VBR(h: Handle, v: c_int) -> c_int;
    pub fn lame_set_VBR_mean_bitrate_kbps(h: Handle, v: c_int) -> c_int;
    pub fn lame_set_VBR_quality(h: Handle, v: f32) -> c_int;
    pub fn lame_set_quality(h: Handle, v: c_int) -> c_int;
    pub fn lame_set_bWriteVbrTag(h: Handle, v: c_int) -> c_int;
    pub fn lame_set_write_id3tag_automatic(h: Handle, v: c_int);
    pub fn lame_set_mode(h: Handle, v: c_int) -> c_int;
    pub fn lame_init_params(h: Handle) -> c_int;
    pub fn lame_get_encoder_delay(h: Handle) -> c_int;
    pub fn lame_encode_buffer_ieee_float(
        h: Handle,
        left: *const f32,
        right: *const f32,
        samples: c_int,
        out: *mut c_uchar,
        size: c_int,
    ) -> c_int;
    pub fn lame_encode_flush(h: Handle, out: *mut c_uchar, size: c_int) -> c_int;
    pub fn lame_get_lametag_frame(h: Handle, out: *mut c_uchar, size: usize) -> usize;
    pub fn lame_close(h: Handle) -> c_int;

    pub fn mpg123_new(decoder: *const c_char, problem: *mut c_int) -> Handle;
    pub fn mpg123_param2(h: Handle, kind: c_int, value: c_long, float: f64) -> c_int;
    pub fn mpg123_open_feed(h: Handle) -> c_int;
    pub fn mpg123_decode(
        h: Handle,
        data: *const c_uchar,
        size: usize,
        out: *mut c_void,
        room: usize,
        done: *mut usize,
    ) -> c_int;
    pub fn mpg123_delete(h: Handle);
}
