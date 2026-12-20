// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Video poster frames. The media is untrusted and FFmpeg's demuxers and decoders are large, so decoding happens in a separate process
//! (`video-helper`), one per file, under a deny-default macOS sandbox: no files, no network, no new processes. The helper gets the bytes on
//! stdin (never a path or URL), runs against a wall-clock timeout, and everything it answers is validated before use. Without the helper
//! binary next to the app, or off macOS, videos stay plain file lines.

use crate::media::Rgba;
use crate::video_proto::*;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

/// A video is only previewed when it is at most this big (the poster needs the whole file: the index of an mp4 is often at the end).
pub const MAX_PREVIEW_BYTES: u64 = 16 << 20;
const TIMEOUT: Duration = Duration::from_secs(20);
/// The helper is killed above this much resident memory.
const MAX_RSS_KIB: u64 = 1536 * 1024;
/// Largest poster side asked of the helper.
const POSTER_SIDE: u32 = 640;

pub struct Poster {
    pub picture: Rgba,
    pub duration_ms: i64,
}

/// The helper is expected next to the app binary.
pub fn helper_path() -> Option<PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let mut dir = exe.parent()?;
    if dir.file_name().is_some_and(|n| n == "deps") {
        dir = dir.parent()?; // `cargo test` runs from target/debug/deps
    }
    let p = dir.join("video-helper").canonicalize().ok()?;
    // the path goes into the sandbox profile text: refuse anything that could end the quoted string
    (p.is_file() && !p.to_string_lossy().contains(['"', '\\', '\n'])).then_some(p)
}

/// Deny everything, then allow only what the dynamic loader and the FFmpeg libraries need, read-only.
fn profile(helper: &str) -> String {
    format!(
        "(version 1)(deny default)\
         (allow process-exec (literal \"{helper}\"))\
         (allow file-read* (subpath \"/usr/lib\") (subpath \"/System/Library\") (subpath \"/System/Volumes/Preboot/Cryptexes\") \
          (subpath \"/private/var/db/dyld\") (subpath \"/opt/homebrew/lib\") (subpath \"/opt/homebrew/opt\") (subpath \"/opt/homebrew/Cellar\") \
          (literal \"/\") (literal \"/opt\") (literal \"/opt/homebrew\") (literal \"/dev/null\"))\
         (allow file-read-metadata)(allow sysctl-read)\
         (allow mach-lookup (global-name \"com.apple.system.opendirectoryd.libinfo\"))\
         (allow signal (target self))"
    )
}

/// Resident memory of a process in KiB, from `ps` (no unsafe code needed). None if it cannot be read.
fn rss_kib(pid: u32) -> Option<u64> {
    let o = Command::new("/bin/ps").args(["-o", "rss=", "-p", &pid.to_string()]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    String::from_utf8_lossy(&o.stdout).trim().parse().ok()
}

fn meta_value(text: &str, key: &str) -> Option<i64> {
    text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')?.parse().ok())
}

/// Read the helper's answer: metadata, one frame, then the end marker. Anything else is an error.
fn read_replies<R: Read>(r: &mut R) -> Result<Poster, String> {
    let (mut duration_ms, mut frame) = (0, None);
    for _ in 0..4 {
        let (ty, p) = read_msg(r).map_err(|e| format!("the video helper stopped: {e}"))?;
        validate_reply(ty, &p)?;
        match ty {
            R_META => duration_ms = meta_value(&String::from_utf8_lossy(&p), "duration_ms").unwrap_or(0).clamp(0, 24 * 3600 * 1000),
            R_FRAME if frame.is_none() => {
                let (w, h) = (u32::from_le_bytes([p[0], p[1], p[2], p[3]]) as usize, u32::from_le_bytes([p[4], p[5], p[6], p[7]]) as usize);
                frame = Some(Rgba { width: w, height: h, data: p[16..].to_vec() });
            }
            R_ERROR => return Err(String::from_utf8_lossy(&p).into_owned()),
            R_DONE => return frame.map(|picture| Poster { picture, duration_ms }).ok_or_else(|| "the video helper sent no picture".into()),
            _ => return Err("unexpected reply".into()),
        }
    }
    Err("the video helper did not finish".into())
}

/// Decode a poster frame from `media` in a sandboxed helper process. Blocking: call from a worker thread.
pub fn poster(media: Vec<u8>) -> Result<Poster, String> {
    if media.is_empty() || media.len() as u64 > MAX_MEDIA {
        return Err("the video is too big to preview".into());
    }
    let helper = helper_path().ok_or("video previews are not available")?;
    let mut cmd = Command::new("/usr/bin/sandbox-exec");
    // a clean environment: nothing of ours (tokens, paths) reaches the helper; Rust opens its own descriptors close-on-exec, so only 0, 1, 2 pass
    cmd.env_clear().arg("-p").arg(profile(&helper.to_string_lossy())).arg(&helper).arg(POSTER_SIDE.to_string());
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = cmd.spawn().map_err(|e| format!("cannot start the video helper: {e}"))?;
    let (mut stdin, mut stdout) = (child.stdin.take().ok_or("no pipe")?, child.stdout.take().ok_or("no pipe")?);
    std::thread::spawn(move || {
        let _ = stdin.write_all(&(media.len() as u64).to_le_bytes()).and_then(|()| stdin.write_all(&media)); // a helper that exits early is reported by the reader
    });
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(read_replies(&mut stdout));
    });
    // wait in short steps so memory can be watched: av_max_alloc limits one allocation, not the total
    let start = std::time::Instant::now();
    let result = loop {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(r) => break r,
            Err(RecvTimeoutError::Disconnected) => break Err("the video helper stopped".into()),
            Err(RecvTimeoutError::Timeout) => {
                if start.elapsed() > TIMEOUT {
                    break Err("the video took too long to read".into());
                }
                if rss_kib(child.id()).is_some_and(|k| k > MAX_RSS_KIB) {
                    break Err("the video needs too much memory".into());
                }
            }
        }
    };
    let _ = child.kill(); // also the normal end: the helper is single-use
    let _ = child.wait();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(ty: u8, parts: &[&[u8]]) -> Vec<u8> {
        let mut v = Vec::new();
        write_msg(&mut v, ty, parts).unwrap();
        v
    }

    fn frame(w: u32, h: u32, extra: usize) -> Vec<u8> {
        let mut p = Vec::new();
        p.extend(w.to_le_bytes());
        p.extend(h.to_le_bytes());
        p.extend(0i64.to_le_bytes());
        p.extend(vec![7u8; w as usize * h as usize * 4 + extra]);
        p
    }

    #[test]
    fn reads_a_good_answer() {
        let mut s = msg(R_META, &[b"duration_ms=3000\nwidth=4\nheight=2\n"]);
        s.extend(msg(R_FRAME, &[&frame(4, 2, 0)]));
        s.extend(msg(R_DONE, &[]));
        let p = read_replies(&mut s.as_slice()).unwrap();
        assert_eq!((p.picture.width, p.picture.height, p.picture.data.len(), p.duration_ms), (4, 2, 32, 3000));
    }

    #[test]
    fn rejects_a_lying_helper() {
        for bad in [frame(4, 2, 1), frame(0, 2, 0), frame(MAX_SIDE + 1, 1, 0), vec![1, 2, 3]] {
            let s = msg(R_FRAME, &[&bad]);
            assert!(read_replies(&mut s.as_slice()).is_err());
        }
        assert!(read_replies(&mut msg(99, &[]).as_slice()).is_err()); // unknown type
        assert!(read_replies(&mut msg(R_DONE, &[]).as_slice()).is_err()); // finished without a picture
        assert!(read_replies(&mut [R_FRAME, 0xff, 0xff, 0xff, 0xff].as_slice()).is_err()); // huge announced length
        assert_eq!(read_replies(&mut msg(R_ERROR, &[b"nope"]).as_slice()).err().as_deref(), Some("nope"));
        let mut many = Vec::new();
        for _ in 0..6 {
            many.extend(msg(R_META, &[b"x=1"]));
        }
        assert!(read_replies(&mut many.as_slice()).is_err()); // never ends
    }

    #[test]
    fn duration_is_clamped() {
        let s = [msg(R_META, &[b"duration_ms=99999999999999\n"]), msg(R_FRAME, &[&frame(2, 2, 0)]), msg(R_DONE, &[])].concat();
        assert_eq!(read_replies(&mut s.as_slice()).unwrap().duration_ms, 24 * 3600 * 1000);
    }

    #[test]
    fn profile_has_no_write_or_network() {
        let p = profile("/x/video-helper");
        assert!(p.starts_with("(version 1)(deny default)") && !p.contains("network") && !p.contains("file-write") && !p.contains("process-fork"));
    }

    /// Needs `cargo build -p video-helper` (and FFmpeg) first; run with --ignored.
    #[test]
    #[ignore]
    fn real_helper_makes_a_poster() {
        let media = std::fs::read(std::env::var("VIDEO_TEST_FILE").expect("set VIDEO_TEST_FILE")).unwrap();
        let p = poster(media).unwrap();
        assert!(p.picture.width > 0 && p.duration_ms > 0);
        assert!(poster(vec![0u8; 1000]).is_err());
        assert!(poster(b"\x00\x00\x00\x18ftypmp42garbage".to_vec()).is_err());
    }
}
