// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! What the app and `pdf-helper` agree on beyond the messages of `video_proto.rs` (the helper includes this file too): which part of a page
//! is drawn, and how its text travels. Text is plain data: words and where they stand. The app trusts none of it (`parse`).

use crate::video_proto::{MAX_SIDE, MAX_TEXT};

/// Longest side, in pixels, of a page at its largest zoom. Only a part of it is drawn at once: see `part`.
pub const FULL_MAX: u32 = 16_384;
/// Of one page; the words after these are left out.
pub const WORDS_MAX: usize = 20_000;
/// Longer ones are sent in pieces.
pub const WORD_BYTES: usize = 128;
const _: () = assert!(WORDS_MAX * (WORD_BYTES + 11) == MAX_TEXT, "a full page fits one message: 11 bytes before each word");
/// When the helper reads the text of page after page, it ends after the page that reaches this.
#[allow(dead_code)] // the helper's
pub const RUN_BYTES: usize = 4 << 20;

/// The size of a page in hundredths of a point. None: no page is like that.
#[cfg_attr(not(test), allow(dead_code))] // the helper's
pub fn hundredths(w: f32, h: f32) -> Option<(u32, u32)> {
    let one = |v: f32| (v * 100.0).round();
    (one(w) >= 1.0 && one(h) >= 1.0 && one(w.max(h)) <= 1e9).then(|| (one(w) as u32, one(h) as u32)) // (false for NaN)
}

/// A page of this size, drawn with `side` pixels on its longer side: its width and height in pixels, and the part of it, at most `MAX_SIDE`
/// each way, that begins at `at` or, near the right or lower edge, before it: x, y, width, height. None: less than a pixel wide or high.
pub fn part((w, h): (u32, u32), side: u32, at: (u32, u32)) -> Option<([u32; 2], [u32; 4])> {
    let full = |v: u32| (u64::from(v) * u64::from(side.min(FULL_MAX)) / u64::from(w.max(h).max(1))) as u32;
    let (w, h) = (full(w), full(h));
    let from = |at: u32, all: u32| at.min(all.saturating_sub(MAX_SIDE));
    (w > 0 && h > 0).then(|| ([w, h], [from(at.0, w), from(at.1, h), w.min(MAX_SIDE), h.min(MAX_SIDE)]))
}

/// What stands between a word and the one before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Gap {
    Nothing,
    Space,
    Line,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub gap: Gap,
    /// Left, top, right, bottom, each as a part of the page's width or height: 65535 is all of it.
    pub at: [u16; 4],
    pub text: String,
}

#[cfg_attr(not(test), allow(dead_code))] // the helper's
pub fn encode(words: &[Word]) -> Vec<u8> {
    let mut out = vec![];
    for w in words {
        out.push(w.gap as u8);
        out.extend(w.at.iter().flat_map(|v| v.to_le_bytes()));
        out.extend((w.text.len() as u16).to_le_bytes());
        out.extend(w.text.as_bytes());
    }
    out
}

/// The words of one page. None: not what `encode` makes within the limits.
#[cfg_attr(not(test), allow(dead_code))] // the app's
pub fn parse(mut p: &[u8]) -> Option<Vec<Word>> {
    let mut words = vec![];
    while !p.is_empty() {
        let (head, rest) = p.split_at_checked(11)?;
        let n = |i: usize| u16::from_le_bytes([head[i], head[i + 1]]);
        let gap = [Gap::Nothing, Gap::Space, Gap::Line].into_iter().find(|g| *g as u8 == head[0])?;
        let (text, rest) = rest.split_at_checked(usize::from(n(9)))?;
        let at = [n(1), n(3), n(5), n(7)];
        if words.len() == WORDS_MAX || text.is_empty() || text.len() > WORD_BYTES || at[0] > at[2] || at[1] > at[3] {
            return None;
        }
        words.push(Word { gap, at, text: std::str::from_utf8(text).ok()?.into() });
        p = rest;
    }
    Some(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_is_within_the_page_and_the_limit() {
        assert_eq!(part((59_500, 84_200), 842, (0, 0)), Some(([595, 842], [0, 0, 595, 842])));
        assert_eq!(part((59_500, 84_200), 8420, (100, 7000)), Some(([5950, 8420], [100, 6372, 2048, 2048])));
        assert_eq!(part((10, 20), u32::MAX, (u32::MAX, 0)), Some(([8192, 16_384], [6144, 0, 2048, 2048]))); // no more than `FULL_MAX`
        for nothing in [part((1, 1_000_000), 2048, (0, 0)), part((0, 0), 9, (0, 0)), part((9, 9), 0, (0, 0))] {
            assert_eq!(nothing, None);
        }
        assert_eq!(hundredths(595.0, 841.89), Some((59_500, 84_189)));
        assert!([(0.0, 1.0), (1.0, 1e8), (f32::NAN, 1.0), (1.0, f32::NAN), (f32::INFINITY, 1.0), (-1.0, 1.0)].iter().all(|(w, h)| hundredths(*w, *h).is_none()));
    }

    #[test]
    fn words_travel_and_a_lying_helper_is_refused() {
        let word = |text: &str| Word { gap: Gap::Line, at: [1, 2, 3, 65535], text: text.into() };
        let words = [word("Grüße"), Word { gap: Gap::Nothing, ..word("x") }, Word { gap: Gap::Space, ..word(&"y".repeat(WORD_BYTES)) }];
        let sent = encode(&words);
        assert_eq!(parse(&sent).as_deref(), Some(&words[..]));
        assert_eq!(parse(&[]), Some(vec![]));
        for cut in [1, 10, 12, sent.len() - 1] {
            assert_eq!(parse(&sent[..cut]), None, "{cut}");
        }
        let (mut gap, mut utf8) = (encode(&[word("a")]), encode(&[word("a")]));
        gap[0] = 3;
        utf8[11] = 0xff;
        for bad in [gap, utf8, encode(&[word("")]), encode(&[word(&"y".repeat(WORD_BYTES + 1))]), encode(&[Word { at: [9, 0, 8, 1], ..word("a") }]), encode(&[Word { at: [0, 9, 1, 8], ..word("a") }]), encode(&vec![word("a"); WORDS_MAX + 1])] {
            assert_eq!(parse(&bad), None);
        }
        assert!(encode(&vec![word(&"y".repeat(WORD_BYTES)); WORDS_MAX]).len() == MAX_TEXT);
    }
}
