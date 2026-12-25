// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The wire format between the app and `video-helper` (the helper includes this file too).
//!
//! * App to helper (stdin): `u64` little-endian length, then that many bytes of media, or `FROM_FILE` and no bytes: the media is then the
//!   file the helper got as its stderr, open for reading only. The helper never gets a path or a URL.
//!   Playback then continues on the SAME stdin with commands `[u8 type][u32 LE length][payload]` (see `Command`).
//! * Helper to app (stdout): messages `[u8 type][u32 LE length][payload]`. The first is `R_HELLO`, sent before anything is read.
//!
//! Everything the helper sends is untrusted: the app calls `validate_reply` before it touches a payload.

use std::io::{self, Read, Write};

/// App and helpers are built and installed together, so their versions must be equal. (Development builds of one version are not told apart.)
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Largest media file handed to the helper.
pub const MAX_MEDIA: u64 = 64 << 20;
/// In place of the length: the media is the open file.
pub const FROM_FILE: u64 = u64::MAX;
/// Largest such file, and so the largest limit in the settings.
pub const MAX_FILE: u64 = 1 << 30;
/// Largest reply payload the app will read (a 2048x2048 RGBA frame is 16 MiB).
pub const MAX_PAYLOAD: usize = 17 << 20;
pub const MAX_SIDE: u32 = 2048;
/// Largest `R_TEXT` message.
pub const MAX_TEXT: usize = 20_000 * 139;

/// A helper that would need more memory than it may have ends with this exit code.
pub const EXIT_TOO_LARGE: i32 = 3;

pub const R_META: u8 = 1; // text "key=value\n..."
pub const R_FRAME: u8 = 2; // u32 w, u32 h, i64 pts_ms, then w*h*4 bytes RGBA
pub const R_AUDIO: u8 = 3; // i64 pts_ms, then f32 little-endian interleaved stereo at the rate the app asked for
pub const R_ERROR: u8 = 4; // utf8 text
pub const R_EOF: u8 = 5; // the end of the media was reached (a seek starts it again)
pub const R_DONE: u8 = 6; // empty: a single-use helper is finished, or a playing one still works on the next picture or sound; `b'S'` + u32 seq: the seek with that number is done, everything before is stale
pub const R_HELLO: u8 = 7; // `VERSION`, once, first (`read_hello`)
pub const R_TEXT: u8 = 8; // the words of one PDF page (`pdf_proto::parse` checks them)

/// Most stereo frames (one sample per channel) in one audio message.
pub const MAX_AUDIO_FRAMES: usize = 16384;
/// Playback positions are milliseconds from the start; nothing is longer than a day.
pub const MAX_PTS_MS: i64 = 24 * 3600 * 1000 + 60_000;

const C_PLAY: u8 = 3;
const C_SEEK: u8 = 4;
const C_PAUSE: u8 = 5;
const C_RESUME: u8 = 6;
const C_STOP: u8 = 7;

/// What the app tells the helper to do once it has the media. The helper treats these as untrusted too (it clamps every number).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))] // the helper parses, the app encodes
pub enum Command {
    /// Start decoding: frames fit `max_w` x `max_h`; `audio_rate` 0 means no sound, else resample to that rate.
    Play { max_w: u32, max_h: u32, start_ms: i64, audio_rate: u32 },
    /// `exact`: decode forward from the keyframe and drop everything before `ms`; otherwise start at the keyframe (fast, for scrubbing).
    /// The helper answers with `R_DONE` carrying `seq` once the seek is done.
    Seek { ms: i64, exact: bool, seq: u32 },
    Pause,
    Resume,
    Stop,
}

#[cfg_attr(not(test), allow(dead_code))] // the helper parses, the app encodes
impl Command {
    pub fn encode(&self) -> (u8, Vec<u8>) {
        match *self {
            Command::Play { max_w, max_h, start_ms, audio_rate } => {
                let mut p = Vec::with_capacity(20);
                p.extend(max_w.to_le_bytes());
                p.extend(max_h.to_le_bytes());
                p.extend(start_ms.to_le_bytes());
                p.extend(audio_rate.to_le_bytes());
                (C_PLAY, p)
            }
            Command::Seek { ms, exact, seq } => {
                let mut p = Vec::with_capacity(13);
                p.extend(ms.to_le_bytes());
                p.push(u8::from(exact));
                p.extend(seq.to_le_bytes());
                (C_SEEK, p)
            }
            Command::Pause => (C_PAUSE, vec![]),
            Command::Resume => (C_RESUME, vec![]),
            Command::Stop => (C_STOP, vec![]),
        }
    }

    pub fn parse(ty: u8, p: &[u8]) -> Result<Command, String> {
        let u32at = |o: usize| u32::from_le_bytes([p[o], p[o + 1], p[o + 2], p[o + 3]]);
        let i64at = |o: usize| i64::from_le_bytes([p[o], p[o + 1], p[o + 2], p[o + 3], p[o + 4], p[o + 5], p[o + 6], p[o + 7]]);
        match (ty, p.len()) {
            (C_PLAY, 20) => Ok(Command::Play { max_w: u32at(0), max_h: u32at(4), start_ms: i64at(8), audio_rate: u32at(16) }),
            (C_SEEK, 13) => Ok(Command::Seek { ms: i64at(0), exact: p[8] != 0, seq: u32at(9) }),
            (C_PAUSE, 0) => Ok(Command::Pause),
            (C_RESUME, 0) => Ok(Command::Resume),
            (C_STOP, 0) => Ok(Command::Stop),
            _ => Err(format!("bad command {ty} ({} bytes)", p.len())),
        }
    }
}

/// The payload of the `R_DONE` that ends a seek.
#[cfg_attr(not(test), allow(dead_code))] // the helper writes it, the app only reads it
pub fn seek_marker(seq: u32) -> [u8; 5] {
    let s = seq.to_le_bytes();
    [b'S', s[0], s[1], s[2], s[3]]
}

/// `Some(seq)` for a seek marker, `None` for a plain end marker.
pub fn parse_marker(p: &[u8]) -> Option<u32> {
    (p.len() == 5 && p[0] == b'S').then(|| u32::from_le_bytes([p[1], p[2], p[3], p[4]]))
}

#[cfg_attr(not(test), allow(dead_code))] // the app only writes in tests (the helper writes for real)
pub fn write_msg<W: Write>(w: &mut W, ty: u8, parts: &[&[u8]]) -> io::Result<()> {
    let len: usize = parts.iter().map(|p| p.len()).sum();
    let len = u32::try_from(len).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "message too long"))?;
    w.write_all(&[ty])?;
    w.write_all(&len.to_le_bytes())?;
    for p in parts {
        w.write_all(p)?;
    }
    w.flush()
}

pub fn read_msg<R: Read>(r: &mut R) -> io::Result<(u8, Vec<u8>)> {
    let mut h = [0u8; 5];
    r.read_exact(&mut h)?;
    let len = u32::from_le_bytes([h[1], h[2], h[3], h[4]]) as usize;
    if len > MAX_PAYLOAD {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "payload too large"));
    }
    let mut v = vec![0u8; len];
    r.read_exact(&mut v)?;
    Ok((h[0], v))
}

/// Not the fault of the file: the helper ended before it said anything, so it never got one.
pub const NOT_STARTED: &str = "the helper could not start in its sandbox: please report this, with your macOS version (or your Linux system)";

/// The first message of a helper. An error means that it is not the one that belongs to this app: nothing else it says can be trusted to mean
/// what this app takes it for.
pub fn read_hello<R: Read>(r: &mut R) -> Result<(), String> {
    match read_msg(r) {
        Ok((R_HELLO, v)) if v == VERSION.as_bytes() => Ok(()),
        Ok(_) => Err("the helper is from another version: restart matterless (an update replaced it); if that does not help, install it again".into()),
        Err(_) => Err(NOT_STARTED.into()),
    }
}

/// Check a reply before use. `Err` means the helper misbehaved: the caller must drop it. Frames may not be bigger than `max_w` x `max_h`
/// (what the app asked for, itself at most `MAX_SIDE`).
pub fn validate_reply(ty: u8, p: &[u8], max_w: u32, max_h: u32) -> Result<(), String> {
    let pts_ok = |pts: i64| (-1_000_000..=MAX_PTS_MS).contains(&pts);
    match ty {
        R_FRAME => {
            if p.len() < 16 {
                return Err("frame header is short".into());
            }
            let w = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
            let h = u32::from_le_bytes([p[4], p[5], p[6], p[7]]);
            if w == 0 || h == 0 || w > max_w.min(MAX_SIDE) || h > max_h.min(MAX_SIDE) {
                return Err(format!("frame size {w}x{h} is out of range"));
            }
            if p.len() as u64 != 16 + u64::from(w) * u64::from(h) * 4 {
                return Err("frame length does not match its size".into());
            }
            if !pts_ok(i64::from_le_bytes([p[8], p[9], p[10], p[11], p[12], p[13], p[14], p[15]])) {
                return Err("frame time is out of range".into());
            }
            Ok(())
        }
        R_AUDIO => {
            // interleaved f32 stereo: 8 bytes per frame
            if p.len() <= 8 || !(p.len() - 8).is_multiple_of(8) || (p.len() - 8) / 8 > MAX_AUDIO_FRAMES {
                return Err("audio length is invalid".into());
            }
            if !pts_ok(i64::from_le_bytes([p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7]])) {
                return Err("audio time is out of range".into());
            }
            Ok(())
        }
        R_META | R_ERROR => if p.len() <= 16 * 1024 { Ok(()) } else { Err("text is too long".into()) },
        R_TEXT => if p.len() <= MAX_TEXT { Ok(()) } else { Err("text is too long".into()) },
        R_EOF => if p.is_empty() { Ok(()) } else { Err("bad end marker".into()) },
        R_DONE => if p.is_empty() || parse_marker(p).is_some() { Ok(()) } else { Err("bad end marker".into()) },
        _ => Err(format!("unknown reply type {ty}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(w: u32, h: u32, pts: i64, extra: usize) -> Vec<u8> {
        let mut p = Vec::new();
        p.extend(w.to_le_bytes());
        p.extend(h.to_le_bytes());
        p.extend(pts.to_le_bytes());
        p.extend(vec![0u8; w as usize * h as usize * 4 + extra]);
        p
    }

    fn audio(frames: usize, pts: i64) -> Vec<u8> {
        let mut p = pts.to_le_bytes().to_vec();
        p.extend(vec![0u8; frames * 8]);
        p
    }

    #[test]
    fn commands_round_trip_and_reject_garbage() {
        for c in [
            Command::Play { max_w: 960, max_h: 540, start_ms: 1234, audio_rate: 48000 },
            Command::Seek { ms: -5, exact: true, seq: 9 },
            Command::Seek { ms: 70_000, exact: false, seq: u32::MAX },
            Command::Pause,
            Command::Resume,
            Command::Stop,
        ] {
            let (t, p) = c.encode();
            assert_eq!(Command::parse(t, &p), Ok(c));
        }
        assert!(Command::parse(3, &[0; 19]).is_err() && Command::parse(3, &[0; 21]).is_err()); // wrong length
        assert!(Command::parse(4, &[0; 12]).is_err());
        assert!(Command::parse(5, &[0]).is_err() && Command::parse(99, &[]).is_err() && Command::parse(1, &[]).is_err());
    }

    #[test]
    fn markers() {
        assert_eq!(parse_marker(&seek_marker(77)), Some(77));
        assert_eq!(parse_marker(&[]), None);
        assert_eq!(parse_marker(b"Sxx"), None);
        assert_eq!(parse_marker(b"Xabcd"), None);
        assert!(validate_reply(R_DONE, &seek_marker(1), 1, 1).is_ok() && validate_reply(R_DONE, &[], 1, 1).is_ok());
        assert!(validate_reply(R_DONE, b"S", 1, 1).is_err() && validate_reply(R_DONE, &[0; 6], 1, 1).is_err());
    }

    #[test]
    fn frames_are_checked_against_the_size_asked_for() {
        assert!(validate_reply(R_FRAME, &frame(4, 2, 0, 0), 960, 540).is_ok());
        assert!(validate_reply(R_FRAME, &frame(960, 540, 12_000, 0), 960, 540).is_ok());
        for bad in [frame(4, 2, 0, 1), frame(0, 2, 0, 0), frame(2, 0, 0, 0), frame(961, 540, 0, 0), frame(960, 541, 0, 0), frame(2, 2, -2_000_000, 0), frame(2, 2, MAX_PTS_MS + 1, 0), vec![1, 2, 3]] {
            assert!(validate_reply(R_FRAME, &bad, 960, 540).is_err());
        }
        // the app's own limit wins even if it asked for more
        assert!(validate_reply(R_FRAME, &frame(MAX_SIDE + 1, 1, 0, 0), u32::MAX, u32::MAX).is_err());
    }

    #[test]
    fn audio_is_whole_stereo_frames_and_capped() {
        assert!(validate_reply(R_AUDIO, &audio(1024, 0), 1, 1).is_ok());
        assert!(validate_reply(R_AUDIO, &audio(MAX_AUDIO_FRAMES, 5), 1, 1).is_ok());
        assert!(validate_reply(R_AUDIO, &audio(MAX_AUDIO_FRAMES + 1, 5), 1, 1).is_err());
        assert!(validate_reply(R_AUDIO, &audio(0, 0), 1, 1).is_err()); // empty
        let mut odd = audio(10, 0);
        odd.pop();
        assert!(validate_reply(R_AUDIO, &odd, 1, 1).is_err()); // not a multiple of 8 bytes
        odd.extend([0, 0, 0, 0, 0]);
        assert!(validate_reply(R_AUDIO, &odd, 1, 1).is_err());
        assert!(validate_reply(R_AUDIO, &audio(4, MAX_PTS_MS + 1), 1, 1).is_err());
        assert!(validate_reply(R_AUDIO, &[0; 7], 1, 1).is_err());
    }

    #[test]
    fn other_replies() {
        assert!(validate_reply(R_EOF, &[], 1, 1).is_ok() && validate_reply(R_EOF, &[0], 1, 1).is_err());
        assert!(validate_reply(R_META, &vec![b'a'; 16 * 1024], 1, 1).is_ok() && validate_reply(R_ERROR, &vec![b'a'; 16 * 1024 + 1], 1, 1).is_err());
        let most = MAX_TEXT;
        assert!(validate_reply(R_TEXT, &vec![0; most], 1, 1).is_ok() && validate_reply(R_TEXT, &vec![0; most + 1], 1, 1).is_err());
        assert!(validate_reply(0, &[], 1, 1).is_err() && validate_reply(99, &[], 1, 1).is_err() && validate_reply(7, &[], 1, 1).is_err());
    }

    #[test]
    fn only_a_helper_of_this_version_is_listened_to() {
        let hello = |ty, text: &[u8]| {
            let mut v = vec![];
            write_msg(&mut v, ty, &[text]).unwrap();
            read_hello(&mut v.as_slice())
        };
        assert_eq!(hello(R_HELLO, VERSION.as_bytes()), Ok(()));
        // another version, and what helpers up to 0.5.0 said first
        for (ty, text) in [(R_HELLO, &b"0.4.9"[..]), (R_HELLO, b""), (R_META, b"pages=1\n"), (R_ERROR, b"nope")] {
            assert!(hello(ty, text).unwrap_err().contains("another version"));
        }
        assert_eq!(read_hello(&mut [].as_slice()).unwrap_err(), NOT_STARTED);
    }

    #[test]
    fn read_msg_refuses_a_huge_length() {
        assert!(read_msg(&mut [R_FRAME, 0xff, 0xff, 0xff, 0xff].as_slice()).is_err());
        assert!(read_msg(&mut [R_FRAME, 9, 0, 0, 0, 1].as_slice()).is_err()); // cut short
    }
}
