// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Hostile text (spec 049): names and messages come from other people and may hide characters that change how they read, such as
//! right-to-left overrides (`report\u{202E}fdp.exe`) or zero-width marks that make two different names look the same.
//! `clean` removes those, but keeps what real text needs: a zero-width joiner inside an emoji sequence (family, flags, `❤️‍🔥`),
//! emoji variation selectors, and a zero-width non-joiner between letters of scripts that use it (Persian, Indic).

use std::borrow::Cow;

/// How strict to be. A message is somebody's writing: marks that scripts need (left-to-right and right-to-left marks for Hebrew and Arabic,
/// the zero-width space of Thai and Khmer, Mongolian and ideographic variation selectors) stay. A name is an identity: anything invisible
/// goes, and a joiner stays only inside an emoji.
#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Message,
    Name,
}

/// Dropped in both modes: they reorder what is drawn, or draw nothing and only make lookalikes.
fn hostile(c: char) -> bool {
    matches!(c,
        '\u{AD}' | '\u{34F}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}' | '\u{180E}' | '\u{180F}'
        | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{2800}' | '\u{3164}' | '\u{1D173}'..='\u{1D17A}'
        | '\u{FE00}'..='\u{FE0D}' | '\u{FEFF}' | '\u{FFA0}' | '\u{FFF9}'..='\u{FFFC}' | '\u{E0000}'..='\u{E001F}')
}

/// Dropped from names, kept in messages (see `Mode`).
fn script_mark(c: char) -> bool {
    matches!(c, '\u{61C}' | '\u{180B}'..='\u{180D}' | '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{E0100}'..='\u{E01EF}')
}

fn always_invisible(c: char, mode: Mode) -> bool {
    hostile(c) || (mode == Mode::Name && script_mark(c))
}

/// Pictographic characters, skin tones and the like: what may sit on either side of an emoji joiner. (Ranges, not a table: close enough
/// for deciding whether an invisible joiner belongs to an emoji.)
fn emoji(c: char) -> bool {
    matches!(c as u32, 0xA9 | 0xAE | 0x203C | 0x2049 | 0x2122 | 0x2139 | 0x2190..=0x21FF | 0x2300..=0x23FF | 0x24C2 | 0x25A0..=0x27BF | 0x2900..=0x297F | 0x2B00..=0x2BFF | 0x3030 | 0x303D | 0x3297 | 0x3299 | 0xFE0E | 0xFE0F | 0x1F000..=0x1FAFF)
}

/// A letter or combining mark of a script that is not ASCII: where a joiner or non-joiner can be part of a message's spelling.
fn scripted(c: char) -> bool {
    !c.is_ascii() && !emoji(c) && (c.is_alphanumeric() || matches!(c as u32, 0x300..=0x36F | 0x900..=0xDFF))
}

/// Does `c` need a decision (so the fast path cannot return the text as it is)?
fn special(c: char, mode: Mode) -> bool {
    always_invisible(c, mode) || matches!(c, '\u{200C}' | '\u{200D}' | '\u{FE0E}' | '\u{FE0F}' | '\u{E0020}'..='\u{E007F}') || (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}

/// True when nothing in the first `max` characters of `s` would be drawn (spaces, controls, invisible characters).
pub fn blank(s: &str, max: usize) -> bool {
    s.chars().take(max).all(|c| c.is_whitespace() || c.is_control() || always_invisible(c, Mode::Name) || special(c, Mode::Name))
}

/// True when `clean` (message mode) would change `s`: a cheap test, so that a clean message is never copied.
pub fn dirty(s: &str) -> bool {
    s.chars().any(|c| special(c, Mode::Message))
}

/// The three flags that are written with tag characters (England, Scotland, Wales): `gbeng`, `gbsct`, `gbwls`, then the cancel tag.
/// `chars` starts right after the black flag; the answer is how many characters belong to the flag.
fn flag_tags(chars: &[char]) -> Option<usize> {
    ["gbeng", "gbsct", "gbwls"].iter().find_map(|code| {
        let want: Vec<char> = code.chars().filter_map(|c| char::from_u32(0xE0000 + c as u32)).chain(std::iter::once('\u{E007F}')).collect();
        chars.starts_with(&want).then_some(want.len())
    })
}

/// A message (lines kept) without hidden or reordering characters.
pub fn clean(s: &str) -> Cow<'_, str> {
    clean_as(s, Mode::Message)
}

/// A name (or other short text from the server) without anything invisible; line breaks stay, `de_name` and `clean_to` remove them.
pub fn clean_name(s: &str) -> Cow<'_, str> {
    clean_as(s, Mode::Name)
}

/// Returns the text itself (no copy) when there is nothing to remove, which is nearly always.
fn clean_as(s: &str, mode: Mode) -> Cow<'_, str> {
    if !s.chars().any(|c| special(c, mode)) {
        return Cow::Borrowed(s);
    }
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut flag: Option<std::ops::Range<usize>> = None; // the tag characters of a real flag sequence: kept
    for (i, &c) in chars.iter().enumerate() {
        if c == '\u{1F3F4}'
            && let Some(n) = flag_tags(&chars[i + 1..])
        {
            flag = Some(i + 1..i + 1 + n);
        }
        // what stands next to it in the text as written (the characters being dropped do not count as neighbours); only joiners need it
        let prev = out.chars().next_back();
        let next = if matches!(c, '\u{200C}' | '\u{200D}' | '\u{FE0E}' | '\u{FE0F}') { chars[i + 1..].iter().copied().find(|n| !always_invisible(*n, mode)) } else { None };
        let keep = match c {
            _ if always_invisible(c, mode) => false,
            '\u{200D}' => match (prev, next) {
                (Some(a), Some(b)) => (emoji(a) && emoji(b)) || (mode == Mode::Message && scripted(a) && scripted(b)),
                _ => false,
            },
            '\u{200C}' => mode == Mode::Message && matches!((prev, next), (Some(a), Some(b)) if scripted(a) && scripted(b)),
            '\u{FE0E}' | '\u{FE0F}' => prev.is_some_and(emoji) || prev.is_some_and(|p| p.is_ascii_digit() || matches!(p, '#' | '*')) && next == Some('\u{20E3}'),
            '\u{E0020}'..='\u{E007F}' => flag.as_ref().is_some_and(|r| r.contains(&i)),
            '\n' | '\r' | '\t' => true,
            _ => !c.is_control(),
        };
        if keep {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

/// For `#[serde(deserialize_with = "crate::text::de")]`: text such as a channel purpose or header (lines kept), cleaned strictly when it arrives.
pub fn de<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    <String as serde::Deserialize>::deserialize(d).map(|s| clean_name(&s).into_owned())
}

/// Like `de` for a name that is drawn on one line (usernames, channel and team names): line breaks and tabs go too.
pub fn de_name<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    <String as serde::Deserialize>::deserialize(d).map(|s| clean_name(&s).chars().filter(|c| !c.is_control()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_text_is_returned_as_it_is() {
        for s in ["hello", "line one\nline two\ttabbed", "naïve café – 日本語", "a ❤ b", "😀 👍🏽", "code `x` ```\nfn main() {}\n```", ""] {
            assert!(matches!(clean(s), Cow::Borrowed(t) if t == s), "{s:?}");
        }
    }

    #[test]
    fn reordering_and_hidden_characters_are_removed() {
        assert_eq!(clean("report\u{202E}fdp.exe"), "reportfdp.exe");
        assert_eq!(clean("a\u{202A}b\u{202B}c\u{202C}d\u{202D}e\u{202E}f"), "abcdef");
        assert_eq!(clean("a\u{2066}b\u{2067}c\u{2068}d\u{2069}e"), "abcde");
        assert_eq!(clean("a\u{FEFF}c\u{2060}d\u{AD}e\u{2028}f\u{2029}g\u{180E}h\u{FFFC}i\u{180F}j\u{1D173}k"), "acdefghijk");
        // names lose the marks that a message keeps for its scripts
        assert_eq!(clean_name("a\u{200E}b\u{200F}c\u{061C}d\u{200B}e\u{180B}f\u{E0100}g"), "abcdefg");
        assert_eq!(clean("a\u{0}b\u{7}c\u{1b}[31md\u{85}e"), "abc[31mde"); // other control characters, line and tab stay
        assert_eq!(clean("a\nb\r\nc\td"), "a\nb\r\nc\td");
        assert_eq!(clean("blank\u{2800}\u{3164}\u{FFA0}name"), "blankname"); // characters that draw as empty
    }

    #[test]
    fn joiners_stay_inside_emoji_and_scripts_but_not_between_plain_letters() {
        let family = "👨\u{200D}👩\u{200D}👧";
        assert_eq!(clean(family), family);
        let fire = "❤\u{FE0F}\u{200D}🔥";
        assert_eq!(clean(fire), fire);
        assert_eq!(clean("❤\u{FE0F} 1\u{FE0F}\u{20E3}"), "❤\u{FE0F} 1\u{FE0F}\u{20E3}"); // presentation selector, keycap
        // a joiner that joins nothing is invisible and only there to make a lookalike
        assert_eq!(clean("ad\u{200D}min"), "admin");
        assert_eq!(clean("ad\u{200C}min"), "admin");
        assert_eq!(clean("\u{200D}x"), "x");
        assert_eq!(clean("x\u{200D}"), "x");
        assert_eq!(clean("👨\u{200D}x"), "👨x");
        assert_eq!(clean("a\u{FE0F}b"), "ab"); // a selector after a plain letter
        // legitimate non-joiner: Persian "می‌خواهم", and a Devanagari conjunct with a joiner
        let persian = "می\u{200C}خواهم";
        assert_eq!(clean(persian), persian);
        let hindi = "क्\u{200D}ष";
        assert_eq!(clean(hindi), hindi);
        assert_eq!(clean("a\u{200C}\u{200C}b"), "ab");
        // a name keeps a joiner only inside an emoji: Persian and Hindi spellings lose theirs (a lookalike would otherwise survive)
        assert_eq!(clean_name(persian), "میخواهم");
        assert_eq!(clean_name(hindi), "क्ष");
        assert_eq!(clean_name(family), family);
    }

    #[test]
    fn flag_tag_sequences_survive_but_lone_tags_do_not() {
        // a tag character at the very start (index 0) is not part of any flag
        assert_eq!(clean("\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}x"), "x");
        assert_eq!(clean("\u{E007F}"), "");
        // only the three real flags: gbeng, gbsct, gbwls
        for code in ["gbeng", "gbsct", "gbwls"] {
            let f: String = std::iter::once('\u{1F3F4}').chain(code.chars().map(|c| char::from_u32(0xE0000 + c as u32).unwrap())).chain(std::iter::once('\u{E007F}')).collect();
            assert_eq!(clean(&f), f);
        }
        let other = "\u{1F3F4}\u{E0075}\u{E0073}\u{E0063}\u{E0061}\u{E007F}"; // "usca": a well-formed tag sequence that no flag uses
        assert_eq!(clean(other), "\u{1F3F4}");
        let scotland = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}";
        assert_eq!(clean(scotland), scotland);
        // text hidden in tag characters (a known way to smuggle words past a reader) is dropped
        assert_eq!(clean("hi\u{E0069}\u{E0067}\u{E006E}\u{E006F}\u{E0072}\u{E0065}"), "hi");
        assert_eq!(clean("\u{E0001}x\u{E0100}"), "x\u{E0100}"); // a message keeps ideographic selectors
        assert_eq!(clean_name("\u{E0001}x\u{E0100}"), "x");
        // a black flag does not make any tag text legitimate: only a short code that ends properly
        assert_eq!(clean("admin\u{1F3F4}\u{E0069}\u{E0067}\u{E006E}\u{E006F}\u{E0072}\u{E0065}"), "admin\u{1F3F4}");
        assert_eq!(clean("\u{1F3F4}\u{E0061}\u{E0062}\u{E0063}\u{E0064}\u{E0065}\u{E0066}\u{E0067}\u{E0068}\u{E007F}"), "\u{1F3F4}");
        assert_eq!(clean_name(&"\u{200B}".repeat(200_000)), "");
    }

    #[test]
    fn a_dropped_character_does_not_make_neighbours_of_the_next_one() {
        // the zero-width space between the emoji and the joiner is gone, so the joiner still has an emoji on its left
        assert_eq!(clean_name("👨\u{200B}\u{200D}👩"), "👨\u{200D}👩");
        assert_eq!(clean_name("a\u{200B}\u{200D}b"), "ab");
    }

    #[test]
    fn a_message_keeps_what_its_scripts_need() {
        // Hebrew with right-to-left marks, Thai/Khmer with zero-width spaces, Arabic with the letter mark, Mongolian and ideographic selectors
        for t in ["שלום \u{200F}world\u{200E} (123)", "สวัสดี\u{200B}ครับ", "مرحبا\u{061C} 123", "ᠮᠣᠩᠭᠣᠯ\u{180B}", "葛\u{E0100}城"] {
            assert!(matches!(clean(t), Cow::Borrowed(_)), "{t:?}");
            assert!(!dirty(t));
        }
        // but the dangerous ones go from the same text
        assert_eq!(clean("שלום\u{202E}\u{200F}abc\u{2067}"), "שלום\u{200F}abc");
        assert!(dirty("a\u{202E}b"));
    }
}
