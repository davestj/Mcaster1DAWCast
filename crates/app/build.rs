// SPDX-License-Identifier: GPL-3.0-or-later
//! Icon and version for Windows.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../assets/icon/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("../../assets/icon/icon.ico")
            .set("ProductName", "Mcaster1DAWCast")
            .set("FileDescription", "Mcaster1DAWCast")
            .set("CompanyName", "Mcaster1")
            .set("LegalCopyright", "Copyright 2027 David St. John. GPL-3.0-or-later.");
        if let Err(e) = r.compile() {
            println!("cargo:warning=no icon in the program: {e}");
        }
    }
}
