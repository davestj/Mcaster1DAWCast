// SPDX-License-Identifier: GPL-3.0-or-later
//! Finding and loading drivers on Windows.
#![cfg_attr(test, allow(dead_code))]

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use anyhow::{Result, bail};
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CLSIDFromString, COINIT_APARTMENTTHREADED, CoCreateInstance,
    CoInitializeEx,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CLASSES_ROOT, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ, RegCloseKey,
    RegEnumKeyExW, RegGetValueW, RegOpenKeyExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetDesktopWindow, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
};

use super::Driver;
use super::abi::This;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// A text value below `key`. An empty `name` is the key's own value.
fn text(key: HKEY, path: &str, name: &str) -> Option<String> {
    let mut room = [0u16; 1024];
    let mut size = size_of_val(&room) as u32;
    let (path, name) = (wide(path), wide(name));
    let done = unsafe {
        RegGetValueW(
            key,
            path.as_ptr(),
            name.as_ptr(),
            // This also takes text with %names% in it, and fills them in.
            RRF_RT_REG_SZ,
            null_mut(),
            room.as_mut_ptr().cast(),
            &mut size,
        )
    };
    let end = room.iter().position(|c| *c == 0).unwrap_or(room.len());
    (done == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&room[..end]))
}

/// Every driver that is installed. None is loaded: that can be slow, and some open a window.
pub fn drivers() -> Vec<Driver> {
    let mut all = Vec::new();
    let mut key: HKEY = null_mut();
    let path = wide("SOFTWARE\\ASIO");
    if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, KEY_READ, &mut key) }
        != ERROR_SUCCESS
    {
        return all;
    }
    for n in 0.. {
        let mut room = [0u16; 256];
        let mut size = room.len() as u32;
        let done = unsafe {
            RegEnumKeyExW(
                key,
                n,
                room.as_mut_ptr(),
                &mut size,
                null(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        if done != ERROR_SUCCESS {
            break;
        }
        let sub = String::from_utf16_lossy(&room[..size as usize]);
        let Some(class) = text(key, &sub, "CLSID") else {
            continue;
        };
        // What is left of a driver that was removed has no file.
        let Some(file) = text(
            HKEY_CLASSES_ROOT,
            &format!("CLSID\\{class}\\InprocServer32"),
            "",
        ) else {
            continue;
        };
        if file.contains('\\') && !std::path::Path::new(file.trim_matches('"')).exists() {
            continue;
        }
        let name = text(key, &sub, "Description").filter(|d| !d.trim().is_empty());
        all.push(Driver {
            id: format!("{}{class}", super::PREFIX),
            name: name.unwrap_or(sub),
        });
    }
    unsafe { RegCloseKey(key) };
    all.sort_by_key(|d| d.name.to_lowercase());
    all
}

/// Drivers want a thread that takes messages, and to be used from that one only.
pub fn prepare() {
    unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
}

pub fn load(class: &str) -> Result<This> {
    let text = wide(class);
    let mut id = unsafe { std::mem::zeroed() };
    let mut driver: *mut c_void = null_mut();
    // A driver's interface goes by the same id as the driver itself.
    let done = unsafe {
        match CLSIDFromString(text.as_ptr(), &mut id) {
            0 => CoCreateInstance(&id, null_mut(), CLSCTX_INPROC_SERVER, &id, &mut driver),
            bad => bad,
        }
    };
    if done != 0 || driver.is_null() {
        bail!("its driver could not be loaded (error {done:08X})");
    }
    Ok(driver.cast())
}

pub fn window() -> *mut c_void {
    unsafe { GetDesktopWindow() }
}

/// For the driver's own windows.
pub fn take_messages() {
    let mut m: MSG = unsafe { std::mem::zeroed() };
    while unsafe { PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) } != 0 {
        unsafe {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_registry_is_read() {
        let path = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";
        assert!(
            text(HKEY_LOCAL_MACHINE, path, "ProductName").is_some_and(|t| t.contains("Windows"))
        );
        // Written with %SystemRoot% in it.
        let path = "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment";
        let command = text(HKEY_LOCAL_MACHINE, path, "ComSpec").unwrap();
        assert!(std::path::Path::new(&command).exists(), "{command}");
        assert_eq!(text(HKEY_LOCAL_MACHINE, path, "Nothing of the kind"), None);
    }
}
