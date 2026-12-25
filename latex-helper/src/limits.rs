// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! What this process may use, whatever a formula does. All unsafe code of this crate is here, in `inherited` and in `sandbox`.
//!
//! - Memory: the allocator below ends the process before it goes over `MEMORY`. It is ours because macOS has no limit that
//!   works: `RLIMIT_AS` and `RLIMIT_DATA` are accepted there, but 2 GB in small pieces went past them (measured on macOS 27). Linux
//!   (`RLIMIT_AS`) and Windows (a job object) limit the process as well.
//! - Files and network: on macOS and Linux what the app left open for its children is closed (the system's graphics code does that with its
//!   caches), and nothing new can be opened (`RLIMIT_NOFILE` 0, checked). Stdin, stdout and stderr stay. On macOS and Linux a sandbox
//!   refuses every other use of files, the network and processes too (`sandbox`). On Windows that rests on this program having no code for
//!   it; there no other process can be started.
//! - Time: `RLIMIT_CPU` (macOS, Linux) ends a formula that needs too much processor time. The app's clock ends what is left (Windows, a
//!   process that hangs).
//! - Traces: on macOS and Linux a crash, also a stack overflow, is a plain exit, so macOS writes no crash report; there is no core file.
//!   (On Linux, once the program is sealed, the sandbox ends one that aborts: SIGSYS.)

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// The exit code when there is no more memory.
const OUT_OF_MEMORY: i32 = 3;

/// Most memory on the heap, in bytes. (Formulas within the limits of the parser and of `draw` stay below 40 MB.)
const MEMORY: usize = 256 << 20;
/// The same for the whole process, where the system can limit it: with the program itself, its stacks and what the allocator sets aside.
#[cfg(not(target_os = "macos"))]
const PROCESS_MEMORY: usize = 2 * MEMORY;

/// Most processor time of a whole life, in seconds, and nothing in the process can raise it. Never reached by honest work: the app starts a
/// new process after 200 formulas of at most two seconds each (`MAX_ANSWERS` in `src/helper.rs`).
#[cfg(unix)]
const LIFE: u64 = 600;

struct Capped;

#[global_allocator]
static HEAP: Capped = Capped;
static USED: AtomicUsize = AtomicUsize::new(0);

/// What an allocation is counted as: with 16 bytes of the allocator's own (one byte takes 32 from glibc), or many tiny ones would count for
/// far less than they take.
fn cost(layout: Layout) -> usize {
    (layout.size().max(layout.align()) + 16).next_multiple_of(16)
}

/// Ends the process at once: nothing is cleaned up, allocated or reported.
#[allow(unsafe_code)]
fn quit(code: i32) -> ! {
    // SAFETY: no arguments but the code; `_exit` may be called anywhere, also in a signal handler and in an allocator.
    #[cfg(unix)]
    unsafe {
        libc::_exit(code)
    }
    // SAFETY: the handle is this process itself.
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        let _ = TerminateProcess(GetCurrentProcess(), code as u32);
        std::process::abort()
    }
}

// SAFETY: every call goes to the system's allocator unchanged, or does not return. (The provided `realloc` and `alloc_zeroed` are built on
// these two, so they count the same.)
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Capped {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if USED.fetch_add(cost(layout), Relaxed).saturating_add(cost(layout)) > MEMORY {
            quit(OUT_OF_MEMORY);
        }
        let at = unsafe { System.alloc(layout) };
        if at.is_null() {
            quit(OUT_OF_MEMORY); // the limit of the whole process came first
        }
        at
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        USED.fetch_sub(cost(layout), Relaxed);
        unsafe { System.dealloc(at, layout) }
    }
}

/// Before anything is read. None: a limit could not be set, and nothing must be drawn.
#[cfg(unix)]
pub fn set() -> Option<()> {
    use rustix::process::{Resource, Rlimit, setrlimit};
    crate::inherited::close()?;
    #[cfg(target_os = "linux")]
    crate::sandbox::landlock()?;
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    crate::sandbox::no_crash_reports();
    let limit = |what, n: usize| setrlimit(what, Rlimit { current: Some(n as u64), maximum: Some(n as u64) }).ok();
    limit(Resource::Nofile, 0)?;
    limit(Resource::Fsize, 0)?;
    #[cfg(target_os = "macos")] // (on Linux threads count too, and `seal` forbids new ones)
    limit(Resource::Nproc, 0)?;
    limit(Resource::Core, 0)?; // (a core file would hold message text)
    #[cfg(not(target_os = "macos"))]
    limit(Resource::As, PROCESS_MEMORY)?;
    renew_time()?;
    (std::fs::File::open("/dev/null").is_err() && std::net::UdpSocket::bind("127.0.0.1:0").is_err()).then_some(())
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub use crate::sandbox::seal;

/// There is no sandbox here (docs/decisions.md).
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn seal() -> Option<()> {
    Some(())
}

/// From now on, this process may use one to two more seconds of processor time, but no more than `LIFE` in all.
#[cfg(unix)]
pub fn renew_time() -> Option<()> {
    use rustix::process::{Resource, Rlimit, setrlimit};
    let used = rustix::time::clock_gettime(rustix::time::ClockId::ProcessCPUTime).tv_sec as u64;
    setrlimit(Resource::Cpu, Rlimit { current: Some((used + 2).min(LIFE)), maximum: Some(LIFE) }).ok()
}

#[cfg(windows)]
#[allow(unsafe_code)]
pub fn set() -> Option<()> {
    use windows::Win32::System::{JobObjects::*, Threading::GetCurrentProcess};
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION { ProcessMemoryLimit: PROCESS_MEMORY, ..Default::default() };
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    limits.BasicLimitInformation.ActiveProcessLimit = 1;
    // SAFETY: plain calls with valid arguments; `limits` outlives the call that reads it, and the size is its own. The job's handle is left
    // open on purpose, for as long as this process runs.
    unsafe {
        let job = CreateJobObjectW(None, None).ok()?;
        SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size_of_val(&limits) as u32).ok()?;
        AssignProcessToJobObject(job, GetCurrentProcess()).ok()
    }
}

#[cfg(windows)]
pub fn renew_time() -> Option<()> {
    Some(())
}

/// The processor time of this thread: time by the clock would count against a formula that only waits for a busy machine.
#[cfg(unix)]
pub fn time_used() -> std::time::Duration {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
    std::time::Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}

/// shortcut: time by the clock, so a busy machine can lose a large formula; `GetThreadTimes` (more unsafe code) if that is ever seen
#[cfg(windows)]
pub fn time_used() -> std::time::Duration {
    static START: std::sync::LazyLock<std::time::Instant> = std::sync::LazyLock::new(std::time::Instant::now);
    START.elapsed()
}

/// The memory in use.
#[cfg(test)]
pub fn memory() -> usize {
    USED.load(Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, ExitStatus};

    /// Runs the ignored test `name` in a process of its own: the limits are for good.
    fn alone(name: &str) -> ExitStatus {
        Command::new(std::env::current_exe().unwrap()).args(["--exact", "--ignored", &format!("limits::tests::{name}")]).output().unwrap().status
    }

    #[test]
    fn the_limits_hold() {
        #[cfg(unix)]
        let each = [("nothing_opens", 0), ("tiny_pieces", OUT_OF_MEMORY), ("aborts", 4)];
        #[cfg(windows)]
        let each = [("the_job_holds", 0), ("tiny_pieces", OUT_OF_MEMORY)];
        for (name, code) in each {
            assert_eq!(alone(name).code(), Some(code), "{name}");
        }
    }

    /// Memory that `Capped` does not count, and other processes.
    #[cfg(windows)]
    #[test]
    #[ignore = "run by the_limits_hold"]
    #[allow(unsafe_code)]
    fn the_job_holds() {
        let starts = || Command::new(std::env::current_exe().unwrap()).arg("--list").output().is_ok_and(|o| o.status.success());
        let all = Layout::from_size_align(PROCESS_MEMORY, 16).unwrap();
        // SAFETY: the size is not 0, and what was given out goes back once, with the same layout.
        let fits = || unsafe {
            let at = System.alloc(all);
            if !at.is_null() {
                System.dealloc(at, all);
            }
            !at.is_null()
        };
        assert!(starts() && fits());
        set().unwrap();
        assert!(!starts() && !fits());
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "run by the_limits_hold"]
    fn nothing_opens() {
        assert!(std::fs::File::open("/dev/null").is_ok());
        set().unwrap();
        assert!(std::fs::File::open("/dev/null").is_err() && std::fs::File::create("/tmp/matterless-latex-test").is_err());
        assert!(std::net::UdpSocket::bind("127.0.0.1:0").is_err() && std::net::TcpStream::connect("127.0.0.1:9").is_err_and(|e| e.raw_os_error() == Some(libc::EMFILE)));
    }

    /// They take more than their size: the limit of the process may come first, and ends it the same way.
    #[test]
    #[ignore = "run by the_limits_hold"]
    fn tiny_pieces() {
        set().unwrap();
        for _ in 0..MEMORY / 16 {
            std::mem::forget(std::hint::black_box(Box::new(1u8)));
        }
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "run by the_limits_hold"]
    fn aborts() {
        set().unwrap();
        std::process::abort();
    }
}
