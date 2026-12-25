// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Hostile text (spec 049): names and messages come from other people and may hide characters that change how they read, such as
//! right-to-left overrides (`report\u{202E}fdp.exe`) or zero-width marks that make two different names look the same.
//! `clean` removes those, but keeps what real text needs: a zero-width joiner inside an emoji sequence (family, flags, `❤️‍🔥`),
//! emoji variation selectors, and in messages the joiners after a letter of a script that is written with them (Arabic, Indic).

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

/// Scripts whose spelling uses joiners and non-joiners: Arabic, Syriac, N'Ko and the like; the Indic ones; Myanmar, Khmer, Mongolian and the
/// other joined scripts of South and Southeast Asia; Adlam. Not Latin, Greek, Cyrillic, Hebrew, Chinese, Japanese or Korean: there a joiner
/// only makes two equal looking words different. (Blocks, not a table: what is unassigned in them draws as a box, not as nothing.)
fn joined_script(c: char) -> bool {
    matches!(c as u32, 0x600..=0xDFF | 0x1000..=0x109F | 0x1780..=0x18AF | 0x1A20..=0x1AAF | 0x1B00..=0x1C4F | 0xA800..=0xA95F | 0xA980..=0xAADF | 0xABC0..=0xABFF
        | 0xFB50..=0xFDFF | 0xFE70..=0xFEFE | 0x11000..=0x11FFF | 0x1E900..=0x1E95F)
}

/// Letters of other alphabets that are drawn like a Latin letter: Cyrillic, Greek, Armenian, Cherokee, and two letters of phonetic script.
/// shortcut: no accents (`paypaĺ`), no `ı`, which Turkish needs; take Unicode's confusables table if those are ever used against someone
const LOOKALIKES: &str = "асԁеһіјӏоркԛѕԝхуүѵгпАВЕЅІЈКМНОРСТУХӀԚԜҮѴαικνορτυωγΑΒΕΖΗΙΚΜΝΟΡΤΥΧհոսօցզՕՍԼᎪᏴᏟᎠᎬᎻᎫᏦᏞᎷᏢᏒᏚᎢᏙᎳᏃɑɡ";

/// Does a word of `s` mix Latin letters with such look-alikes (`pаypal` with a Cyrillic `а`)? A word wholly in one alphabet (`Сара`) does not.
pub fn mixed_letters(s: &str) -> bool {
    s.split(|c: char| !c.is_alphanumeric()).any(|w| !w.is_ascii() && w.contains(|c: char| c.is_ascii_alphabetic()) && w.contains(|c| LOOKALIKES.contains(c)))
}

/// Is `host`, as someone wrote it, made to be taken for another one? Besides mixed words: a part wholly of look-alikes (`сосо.com`) under an
/// ending in Latin letters.
pub fn lookalike_host(host: &str) -> bool {
    let dot = ['.', '。', '．', '｡']; // all four separate the parts of a host
    let latin_ending = host.trim_end_matches(dot).rsplit(dot).next().is_some_and(|t| t.is_ascii());
    let alike = |part: &str| part.contains(char::is_alphabetic) && part.chars().filter(|c| c.is_alphabetic()).all(|c| LOOKALIKES.contains(c));
    mixed_letters(host) || (latin_ending && host.split(dot).any(alike))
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

/// A name (or other short text from the server) without anything invisible; line breaks stay, `flat` and `one_line` remove them.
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
        let next = if matches!(c, '\u{200D}' | '\u{FE0E}' | '\u{FE0F}') { chars[i + 1..].iter().copied().find(|n| !always_invisible(*n, mode)) } else { None };
        let keep = match c {
            _ if always_invisible(c, mode) => false,
            // at the end of a word too: Arabic abbreviations and Malayalam's final consonants are written so
            '\u{200C}' | '\u{200D}' if mode == Mode::Message && prev.is_some_and(joined_script) => true,
            '\u{200D}' => prev.is_some_and(emoji) && next.is_some_and(emoji),
            '\u{200C}' => false,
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

/// The start of `s` that is looked at to show `max` characters of it, so that a huge or padded text costs no more than a long one; and whether
/// there is more. Real text has fewer than three invisible characters for each visible one.
fn head(s: &str, max: usize) -> (&str, bool) {
    s.char_indices().nth(max.saturating_mul(4)).map_or((s, false), |(i, _)| (&s[..i], true))
}

/// `s` cut to `max` characters, with "…" if anything was left out, here or before (`more`). Nothing visible is just "".
fn cut(mut s: String, max: usize, more: bool) -> String {
    let end = s.char_indices().nth(max).map(|(i, _)| i);
    s.truncate(end.unwrap_or(s.len()));
    if end.is_some() || (more && !s.is_empty()) {
        s.push('…');
    }
    s
}

/// Text from the server on one line (`clean_to` elsewhere): cleaned like a name, control characters and line breaks gone, at most `max`
/// characters and "…".
pub fn flat(s: &str, max: usize) -> String {
    let (s, more) = head(s, max);
    cut(clean_name(s).chars().filter(|c| !c.is_control()).collect(), max, more)
}

/// `flat` for a text of several words or lines: every run of spaces and line breaks becomes one space, and those around it go.
pub fn one_line(s: &str, max: usize) -> String {
    let (s, more) = head(s.trim_start(), max);
    let spaced: String = s.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).collect();
    cut(clean_name(&spaced).split_whitespace().collect::<Vec<_>>().join(" "), max, more)
}

/// For `#[serde(deserialize_with = "crate::text::de")]`: text such as a channel purpose or header (lines kept), cleaned strictly when it arrives.
pub fn de<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    <String as serde::Deserialize>::deserialize(d).map(|s| clean_name(&s).into_owned())
}

/// Like `de` for a name that is drawn on one line (usernames, channel and team names): line breaks and tabs go too.
pub fn de_name<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    <String as serde::Deserialize>::deserialize(d).map(|s| flat(&s, usize::MAX))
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

    /// What the callers of the one-line helpers showed before `flat` and `one_line` replaced six copies of them (mtl-8hsn).
    #[test]
    fn the_one_line_helpers_show_what_their_callers_always_did() {
        let family = "👨\u{200D}👩\u{200D}👧";
        let word = |n: usize| "word ".repeat(n);
        for (given, max, flat, line) in [
            ("", 5, "", ""),
            ("plain", 5, "plain", "plain"),
            ("plain!", 5, "plain…", "plain…"),
            ("a  b", 9, "a  b", "a b"),
            ("  a\r\n\tb ", 9, "  ab ", "a b"),
            ("a\u{A0}\u{3000}b", 9, "a\u{A0}\u{3000}b", "a b"),
            ("a\u{0}b\u{7}c", 9, "abc", "abc"),
            ("report\u{202E}fdp.exe", 20, "reportfdp.exe", "reportfdp.exe"),
            ("ad\u{200B}min\u{200F}", 5, "admin", "admin"),
            (family, 9, family, family),
            ("שלום עולם", 9, "שלום עולם", "שלום עולם"),
            ("नमस्ते  दुनिया", 20, "नमस्ते  दुनिया", "नमस्ते दुनिया"),
            ("日本語の名前", 3, "日本語…", "日本語…"),
            (&word(3), 12, "word word wo…", "word word wo…"),
            (&word(3), 10, "word word …", "word word …"),
        ] {
            assert_eq!(crate::clean_to(given, max), flat, "{given:?}");
            assert_eq!(one_line(given, max), line, "{given:?}");
            assert_eq!(crate::embeds::plain(given, max), if given == family { "" } else { line }, "{given:?}"); // (a preview needs a letter or digit)
        }
        assert_eq!(crate::pins::one_line(&word(80)), format!("{}…", word(32)));
        // cut without an ellipsis: a person's full name in the suggestions, and the lines of a confirmation
        let person = |full: &str| crate::complete::person_item("ann", full).unwrap().1;
        assert_eq!(person(" Ann \n Lee\u{202E} "), "@ann  Ann Lee");
        assert_eq!(person(&"é".repeat(90)), format!("@ann  {}", "é".repeat(40)));
        let c = crate::admin::Confirm::new(&"s".repeat(130), "Delete\n", "a\u{200B}  b\u{202E}", "x\ty");
        assert_eq!((c.title().as_str(), c.lines()), ("Delete a  b?", [format!("Server: {}", "s".repeat(120)), "Object: a  b".into(), "Effect: xy".into()]));
        #[derive(serde::Deserialize)]
        struct N(#[serde(deserialize_with = "de_name")] String);
        let long = format!("\"a\\n b\\u202e{}\"", "c".repeat(5000));
        assert_eq!(serde_json::from_str::<N>(&long).unwrap().0, format!("a b{}", "c".repeat(5000)), "a name from the server is cleaned, never cut");
    }

    #[test]
    fn a_huge_or_padded_text_is_read_only_at_its_start_and_says_so() {
        // what the invisible padding pushes out is announced, so a file's real extension cannot be hidden behind it
        assert_eq!(flat(&format!("a.pdf{}.exe", "\u{200B}".repeat(100)), 10), "a.pdf…");
        assert_eq!(one_line(&format!("{}first {} last", " ".repeat(1000), " ".repeat(1000)), 10), "first…");
        assert_eq!(flat(&"\u{200B}".repeat(1000), 10), "", "nothing visible stays nothing, so that callers use their fallback");
        assert_eq!(flat(&"x".repeat(1000), 10), format!("{}…", "x".repeat(10)));
        assert_eq!(one_line("a \u{200B} b", 10), "a b", "a space that only an invisible character split is one space");
        let huge = "word ".repeat(2_000_000);
        let t = std::time::Instant::now();
        (0..1000).for_each(|_| assert_eq!(one_line(&huge, 4), "word…"));
        assert!(t.elapsed().as_millis() < 1000, "the cost does not grow with the text");
    }

    #[test]
    fn real_text_of_every_script_is_left_alone() {
        for t in [
            "مرحبا بالعالم، كيف الحال؟", "صلى الله عليه وسلم ﷺ", "١٤٤٥ ه\u{200D}", "الطبعة ٢ (PDF)\u{200F}", // Arabic; "AH" is written with a joiner at the end
            "می\u{200C}خواهم کتاب\u{200C}ها را بخوانم", "خانه\u{200C}ای", // Persian
            "שלום עולם, מה שלומך?", "קובץ \u{200E}report.pdf\u{200E} מצורף", "שָׁלוֹם", // Hebrew, with vowel points
            "नमस्ते दुनिया", "क्\u{200D}ष और क्\u{200C}ष", "प्रार्थना", // Hindi
            "അവന്\u{200D} വന്നു", "ශ්\u{200D}රී ලංකා", "র\u{200D}্যাব", "தமிழ்", "ខ្មែរ\u{200B}ភាសា", // Malayalam, Sinhala, Bengali, Tamil, Khmer
            "👩\u{200D}💻 👨\u{200D}👩\u{200D}👧\u{200D}👦 🏳\u{FE0F}\u{200D}🌈 👩🏽\u{200D}🚀 🧑\u{200D}🤝\u{200D}🧑 ❤\u{FE0F}\u{200D}🔥 🐻\u{200D}❄\u{FE0F} 1\u{FE0F}\u{20E3} 🇸🇦", // emoji
            "Ελλάδα, Россия, Հայաստան, 日本語, 한국어, Tiếng Việt, Yıldız",
        ] {
            assert_eq!(clean(t), t, "{t:?}");
        }
        // a name loses the marks that draw nothing, and no letter, vowel point or emoji
        for (given, name) in [
            ("می\u{200C}خواهم", "میخواهم"), ("\u{200F}דוד\u{200F}", "דוד"), ("שָׁלוֹם", "שָׁלוֹם"), ("محمد\u{61C}", "محمد"), ("क्\u{200D}ष", "क्ष"), ("प्रार्थना", "प्रार्थना"),
            ("Ann 👩🏽\u{200D}🚀", "Ann 👩🏽\u{200D}🚀"), ("🏳\u{FE0F}\u{200D}🌈", "🏳\u{FE0F}\u{200D}🌈"),
        ] {
            assert_eq!(clean_name(given), name, "{given:?}");
        }
    }

    #[test]
    fn a_joiner_goes_where_the_script_has_none() {
        for (given, shown) in [
            ("caf\u{E9}\u{200D}\u{E9}", "caféé"), ("ад\u{200C}мин", "админ"), ("Ω\u{200D}Ω", "ΩΩ"), ("שלו\u{200D}ם", "שלום"), ("日\u{200D}本", "日本"), ("a\u{200D}م", "aم"),
            ("م\u{200D}\u{200D}\u{200C}", "م\u{200D}"), // one is spelling, a row of them hides something
        ] {
            assert_eq!(clean(given), shown, "{given:?}");
        }
    }

    #[test]
    fn letters_that_imitate_latin_ones_are_noticed() {
        for t in ["pаypal", "Аnn Lee", "Ann Lее", "gοogle", "ɡoogle", "аdmin (bot)", "Օlga"] {
            assert!(mixed_letters(t), "{t}");
        }
        for t in ["", "Ann Lee", "Сара", "Анна Smith", "Ελένη", "Zoë Müller", "Yıldız", "Nguyễn", "ΔT", "東京Tower", "محمد Ali", "Привет, world"] {
            assert!(!mixed_letters(t), "{t}");
        }
        for h in ["pаypal.com", "www.pаypal.com", "сосо.com", "а1.com", "ɡithub.com", "сосо。com", "сосо．com", "www｡сосо｡com｡", "login.аррӏе.com."] {
            assert!(lookalike_host(h), "{h}");
        }
        for h in ["paypal.com", "почта.рф", "яндекс.com", "сосо.рф", "müller.de", "例え.jp", "ελλάδα.gr", "сосо。рф", "10.0.0.1", "a..b", ""] {
            assert!(!lookalike_host(h), "{h}");
        }
    }
}
