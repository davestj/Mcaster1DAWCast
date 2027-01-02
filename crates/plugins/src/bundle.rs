// SPDX-License-Identifier: GPL-3.0-or-later
//! Puts the library into the folders that programs expect.

use std::fmt::Write;
use std::io::Result;
use std::path::{Path, PathBuf};

use crate::{MAKER, MAKER_LETTERS, class, letters, vst};

pub const NAME: &str = "Mcaster1 MC1 Effects";

fn plist(kind: &str, id: &str, more: &str) -> String {
    let version = env!("CARGO_PKG_VERSION").split('-').next().unwrap_or_default();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleDevelopmentRegion</key><string>en</string>
<key>CFBundleExecutable</key><string>{NAME}</string>
<key>CFBundleIdentifier</key><string>com.mcaster1.mc1.{id}</string>
<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
<key>CFBundleName</key><string>{NAME}</string>
<key>CFBundlePackageType</key><string>{kind}</string>
<key>CFBundleSignature</key><string>????</string>
<key>CFBundleShortVersionString</key><string>{version}</string>
<key>CFBundleVersion</key><string>{version}</string>
<key>LSMinimumSystemVersion</key><string>11.0</string>
<key>NSHighResolutionCapable</key><true/>
{more}</dict></plist>
"#
    )
}

/// The VST3 bundle, in `to`. `platform` is the folder's name for the kind of computer.
pub fn vst3(library: &Path, to: &Path, platform: &str) -> Result<PathBuf> {
    let bundle = to.join(format!("{NAME}.vst3"));
    let contents = bundle.join("Contents");
    let ending = if platform.ends_with("-win") { ".vst3" } else if platform.ends_with("-linux") { ".so" } else { "" };
    for folder in [platform, "Resources"] { std::fs::create_dir_all(contents.join(folder))? }
    std::fs::copy(library, contents.join(platform).join(format!("{NAME}{ending}")))?;
    if platform == "MacOS" {
        std::fs::write(contents.join("Info.plist"), plist("BNDL", "vst3", ""))?;
        std::fs::write(contents.join("PkgInfo"), "BNDL????")?;
    }
    let mut classes = String::new();
    for a in mc1::all() {
        let id: String = class(a).iter().map(|w| format!("{w:08X}")).collect();
        let kinds = vst::kind(a.kind).replace('|', "\", \"");
        let comma = if classes.is_empty() { "" } else { ",\n" };
        let version = env!("CARGO_PKG_VERSION");
        let _ = write!(classes, r#"{comma}{{"CID": "{id}", "Category": "Audio Module Class", "Name": "{}", "Vendor": "{MAKER}", "Version": "{version}", "SDKVersion": "VST 3.7.14", "Sub Categories": ["{kinds}"], "Class Flags": 0, "Cardinality": 2147483647, "Snapshots": []}}"#, a.name);
    }
    let info = format!(
        r#"{{"Name": "{NAME}", "Version": "{}", "Factory Info": {{"Vendor": "{MAKER}", "URL": "https://mcaster1.com", "E-Mail": "", "Flags": {{"Unicode": true, "Classes Discardable": false, "Component Non Discardable": false}}}}, "Compatibility": [], "Classes": [
{classes}
]}}
"#,
        env!("CARGO_PKG_VERSION")
    );
    std::fs::write(contents.join("Resources/moduleinfo.json"), info)?;
    Ok(bundle)
}

/// The bundle with all Audio Units, in `to`.
pub fn component(library: &Path, to: &Path) -> Result<PathBuf> {
    let bundle = to.join(format!("{NAME}.component"));
    let contents = bundle.join("Contents");
    std::fs::create_dir_all(contents.join("MacOS"))?;
    std::fs::copy(library, contents.join("MacOS").join(NAME))?;
    let number = |v: &str| v.parse::<u32>().unwrap_or(0);
    let version = env!("CARGO_PKG_VERSION").split(['.', '-']).take(3).fold(0, |all, v| all << 8 | number(v));
    let mut units = String::from("<key>AudioComponents</key><array>\n");
    for a in mc1::all() {
        let four = |l: [u8; 4]| l.map(char::from).iter().collect::<String>();
        let _ = writeln!(
            units,
            "<dict><key>name</key><string>{MAKER}: {}</string><key>description</key><string>{}</string><key>factoryFunction</key><string>MC1AudioUnitFactory</string><key>manufacturer</key><string>{}</string><key>subtype</key><string>{}</string><key>type</key><string>aufx</string><key>version</key><integer>{version}</integer><key>sandboxSafe</key><true/><key>tags</key><array><string>Effects</string></array></dict>",
            a.name.replace('&', "&amp;"), a.about.replace('&', "&amp;"), four(MAKER_LETTERS), four(letters(a)),
        );
    }
    units.push_str("</array>\n");
    std::fs::write(contents.join("Info.plist"), plist("BNDL", "component", &units))?;
    std::fs::write(contents.join("PkgInfo"), "BNDL????")?;
    Ok(bundle)
}
