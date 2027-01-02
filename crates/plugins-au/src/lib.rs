// SPDX-License-Identifier: GPL-3.0-or-later
//! The file inside the Audio Unit bundle. It differs from the VST3 only by a class: a program may load both, and then a class in
//! both files would be found in the wrong one.
#![cfg(target_os = "macos")]
#![allow(unsafe_code)]

use std::ffi::c_void;

unsafe extern "C" {
    fn mc1_keep_views();
}

/// What `Info.plist` names as the factory.
///
/// # Safety
/// For the system only, which gives the description of a component.
#[unsafe(no_mangle)]
pub unsafe extern "C-unwind" fn MC1EffectsFactory(what: *const c_void) -> *mut c_void {
    unsafe {
        mc1_keep_views();
        mc1_plugins::audio_unit(what, env!("MC1_VIEWS"))
    }
}
