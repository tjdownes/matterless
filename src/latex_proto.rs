// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! What the app asks of `latex-helper` and what it answers (both include this file). Neither trusts the other's bytes.

/// Longest source, in bytes.
pub const MAX_SOURCE: usize = 4_000;
/// Largest picture, in pixels: a side (a line of 160 em on a Retina screen fits), and all of it (8 MB).
pub const MAX_SIDE: usize = 8_192;
pub const MAX_PIXELS: usize = 2_000_000;
/// The longest messages, each way.
pub const MAX_REQUEST: usize = 9 + MAX_SOURCE;
pub const MAX_REPLY: usize = 8 + 4 * MAX_PIXELS;

/// One formula. As bytes: display (0 or 1), em (`u32`, little-endian), color, source.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Request {
    pub source: String,
    /// On its own in a block, not in a line of text.
    pub display: bool,
    /// Pixels per em.
    pub em: u32,
    /// Red, green, blue, alpha (not premultiplied).
    pub color: [u8; 4],
}

impl Request {
    pub fn encode(&self) -> Vec<u8> {
        [&[u8::from(self.display)], &self.em.to_le_bytes()[..], &self.color, self.source.as_bytes()].concat()
    }

    pub fn decode(b: &[u8]) -> Option<Request> {
        let (&[display, e0, e1, e2, e3, r, g, b, a], source) = b.split_first_chunk()?;
        (source.len() <= MAX_SOURCE).then_some(())?;
        Some(Request { source: str::from_utf8(source).ok()?.into(), display: display != 0, em: u32::from_le_bytes([e0, e1, e2, e3]), color: [r, g, b, a] })
    }
}

/// A drawn formula: width and height (`u32`, little-endian), then the pixels (RGBA, premultiplied). An empty reply is a refusal: too big,
/// wrong or unknown.
pub fn encode_picture(w: u16, h: u16, pixels: &[u8]) -> Vec<u8> {
    [&u32::from(w).to_le_bytes()[..], &u32::from(h).to_le_bytes(), pixels].concat()
}

pub fn decode_picture(b: &[u8]) -> Option<([usize; 2], &[[u8; 4]])> {
    let (size, pixels) = b.split_first_chunk::<8>()?;
    let [w, h] = [0, 4].map(|i| u32::from_le_bytes([size[i], size[i + 1], size[i + 2], size[i + 3]]) as usize);
    let (pixels, rest) = pixels.as_chunks();
    let fits = |side| (1..=MAX_SIDE).contains(&side);
    (fits(w) && fits(h) && w * h <= MAX_PIXELS && pixels.len() == w * h && rest.is_empty()).then_some(([w, h], pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_ends_check_what_they_get() {
        let r = Request { source: "é^2".into(), display: true, em: 34, color: [1, 2, 3, 4] };
        assert_eq!(Request::decode(&r.encode()), Some(r.clone()));
        let long = |n| Request { source: "x".repeat(n), ..r.clone() }.encode();
        assert!(long(MAX_SOURCE).len() == MAX_REQUEST && Request::decode(&long(MAX_SOURCE)).is_some() && Request::decode(&long(MAX_SOURCE + 1)).is_none());
        assert!(Request::decode(&r.encode()[..8]).is_none() && Request::decode(&[&[0; 9][..], &[255]].concat()).is_none());

        let p = encode_picture(2, 1, &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(decode_picture(&p), Some(([2, 1], &[[1, 2, 3, 4], [5, 6, 7, 8]][..])));
        let sized = |w: u32, h: u32, n: usize| [&w.to_le_bytes()[..], &h.to_le_bytes(), &vec![0; n]].concat();
        assert!(decode_picture(&sized(2000, 1000, 8_000_000)).is_some());
        for (w, h, n) in [(0, 0, 0), (0, 5, 0), (2, 1, 7), (2, 1, 9), (2, 1, 12), (8193, 1, 4 * 8193), (2001, 1000, 4 * 2_001_000), (u32::MAX, u32::MAX, 4)] {
            assert!(decode_picture(&sized(w, h, n)).is_none(), "{w} {h} {n}");
        }
        assert!(decode_picture(&[]).is_none() && decode_picture(&[1; 7]).is_none());
    }
}
