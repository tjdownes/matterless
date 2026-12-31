// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! What this process may use, whatever a file does to FFmpeg. The sandbox (`src/helper.sb`) is around it; these hold inside.

use std::time::Duration;

/// Most processor time for one step (opening the file, the next picture, a jump), in seconds, all threads together. `Session::next` comes
/// back every half second, so only a decoder that does not come back gets there.
const STEP: u64 = 10;
/// Most memory, in bytes: what the app allows too (`MAX_RSS_KIB`), but it looks only every now and then.
/// shortcut: seen between two steps only; FFmpeg takes its memory from the system itself, and macOS has no limit that works (`RLIMIT_AS`).
const MEMORY: u64 = 1536 << 20;

/// Most processor time without a picture or a sound to show for it, all threads together: a jump into a file with one keyframe decodes all
/// that comes before, and a hostile file could be made to keep a processor busy for hours.
const FRUITLESS: Duration = Duration::from_secs(120);

pub fn fruitless() -> Duration {
    // for tests (a release build has no such switch)
    if cfg!(debug_assertions) && std::env::args().any(|a| a == "--no-patience") { Duration::ZERO } else { FRUITLESS }
}

/// Before anything is read, and before any thread starts. The limits but the processor time are for good.
#[cfg(target_os = "macos")]
pub fn set() -> Result<(), String> {
    crate::sandbox::no_crash_reports();
    for what in [libc::RLIMIT_NOFILE, libc::RLIMIT_FSIZE, libc::RLIMIT_NPROC, libc::RLIMIT_CORE] {
        limit(what, 0, 0)?;
    }
    renew()?;
    crate::sandbox::seal().ok_or("the lock-down does not hold".into())
}

#[cfg(not(target_os = "macos"))]
pub fn set() -> Result<(), String> {
    Err("there is no sandbox for it on this system".into()) // mtl-ff4v.1
}

fn limit(what: libc::c_int, soft: u64, hard: u64) -> Result<(), String> {
    // SAFETY: a plain system call that reads one struct
    let set = unsafe { libc::setrlimit(what as _, &libc::rlimit { rlim_cur: soft, rlim_max: hard }) };
    if set == 0 { Ok(()) } else { Err(format!("cannot lock down: {}", std::io::Error::last_os_error())) }
}

fn used() -> libc::rusage {
    // SAFETY: fills one struct of plain numbers
    unsafe {
        let mut u: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut u);
        u
    }
}

/// The most physical memory this process has had, as macOS charges it: compressed pages count too. 0 if it does not say.
#[cfg(target_os = "macos")]
fn footprint() -> u64 {
    // SAFETY: V4 fills one `rusage_info_v4`, a struct of plain numbers; the pointer type in the signature is only nominal
    unsafe {
        let mut u: libc::rusage_info_v4 = std::mem::zeroed();
        let ok = libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V4, (&raw mut u).cast()) == 0;
        if ok { u.ri_lifetime_max_phys_footprint } else { 0 }
    }
}

#[cfg(not(target_os = "macos"))]
fn footprint() -> u64 {
    0
}

/// The processor time of this process so far.
pub fn time_used() -> Duration {
    let u = used();
    [u.ru_utime, u.ru_stime].map(|t| Duration::new(t.tv_sec as u64, t.tv_usec as u32 * 1000)).iter().sum()
}

/// Before each step.
pub fn renew() -> Result<(), String> {
    let used = used();
    // the larger of the two: the peak of resident memory misses what the system has compressed
    if footprint().max(used.ru_maxrss as u64) > MEMORY {
        return Err("it needs too much memory".into());
    }
    limit(libc::RLIMIT_CPU as _, (used.ru_utime.tv_sec + used.ru_stime.tv_sec) as u64 + 1 + STEP, libc::RLIM_INFINITY)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::process::{Command, Output};

    /// Runs the ignored test `name` in a process of its own, because the limits are for good; with or without the app's sandbox.
    fn alone(name: &str, sandbox: bool) -> Output {
        let me = std::env::current_exe().unwrap().canonicalize().unwrap();
        let mut c = Command::new(if sandbox { "/usr/bin/sandbox-exec".as_ref() } else { me.as_path() });
        if sandbox {
            c.arg("-D").arg(format!("HELPER={}", me.display())).args(["-p", concat!(include_str!("../../src/helper.sb"), include_str!("../../src/ffmpeg.sb"))]).arg(&me);
        }
        c.args(["--exact", "--ignored", "--nocapture", "--test-threads=1", &format!("limits::tests::{name}")]).output().unwrap()
    }

    #[test]
    fn the_limits_hold() {
        use std::os::unix::process::ExitStatusExt;
        let shut = alone("nothing_opens", true);
        assert!(shut.status.success(), "{}", String::from_utf8_lossy(&shut.stdout));
        assert_eq!(alone("spins", true).status.signal(), Some(libc::SIGXCPU));
        assert_eq!(alone("aborts", true).status.code(), Some(4));
        assert!(alone("takes_too_much", true).status.success());
        // without the sandbox it says so, and nothing is read
        assert!(!alone("nothing_opens", false).status.success());
    }

    #[test]
    #[ignore = "run by the_limits_hold"]
    fn nothing_opens() {
        set().unwrap();
        assert!(std::fs::File::open("/").is_err() && std::fs::metadata("/private/etc/passwd").is_err_and(|e| e.raw_os_error() == Some(libc::EPERM)));
        assert!(std::fs::remove_file(std::env::args().next().unwrap()).is_err_and(|e| e.raw_os_error() == Some(libc::EPERM)));
        assert!(std::net::UdpSocket::bind("127.0.0.1:0").is_err() && Command::new("/usr/bin/true").status().is_err());
    }

    #[test]
    #[ignore = "run by the_limits_hold"]
    fn spins() {
        set().unwrap();
        limit(libc::RLIMIT_CPU as _, 1, libc::RLIM_INFINITY).unwrap(); // (ten seconds are long for a test)
        loop {
            std::hint::spin_loop();
        }
    }

    #[test]
    #[ignore = "run by the_limits_hold"]
    fn takes_too_much() {
        set().unwrap();
        let v = vec![1u8; MEMORY as usize];
        // Wired: else a busy system compresses some of it before all is there, and the peak of resident memory stays under the limit.
        // SAFETY: the pages of `v`, which lives until the process ends the test
        assert_eq!(unsafe { libc::mlock(v.as_ptr().cast(), v.len()) }, 0, "{}", std::io::Error::last_os_error());
        assert!(footprint() > MEMORY, "the sandbox does not let it ask: {}", footprint());
        assert!(renew().is_err_and(|e| e.contains("memory")));
        std::hint::black_box(v);
    }

    #[test]
    #[ignore = "run by the_limits_hold"]
    fn aborts() {
        set().unwrap();
        std::process::abort();
    }
}
