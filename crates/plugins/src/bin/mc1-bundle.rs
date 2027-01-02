// SPDX-License-Identifier: GPL-3.0-or-later
//! `mc1-bundle LIBRARY FOLDER MacOS|x86_64-win|x86_64-linux|…` makes what gets installed.

use std::path::Path;

fn main() -> std::io::Result<()> {
    let all: Vec<String> = std::env::args().skip(1).collect();
    let [library, to, platform] = &all[..] else { return Err(std::io::Error::other("mc1-bundle LIBRARY FOLDER PLATFORM")) };
    println!("{}", mc1_plugins::bundle::vst3(Path::new(library), Path::new(to), platform)?.display());
    if platform == "MacOS" { println!("{}", mc1_plugins::bundle::component(Path::new(library), Path::new(to))?.display()) }
    Ok(())
}
