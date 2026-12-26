// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Packs the licence notices of the About window (1.4 MB of text, 0.2 MB packed); `third_party_lines` in src/about.rs unpacks them.

fn main() {
    let mut text = String::new();
    for f in ["THIRD-PARTY-NOTICES.md", "THIRD-PARTY-FFMPEG.md"] {
        println!("cargo:rerun-if-changed={f}");
        text += &std::fs::read_to_string(f).unwrap_or_else(|e| panic!("{f}: {e}"));
    }
    let out = std::path::Path::new(&std::env::var_os("OUT_DIR").expect("cargo sets it")).join("notices.deflate");
    std::fs::write(out, miniz_oxide::deflate::compress_to_vec(text.as_bytes(), 9)).expect("the build folder is writable");
}
