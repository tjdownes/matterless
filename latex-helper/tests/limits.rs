// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! What holds the program when the limits of the parser and of `draw` do not: it is run with them switched off (`--no-limits`, which only
//! a debug build has), and nothing here ends it from outside.
#![cfg(debug_assertions)]

#[allow(dead_code)]
#[path = "../../src/helper_proto.rs"]
mod helper_proto;
mod hostile;
#[allow(dead_code)]
#[path = "../../src/latex_proto.rs"]
mod latex_proto;

use latex_proto::*;
use std::io;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

struct Helper(Child);

impl Helper {
    fn start(args: &[&str]) -> Helper {
        let mut child = Command::new(env!("CARGO_BIN_EXE_matterless-latex")).args(args).env_clear().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        assert_eq!(helper_proto::read(child.stdout.as_mut().unwrap(), 0).unwrap(), [], "ready");
        Helper(child)
    }

    fn send(&mut self, source: &str) {
        let r = Request { source: source.into(), display: true, em: 34, color: [255; 4] };
        helper_proto::write(self.0.stdin.as_mut().unwrap(), &r.encode()).unwrap();
    }

    fn ask(&mut self, source: &str) -> io::Result<Vec<u8>> {
        self.send(source);
        helper_proto::read(self.0.stdout.as_mut().unwrap(), MAX_REPLY)
    }
}

/// How it ended, by itself.
fn ended(mut h: Helper) -> ExitStatus {
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(s) = h.0.try_wait().unwrap() {
            return s;
        }
        if Instant::now() > until {
            let _ = h.0.kill();
            panic!("it goes on");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn worst(name: &str) -> String {
    hostile::hostile().into_iter().find(|(n, _)| *n == name).unwrap().1
}

#[test]
fn formulas_are_answered_one_after_the_other() {
    let mut h = Helper::start(&[]);
    for _ in 0..3 {
        assert!(decode_picture(&h.ask(r"\frac{1}{2}").unwrap()).is_some());
        // wrong, over a limit, a panic of the layout, too long
        for refused in [r"\frac{1", &worst("columns"), r"\href{a}{y\kern-9em}", &"x".repeat(MAX_SOURCE + 1)] {
            assert_eq!(h.ask(refused).map_err(|e| e.kind()), if refused.len() > MAX_SOURCE { Err(io::ErrorKind::UnexpectedEof) } else { Ok(vec![]) }, "{refused}");
        }
        h = Helper::start(&[]);
    }
}

#[test]
fn too_much_memory_ends_the_process() {
    for name in ["columns", "columns, in a macro", "bold", "braces", "long arrows"] {
        let mut h = Helper::start(&["--no-limits"]);
        assert!(h.ask(&worst(name)).is_err(), "{name}");
        let status = ended(h);
        #[cfg(unix)]
        assert_eq!(std::os::unix::process::ExitStatusExt::signal(&status), Some(6), "{name}: {status}"); // SIGABRT: no memory
        assert!(!status.success(), "{name}");
    }
}

/// (Windows has no such limit: the app's clock ends it there, and the end of the app.)
#[cfg(unix)]
#[test]
fn too_much_time_ends_the_process() {
    for name in ["digits", "middles"] {
        let mut h = Helper::start(&["--no-limits"]);
        assert!(h.ask(&worst(name)).is_err(), "{name}");
        assert_eq!(std::os::unix::process::ExitStatusExt::signal(&ended(h)), Some(24), "{name}"); // SIGXCPU
    }
}

/// The time limit is for each formula: many quick ones do not add up to it.
#[cfg(unix)]
#[test]
fn a_long_life_is_no_reason_to_end() {
    let mut h = Helper::start(&["--no-limits"]);
    let begun = Instant::now();
    while begun.elapsed() < Duration::from_secs(4) {
        assert!(!h.ask(&worst("grid")).unwrap().is_empty());
    }
}

#[test]
fn it_ends_with_the_app_also_in_the_middle_of_a_formula() {
    for busy in [false, true] {
        let mut h = Helper::start(&["--no-limits"]);
        if busy {
            h.send(&worst("digits"));
            std::thread::sleep(Duration::from_millis(100));
        }
        drop(h.0.stdin.take());
        assert!(ended(h).success(), "busy: {busy}"); // (not by the time limit)
    }
}
