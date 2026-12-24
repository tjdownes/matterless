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
        let _ = tx.send(out.map(answer_line).unwrap_or_default());
        wake();
    })?;
    Ok(w)
}

/// The first line that is a `mattermost://` link, or nothing when the output ends without one. Libraries may print other lines; all of
/// it is bounded.
fn answer_line(out: impl Read) -> String {
    let mut r = BufReader::new(out.take(32 * MAX_LEN as u64));
    let mut line = Vec::new();
    while r.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
        if line.starts_with(b"mattermost://") && line.len() <= MAX_LEN + 1 {
            return String::from_utf8(line).unwrap_or_default();
        }
        line.clear();
    }
    String::new()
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
        assert_eq!(run("read page; echo noise; echo \"mattermost://$page\"").1, Answer::Link("mattermost://page-address".into()));
        assert_eq!(run("read page; exit 0").1, Answer::Closed);
        assert_eq!(run("exit 127").1, Answer::Failed);
    }

    #[test]
    fn other_lines_are_skipped_and_the_read_is_bounded() {
        assert_eq!(answer_line(&b"Gtk warning\n\xff\nmattermost://h/x\n"[..]), "mattermost://h/x\n");
        assert_eq!(answer_line(&b"only noise\n"[..]), "");
        assert_eq!(answer_line(format!("mattermost://{}\n", "a".repeat(MAX_LEN)).as_bytes()), "");
        assert_eq!(answer_line(std::io::repeat(b'a')), "");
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
