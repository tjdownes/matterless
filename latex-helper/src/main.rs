// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! latex-helper: draws the formulas of messages for matterless, in a process of its own because message text is hostile input and the
//! library that reads it (RaTeX) is young. Whatever a formula does, it ends at most this process: see `limits` here and `src/helper.rs`
//! in the app, which starts it, asks for one formula at a time and ends it when one takes too long.
#![deny(unsafe_code)]
#![cfg_attr(windows, windows_subsystem = "windows")] // no console window behind the app

mod draw;
mod heap;
#[path = "../../src/helper_proto.rs"]
mod helper_proto;
#[cfg(unix)]
mod inherited;
#[allow(dead_code)] // one half is for the app
#[path = "../../src/latex_proto.rs"]
mod latex_proto;
mod limits;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod sandbox;

use std::io::{stdin, stdout};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, channel};

fn main() {
    // for tests of the limits of the process: without those of the parser and of `draw` (a release build has no such switch)
    if cfg!(debug_assertions) && std::env::args().any(|a| a == "--no-limits") {
        ratex_parser::NO_LIMITS.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    std::panic::set_hook(Box::new(|_| {})); // nobody reads the message, and to write it takes a system call that `seal` forbids
    let (tx, rx) = channel();
    let (started, running) = channel();
    // the layout is recursive: far more stack than its nesting limit needs
    let worker = std::thread::Builder::new().stack_size(16 << 20);
    let work = move || {
        let _ = started.send(()); // the start of a thread needs more than `seal` leaves
        answer(rx)
    };
    if limits::set().is_none() || worker.spawn(work).is_err() || running.recv().is_err() || limits::seal().is_none() || helper_proto::write(&mut stdout(), &[]).is_err() {
        std::process::exit(1);
    }
    #[cfg(target_os = "linux")]
    sandbox::break_out();
    // When the app is gone, this ends, and the process with it, also in the middle of a formula.
    while let Ok(request) = helper_proto::read(&mut stdin(), size_of::<helper_proto::Id>() + latex_proto::MAX_REQUEST) {
        if tx.send(request).is_err() {
            break;
        }
    }
}

fn answer(requests: Receiver<Vec<u8>>) {
    for r in requests {
        limits::renew_time();
        let Some((id, r)) = r.split_first_chunk::<{ size_of::<helper_proto::Id>() }>() else { std::process::exit(1) };
        // a known panic of the layout (docs/decisions.md) costs one formula, not the process
        let reply = latex_proto::Request::decode(r).and_then(|r| catch_unwind(AssertUnwindSafe(|| draw::render(&r))).ok()?).unwrap_or_default();
        if helper_proto::write(&mut stdout(), &[&id[..], &reply].concat()).is_err() {
            std::process::exit(1);
        }
    }
}
