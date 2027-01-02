// SPDX-License-Identifier: GPL-3.0-or-later
//! Carries sound from a plugin inside a player to Encoder2, which is a program
//! of its own. So a player with 32 bits works with an encoder with 64, and
//! neither can take the other down.
//!
//! Only programs of the same user on the same computer can connect: through a
//! socket in the settings folder, or a named pipe on Windows.

mod client;
mod server;
#[cfg(unix)]
#[path = "unix.rs"]
mod system;
#[cfg(windows)]
#[path = "windows.rs"]
mod system;

use std::fs;
use std::io::{self, Read};
use std::path::PathBuf;

pub use client::{Link, Tap, Title, open_program};
pub use server::{Hub, Player};

/// The version is in it.
const HELLO: &[u8; 8] = b"MC1PLUG1";
/// Nothing new. Shows that the player still lives.
const IDLE: u8 = 0;
/// Rate and number of frames, then two `f32` for each.
const SOUND: u8 = 1;
/// The song, as text.
const TITLE: u8 = 2;

const MOST_FRAMES: u32 = 1 << 16;
const RATES: std::ops::RangeInclusive<u32> = 8_000..=384_000;

/// The same as the folder of the settings.
pub fn folder() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("MC1ENC_DATA_DIR") {
        return Some(path.into());
    }
    let dirs = directories::BaseDirs::new()?;
    Some(dirs.data_dir().join("Mcaster1/Mcaster1DSPEncoder2"))
}

fn program_file() -> Option<PathBuf> {
    Some(folder()?.join("program.txt"))
}

/// Notes where this program is, so that plugins can start it.
pub fn remember_program() -> io::Result<()> {
    let (Some(file), Ok(program)) = (program_file(), std::env::current_exe()) else {
        return Ok(());
    };
    let Some(program) = program.to_str() else {
        return Ok(());
    };
    if fs::read_to_string(&file).is_ok_and(|old| old == program) {
        return Ok(());
    }
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(file, program)
}

fn text(from: &mut impl Read) -> io::Result<String> {
    let mut size = [0; 2];
    from.read_exact(&mut size)?;
    let mut text = vec![0; u16::from_le_bytes(size).into()];
    from.read_exact(&mut text)?;
    Ok(String::from_utf8_lossy(&text).into_owned())
}

fn put_text(text: &str, out: &mut Vec<u8>) {
    let mut end = text.len().min(1000);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    out.extend((end as u16).to_le_bytes());
    out.extend(&text.as_bytes()[..end]);
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(8), "never: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// One test, because all of them would use the same address.
    #[test]
    fn the_whole_way() {
        let folder = std::env::temp_dir().join(format!("mc1l{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let hub = Hub::open_at(&folder).unwrap();
        assert!(Hub::open_at(&folder).is_err(), "two at one address");

        let title: Title = Box::new(|| Some("Artist - Song".into()));
        let (link, mut tap) = Link::connect_to(&folder, "Test Player", Some(title));
        until("connected", || hub.player().is_some());
        assert_eq!(hub.player().unwrap().name, "Test Player");
        assert!(link.connected());
        until("title", || {
            hub.player().unwrap().title.as_deref() == Some("Artist - Song")
        });

        // Not kept for nobody.
        tap.push(44_100, [[0.9; 2]; 100].into_iter());
        std::thread::sleep(Duration::from_millis(100));
        hub.attach();
        let wave = |i: usize| [i as f32 / 5000.0, -(i as f32) / 5000.0];
        tap.push(44_100, (0..3000).map(wave));
        tap.push(48_000, (3000..5000).map(wave));
        tap.push(48_000, [[f32::NAN; 2]].into_iter());
        let (mut out, mut rates) = (Vec::new(), Vec::new());
        until("all sound", || {
            let before = out.len();
            let rate = hub.read(&mut out);
            if out.len() > before && rates.last() != Some(&rate) {
                rates.push(rate);
            }
            out.len() >= 5001 * 2
        });
        assert_eq!(rates, [44_100, 48_000]);
        let wanted: Vec<f32> = (0..5000).flat_map(wave).chain([0.0; 2]).collect();
        assert!(out == wanted, "changed on the way");
        hub.detach();

        // Encoder2 starts anew, and the player finds it again.
        drop(hub);
        let hub = Hub::open_at(&folder).unwrap();
        until("connected again", || hub.player().is_some());
        drop(link);
        until("gone", || hub.player().is_none());

        // Something else does no harm.
        let mut wrong = system::connect(&folder).unwrap();
        let _ = io::Write::write_all(&mut wrong, &[0x41; 300]);
        std::thread::sleep(Duration::from_millis(50));
        assert!(hub.player().is_none());
        let (_link, _tap) = Link::connect_to(&folder, "Next", None);
        until("still works", || hub.player().is_some());
        drop(hub);
        fs::remove_dir_all(&folder).unwrap();
    }
}
