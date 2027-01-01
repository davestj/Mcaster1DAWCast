// SPDX-License-Identifier: GPL-3.0-or-later

use std::io::{BufWriter, Write};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use dawcast_core::Project;

use crate::{BLOCK, Rack, Sounds, launch, master, mix};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    Int16,
    Int24,
    Float32,
}

/// The finished mix as WAV, through plugins of its own. `progress` gets parts of 1 and stops it with `false`.
pub fn export(p: &Project, sounds: &Sounds, file: &Path, depth: Depth, mut progress: impl FnMut(f32) -> bool) -> Result<()> {
    let length = p.length();
    ensure!(length > 0, "there is nothing to export");
    let missing = p.tracks.iter().flat_map(|t| &t.clips).find(|c| !sounds.contains_key(&c.file));
    ensure!(missing.is_none(), "{} isn't there", missing.map_or_else(String::new, |c| c.file.display().to_string()));
    let mut rack = Rack::new();
    for i in p.master.iter().filter(|i| !i.bypass) {
        rack.insert(i.id, launch(i, true)?);
    }
    let mut late = 0;
    for i in p.master.iter().filter(|i| !i.bypass) {
        late += rack[&i.id].prepare(f64::from(p.rate)).with_context(|| i.name.clone())? as u64;
    }
    let part = file.with_extension("wav-part");
    let result = (|| {
        let mut out = BufWriter::new(std::fs::File::create(&part)?);
        out.write_all(&header(length, p.rate, depth)?)?;
        let mut dither = Dither(0x9E37_79B9);
        let (mut at, mut block) = (0, vec![0.0; BLOCK * 2]);
        // What plugins hold back is waited for at the end and left out at the beginning.
        while at < length + late {
            mix(p, sounds, at, &mut block);
            master(p, &rack, at, &mut block)?;
            let keep = late.saturating_sub(at).min(BLOCK as u64) as usize..(length + late - at).min(BLOCK as u64) as usize;
            for s in block.get(keep.start * 2..keep.end * 2).unwrap_or_default() {
                match depth {
                    Depth::Float32 => out.write_all(&s.to_le_bytes())?,
                    Depth::Int16 => out.write_all(&(dither.round(*s, 32768.0) as i16).to_le_bytes())?,
                    Depth::Int24 => out.write_all(&dither.round(*s, 8_388_608.0).to_le_bytes()[..3])?,
                }
            }
            at += BLOCK as u64;
            ensure!(progress((at as f32 / (length + late) as f32).min(1.0)), "stopped");
        }
        out.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        std::fs::rename(&part, file)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

/// Noise of two steps, which turns rounding errors into an even hiss.
struct Dither(u32);

impl Dither {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32
    }

    fn round(&mut self, sample: f32, full: f32) -> i32 {
        let noise = f64::from(self.next() - self.next());
        (f64::from(sample) * f64::from(full) + noise).round().clamp(-f64::from(full), f64::from(full) - 1.0) as i32
    }
}

fn header(frames: u64, rate: u32, depth: Depth) -> Result<Vec<u8>> {
    let (kind, bits) = match depth {
        Depth::Int16 => (1u16, 16u16),
        Depth::Int24 => (1, 24),
        Depth::Float32 => (3, 32),
    };
    let frame = bits / 4;
    let data = u32::try_from(frames * u64::from(frame)).ok().filter(|d| *d < u32::MAX - 36).context("it is too long for a WAV file")?;
    let mut h = b"RIFF".to_vec();
    h.extend((data + 36).to_le_bytes());
    h.extend(b"WAVEfmt \x10\0\0\0");
    h.extend([kind, 2].iter().flat_map(|v| v.to_le_bytes()));
    h.extend([rate, rate * u32::from(frame)].iter().flat_map(|v| v.to_le_bytes()));
    h.extend([frame, bits].iter().flat_map(|v| v.to_le_bytes()));
    h.extend(b"data");
    h.extend(data.to_le_bytes());
    Ok(h)
}
