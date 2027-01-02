// SPDX-License-Identifier: GPL-3.0-or-later

use std::fs::{self, Permissions};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

fn address(folder: &Path) -> PathBuf {
    folder.join("player.sock")
}

pub fn connect(folder: &Path) -> io::Result<UnixStream> {
    UnixStream::connect(address(folder))
}

pub struct Listener {
    listener: UnixListener,
    path: PathBuf,
}

impl Listener {
    pub fn new(folder: &Path) -> Result<Self, String> {
        if connect(folder).is_ok() {
            return Err("another Encoder2 already takes the sound of players".into());
        }
        let path = address(folder);
        let open = || {
            fs::create_dir_all(folder)?;
            // Left behind by one that did not end well.
            if let Err(e) = fs::remove_file(&path)
                && e.kind() != io::ErrorKind::NotFound
            {
                return Err(e);
            }
            let listener = UnixListener::bind(&path)?;
            fs::set_permissions(&path, Permissions::from_mode(0o600))?;
            Ok(listener)
        };
        let listener = open().map_err(|e| format!("players cannot connect: {e}"))?;
        Ok(Self { listener, path })
    }

    pub fn accept(&mut self) -> io::Result<UnixStream> {
        self.listener.accept().map(|(stream, _)| stream)
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
