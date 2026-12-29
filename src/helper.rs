// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! A long-lived helper process that does risky work, one request at a time (`src/helper_proto.rs`). It limits itself; here it is started
//! when it is first needed, ended when an answer takes too long, and started again for the next request, but not without end. Nothing in
//! this file knows what the requests are about.

use crate::helper_proto::{Id, read, write};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc::channel;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// For the start of the process, which is not the fault of any request (the system may check a new program first).
const START_TIME: Duration = Duration::from_secs(10);
/// A helper that ended this often within `WINDOW` is not started again until it is over.
const MAX_ENDS: usize = 5;
pub const WINDOW: Duration = Duration::from_secs(60);
/// After this many answers a new process takes over, long before the old one has used up the processor time of a whole life
/// (`latex-helper/src/limits.rs`).
const MAX_ANSWERS: usize = 200;

/// A program that is installed next to the app. (The tests run from deeper in target/debug: deps, or build/matterless/<hash>/out since Rust 1.101.)
pub fn beside_app(name: &str) -> Option<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let up = if cfg!(test) { 5 } else { 1 };
    std::env::current_exe().ok()?.ancestors().skip(1).take(up).map(|dir| dir.join(&file)).find(|p| p.is_file())
}

#[derive(Debug, PartialEq)]
pub enum Answer {
    Reply(Vec<u8>),
    /// The helper ended, or was ended, while it worked on this request: do not ask it again.
    Fatal,
    /// Its sandbox ended it, for a system call it does not allow: a gap in the list, or an attack. Not held against the request.
    Forbidden,
    /// The request was not worked on: there is no helper, it ended too often, or `stop` was called.
    Unavailable,
}

type Pipes = (ChildStdin, ChildStdout);

pub struct Helper {
    command: fn() -> Option<Command>,
    limit: Duration,
    max_reply: usize,
    /// None: not running. Held during a whole request, so there is one at a time.
    pipes: Mutex<Option<Pipes>>,
    /// Never held for long.
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    child: Option<Child>,
    /// When it ended without being asked to.
    ends: VecDeque<Instant>,
    stopped: bool,
    /// Of `child`.
    answers: usize,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether the sandbox on Linux ended it (SIGSYS).
#[cfg(unix)]
pub fn forbidden(status: ExitStatus) -> bool {
    std::os::unix::process::ExitStatusExt::signal(&status) == Some(if cfg!(target_os = "macos") { 12 } else { 31 })
}

#[cfg(not(unix))]
pub fn forbidden(_: ExitStatus) -> bool {
    false
}

/// Ends the process at once; a thread waits for what is left of it.
fn end(mut child: Child) {
    let _ = child.kill();
    let _ = std::thread::Builder::new().name("helper end".into()).spawn(move || child.wait());
}

impl Helper {
    /// Nothing is started yet. `limit`: the longest time for one request; `max_reply`: the most bytes in an answer.
    pub fn new(command: fn() -> Option<Command>, limit: Duration, max_reply: usize) -> Helper {
        Helper { command, limit, max_reply, pipes: Mutex::default(), state: Mutex::default() }
    }

    /// Blocks, for `limit` and the start of the process at most: never call it from the UI thread.
    pub fn ask(&self, request: Vec<u8>) -> Answer {
        let mut pipes = lock(&self.pipes);
        if lock(&self.state).child.as_mut().is_some_and(|c| !matches!(c.try_wait(), Ok(None))) {
            *pipes = None; // it ended while it had nothing to do: not the fault of this request
            self.ended();
        }
        let mut s = lock(&self.state);
        if s.answers >= MAX_ANSWERS && let Some(old) = s.child.take() {
            *pipes = None;
            end(old);
        }
        drop(s);
        let ready = match pipes.take().map_or_else(|| self.start(), Ok) {
            Ok(ready) => ready,
            Err(why) => return why,
        };
        let mut id = Id::default();
        if getrandom::fill(&mut id).is_err() {
            *pipes = Some(ready);
            return Answer::Unavailable;
        }
        let answer = self.exchange(ready, Some([&id[..], &request].concat()), self.limit);
        match answer.and_then(|(still, reply)| Some((still, reply.strip_prefix(&id)?.to_vec()))) {
            Some((still, reply)) => {
                *pipes = Some(still);
                lock(&self.state).answers += 1;
                Answer::Reply(reply)
            }
            None => self.ended(), // (also when it sent something else than the answer to this request)
        }
    }

    /// Ends the process at once, also in the middle of a request, for good. Does not block.
    pub fn stop(&self) {
        let mut s = lock(&self.state);
        s.stopped = true;
        if let Some(child) = s.child.take() {
            end(child);
        }
    }

    fn start(&self) -> Result<Pipes, Answer> {
        let mut s = lock(&self.state);
        s.ends.retain(|t| t.elapsed() < WINDOW);
        if s.stopped || s.ends.len() >= MAX_ENDS {
            return Err(Answer::Unavailable);
        }
        drop(s); // (starting a process takes a moment, and `stop` must not wait)
        let mut command = (self.command)().ok_or(Answer::Unavailable)?;
        let mut child = command.env_clear().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|_| Answer::Unavailable)?;
        let pipes = child.stdin.take().zip(child.stdout.take());
        let mut s = lock(&self.state);
        if s.stopped {
            end(child);
            return Err(Answer::Unavailable);
        }
        (s.child, s.answers) = (Some(child), 0);
        drop(s);
        match pipes.and_then(|p| self.exchange(p, None, START_TIME)) {
            Some((pipes, message)) if message.is_empty() => Ok(pipes),
            _ if self.ended() == Answer::Forbidden => Err(Answer::Forbidden),
            _ => Err(Answer::Unavailable), // (no request was made yet)
        }
    }

    /// The process is of no more use: ends it, unless `stop` did, and says what that means for a request it worked on.
    fn ended(&self) -> Answer {
        let mut s = lock(&self.state);
        let Some(mut child) = s.child.take() else { return Answer::Unavailable };
        s.ends.push_back(Instant::now());
        drop(s); // (`stop` must not wait)
        let _ = child.kill(); // (changes nothing about how it ended, if it did)
        if child.wait().is_ok_and(forbidden) { Answer::Forbidden } else { Answer::Fatal }
    }

    /// Sends `request`, if any, and waits for one message. On a thread, which ends when the pipes break: neither writing nor reading has a
    /// time limit of its own.
    fn exchange(&self, (mut to, mut from): Pipes, request: Option<Vec<u8>>, limit: Duration) -> Option<(Pipes, Vec<u8>)> {
        let (tx, rx) = channel();
        let max = size_of::<Id>() + self.max_reply;
        let work = move || {
            let reply = request.map_or(Ok(()), |r| write(&mut to, &r)).and_then(|()| read(&mut from, max));
            let _ = tx.send(reply.ok().map(|r| ((to, from), r)));
        };
        std::thread::Builder::new().name("helper pipes".into()).spawn(work).ok()?;
        rx.recv_timeout(limit).ok()?
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
impl Helper {
    pub fn pid(&self) -> Option<u32> {
        lock(&self.state).child.as_ref().map(Child::id)
    }
}

/// Whether process `pid` is gone, soon.
#[cfg(all(test, unix))]
pub fn gone(pid: u32) -> bool {
    let there = || Command::new("/bin/ps").args(["-p", &pid.to_string()]).stdout(Stdio::null()).status().unwrap().success();
    (0..200).any(|_| {
        std::thread::sleep(Duration::from_millis(10));
        !there()
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    const LIMIT: Duration = Duration::from_millis(500);

    fn sh(script: &str) -> Option<Command> {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", script]);
        Some(c)
    }

    /// Says it is ready, then sends back what it gets.
    fn echo() -> Helper {
        Helper::new(|| sh(r"printf '\000\000\000\000'; exec cat"), LIMIT, 100)
    }

    fn hangs() -> Helper {
        Helper::new(|| sh(r"printf '\000\000\000\000'; exec sleep 60"), LIMIT, 100)
    }

    #[test]
    fn one_process_answers_all_and_is_started_with_the_first() {
        let h = echo();
        assert_eq!(h.pid(), None);
        assert_eq!(h.ask(b"one".to_vec()), Answer::Reply(b"one".to_vec()));
        let pid = h.pid().unwrap();
        assert_eq!((h.ask(vec![]), h.pid()), (Answer::Reply(vec![]), Some(pid)));
        // more than may be answered: not read
        assert_eq!(h.ask(vec![0; 101]), Answer::Fatal);
        assert!(gone(pid));
        assert_eq!(h.ask(b"two".to_vec()), Answer::Reply(b"two".to_vec()));
        let pid = h.pid().unwrap();
        drop(h);
        assert!(gone(pid));
    }

    #[test]
    fn one_that_takes_too_long_is_ended_and_started_again_but_not_without_end() {
        let h = hangs();
        for n in 0..MAX_ENDS {
            let begun = Instant::now();
            assert_eq!(h.ask(vec![1]), Answer::Fatal, "{n}");
            assert!(begun.elapsed() >= LIMIT && h.pid().is_none());
        }
        assert_eq!(h.ask(vec![1]), Answer::Unavailable);
        assert_eq!(h.pid(), None);
        // the first one is over
        lock(&h.state).ends[0] -= WINDOW;
        assert_eq!((h.ask(vec![1]), h.ask(vec![1])), (Answer::Fatal, Answer::Unavailable));
    }

    #[test]
    fn one_that_its_sandbox_ends_is_told_apart() {
        // while it works, and before it is ready (`-r`: the request starts with random bytes, and a `\` as the last of them would otherwise join
        // the line's end to a next line that never comes)
        for command in [|| sh(r"printf '\000\000\000\000'; read -r x; kill -SYS $$"), || sh("kill -SYS $$")] {
            let h = Helper::new(command, START_TIME, 100); // (not `LIMIT`: on a busy computer, or while Linux writes a core dump, half a second can pass)
            assert_eq!((h.ask(b"\n".to_vec()), h.pid()), (Answer::Forbidden, None));
        }
    }

    #[test]
    fn a_new_process_takes_over_after_many_answers() {
        let h = echo();
        let ask = || (h.ask(vec![1]), h.pid().unwrap());
        let (_, first) = ask();
        assert!((1..MAX_ANSWERS).all(|_| ask() == (Answer::Reply(vec![1]), first)));
        assert!(matches!(ask(), (Answer::Reply(_), second) if second != first) && gone(first));
        assert_eq!(lock(&h.state).ends.len(), 0, "not a failure");
    }

    #[test]
    fn stopped_it_ends_in_the_middle_of_a_request_and_for_good() {
        let h = hangs();
        std::thread::scope(|s| {
            let asked = s.spawn(|| h.ask(vec![1]));
            let pid = loop {
                if let Some(p) = h.pid() {
                    break p;
                }
                std::thread::yield_now();
            };
            let begun = Instant::now();
            h.stop();
            assert!(begun.elapsed() < Duration::from_millis(100), "the UI thread calls it");
            assert_eq!(asked.join().unwrap(), Answer::Unavailable); // (not the fault of the request)
            assert!(gone(pid));
        });
        assert_eq!((h.ask(vec![1]), h.pid()), (Answer::Unavailable, None));
    }

    #[test]
    fn the_request_is_not_blamed_for_what_it_did_not_do() {
        // killed while it had nothing to do
        let h = echo();
        h.ask(vec![]);
        let pid = h.pid().unwrap();
        Command::new("/bin/kill").args(["-9", &pid.to_string()]).status().unwrap();
        while lock(&h.state).child.as_mut().unwrap().try_wait().unwrap().is_none() {
            std::thread::yield_now();
        }
        assert_eq!(h.ask(vec![7]), Answer::Reply(vec![7]));
        // never ready, or not there
        for command in [|| sh("exit 1"), || Some(Command::new("/no/such/program")), || None] {
            assert_eq!(Helper::new(command, LIMIT, 100).ask(vec![1]), Answer::Unavailable);
        }
    }

    #[test]
    fn what_was_not_asked_for_is_no_answer() {
        // ready, and at once an answer to a request that was not made; then it would send back what it gets
        let h = Helper::new(|| sh(r"printf '\000\000\000\000\011\000\000\000123456789'; exec cat"), LIMIT, 100);
        assert_eq!((h.ask(vec![1]), h.pid()), (Answer::Fatal, None));
        let h = Helper::new(|| sh(r"printf '\001\000\000\0001'; exec cat"), LIMIT, 100);
        assert_eq!((h.ask(vec![1]), h.pid()), (Answer::Unavailable, None));
    }

    #[test]
    fn it_gets_nothing_of_the_apps_environment() {
        let h = Helper::new(|| sh(r#"[ -z "$HOME$CARGO_MANIFEST_DIR" ] && printf '\000\000\000\000'; exec cat"#), LIMIT, 100);
        assert_eq!(h.ask(vec![1]), Answer::Reply(vec![1]));
    }
}
