// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The heap of a helper program, with a hard limit: the allocator ends the process before it goes over it. It is ours because macOS has no
//! limit that works (see `limits`). Shared: the PDF helper includes this file too.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

pub struct Capped {
    /// Most bytes in use.
    most: usize,
    /// The exit code when there is no more memory.
    code: i32,
    used: AtomicUsize,
}

/// What an allocation is counted as: with 16 bytes of the allocator's own (one byte takes 32 from glibc), or many tiny ones would count for
/// far less than they take.
fn cost(size: usize, align: usize) -> usize {
    (size.max(align) + 16).next_multiple_of(16)
}

/// Ends the process at once: nothing is cleaned up, allocated or reported. (A null answer would abort, and macOS writes a crash report for that.)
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

impl Capped {
    pub const fn new(most: usize, code: i32) -> Self {
        Capped { most, code, used: AtomicUsize::new(0) }
    }

    /// The memory in use.
    #[cfg(test)]
    #[allow(dead_code)] // the PDF helper does not ask
    pub fn used(&self) -> usize {
        self.used.load(Relaxed)
    }

    fn take(&self, n: usize) {
        if self.used.fetch_add(n, Relaxed).saturating_add(n) > self.most {
            quit(self.code);
        }
    }

    /// An answer of the system: none means that the limit of the whole process came first.
    fn got(&self, at: *mut u8) -> *mut u8 {
        if at.is_null() {
            quit(self.code);
        }
        at
    }
}

// SAFETY: every call goes to the system's allocator unchanged, or does not return.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Capped {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        self.take(cost(l.size(), l.align()));
        self.got(unsafe { System.alloc(l) })
    }

    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        self.take(cost(l.size(), l.align()));
        self.got(unsafe { System.alloc_zeroed(l) })
    }

    unsafe fn dealloc(&self, at: *mut u8, l: Layout) {
        unsafe { System.dealloc(at, l) };
        self.used.fetch_sub(cost(l.size(), l.align()), Relaxed);
    }

    unsafe fn realloc(&self, at: *mut u8, l: Layout, new: usize) -> *mut u8 {
        self.take(cost(new, l.align())); // (both count while the content moves)
        let to = self.got(unsafe { System.realloc(at, l, new) });
        self.used.fetch_sub(cost(l.size(), l.align()), Relaxed);
        to
    }
}
