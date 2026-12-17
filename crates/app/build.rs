// SPDX-License-Identifier: GPL-3.0-or-later
//! Windows: put the program icon (packaging/icon/clickling.ico) and the
//! version details into the .exe, so Explorer and the taskbar show them.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../packaging/icon/clickling.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("../../packaging/icon/clickling.ico");
    res.set("ProductName", "Clickling");
    res.set("FileDescription", "Clickling");
    // Building for Windows from another system needs a resource compiler;
    // without one the .exe just has no icon.
    if let Err(e) = res.compile() {
        println!("cargo:warning=no icon in the .exe: {e}");
    }
}
