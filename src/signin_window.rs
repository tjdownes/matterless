// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The app's side of the Linux sign-in window (`signin-helper`): start it, give it the page over stdin, read the answer from its stdout.
//! Nothing here is specific to Linux, so it is tested on every Unix.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};

use crate::extlink::MAX_LEN;

#[derive(Debug, PartialEq)]
pub enum Answer {
    /// The `mattermost://` link the server answered with (still to be checked).
    Link(String),
    /// The window was closed.
    Closed,
    /// It could not run (no WebKitGTK, no display).
    Failed,
}

/// The running window; dropping it closes it.
pub struct Window {
    child: Child,
    line: Receiver<String>,
}

/// The helper installed next to the app.
pub fn helper() -> Option<PathBuf> {
    let p = std::env::current_exe().ok()?.parent()?.join("matterless-signin");
    p.is_file().then_some(p)
}

/// Start `command` and give it `page`. `wake` is called (from another thread) when `poll` has something.
pub fn open(mut command: Command, page: &str, wake: impl Fn() + Send + 'static) -> std::io::Result<Window> {
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let out = child.stdout.take();
    let (tx, line) = channel();
    let mut w = Window { child, line };
    // stdin stays open: its end tells the window to close. A helper that died at once is reported by `poll`, not here.
    if let Some(i) = w.child.stdin.as_mut() {
        let _ = writeln!(i, "{page}");
    }
    std::thread::Builder::new().name("sign-in-window".into()).spawn(move || {
        let mut s = String::new();
        if let Some(out) = out {
            let _ = BufReader::new(out.take(MAX_LEN as u64 + 1)).read_line(&mut s);
        }
        let _ = tx.send(s);
        wake();
    })?;
    Ok(w)
}

impl Window {
    /// The outcome, once there is one.
    pub fn poll(&mut self) -> Option<Answer> {
        let s = self.line.try_recv().ok()?;
        Some(match s.trim() {
            // the output closed without a line: the process is ending
            "" => match self.child.wait() {
                Ok(status) if status.success() => Answer::Closed,
                _ => Answer::Failed,
            },
            link => Answer::Link(link.to_string()),
        })
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn run(script: &str) -> (Window, Answer) {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", script]);
        let (tx, woken) = channel();
        let mut w = open(c, "page-address", move || { let _ = tx.send(()); }).unwrap();
        woken.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        let a = w.poll().unwrap();
        (w, a)
    }

    #[test]
    fn the_page_goes_in_on_stdin_and_the_answer_comes_out() {
        assert_eq!(run("read page; echo \"got $page\"").1, Answer::Link("got page-address".into()));
        assert_eq!(run("read page; exit 0").1, Answer::Closed);
        assert_eq!(run("exit 127").1, Answer::Failed);
    }

    #[test]
    fn dropping_the_window_ends_the_process() {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", "exec sleep 30"]);
        let w = open(c, "p", || {}).unwrap();
        let start = std::time::Instant::now();
        drop(w);
        assert!(start.elapsed().as_secs() < 10);
    }
}
