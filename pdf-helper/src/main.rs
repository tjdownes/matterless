// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! matterless-pdf: draws one page of an untrusted PDF. `matterless-pdf <page from 0> <largest side in pixels>`, one process per page.
//! Input: stdin (`u64` little-endian length, then the file). Output: stdout, the messages of `video_proto.rs`: the page count, the page as
//! RGBA, the end. The file is hostile: before a byte of it is parsed the process gives up opening files, sockets and processes (Unix), and
//! it can never hold more than `MAX_MEMORY`. A file that breaks a limit ends the process; the app shows its plain panel then.
//! The renderer runs no scripts or actions and follows no links; nothing here does either.

#![cfg_attr(windows, windows_subsystem = "windows")] // no console window flashes up; the pipes work all the same

#[allow(dead_code)] // the app uses the reading half
#[path = "../../src/video_proto.rs"]
mod proto;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use proto::{MAX_MEDIA, MAX_SIDE, R_DONE, R_ERROR, R_FRAME, R_META, write_msg};
use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{self, Read};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// The most memory all allocations together may hold. Counted here because no system limit does it everywhere: macOS refuses a small
/// `RLIMIT_AS`, and Windows has none without a job object.
const MAX_MEMORY: usize = 768 << 20;
/// Processor time for one page (Unix); the app also kills the helper by the clock.
#[cfg(unix)]
const CPU_SECONDS: u64 = 10;
/// Nested forms and groups recurse: more than the 8 MB (Windows: 1 MB) a main thread has.
const STACK: usize = 64 << 20;

struct Capped;
static USED: AtomicUsize = AtomicUsize::new(0);

/// Count `n` more bytes, unless that is too many.
fn take(n: usize) -> bool {
    let ok = USED.fetch_add(n, Ordering::Relaxed).saturating_add(n) <= MAX_MEMORY;
    if !ok {
        USED.fetch_sub(n, Ordering::Relaxed);
    }
    ok
}

// SAFETY: every call goes to the system allocator unchanged; a null answer is how an allocator says "no" (Rust then ends the process).
unsafe impl GlobalAlloc for Capped {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if take(l.size()) { unsafe { System.alloc(l) } } else { std::ptr::null_mut() }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        if take(l.size()) { unsafe { System.alloc_zeroed(l) } } else { std::ptr::null_mut() }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        USED.fetch_sub(l.size(), Ordering::Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        if !take(new) {
            return std::ptr::null_mut();
        }
        let q = unsafe { System.realloc(p, l, new) };
        USED.fetch_sub(if q.is_null() { new } else { l.size() }, Ordering::Relaxed);
        q
    }
}

#[global_allocator]
static ALLOCATOR: Capped = Capped;

/// From here on: no new file, socket or process, no file growth, no core dump, and little processor time. Stdin and stdout stay open.
/// The limits are hard, so nothing in this process can raise them again.
#[cfg(unix)]
fn lock_down() -> Result<(), String> {
    let limits = [
        (libc::RLIMIT_CPU, CPU_SECONDS),
        (libc::RLIMIT_FSIZE, 0),
        (libc::RLIMIT_CORE, 0),
        (libc::RLIMIT_NPROC, 0),
        (libc::RLIMIT_NOFILE, 0),
        #[cfg(target_os = "linux")]
        (libc::RLIMIT_AS, 2 << 30), // a second line behind MAX_MEMORY; address space also counts stacks and the allocator's reserves
    ];
    for (what, max) in limits {
        let l = libc::rlimit { rlim_cur: max, rlim_max: max };
        // SAFETY: a plain system call reading one struct
        if unsafe { libc::setrlimit(what, &l) } != 0 {
            return Err(format!("cannot lock down: {}", io::Error::last_os_error()));
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn lock_down() -> Result<(), String> {
    Ok(()) // shortcut: Windows has only the memory cap, the app's time limit and safe Rust; a job object or AppContainer is mtl-ff4v.1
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
    let mut args = std::env::args().skip(1).map(|a| a.parse::<u32>());
    let (Some(Ok(page)), Some(Ok(side))) = (args.next(), args.next()) else { std::process::exit(2) };
    // if the app dies nobody kills us: stop ourselves after a while
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(30));
        std::process::exit(2);
    });
    let work = std::thread::Builder::new().stack_size(STACK).spawn(move || draw(page as usize, side.clamp(1, MAX_SIDE)));
    let e = match work.map(|w| w.join()) {
        Ok(Ok(Ok(()))) => return,
        Ok(Ok(Err(e))) => e,
        _ => "it could not be read".into(), // the renderer panicked, or there was no thread
    };
    let _ = write_msg(&mut io::stdout().lock(), R_ERROR, &[e.as_bytes()]);
}
