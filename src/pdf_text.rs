// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The text of one PDF page in the app: what the helper says stands where, for search and copying. It is plain text: never read as markup, and
//! without control characters and those that hide or turn text around.

use crate::pdf_proto::{Gap, Word};
use eframe::egui::{Pos2, Rect, vec2};

#[derive(Default)]
pub struct Text {
    words: Vec<Placed>,
    /// All words with a space or a line break between them.
    all: String,
    /// The same in lower case, for `find`, with a space for a line break too.
    low: String,
}

struct Placed {
    /// See `pdf_proto::Word::at`.
    at: [u16; 4],
    /// Where the word is in `all`, and where it begins in `low`.
    all: std::ops::Range<usize>,
    low: usize,
}

/// First and last word.
pub type Span = (usize, usize);

impl Text {
    pub fn new(words: Vec<Word>) -> Text {
        let mut t = Text::default();
        let mut gap = Gap::Nothing;
        for w in words {
            gap = gap.max(w.gap);
            let clean: String = crate::text::clean_name(&w.text).chars().filter(|c| !c.is_control()).collect();
            if clean.trim().is_empty() {
                continue;
            }
            if !t.words.is_empty() {
                t.all += ["", " ", "\n"][gap as usize];
                t.low += ["", " ", " "][gap as usize];
            }
            let begin = t.all.len();
            t.all += &clean;
            t.words.push(Placed { at: w.at, all: begin..t.all.len(), low: t.low.len() });
            t.low += &clean.to_lowercase();
            gap = Gap::Nothing;
        }
        t
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    pub fn len(&self) -> usize {
        self.words.len()
    }

    pub fn all(&self) -> &str {
        &self.all
    }

    /// The memory it takes, about.
    pub fn bytes(&self) -> usize {
        self.words.len() * size_of::<Placed>() + self.all.len() + self.low.len()
    }

    /// Where a word is on a page drawn at `page`.
    pub fn place(&self, word: usize, page: Rect) -> Rect {
        let [x0, y0, x1, y1] = self.words[word].at.map(|v| f32::from(v) / 65535.0);
        Rect::from_min_max(page.min + vec2(x0, y0) * page.size(), page.min + vec2(x1, y1) * page.size())
    }

    /// The word at `pos`, or else the nearest one.
    pub fn nearest(&self, pos: Pos2, page: Rect) -> Option<usize> {
        let far = |i: &usize| self.place(*i, page).distance_sq_to_pos(pos);
        (0..self.words.len()).min_by(|a, b| far(a).total_cmp(&far(b)))
    }

    /// What to look for: the words of `typed` with one space between them, in lower case.
    pub fn query(typed: &str) -> String {
        typed.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The words that hold each place where `query` stands.
    pub fn find<'a>(&'a self, query: &'a str) -> impl Iterator<Item = Span> + 'a {
        let word = |at: usize| self.words.partition_point(|w| w.low <= at).saturating_sub(1);
        self.low.match_indices(query).filter(|(_, q)| !q.is_empty()).map(move |(at, q)| (word(at), word(at + q.len() - 1)))
    }

    /// The text from one word to another, whichever comes first.
    pub fn copy(&self, (a, b): Span) -> &str {
        match (self.words.get(a.min(b)), self.words.get(a.max(b))) {
            (Some(a), Some(b)) => &self.all[a.all.start..b.all.end],
            _ => "",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(gap: Gap, text: &str, x: u16) -> Word {
        Word { gap, at: [x, 0, x + 9, 9], text: text.into() }
    }

    #[test]
    fn it_is_found_across_lines_and_pieces_and_copied_as_it_stands() {
        let t = Text::new(vec![word(Gap::Line, "The", 0), word(Gap::Space, "QUI", 10), word(Gap::Nothing, "ck", 20), word(Gap::Line, "İzmir", 30), word(Gap::Space, "fox", 40)]);
        let find = |q: &str| t.find(&Text::query(q)).collect::<Vec<_>>();
        assert_eq!(find(" the  Quick"), [(0, 2)]);
        assert_eq!(find("ck izm"), []); // (a dotted capital I is two characters in lower case)
        assert_eq!(find("mir FOX"), [(3, 4)]);
        assert_eq!(find("k"), [(2, 2)]);
        assert!(find("").is_empty() && find("  ").is_empty() && find("quick brown").is_empty());
        assert_eq!((t.copy((3, 1)), t.copy((0, 0)), t.copy((0, 9))), ("QUIck\nİzmir", "The", ""));
        let page = Rect::from_min_size(Pos2::ZERO, vec2(65535.0, 65535.0));
        assert_eq!((t.nearest(eframe::egui::pos2(24.0, 5.0), page), t.nearest(eframe::egui::pos2(900.0, 900.0), page), Text::default().nearest(Pos2::ZERO, page)), (Some(2), Some(4), None));
    }

    #[test]
    fn hidden_and_control_characters_are_dropped() {
        let t = Text::new(vec![word(Gap::Line, "\u{202E}", 0), word(Gap::Space, "a\u{1b}[31m\u{200B}\u{2066}b\n", 0), word(Gap::Line, "\u{200B}", 0), word(Gap::Space, "<b>*x*", 0)]);
        assert_eq!((t.all(), t.len()), ("a[31mb\n<b>*x*", 2)); // (the line break of the dropped word stays)
    }
}
