// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! matterless-pdf: draws one page of an untrusted PDF, or reads its text. One process per answer:
//! - `matterless-pdf <page from 0> <longer side of the page in pixels> <x> <y>`: the part of the page that begins there (`pdf_proto::part`).
//!   Answer: the page count and the size of the page, the pixels as RGBA, the page's words, the end.
//! - `matterless-pdf <page from 0> text`: the page count, then the words of that page and of those after it, one message for each, until a
//!   second or `RUN_BYTES` is over, then the end.
//!
//! Input: stdin (`u64` little-endian length, then the file). Output: stdout, the messages of `video_proto.rs`. The file is hostile: on macOS the app starts this under `sandbox-exec`, on Linux it shuts itself in (`sandbox`), and before
//! a byte is read the process also gives up opening files, sockets and processes and checks that this holds. It never holds more than
//! `MAX_MEMORY`. macOS and Linux only, like the app's use of it.
//! The renderer runs no scripts or actions and follows no links; nothing here does either.

#[allow(dead_code)] // the app uses the reading half
#[path = "../../src/video_proto.rs"]
mod video_proto;
#[path = "../../src/pdf_proto.rs"]
mod pdf_proto;
mod text;

#[path = "../../latex-helper/src/inherited.rs"]
mod inherited;
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[path = "../../latex-helper/src/sandbox.rs"]
mod sandbox;

use hayro::hayro_interpret::{InterpreterCache, InterpreterSettings, TransformExt};
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::kurbo::Affine;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{RenderCache, RenderSettings, render_into};
use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{self, Read};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use video_proto::{EXIT_TOO_LARGE, MAX_MEDIA, R_DONE, R_ERROR, R_FRAME, R_HELLO, R_META, R_TEXT, VERSION, write_msg};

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

/// An answer of the system: none means that `RLIMIT_AS` came first (Linux), which is too much memory as well.
fn got(p: *mut u8) -> *mut u8 {
    if p.is_null() {
        // SAFETY: ends the process without running anything else
        unsafe { libc::_exit(EXIT_TOO_LARGE) }
    }
    p
}

// SAFETY: every call goes to the system allocator unchanged, or does not return.
unsafe impl GlobalAlloc for Capped {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        take(l.size());
        got(unsafe { System.alloc(l) })
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        take(l.size());
        got(unsafe { System.alloc_zeroed(l) })
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        USED.fetch_sub(l.size(), Ordering::Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        take(new);
        let q = got(unsafe { System.realloc(p, l, new) });
        USED.fetch_sub(l.size(), Ordering::Relaxed);
        q
    }
}

#[global_allocator]
static ALLOCATOR: Capped = Capped;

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

/// What is asked for.
#[derive(Clone, Copy)]
enum Ask {
    Draw { side: u32, at: (u32, u32) },
    Text,
}

fn answer(page: usize, ask: Ask) -> Result<(), String> {
    lock_down()?;
    let pdf = Pdf::new(read_file()?).map_err(|e| match e {
        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => "it is protected with a password",
        LoadPdfError::Decryption(_) => "its encryption is not supported",
        LoadPdfError::Invalid => "it is damaged or not a PDF",
    })?;
    let pages = pdf.pages();
    let p = pages.get(page).ok_or("there is no such page")?;
    let mut out = io::stdout().lock();
    let mut send = |ty, parts: &[&[u8]]| write_msg(&mut out, ty, parts).map_err(|e| e.to_string());
    match ask {
        Ask::Draw { side, at } => {
            let (w, h) = p.render_dimensions();
            let size = pdf_proto::hundredths(w, h).ok_or("the page has an impossible size")?;
            let ([full_w, full_h], [x, y, w, h]) = pdf_proto::part(size, side, at).ok_or("the page has an impossible size")?;
            let scale = f64::from(full_w.max(full_h)) * 100.0 / f64::from(size.0.max(size.1));
            let mut ctx = RenderContext::new(w as u16, h as u16);
            let place = Affine::translate((-f64::from(x), -f64::from(y))) * Affine::scale(scale) * p.initial_transform(true).to_kurbo();
            render_into(p, &RenderCache::new(), &InterpreterSettings::default(), &RenderSettings::default(), &mut ctx, place);
            ctx.flush();
            let mut pic = Pixmap::new(ctx.width(), ctx.height());
            ctx.render_with(&mut pic, &mut Resources::default(), RasterizerSettings { target_init: TargetInit::Clear(WHITE), ..Default::default() });
            send(R_META, &[format!("pages={}\nwidth={}\nheight={}\n", pages.len(), size.0, size.1).as_bytes()])?;
            // on a white page every pixel is opaque, so premultiplied and plain RGBA are the same
            send(R_FRAME, &[&w.to_le_bytes(), &h.to_le_bytes(), &0i64.to_le_bytes(), pic.data_as_u8_slice()])?;
            send(R_TEXT, &[&pdf_proto::encode(&text::words(p, &InterpreterCache::new()))])?;
        }
        Ask::Text => {
            send(R_META, &[format!("pages={}\n", pages.len()).as_bytes()])?;
            let (cache, until, mut sent) = (InterpreterCache::new(), Instant::now() + Duration::from_secs(1), 0);
            for p in &pages[page..] {
                let words = pdf_proto::encode(&text::words(p, &cache));
                send(R_TEXT, &[&words])?;
                sent += words.len();
                if sent >= pdf_proto::RUN_BYTES || Instant::now() > until {
                    break;
                }
            }
        }
    }
    send(R_DONE, &[])
}

/// Says why there is no page, so that the app does not blame the file for it.
fn refuse(why: &str) {
    let _ = write_msg(&mut io::stdout().lock(), R_ERROR, &[why.as_bytes()]);
}

fn main() {
    let _ = write_msg(&mut io::stdout().lock(), R_HELLO, &[VERSION.as_bytes()]);
    if inherited::close().is_none() {
        return refuse("the lock-down does not hold: files of the app stay open");
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    sandbox::no_crash_reports();
    std::panic::set_hook(Box::new(|_| {})); // a panic message can quote the document
    let args: Vec<_> = std::env::args().skip(1).collect();
    let number = |i: usize| args.get(i).and_then(|a| a.parse::<u32>().ok());
    let ask = match (args.get(1).map(String::as_str), number(1)) {
        (Some("text"), _) => Ask::Text,
        (_, Some(side)) => Ask::Draw { side, at: (number(2).unwrap_or(0), number(3).unwrap_or(0)) },
        _ => std::process::exit(2),
    };
    let Some(page) = number(0) else { std::process::exit(2) };
    // if the app dies nobody kills us: stop ourselves after a while
    // SAFETY: a plain system call; the signal ends the process
    unsafe { libc::alarm(30) };
    #[cfg(target_os = "linux")]
    if sandbox::landlock().is_none() {
        return refuse("the lock-down does not hold: Landlock");
    }
    let work = std::thread::Builder::new().stack_size(STACK).spawn(move || answer(page as usize, ask));
    let e = match work.map(|w| w.join()) {
        Ok(Ok(Ok(()))) => return,
        Ok(Ok(Err(e))) => e,
        _ => "it could not be read".into(), // the renderer panicked, or there was no thread
    };
    refuse(&e);
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    /// Each half alone is not enough: the limits without the sandbox, the sandbox without the limits. (In processes of their own: it is for good.)
    #[test]
    fn the_self_test_wants_the_sandbox_and_the_limits() {
        assert!(sandbox::seal().is_none(), "neither");
        let me = std::env::current_exe().unwrap().canonicalize().unwrap();
        let run = |sandboxed: bool, name: &str| {
            let mut c = std::process::Command::new(if sandboxed { "/usr/bin/sandbox-exec".as_ref() } else { me.as_path() });
            if sandboxed {
                c.arg("-D").arg(format!("HELPER={}", me.display())).args(["-p", include_str!("../../src/helper.sb")]).arg(&me);
            }
            let o = c.args(["--exact", "--ignored", "--nocapture", "--test-threads=1", name]).output().unwrap();
            String::from_utf8_lossy(&o.stdout).lines().find_map(|l| Some(l.split_once("seal: ")?.1.to_string()))
        };
        assert_eq!(run(true, "tests::seal_now").as_deref(), Some("false"), "no limits");
        assert_eq!(run(false, "tests::seal_limited").as_deref(), Some("false"), "no sandbox");
        assert_eq!(run(true, "tests::seal_limited").as_deref(), Some("true"));
    }

    #[test]
    #[ignore = "run by the_self_test_wants_the_sandbox_and_the_limits"]
    fn seal_now() {
        println!("seal: {}", sandbox::seal().is_some());
    }

    #[test]
    #[ignore = "run by the_self_test_wants_the_sandbox_and_the_limits"]
    fn seal_limited() {
        println!("seal: {}", lock_down().is_ok());
    }
}
