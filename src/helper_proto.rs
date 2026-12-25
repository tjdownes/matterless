// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! How the app and a long-lived helper process talk (both include this file; `src/helper.rs` is the app's side): messages of a `u32`
//! little-endian length and that many bytes. The helper first sends an empty message, once its limits are set. Then each request on its
//! stdin gets one reply on its stdout.

use std::io::{self, Read, Write};

pub fn write(w: &mut impl Write, message: &[u8]) -> io::Result<()> {
    let len = u32::try_from(message.len()).map_err(io::Error::other)?;
    w.write_all(&len.to_le_bytes())?;
    w.write_all(message)?;
    w.flush()
}

/// The next message; one of more than `max` bytes is an error. Memory is taken for what arrives, not for what is announced.
pub fn read(r: &mut impl Read, max: usize) -> io::Result<Vec<u8>> {
    let mut len = [0; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len);
    if len as usize > max {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut message = Vec::new();
    r.take(len.into()).read_to_end(&mut message)?;
    if message.len() == len as usize { Ok(message) } else { Err(io::ErrorKind::UnexpectedEof.into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_come_back_whole_or_not_at_all() {
        let mut b = Vec::new();
        for m in [&b"one"[..], b"", b"two"] {
            write(&mut b, m).unwrap();
        }
        let mut r = &b[..];
        assert_eq!([0; 3].map(|_| read(&mut r, 3).unwrap()), [&b"one"[..], b"", b"two"]);
        assert_eq!(read(&mut r, 3).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        assert_eq!(read(&mut &b[..], 2).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(read(&mut &b[..6], 3).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        // announced, but not there: nothing is set aside for it
        assert_eq!(read(&mut &[255; 9][..], usize::MAX).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    }
}
