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

const ID: helper_proto::Id = *b"request1";

struct Helper(Child);

/// As the app starts it: on macOS in the sandbox (`src/video.rs`).
fn program() -> Command {
    let helper = std::path::Path::new(env!("CARGO_BIN_EXE_matterless-latex")).canonicalize().unwrap();
    let mut c = Command::new(if cfg!(target_os = "macos") { "/usr/bin/sandbox-exec".as_ref() } else { helper.as_path() });
    if cfg!(target_os = "macos") {
        c.arg("-D").arg(format!("HELPER={}", helper.display())).args(["-f", concat!(env!("CARGO_MANIFEST_DIR"), "/../src/helper.sb")]).arg(&helper);
    }
    c
}

impl Helper {
    fn start(args: &[&str]) -> Helper {
        let mut child = program().args(args).env_clear().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        assert_eq!(helper_proto::read(child.stdout.as_mut().unwrap(), 0).unwrap(), [], "ready");
        Helper(child)
    }

    fn send(&mut self, source: &str) {
        let r = Request { source: source.into(), display: true, em: 34, color: [255; 4] };
        // (a helper that refuses a request by its length may be gone before all of it is written: the read then says so)
        let _ = helper_proto::write(self.0.stdin.as_mut().unwrap(), &[&ID[..], &r.encode()].concat());
    }

    fn ask(&mut self, source: &str) -> io::Result<Vec<u8>> {
        self.send(source);
        let reply = helper_proto::read(self.0.stdout.as_mut().unwrap(), ID.len() + MAX_REPLY)?;
        Ok(reply.strip_prefix(&ID).expect("the id of the request").to_vec())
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

/// With all limits on, no hostile formula even ends the process.
#[test]
fn hostile_formulas_are_drawn_or_refused() {
    let mut h = Helper::start(&[]);
    for (name, s) in hostile::hostile() {
        let r = h.ask(&s).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(r.is_empty() || decode_picture(&r).is_some(), "{name}");
    }
}

#[test]
fn too_much_memory_ends_the_process() {
    for name in ["columns", "columns, in a macro", "bold", "braces", "long arrows"] {
        let mut h = Helper::start(&["--no-limits"]);
        assert!(h.ask(&worst(name)).is_err(), "{name}");
        let status = ended(h);
        // `OUT_OF_MEMORY` (an exit, so no crash report); on a slow machine the time limit may come first, which holds as well
        #[cfg(unix)]
        let in_time = std::os::unix::process::ExitStatusExt::signal(&status) == Some(24); // SIGXCPU
        #[cfg(not(unix))]
        let in_time = false;
        assert!(status.code() == Some(3) || in_time, "{name}: {status}");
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

/// So a formula that overflows the stack is told apart from one that needs a system call the sandbox does not know.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn a_crash_is_a_quiet_exit() {
    for signal in ["-SEGV", "-BUS", "-ABRT"] {
        let h = Helper::start(&[]);
        assert!(Command::new("/bin/kill").args([signal, &h.0.id().to_string()]).status().unwrap().success());
        assert_eq!(ended(h).code(), Some(4), "{signal}");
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

/// The app's own files are not marked "close on exec" everywhere: the system's graphics code leaves some open.
#[cfg(unix)]
#[test]
fn what_the_app_has_open_is_closed() {
    let p = program();
    let mut child = Command::new("/bin/sh").args(["-c", r#"exec "$@" 7>&2 2>/dev/null"#, "sh"]).arg(p.get_program()).args(p.get_args()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut left = child.stderr.take().unwrap();
    let mut h = Helper(child);
    assert_eq!(helper_proto::read(h.0.stdout.as_mut().unwrap(), 0).unwrap(), []);
    // 7 was the only one that wrote to this: it ends, though the helper goes on
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(io::Read::read(&mut left, &mut [0]).unwrap()));
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)), Ok(0));
    assert!(!h.ask("x").unwrap().is_empty());
}

/// No sandbox, no formulas.
#[cfg(target_os = "macos")]
#[test]
fn it_does_not_work_without_the_sandbox() {
    let o = Command::new(env!("CARGO_BIN_EXE_matterless-latex")).stdin(Stdio::null()).output().unwrap();
    assert_eq!((o.status.code(), o.stdout), (Some(1), vec![]));
}

/// Every kind of call that could reach the user's files, processes or network. (Opening a file is refused, but does not end it.)
#[cfg(target_os = "linux")]
#[test]
fn a_forbidden_system_call_ends_the_process() {
    for call in ["unlink", "rename", "mkdir", "symlink", "chmod", "truncate", "socket", "kill", "ptrace", "mount", "io_uring", "exec", "fork"] {
        let h = Helper::start(&[&format!("--break-out={call}")]);
        assert_eq!(std::os::unix::process::ExitStatusExt::signal(&ended(h)), Some(31), "{call}"); // SIGSYS
    }
    assert!(!Helper::start(&["--break-out=open"]).ask("x").unwrap().is_empty());
}

/// As when the computer sleeps: the kernel may go on with a call of its own.
#[cfg(target_os = "linux")]
#[test]
fn it_survives_being_stopped() {
    let mut h = Helper::start(&[]);
    for signal in ["-STOP", "-CONT"] {
        assert!(Command::new("/bin/kill").args([signal, &h.0.id().to_string()]).status().unwrap().success());
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!h.ask("x").unwrap().is_empty());
}
