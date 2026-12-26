// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! One running matterless per user on Windows and Linux (spec 072, mtl-ff4v.13): a second launch, usually a `mattermost://` link opened
//! by the OS, hands the link to the running one and exits. (macOS needs none: LaunchServices does it.)
//!
//! The first instance holds an exclusive advisory lock on `instance.lock` (std `File::try_lock`: the OS drops it when the process ends,
//! even by a crash, so it cannot get stuck), listens on 127.0.0.1 on a random port and writes `<port> <token>` to `instance` (owner-only
//! on Unix; under `%LOCALAPPDATA%` on Windows, which only the user can read). A second launch that cannot take the lock reads that file
//! and sends `<token>\n<link>\n` (an empty link means "just raise the window"). The port is open to every local user, so the 128-bit
//! random token is what authorises a message; the link is still checked by `extlink` and `permalink` afterwards like any other.
//! shortcut: the listener serves one connection at a time and gives each 2 s in all, so a local process that connects and stays silent can
//! delay links by 2 s per connection; a link that arrives while the app is closing is acknowledged but never shown (it cannot inject one without the token); upgrade to a per-user named pipe / Unix socket when a
//! Windows or Linux user needs it. The runtime directory is trusted to be the user's own (`$XDG_RUNTIME_DIR` or the data folder).

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::extlink::MAX_LEN;

const IO_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a second launch waits for an instance that holds the lock but is not listening yet (it is starting).
const WAIT: Duration = Duration::from_secs(3);

/// What `start` decided for this process.
pub enum Start {
    /// This is the one instance: keep the guard until exit.
    Primary(Guard),
    /// Another instance took the message: exit now.
    Delivered,
    /// Single instance is not available (no folder, no lock support, the other one is stuck): run normally.
    Alone,
}

/// Holds the lock for the life of the process and removes the port file at a normal exit (a crash leaves it; the next instance replaces it).
pub struct Guard {
    info: PathBuf,
    _lock: File, // dropped after `drop` has run, so the file is gone before the lock is released
}

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.info);
    }
}

/// `link` is what this launch was asked to open (already accepted by `extlink::accept`). `handler` runs on the listener thread for every
/// message another launch delivers: `Some(link)` or `None` for "raise the window".
pub fn start(link: Option<&str>, handler: impl Fn(Option<String>) + Send + 'static) -> Start {
    let attempt = dir().ok_or_else(|| io::Error::other("no folder for the lock")).and_then(|d| start_in(&d, link, handler));
    attempt.unwrap_or_else(|e| {
        crate::store::debug(|| format!("single instance is off: {e}"));
        Start::Alone
    })
}

fn dir() -> Option<PathBuf> {
    dirs::runtime_dir().or_else(dirs::data_local_dir).map(|d| d.join("matterless"))
}

fn start_in(dir: &Path, link: Option<&str>, handler: impl Fn(Option<String>) + Send + 'static) -> io::Result<Start> {
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)?;
    let lock = open(&dir.join("instance.lock"), false)?;
    let deadline = Instant::now() + WAIT;
    loop {
        match lock.try_lock() {
            Ok(()) => return serve(dir, lock, handler),
            Err(TryLockError::WouldBlock) if send(dir, link).is_ok() => return Ok(Start::Delivered),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            Err(TryLockError::WouldBlock) => return Err(io::Error::other("the running instance did not answer")),
            Err(TryLockError::Error(e)) => return Err(e),
        }
    }
}

/// Owner-only file (mode 0600 on Unix).
fn open(path: &Path, truncate: bool) -> io::Result<File> {
    let mut o = OpenOptions::new();
    o.read(true).write(true).create(true).truncate(truncate);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path)
}

/// We hold the lock: any port file is stale. Listen first, then publish the port, so a reader of the file can always connect.
fn serve(dir: &Path, lock: File, handler: impl Fn(Option<String>) + Send + 'static) -> io::Result<Start> {
    let info = dir.join("instance");
    let _ = fs::remove_file(&info);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let token = token()?;
    let tmp = dir.join("instance.tmp");
    let mut f = open(&tmp, true)?;
    writeln!(f, "{} {token}", listener.local_addr()?.port())?;
    drop(f);
    fs::rename(&tmp, &info)?;
    std::thread::Builder::new().name("single-instance".into()).spawn(move || {
        for c in listener.incoming() {
            let Ok(mut c) = c else {
                std::thread::sleep(Duration::from_millis(100)); // e.g. out of file handles: do not spin
                continue;
            };
            let _ = c.set_write_timeout(Some(IO_TIMEOUT));
            // the cap and the deadline bound what a hostile peer can make us read and for how long; the reply goes out only after the handler has the link
            let r = Deadline { s: &c, end: Instant::now() + IO_TIMEOUT };
            if let Some(m) = read_request(BufReader::new(r.take(MAX_LEN as u64 + 128)), &token) {
                handler(m);
                let _ = c.write_all(b"ok\n");
            }
        }
    })?;
    Ok(Start::Primary(Guard { info, _lock: lock }))
}

/// A stream whose reads all have to finish by `end` (a plain read timeout restarts with every byte a slow peer sends).
struct Deadline<'a> {
    s: &'a TcpStream,
    end: Instant,
}

impl Read for Deadline<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.end.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()).ok_or(io::ErrorKind::TimedOut)?;
        self.s.set_read_timeout(Some(left))?;
        self.s.read(buf)
    }
}

/// 128 random bits from the OS, as hex.
fn token() -> io::Result<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(io::Error::other)?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn send(dir: &Path, link: Option<&str>) -> io::Result<()> {
    let text = fs::read_to_string(dir.join("instance"))?;
    let bad = || io::Error::other("bad port file");
    let (port, token) = text.trim().split_once(' ').ok_or_else(bad)?;
    let mut c = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port.parse().map_err(|_| bad())?)), IO_TIMEOUT)?;
    c.set_read_timeout(Some(IO_TIMEOUT))?;
    c.set_write_timeout(Some(IO_TIMEOUT))?;
    writeln!(c, "{token}\n{}", link.unwrap_or(""))?;
    let mut reply = String::new();
    BufReader::new(c).read_line(&mut reply)?;
    if reply == "ok\n" { Ok(()) } else { Err(io::Error::other("refused")) }
}

/// The message of one connection: `None` when the token is wrong (nothing is done, nothing is answered); otherwise `Some(link)`, where
/// the link is `None` for an empty or unacceptable one (the window is still raised).
fn read_request(mut r: impl BufRead, token: &str) -> Option<Option<String>> {
    let (mut got, mut link) = (String::new(), String::new());
    r.read_line(&mut got).ok()?;
    if !same(got.trim_end(), token) {
        return None;
    }
    r.read_line(&mut link).ok()?;
    Some(crate::extlink::accept(&link))
}

/// Equal without stopping at the first difference.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Sender, channel};

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("matterless-inst-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    fn primary(d: &Path, tx: Sender<Option<String>>) -> Guard {
        match start_in(d, None, move |m| tx.send(m).unwrap()).unwrap() {
            Start::Primary(g) => g,
            _ => panic!("expected to be the first instance"),
        }
    }

    #[test]
    fn the_request_needs_the_token_and_a_good_link() {
        let req = |s: &str| read_request(s.as_bytes(), "tok");
        assert_eq!(req("tok\nmattermost://h/t/channels/c\n"), Some(Some("mattermost://h/t/channels/c".into())));
        assert_eq!(req("tok\n\n"), Some(None)); // raise only
        assert_eq!(req("tok\n"), Some(None));
        assert_eq!(req("tok\nhttps://evil/\n"), Some(None)); // right token, wrong kind of link: raised, link dropped
        assert_eq!(req("nope\nmattermost://h/x\n"), None);
        assert_eq!(req("toK\nmattermost://h/x\n"), None);
        assert_eq!(req("tokx\nmattermost://h/x\n"), None);
        assert_eq!(req("mattermost://h/x\n"), None);
        assert_eq!(req(""), None);
        let long = format!("tok\nmattermost://h/{}\n", "a".repeat(MAX_LEN));
        assert_eq!(read_request(BufReader::new(long.as_bytes().take(MAX_LEN as u64 + 128)), "tok"), Some(None)); // capped, then refused
    }

    #[test]
    fn a_second_launch_hands_its_link_over_and_a_crash_leaves_no_lock() {
        let d = tmp("flow");
        let (tx, rx) = channel();
        let g = primary(&d, tx);
        assert!(matches!(start_in(&d, Some("mattermost://h/t/channels/a"), |_| panic!("not the first")).unwrap(), Start::Delivered));
        assert_eq!(rx.recv().unwrap().as_deref(), Some("mattermost://h/t/channels/a"));
        assert!(matches!(start_in(&d, None, |_| panic!()).unwrap(), Start::Delivered));
        assert_eq!(rx.recv().unwrap(), None);
        // a stale port file from a crash is replaced by the next first instance
        // the lock can outlive the guard for a moment: a child process another test starts holds a copy until it has exec'd
        let held = g._lock.try_clone().unwrap();
        drop(g);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(held);
        });
        fs::write(d.join("instance"), "1 stale\n").unwrap(); // nobody answers there, as after a crash
        let (tx2, rx2) = channel();
        let _g2 = primary(&d, tx2);
        assert!(matches!(start_in(&d, Some("mattermost://h/x"), |_| panic!()).unwrap(), Start::Delivered));
        assert_eq!(rx2.recv().unwrap().as_deref(), Some("mattermost://h/x"));
        let _ = fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn the_files_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmp("perm");
        let (tx, _rx) = channel();
        let _g = primary(&d, tx);
        for (f, mode) in [("", 0o700), ("/instance", 0o600), ("/instance.lock", 0o600)] {
            let m = fs::metadata(format!("{}{f}", d.display())).unwrap().permissions().mode() & 0o777;
            assert_eq!(m, mode, "{f}");
        }
        let _ = fs::remove_dir_all(&d);
    }
}
