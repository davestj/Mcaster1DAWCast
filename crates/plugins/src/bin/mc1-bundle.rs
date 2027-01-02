// SPDX-License-Identifier: GPL-3.0-or-later
//! `mc1-bundle LIBRARY FOLDER MacOS|x86_64-win|x86_64-linux|…` makes the VST3 that gets installed, and
//! `mc1-bundle LIBRARY FOLDER component` the Audio Units for macOS.

use std::path::Path;

fn main() -> std::io::Result<()> {
    let all: Vec<String> = std::env::args().skip(1).collect();
    let [library, to, platform] = &all[..] else { return Err(std::io::Error::other("mc1-bundle LIBRARY FOLDER PLATFORM")) };
    let (library, to) = (Path::new(library), Path::new(to));
    let made = if platform == "component" { mc1_plugins::bundle::component(library, to)? } else { mc1_plugins::bundle::vst3(library, to, platform)? };
    println!("{}", made.display());
    Ok(())
}
