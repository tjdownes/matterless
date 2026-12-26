// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Shuts `matterless-latex` and `matterless-pdf` in and tries out that it holds.
//!
//! - macOS: the app starts them under `sandbox-exec` (`src/helper.sb`), which cannot be left again. `seal` checks that it is there.
//! - Linux: the program does it itself, in two steps, because Landlock holds only for threads started later, and starting a thread is not
//!   allowed in the end. `landlock` comes first (no files, TCP or signals to others; what the kernel knows of it), then `seal`, when all
//!   threads run: two seccomp filters for all of them. The first answers a forbidden call with `REFUSED`, so that this can be tried
//!   out; the second ends the process instead. None of it can be undone.
#![allow(unsafe_code)]

/// A crash ends the process quietly, with exit code 4: a system crash report could carry pieces of the document. (On Linux after `seal` an
/// abort needs a forbidden call, so there the filter ends it. A stack overflow does not.)
pub fn no_crash_reports() {
    extern "C" fn end(_: libc::c_int) {
        // SAFETY: async-signal-safe, ends the process
        unsafe { libc::_exit(4) }
    }
    for s in [libc::SIGSEGV, libc::SIGBUS, libc::SIGILL, libc::SIGTRAP, libc::SIGFPE, libc::SIGABRT, libc::SIGSYS] {
        // SAFETY: a zeroed `sigaction` is valid; the handler runs on the spare stack Rust gives every thread, so a full stack is covered
        unsafe {
            let mut a: libc::sigaction = std::mem::zeroed();
            a.sa_sigaction = end as *const () as usize;
            a.sa_flags = libc::SA_ONSTACK;
            libc::sigaction(s, &a, std::ptr::null_mut());
        }
    }
}

/// None: the sandbox or a limit on files or processes is missing, and nothing must be read. After those limits are set.
#[cfg(target_os = "macos")]
pub fn seal() -> Option<()> {
    let root = std::fs::File::open("/").is_ok(); // (the sandbox lets this one be read, the limit does not)
    let seen = std::fs::metadata("/private/etc/passwd").is_ok(); // (everybody may; the sandbox only tells that it is there)
    // SAFETY: plain system calls; a child, if there is one after all, ends at once
    let (socket, child) = unsafe { (libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0), libc::fork()) };
    if child == 0 {
        unsafe { libc::_exit(0) }
    }
    (!root && !seen && socket < 0 && child < 0).then_some(())
}

#[cfg(target_os = "linux")]
pub use linux::{break_out, landlock, seal};

#[cfg(target_os = "linux")]
mod linux {
    use landlock::{ABI, Access, AccessFs, AccessNet, RestrictionStatus, Ruleset, RulesetAttr, Scope};
    use seccompiler::{BpfProgram, SeccompAction, SeccompCmpArgLen::Dword, SeccompCmpOp, SeccompCondition, SeccompFilter, SeccompRule, apply_filter_all_threads};
    use std::io;

    /// The answer to a forbidden call: an error that none of the calls in `TRIES` gives by itself.
    const REFUSED: i32 = libc::EDOM;

    /// What both programs need once their threads run, found by tracing their tests (docs/decisions.md). `install` narrows three of them.
    const ALLOWED: [libc::c_long; 17] = [
        libc::SYS_read,
        libc::SYS_write,
        // memory (glibc's allocator, the stacks of threads that end)
        libc::SYS_brk,
        libc::SYS_mmap,
        libc::SYS_mprotect,
        libc::SYS_mremap,
        libc::SYS_munmap,
        libc::SYS_madvise,
        // threads that wait for each other
        libc::SYS_futex,
        libc::SYS_sched_yield,
        // clocks (a system call only for processor time and on machines without a fast clock), the time limit, random hash keys
        libc::SYS_clock_gettime,
        libc::SYS_prlimit64,
        libc::SYS_getrandom,
        // the end of a thread or the process
        libc::SYS_rt_sigprocmask,
        libc::SYS_sigaltstack,
        libc::SYS_exit,
        libc::SYS_exit_group,
    ];

    /// The second layer. A kernel without Landlock, or with an old one, enforces less of it or nothing: `seal` does not rely on it.
    pub fn landlock() -> Option<RestrictionStatus> {
        // SAFETY: plain arguments. No core file, whatever collects them (it ignores `RLIMIT_CORE`); no other process of the user may look in.
        if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0 {
            return None;
        }
        let all = Ruleset::default().handle_access(AccessFs::from_all(ABI::V6)).ok()?.handle_access(AccessNet::from_all(ABI::V6)).ok()?;
        all.scope(Scope::from_all(ABI::V6)).ok()?.create().ok()?.restrict_self().ok()
    }

    /// None: a filter could not be set or does not hold, and nothing must be read.
    pub fn seal() -> Option<()> {
        install(SeccompAction::Errno(REFUSED as u32), &[libc::SYS_seccomp, libc::SYS_prctl])?; // (for the second)
        if !TRIES.iter().all(|(_, call)| call().is_err_and(|e| e.raw_os_error() == Some(REFUSED))) {
            return None;
        }
        // The stricter answer of the two counts, so opening a file stays refused, but does not end the process: glibc's allocator tries to
        // read /proc/sys/vm/overcommit_memory when it gives back memory, and does without.
        install(SeccompAction::KillProcess, &[libc::SYS_openat])
    }

    fn install(otherwise: SeccompAction, also: &[libc::c_long]) -> Option<()> {
        let only = |arg, op, value: libc::c_int| SeccompCondition::new(arg, Dword, op, value as u64);
        let not_executable = || only(2, SeccompCmpOp::MaskedEq(libc::PROT_EXEC as u64), 0);
        let mut rules: std::collections::BTreeMap<_, _> = ALLOWED.iter().chain(also).map(|call| (*call, vec![])).collect();
        rules.insert(libc::SYS_mmap, vec![SeccompRule::new(vec![not_executable().ok()?]).ok()?]);
        rules.insert(libc::SYS_mprotect, vec![SeccompRule::new(vec![not_executable().ok()?]).ok()?]);
        // its own processor time: the same call can also limit, and so end, other processes of the user
        let own_time = vec![only(0, SeccompCmpOp::Eq, 0).ok()?, only(1, SeccompCmpOp::Eq, libc::RLIMIT_CPU as i32).ok()?];
        rules.insert(libc::SYS_prlimit64, vec![SeccompRule::new(own_time).ok()?]);
        let filter = SeccompFilter::new(rules, otherwise, SeccompAction::Allow, std::env::consts::ARCH.try_into().ok()?).ok()?;
        apply_filter_all_threads(&BpfProgram::try_from(filter).ok()?).ok()
    }

    type Try = (&'static str, fn() -> io::Result<()>);

    /// Harmless if they work after all: the paths do not exist, signal 0 only asks, and a child ends at once.
    const TRIES: [Try; 14] = [
        ("open", || std::fs::File::open("/dev/null").map(drop)),
        ("unlink", || std::fs::remove_file("/no/such/file")),
        ("rename", || std::fs::rename("/no/such/file", "/no/such/other")),
        ("mkdir", || std::fs::create_dir("/no/such/dir")),
        ("symlink", || std::os::unix::fs::symlink("/", "/no/such/link")),
        // SAFETY (all below): plain system calls with valid, null-terminated paths
        ("chmod", || done(unsafe { libc::chmod(c"/no/such/file".as_ptr(), 0) })),
        ("truncate", || done(unsafe { libc::truncate(c"/no/such/file".as_ptr(), 0) })),
        ("socket", || std::net::UdpSocket::bind("127.0.0.1:0").map(drop)),
        ("kill", || done(unsafe { libc::kill(1, 0) })),
        // (process 0, no arguments)
        ("ptrace", || done(unsafe { libc::syscall(libc::SYS_ptrace, libc::PTRACE_ATTACH, 0, 0, 0) } as libc::c_int)),
        ("mount", || done(unsafe { libc::syscall(libc::SYS_mount, 0, 0, 0, 0, 0) } as libc::c_int)),
        ("io_uring", || done(unsafe { libc::syscall(libc::SYS_io_uring_setup, 0, 0) } as libc::c_int)),
        ("exec", || done(unsafe { libc::execv(c"/no/such/file".as_ptr(), [std::ptr::null()].as_ptr()) })),
        ("fork", || {
            let child = unsafe { libc::fork() };
            if child == 0 {
                unsafe { libc::_exit(0) }
            }
            done(child)
        }),
    ];

    fn done(result: libc::c_int) -> io::Result<()> {
        if result < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    /// For tests: `--break-out=<name>` makes a sealed debug build do one of `TRIES` (a release build has no such switch).
    pub fn break_out() {
        if cfg!(debug_assertions)
            && let Some(name) = std::env::args().find_map(|a| Some(a.strip_prefix("--break-out=")?.to_string()))
            && let Some((_, call)) = TRIES.iter().find(|(n, _)| *n == name)
        {
            let _ = call();
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Otherwise `seal` could take the answer of an open system for that of the filter.
        #[test]
        fn nothing_is_refused_before() {
            for (name, call) in TRIES {
                assert_ne!(call().err().and_then(|e| e.raw_os_error()), Some(REFUSED), "{name}");
            }
        }

        /// Without the filters, so on a kernel that has it. (For good, so in a process of its own.)
        #[test]
        fn landlock_alone_keeps_files_as_they_are() {
            let run = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", "--ignored", "sandbox::linux::tests::landlocked"]).output().unwrap();
            assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stdout));
        }

        #[test]
        #[ignore = "run by landlock_alone_keeps_files_as_they_are"]
        fn landlocked() {
            let file = std::env::temp_dir().join(format!("matterless-landlock-{}", std::process::id()));
            std::fs::write(&file, "").unwrap();
            let there = landlock().unwrap().landlock;
            println!("{there:?}");
            let kept = std::fs::remove_file(&file).is_err_and(|e| e.raw_os_error() == Some(libc::EACCES));
            assert_eq!(kept, matches!(there, landlock::LandlockStatus::Available { .. }));
        }
    }
}
