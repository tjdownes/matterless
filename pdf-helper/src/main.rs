// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! matterless-pdf: draws one page of an untrusted PDF. `matterless-pdf <page from 0> <largest side in pixels>`, one process per page.
//! Input: stdin (`u64` little-endian length, then the file). Output: stdout, the messages of `video_proto.rs`: the page count, the page as
//! RGBA, the end. The file is hostile: on macOS the app starts this under `sandbox-exec`, on Linux it shuts itself in (`sandbox`), and before
//! a byte is read the process also gives up opening files, sockets and processes and checks that this holds. It never holds more than
//! `MAX_MEMORY`. macOS and Linux only, like the app's use of it.
//! The renderer runs no scripts or actions and follows no links; nothing here does either.

#[allow(dead_code)] // the app uses the reading half
#[path = "../../src/video_proto.rs"]
mod proto;

#[path = "../../latex-helper/src/inherited.rs"]
mod inherited;
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[path = "../../latex-helper/src/sandbox.rs"]
mod sandbox;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use proto::{EXIT_TOO_LARGE, MAX_MEDIA, MAX_SIDE, R_DONE, R_ERROR, R_FRAME, R_META, write_msg};
use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{self, Read};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The most memory all allocations together may hold. Counted here because macOS refuses a small `RLIMIT_AS`.
const MAX_MEMORY: usize = 768 << 20;
/// Nested forms and groups recurse: more than the 8 MB a main thread has.
const STACK: usize = 64 << 20;

struct Capped;
static USED: AtomicUsize = AtomicUsize::new(0);

/// Count `n` more bytes. Too many end the process here and now: a null answer would abort it, and macOS writes a crash report for that.
fn take(n: usize) {
    if USED.fetch_add(n, Ordering::Relaxed).saturating_add(n) > MAX_MEMORY {
        // SAFETY: ends the process without running anything else
        unsafe { libc::_exit(EXIT_TOO_LARGE) }
    }
}

// SAFETY: every call goes to the system allocator unchanged.
unsafe impl GlobalAlloc for Capped {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        take(l.size());
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        take(l.size());
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        USED.fetch_sub(l.size(), Ordering::Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        take(new);
        let q = unsafe { System.realloc(p, l, new) };
        USED.fetch_sub(if q.is_null() { new } else { l.size() }, Ordering::Relaxed);
        q
    }
}

#[global_allocator]
static ALLOCATOR: Capped = Capped;

/// A crash ends the process quietly: a system crash report could carry pieces of the document.
fn no_crash_reports() {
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

/// From here on: no new file, socket or process, no file growth, no core dump, and ten seconds of processor time. Stdin and stdout stay
/// open. The limits are hard, so nothing in this process can raise them again. Tried out before it is trusted: if one does not hold, no
/// file is read.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn lock_down() -> Result<(), String> {
    let limits = [
        (libc::RLIMIT_CPU, 10),
        (libc::RLIMIT_FSIZE, 0),
        (libc::RLIMIT_CORE, 0),
        (libc::RLIMIT_NPROC, 0),
        (libc::RLIMIT_NOFILE, 0),
        #[cfg(target_os = "linux")] // also what the allocator below does not see (macOS refuses this one)
        (libc::RLIMIT_AS, 2 * MAX_MEMORY as u64),
    ];
    for (what, max) in limits {
        let l = libc::rlimit { rlim_cur: max, rlim_max: max };
        // SAFETY: a plain system call reading one struct
        if unsafe { libc::setrlimit(what, &l) } != 0 {
            return Err(format!("cannot lock down: {}", io::Error::last_os_error()));
        }
    }
    sandbox::seal().ok_or("the lock-down does not hold")?;
    #[cfg(target_os = "linux")]
    sandbox::break_out();
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn lock_down() -> Result<(), String> {
    Err("there is no sandbox for it on this system".into()) // mtl-2aon
}

fn read_file() -> Result<Vec<u8>, String> {
    let mut stdin = io::stdin().lock();
    let mut len = [0u8; 8];
    stdin.read_exact(&mut len).map_err(|e| e.to_string())?;
    let len = u64::from_le_bytes(len);
    if len == 0 || len > MAX_MEDIA {
        return Err("the file size is out of range".into());
    }
    let mut data = Vec::with_capacity(len as usize);
    stdin.take(len).read_to_end(&mut data).map_err(|e| e.to_string())?;
    if data.len() as u64 != len {
        return Err("the file was cut short".into());
    }
    Ok(data)
}

/// The factor that makes a `w` x `h` page fit `side` pixels, if both sides then have at least one.
fn scale_to(w: f32, h: f32, side: u32) -> Option<f32> {
    let s = side as f32 / w.max(h);
    (s.is_finite() && w * s >= 1.0 && h * s >= 1.0).then_some(s)
}

fn draw(page: usize, side: u32) -> Result<(), String> {
    lock_down()?;
    let pdf = Pdf::new(read_file()?).map_err(|e| match e {
        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => "it is protected with a password",
        LoadPdfError::Decryption(_) => "its encryption is not supported",
        LoadPdfError::Invalid => "it is damaged or not a PDF",
    })?;
    let pages = pdf.pages();
    let p = pages.get(page).ok_or("there is no such page")?;
    let (w, h) = p.render_dimensions();
    let s = scale_to(w, h, side).ok_or("the page has an impossible size")?;
    let look = PixmapSettings { x_scale: s, y_scale: s, bg_color: WHITE };
    let pic = render(p, &RenderCache::new(), &InterpreterSettings::default(), &RenderSettings::default(), &look);
    let mut out = io::stdout().lock();
    let mut send = |ty, parts: &[&[u8]]| write_msg(&mut out, ty, parts).map_err(|e| e.to_string());
    send(R_META, &[format!("pages={}\n", pages.len()).as_bytes()])?;
    // on a white page every pixel is opaque, so premultiplied and plain RGBA are the same
    send(R_FRAME, &[&u32::from(pic.width()).to_le_bytes(), &u32::from(pic.height()).to_le_bytes(), &0i64.to_le_bytes(), pic.data_as_u8_slice()])?;
    send(R_DONE, &[])
}

fn main() {
    if inherited::close().is_none() {
        std::process::exit(1);
    }
    no_crash_reports();
    std::panic::set_hook(Box::new(|_| {})); // a panic message can quote the document
    let mut args = std::env::args().skip(1).map(|a| a.parse::<u32>());
    let (Some(Ok(page)), Some(Ok(side))) = (args.next(), args.next()) else { std::process::exit(2) };
    // if the app dies nobody kills us: stop ourselves after a while
    // SAFETY: a plain system call; the signal ends the process
    unsafe { libc::alarm(30) };
    #[cfg(target_os = "linux")]
    if sandbox::landlock().is_none() {
        std::process::exit(1);
    }
    let work = std::thread::Builder::new().stack_size(STACK).spawn(move || draw(page as usize, side.clamp(1, MAX_SIDE)));
    let e = match work.map(|w| w.join()) {
        Ok(Ok(Ok(()))) => return,
        Ok(Ok(Err(e))) => e,
        _ => "it could not be read".into(), // the renderer panicked, or there was no thread
    };
    let _ = write_msg(&mut io::stdout().lock(), R_ERROR, &[e.as_bytes()]);
}
