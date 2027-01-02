// SPDX-License-Identifier: GPL-3.0-or-later
//! Sends raw 32-bit stereo at 48 kHz through an effect: `run ID [NUMBER VALUE]... < in > out`.

use std::io::{Read, Write};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let about = mc1::find(args.first().ok_or("which effect?")?).ok_or("no such effect")?;
    let mut values = about.complete(&[]);
    for pair in args[1..].as_chunks::<2>().0 {
        *values.get_mut(pair[0].parse::<usize>()?).ok_or("no such value")? = pair[1].parse()?;
    }
    let mut bytes = Vec::new();
    std::io::stdin().read_to_end(&mut bytes)?;
    let mut sound: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    let mut effect = (about.new)(48_000.0);
    effect.set(&values);
    effect.reset();
    let start = std::time::Instant::now();
    sound.chunks_mut(1_024).for_each(|part| effect.process(part));
    eprintln!("{:.0} times faster than it plays", sound.len() as f64 / 96_000.0 / start.elapsed().as_secs_f64());
    std::io::stdout().write_all(&sound.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<u8>>())?;
    Ok(())
}
