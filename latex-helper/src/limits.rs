// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! What this process may use, whatever a formula does. All unsafe code of this crate is here.
//!
//! - Memory: the allocator below refuses to go over `MEMORY`, and Rust then ends the process. It is ours because macOS has no limit that
//!   works: `RLIMIT_AS` and `RLIMIT_DATA` are accepted there, but 2 GB in small pieces went past them (measured on macOS 27). Linux
//!   (`RLIMIT_AS`) and Windows (a job object) limit the process as well.
//! - Files and network: on macOS and Linux nothing new can be opened (`RLIMIT_NOFILE` 0). On Windows that rests on this program having no
//!   code for it; there no other process can be started.
//! - Time: the app ends this process when a formula takes too long. `RLIMIT_CPU` (macOS, Linux) is for when the app cannot.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// Most memory on the heap, in bytes. (Formulas within the limits of the parser and of `draw` stay below 40 MB.)
const MEMORY: usize = 256 << 20;
/// The same for the whole process, where the system can limit it: with the program itself, its stacks and what the allocator sets aside.
#[cfg(not(target_os = "macos"))]
const PROCESS_MEMORY: usize = 2 * MEMORY;

struct Capped;

#[global_allocator]
static HEAP: Capped = Capped;
static USED: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes to the system's allocator unchanged, or `alloc` returns null, which stands for "out of memory". (The provided
// `realloc` and `alloc_zeroed` are built on these two.)
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Capped {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if USED.fetch_add(layout.size(), Relaxed).saturating_add(layout.size()) > MEMORY {
            USED.fetch_sub(layout.size(), Relaxed);
            return std::ptr::null_mut();
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        USED.fetch_sub(layout.size(), Relaxed);
        unsafe { System.dealloc(at, layout) }
    }
}

/// Before anything is read. None: a limit could not be set, and nothing must be drawn.
#[cfg(unix)]
pub fn set() -> Option<()> {
    use rustix::process::{Resource, Rlimit, setrlimit};
    let limit = |what, n: usize| setrlimit(what, Rlimit { current: Some(n as u64), maximum: Some(n as u64) }).ok();
    limit(Resource::Nofile, 0)?;
    limit(Resource::Core, 0)?; // (a core file would hold message text)
    #[cfg(not(target_os = "macos"))]
    limit(Resource::As, PROCESS_MEMORY)?;
    renew_time()
}

/// From now on, this process may use one to two more seconds of processor time.
#[cfg(unix)]
pub fn renew_time() -> Option<()> {
    use rustix::process::{Resource, Rlimit, setrlimit};
    let used = rustix::time::clock_gettime(rustix::time::ClockId::ProcessCPUTime).tv_sec as u64;
    setrlimit(Resource::Cpu, Rlimit { current: Some(used + 2), maximum: None }).ok()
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
