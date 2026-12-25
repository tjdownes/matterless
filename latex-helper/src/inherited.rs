// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Shared by the helper programs (`matterless-latex`, `matterless-pdf`, `video-helper`): their sandboxes limit what can be opened, not what is
//! open already, and macOS's graphics code leaves its shader caches open, for writing, in every process the app starts.

/// Closes all but stdin, stdout and stderr, and looks again. Call it first: nothing in the program may own a file yet. None: something is
/// still open, and nothing must be read.
#[allow(unsafe_code)]
pub fn close() -> Option<()> {
    let others = || Some(std::fs::read_dir("/dev/fd").ok()?.filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok()).filter(|fd| *fd > 2).collect::<Vec<i32>>());
    // SAFETY: nothing owns these yet (the one of the list itself is closed when the list is there)
    others()?.into_iter().for_each(|fd| unsafe {
        libc::close(fd);
    });
    // SAFETY: only asks
    others()?.into_iter().all(|fd| unsafe { libc::fcntl(fd, libc::F_GETFD) } == -1).then_some(())
}
