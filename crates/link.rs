// SPDX-License-Identifier: GPL-3.0-or-later
// Included by the build scripts of the codec drivers. Links a library into the
// program, so that nothing has to be installed to run it.

fn link(libraries: &[&str]) {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../third_party");
    let windows = std::env::var("CARGO_CFG_WINDOWS").is_ok();
    let folder = if windows {
        let processor = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
        let processor = if processor == "x86" { "i686".into() } else { processor };
        format!("{root}/{processor}-w64-mingw32/lib")
    } else {
        format!("{root}/lib")
    };
    println!("cargo:rerun-if-changed=../link.rs");
    for library in libraries {
        let file = format!("{folder}/lib{library}.a");
        println!("cargo:rerun-if-changed={file}");
        if !std::path::Path::new(&file).exists() {
            println!("cargo:warning={library} is missing: run tools/build-codecs.sh once");
        }
        println!("cargo:rustc-link-lib=static={library}");
    }
    println!("cargo:rustc-link-search=native={folder}");
    if windows && libraries.contains(&"mpg123") {
        println!("cargo:rustc-link-lib=shlwapi");
    }
}
