//! Pretends to be a MIDI keyboard, to try playing and recording without one:
//! `cargo run --release -p dawcast-audio --example keyboard -- WAIT GAP KEY...` waits, then strikes one key every GAP seconds.

#[cfg(unix)]
fn main() -> anyhow::Result<()> {
    use midir::os::unix::VirtualOutput;
    use std::time::{Duration, Instant};
    let args: Vec<f64> = std::env::args().skip(1).map(|a| a.parse()).collect::<Result<_, _>>()?;
    let [wait, gap, keys @ ..] = &args[..] else { anyhow::bail!("needs WAIT GAP KEY...") };
    let out = midir::MidiOutput::new("Test keyboard")?;
    let mut port = out.create_virtual("Test keyboard").map_err(|e| anyhow::anyhow!("{e}"))?;
    let begun = Instant::now();
    let until = |at: f64| std::thread::sleep(Duration::from_secs_f64(at).saturating_sub(begun.elapsed()));
    for (i, key) in keys.iter().enumerate() {
        let at = wait + gap * i as f64;
        until(at);
        port.send(&[0x90, *key as u8, 100])?;
        until(at + gap / 2.0);
        port.send(&[0x80, *key as u8, 0])?;
    }
    std::thread::sleep(Duration::from_secs(1));
    Ok(())
}

#[cfg(not(unix))]
fn main() {
    eprintln!("Windows has no virtual MIDI ports");
}
