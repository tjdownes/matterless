// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

use std::process::Command;

/// The helper as the app starts it (`sandboxed` in `src/video.rs`): without the sandbox it refuses to work.
pub fn helper(mode: &str) -> Command {
    let helper = std::path::Path::new(env!("CARGO_BIN_EXE_video-helper")).canonicalize().unwrap();
    let mut c = Command::new("/usr/bin/sandbox-exec");
    c.arg("-D").arg(format!("HELPER={}", helper.display())).args(["-p", concat!(include_str!("../../../src/helper.sb"), include_str!("../../../src/ffmpeg.sb"))]).arg(helper).arg(mode).env_clear();
    c
}
