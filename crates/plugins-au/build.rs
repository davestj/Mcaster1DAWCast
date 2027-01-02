// SPDX-License-Identifier: GPL-3.0-or-later
//! Compiles the one class that macOS has to find in the file.

fn main() {
    println!("cargo:rerun-if-changed=src/views.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") { return }
    let name = format!("MC1Views_{}", env!("CARGO_PKG_VERSION").replace(['.', '-'], "_"));
    println!("cargo:rustc-env=MC1_VIEWS={name}");
    cc::Build::new().file("src/views.m").define("MC1_VIEWS", &*name).flag("-fno-objc-arc").compile("mc1views");
    println!("cargo:rustc-link-lib=framework=Cocoa");
    println!("cargo:rustc-link-lib=framework=AudioToolbox");
}
