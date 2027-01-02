//! What a host and the editor say to each other: a letter, a length and that many bytes.

use std::io::{Read, Result, Write};

use serde::{Deserialize, Serialize};

use crate::Format;
use dawcast_core::{Meter, Moment, Strike};

/// The plugin to run. The first message to a host.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Load {
    pub format: Format,
    pub id: String,
    pub name: String,
    pub instrument: bool,
    /// Sound isn't needed as fast as it is heard, but complete: for exports.
    pub offline: bool,
    pub rate: f64,
    /// Its settings; empty for the ones its maker gave it.
    pub state: Vec<u8>,
}

/// To the host.
pub const LOAD: u8 = b'I';
pub const PREPARE: u8 = b'R';
pub const SHOW: u8 = b'W';
pub const HIDE: u8 = b'H';
pub const ASK_STATE: u8 = b'G';
pub const PICTURE: u8 = b'C';
/// Both ways. To the host, a `Moment` and the notes come before the sound.
pub const SOUND: u8 = b'P';
/// To the host, before sound: numbers of parameters, each with its new place.
pub const TURN: u8 = b'T';
/// From the host.
pub const READY: u8 = b'L';
pub const FAILED: u8 = b'E';
pub const STATE: u8 = b'S';
/// Settings were changed by hand.
pub const EDITED: u8 = b'D';
pub const OPENED: u8 = b'O';
pub const CLOSED: u8 = b'X';
pub const PICTURED: u8 = b'Q';
pub const NO_WINDOW: u8 = b'N';
/// What else the plugin's file offers, once.
pub const CHOICES: u8 = b'A';
/// Everything that can be turned, once.
pub const PARAMETERS: u8 = b'M';

pub fn send(to: &mut impl Write, tag: u8, body: &[u8]) -> Result<()> {
    let mut all = Vec::with_capacity(body.len() + 5);
    all.push(tag);
    all.extend((body.len() as u32).to_le_bytes());
    all.extend(body);
    to.write_all(&all)?;
    to.flush()
}

pub fn receive(from: &mut impl Read) -> Result<(u8, Vec<u8>)> {
    let mut head = [0; 5];
    from.read_exact(&mut head)?;
    let mut body = vec![0; u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize];
    from.read_exact(&mut body)?;
    Ok((head[0], body))
}

/// Length of a moment.
pub const MOMENT: usize = 44;

pub fn moment_bytes(m: &Moment) -> Vec<u8> {
    let mut all: Vec<u8> = [m.time, m.tempo, m.quarters, m.bar].iter().flat_map(|v| v.to_le_bytes()).collect();
    [m.meter.beats, m.meter.unit, m.playing as u32].iter().for_each(|v| all.extend(v.to_le_bytes()));
    all
}

pub fn moment(b: &[u8; MOMENT]) -> Moment {
    let float = |i: usize| f64::from_le_bytes(b[i * 8..i * 8 + 8].try_into().unwrap());
    let int = |i: usize| u32::from_le_bytes(b[32 + i * 4..36 + i * 4].try_into().unwrap());
    let meter = Meter { beats: int(0), unit: int(1) };
    Moment { time: float(0), tempo: float(1), quarters: float(2), bar: float(3), meter, playing: int(2) != 0 }
}

/// How many there are, then each in six bytes.
pub fn note_bytes(notes: &[Strike]) -> Vec<u8> {
    let mut all = (notes.len() as u32).to_le_bytes().to_vec();
    notes.iter().for_each(|n| {
        all.extend(n.frame.to_le_bytes());
        all.extend([n.key, n.velocity]);
    });
    all
}

/// The notes, and what comes after them.
pub fn notes(b: &[u8]) -> Option<(Vec<Strike>, &[u8])> {
    let (count, rest) = b.split_first_chunk()?;
    let (notes, rest) = rest.split_at_checked(u32::from_le_bytes(*count) as usize * 6)?;
    let one = |b: &[u8]| Strike { frame: u32::from_le_bytes([b[0], b[1], b[2], b[3]]), key: b[4], velocity: b[5] };
    Some((notes.chunks_exact(6).map(one).collect(), rest))
}

pub fn bytes(sound: &[f32]) -> Vec<u8> {
    sound.iter().flat_map(|s| s.to_le_bytes()).collect()
}

pub fn samples(bytes: &[u8]) -> impl Iterator<Item = f32> + '_ {
    bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

pub fn turn_bytes(turns: &[(u32, f32)]) -> Vec<u8> {
    turns.iter().flat_map(|(id, v)| [id.to_le_bytes(), v.to_le_bytes()]).flatten().collect()
}

pub fn turns(bytes: &[u8]) -> impl Iterator<Item = (u32, f32)> + '_ {
    bytes.as_chunks::<8>().0.iter().map(|b| (u32::from_le_bytes([b[0], b[1], b[2], b[3]]), f32::from_le_bytes([b[4], b[5], b[6], b[7]])))
}
