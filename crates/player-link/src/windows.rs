// SPDX-License-Identifier: GPL-3.0-or-later
#![allow(unsafe_code)]

use std::fs::{File, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_PIPE_CONNECTED, GetLastError,
    INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND, SECURITY_IDENTIFICATION,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::CreateMutexW;

/// Players from before let go of the pipe with their next message, which comes at
/// least twice a second.
const LET_GO: Duration = Duration::from_millis(1500);

/// Pipes have no folders, so the folder of this user is in the name. The hasher
/// has fixed keys, and both sides are built from the same source.
fn name(folder: &Path) -> String {
    let mut hasher = DefaultHasher::new();
    folder.to_string_lossy().to_lowercase().hash(&mut hasher);
    format!("Mcaster1DSPEncoder2-{:016x}", hasher.finish())
}

fn address(folder: &Path) -> String {
    format!(r"\\.\pipe\{}", name(folder))
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Only one can have this. It is free again when that one ends, however it ends.
fn own(folder: &Path) -> io::Result<OwnedHandle> {
    let name = wide(&format!(r"Local\{}", name(folder)));
    // SAFETY: The name ends with a zero and lives during this call. The error is
    // read before anything else can change it.
    let (handle, error) = unsafe { (CreateMutexW(null(), 0, name.as_ptr()), GetLastError()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: It is open, and nobody else has it.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    if error == ERROR_ALREADY_EXISTS {
        return Err(io::Error::from_raw_os_error(ERROR_ACCESS_DENIED as i32));
    }
    Ok(handle)
}

pub fn connect(folder: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        // Whoever has made the pipe cannot act in our name.
        .security_qos_flags(SECURITY_IDENTIFICATION)
        .open(address(folder))
}

pub struct Listener {
    address: Vec<u16>,
    /// The next player gets this one.
    ready: Option<File>,
    _own: OwnedHandle,
}

impl Listener {
    pub fn new(folder: &Path) -> Result<Self, String> {
        let denied = |e: &io::Error| e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32);
        let explain = |e: io::Error| {
            if denied(&e) {
                "another Encoder2 already takes the sound of players".to_owned()
            } else {
                format!("players cannot connect: {e}")
            }
        };
        let own = own(folder).map_err(explain)?;
        let address = wide(&address(folder));
        let start = Instant::now();
        let first = loop {
            match pipe(&address, FILE_FLAG_FIRST_PIPE_INSTANCE) {
                Err(e) if denied(&e) && start.elapsed() < LET_GO => {
                    thread::sleep(Duration::from_millis(20));
                }
                first => break first.map_err(explain)?,
            }
        };
        Ok(Self {
            address,
            ready: Some(first),
            _own: own,
        })
    }

    pub fn accept(&mut self) -> io::Result<File> {
        let ready = match self.ready.take() {
            Some(ready) => ready,
            None => pipe(&self.address, 0)?,
        };
        // SAFETY: A pipe that is open during this call, used without overlapping.
        let done = unsafe { ConnectNamedPipe(ready.as_raw_handle(), null_mut()) };
        // SAFETY: Only reads the error of the call before.
        if done == 0 && unsafe { GetLastError() } != ERROR_PIPE_CONNECTED {
            // It came and went. The next `read` says so.
            return Ok(ready);
        }
        // Before anything else, so that the name never vanishes.
        self.ready = pipe(&self.address, 0).ok();
        Ok(ready)
    }
}

/// Without a descriptor, only this user, administrators and the system can write.
fn pipe(address: &[u16], extra: u32) -> io::Result<File> {
    // SAFETY: The name ends with a zero and lives during this call.
    let handle = unsafe {
        CreateNamedPipeW(
            address.as_ptr(),
            PIPE_ACCESS_INBOUND | extra,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            0,
            1 << 18,
            0,
            null(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: It is open, and nobody else has it.
    Ok(File::from(unsafe { OwnedHandle::from_raw_handle(handle) }))
}
