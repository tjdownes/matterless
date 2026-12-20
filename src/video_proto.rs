// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The wire format between the app and `video-helper` (the helper includes this file too). One request, then replies:
//!
//! * App to helper (stdin): `u64` little-endian length, then that many bytes of media. The helper never gets a path or a URL.
//! * Helper to app (stdout): messages `[u8 type][u32 LE length][payload]`.
//!
//! Everything the helper sends is untrusted: the app calls `validate_reply` before it touches a payload.

use std::io::{self, Read, Write};

/// Largest media file handed to the helper.
pub const MAX_MEDIA: u64 = 64 << 20;
/// Largest reply payload the app will read (a 2048x2048 RGBA frame is 16 MiB).
pub const MAX_PAYLOAD: usize = 17 << 20;
pub const MAX_SIDE: u32 = 2048;

pub const R_META: u8 = 1; // text "key=value\n..."
pub const R_FRAME: u8 = 2; // u32 w, u32 h, i64 pts_ms, then w*h*4 bytes RGBA
pub const R_ERROR: u8 = 4; // utf8 text
pub const R_DONE: u8 = 6;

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

/// Check a reply before use. `Err` means the helper misbehaved: the caller must drop it.
pub fn validate_reply(ty: u8, p: &[u8]) -> Result<(), String> {
    match ty {
        R_FRAME => {
            if p.len() < 16 {
                return Err("frame header is short".into());
            }
            let w = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
            let h = u32::from_le_bytes([p[4], p[5], p[6], p[7]]);
            if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
                return Err(format!("frame size {w}x{h} is out of range"));
            }
            if p.len() as u64 != 16 + u64::from(w) * u64::from(h) * 4 {
                return Err("frame length does not match its size".into());
            }
            Ok(())
        }
        R_META | R_ERROR => if p.len() <= 16 * 1024 { Ok(()) } else { Err("text is too long".into()) },
        R_DONE => if p.is_empty() { Ok(()) } else { Err("bad end marker".into()) },
        _ => Err(format!("unknown reply type {ty}")),
    }
}
