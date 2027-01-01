// SPDX-License-Identifier: GPL-3.0-or-later
// Included by the build scripts of the codec drivers. Links a library into the
// program, so that nothing has to be installed to run it.

fn link(libraries: &[&str]) {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../third_party");
    let windows = std::env::var("CARGO_CFG_WINDOWS").is_ok();
    let processor = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let processor = if processor == "x86" { "i686".into() } else { processor };
    let system = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let system = match system.as_str() {
        "windows" => "w64-mingw32",
        "macos" => "apple-darwin",
        _ => "linux-gnu",
    };
    // Those for this computer are not in a folder of their own.
    let own = std::env::var("HOST").ok() == std::env::var("TARGET").ok();
    let folder = if own {
        format!("{root}/lib")
    } else {
        format!("{root}/{processor}-{system}/lib")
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
    // LAME asks which processor it is through the library of the compiler, which
    // Rust leaves out.
    if system == "apple-darwin" && processor == "x86_64" && libraries.contains(&"mp3lame") {
        let answer = std::process::Command::new("clang")
            .arg("--print-runtime-dir")
            .output();
        if let Ok(answer) = answer {
            let folder = String::from_utf8_lossy(&answer.stdout);
            println!("cargo:rustc-link-search=native={}", folder.trim());
            println!("cargo:rustc-link-lib=static=clang_rt.osx");
        }
    }
    if windows && libraries.contains(&"mpg123") {
        println!("cargo:rustc-link-lib=shlwapi");
    }
}
