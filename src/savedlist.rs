// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The pure rules of the Saved and Pinned windows (spec 066): folding text for search, filtering and sorting the loaded posts, merging
//! pages. No drawing here; `pins.rs` draws.

use crate::api::{Post, safe_id};
use std::collections::HashSet;

/// Posts asked per page, and the most kept in memory for one window.
pub const PAGE: usize = 50;
pub const KEEP_MAX: usize = 500;
/// Search words used, characters per word, and characters of one message that are searched.
const WORDS: usize = 8;
const WORD_CHARS: usize = 64;
const HAY_CHARS: usize = 4000;
pub const QUERY_CHARS: usize = 200;

/// What a lower-case letter is taken for without its accents: itself, an ASCII letter or two, or a Greek or Cyrillic one.
/// The accents go by Unicode's decomposition (й is и with a sign, a Hangul syllable has none); the table has the letters that are not made
/// of a letter and a sign: those the web app knows (`latinise`), and three more (ð, þ, ς) for the search.
pub fn unaccented(c: char, out: &mut String) {
    let (mut letter, mut plain) = (None, true);
    if c.is_alphabetic() {
        unicode_normalization::char::decompose_canonical(c, |d| match letter {
            None => letter = Some(d),
            _ => plain &= ('\u{300}'..='\u{36f}').contains(&d),
        });
    }
    let c = letter.filter(|_| plain).unwrap_or(c);
    out.push_str(match c {
        'ð' => "d",
        'þ' => "th",
        'ς' => "σ",
        'ɐ' | 'ᴀ' | 'ᶏ' | 'ẚ' | 'ₐ' | 'ⱥ' => "a",
        'ꜳ' => "aa",
        'æ' | 'ᴁ' | 'ᴂ' => "ae",
        'ꜵ' => "ao",
        'ꜷ' => "au",
        'ꜹ' | 'ꜻ' => "av",
        'ꜽ' => "ay",
        'ƀ' | 'ƃ' | 'ɓ' | 'ʙ' | 'ᴃ' | 'ᵬ' | 'ᶀ' => "b",
        'ƈ' | 'ȼ' | 'ɕ' | 'ᴄ' | 'ↄ' | 'ꜿ' => "c",
        'đ' | 'ƌ' | 'ȡ' | 'ɖ' | 'ɗ' | 'ᴅ' | 'ᵭ' | 'ᶁ' | 'ᶑ' | 'ꝺ' => "d",
        'ǆ' | 'ǳ' => "dz",
        'ǝ' | 'ɇ' | 'ɘ' | 'ɛ' | 'ᴇ' | 'ᶒ' | 'ᶓ' | 'ₑ' | 'ⱸ' | 'ⱻ' => "e",
        'ꝫ' => "et",
        'ƒ' | 'ᵮ' | 'ᶂ' | 'ꜰ' | 'ꝼ' => "f",
        'ﬀ' => "ff",
        'ﬃ' => "ffi",
        'ﬄ' => "ffl",
        'ﬁ' => "fi",
        'ﬂ' => "fl",
        'ǥ' | 'ɠ' | 'ɡ' | 'ɢ' | 'ʛ' | 'ᵷ' | 'ᵹ' | 'ᶃ' => "g",
        'ħ' | 'ɥ' | 'ɦ' | 'ʜ' | 'ʮ' | 'ʯ' | 'ⱨ' => "h",
        'ƕ' => "hv",
        'ı' | 'ɨ' | 'ɪ' | 'ᴉ' | 'ᵢ' | 'ᶖ' => "i",
        'ĳ' => "ij",
        'ꝭ' => "is",
        'ȷ' | 'ɉ' | 'ɟ' | 'ʄ' | 'ʝ' | 'ᴊ' | 'ⱼ' => "j",
        'ƙ' | 'ʞ' | 'ᴋ' | 'ᶄ' | 'ⱪ' | 'ꝁ' | 'ꝃ' | 'ꝅ' => "k",
        'ŀ' | 'ł' | 'ƚ' | 'ȴ' | 'ɫ' | 'ɬ' | 'ɭ' | 'ʟ' | 'ᴌ' | 'ᶅ' | 'ⱡ' | 'ꝉ' | 'ꞁ' => "l",
        'ǉ' => "lj",
        'ɯ' | 'ɰ' | 'ɱ' | 'ᴍ' | 'ᵯ' | 'ᶆ' => "m",
        'ƞ' | 'ȵ' | 'ɲ' | 'ɳ' | 'ɴ' | 'ᴎ' | 'ᵰ' | 'ᶇ' => "n",
        'ǌ' => "nj",
        'ø' | 'ɔ' | 'ɵ' | 'ᴏ' | 'ᴐ' | 'ᴑ' | 'ᴓ' | 'ᶗ' | 'ₒ' | 'ⱺ' | 'ꝋ' | 'ꝍ' => "o",
        'œ' | 'ɶ' | 'ᴔ' => "oe",
        'ƣ' => "oi",
        'ꝏ' => "oo",
        'ȣ' | 'ᴕ' => "ou",
        'ƥ' | 'ᴘ' | 'ᵱ' | 'ᵽ' | 'ᶈ' | 'ꝑ' | 'ꝓ' | 'ꝕ' => "p",
        'ɋ' | 'ʠ' | 'ꝗ' | 'ꝙ' => "q",
        'ɍ' | 'ɹ' | 'ɺ' | 'ɻ' | 'ɼ' | 'ɽ' | 'ɾ' | 'ɿ' | 'ʀ' | 'ʁ' | 'ᴙ' | 'ᴚ' | 'ᵣ' | 'ᵲ' | 'ᵳ' | 'ᶉ' | 'ⱹ' | 'ꞃ' => "r",
        'ſ' | 'ȿ' | 'ʂ' | 'ᵴ' | 'ᶊ' | 'ẜ' | 'ẝ' | 'ꜱ' | 'ꞅ' => "s",
        'ß' => "ss",
        'ﬆ' => "st",
        'ŧ' | 'ƫ' | 'ƭ' | 'ȶ' | 'ʇ' | 'ʈ' | 'ᴛ' | 'ᵵ' | 'ⱦ' | 'ꞇ' => "t",
        'ᵺ' => "th",
        'ꜩ' => "tz",
        'ᴜ' | 'ᴝ' | 'ᵤ' | 'ᶙ' => "u",
        'ᵫ' => "ue",
        'ꝸ' => "um",
        'ʋ' | 'ʌ' | 'ᴠ' | 'ᵥ' | 'ᶌ' | 'ⱱ' | 'ⱴ' | 'ꝟ' => "v",
        'ꝡ' => "vy",
        'ʍ' | 'ᴡ' | 'ⱳ' => "w",
        'ᶍ' | 'ₓ' => "x",
        'ƴ' | 'ɏ' | 'ʎ' | 'ʏ' | 'ỿ' => "y",
        'ƶ' | 'ȥ' | 'ɀ' | 'ʐ' | 'ʑ' | 'ᴢ' | 'ᵶ' | 'ᶎ' | 'ⱬ' => "z",
        c => return out.push(c),
    });
}

/// Lower case with accents removed (`É` and `e\u{301}` both become `e`), so "cafe" finds "Café". Lower-casing comes first (`İ` becomes
/// `i` and a combining dot, which is then dropped).
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase).filter(|c| !('\u{300}'..='\u{36f}').contains(c)) {
        unaccented(c, &mut out);
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Age {
    #[default]
    Any,
    Day,
    Week,
    Month,
}

impl Age {
    pub const ALL: [(Age, &'static str); 4] = [(Age::Any, "Any time"), (Age::Day, "Last 24 hours"), (Age::Week, "Last 7 days"), (Age::Month, "Last 30 days")];

    fn millis(self) -> Option<i64> {
        let day = 86_400_000;
        match self {
            Age::Any => None,
            Age::Day => Some(day),
            Age::Week => Some(7 * day),
            Age::Month => Some(30 * day),
        }
    }
}

/// Mattermost keeps no time for when a message was saved, so the order is by when it was posted.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Sort {
    #[default]
    Newest,
    Oldest,
}

#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct Filters {
    pub query: String,
    /// Channel id and author id ("" = any).
    pub channel: String,
    pub author: String,
    pub file: bool,
    pub image: bool,
    pub video: bool,
    pub link: bool,
    pub age: Age,
    pub sort: Sort,
}

impl Filters {
    /// Whether anything narrows the list (the sort order does not).
    pub fn active(&self) -> bool {
        Filters { query: self.query.trim().to_string(), sort: Sort::Newest, ..self.clone() } != Filters::default()
    }

    pub fn clear(&mut self) {
        *self = Filters { sort: self.sort, ..Filters::default() };
    }
}

/// What a post is searched for: its text, its author's and channel's names and its file names, folded.
fn haystack(p: &Post, author: &str, channel: &str) -> String {
    let mut h: String = if crate::priority::is_burn(p) { String::new() } else { p.preview_text().chars().take(HAY_CHARS).collect() };
    for part in [author, channel].into_iter().chain(p.metadata.files.iter().map(|f| f.name.as_str())) {
        h.push(' ');
        h.extend(part.chars().take(120));
    }
    fold(&h)
}

fn has_link(p: &Post) -> bool {
    !p.metadata.embeds.is_empty() || p.message.contains("http://") || p.message.contains("https://")
}

/// Indexes into `posts` of the ones to show, in order. `label` gives (author, channel) names, `keep` drops posts that no longer belong
/// (for example one I just unsaved), `now` is in milliseconds. Every word of the query must appear (AND); an empty query matches all.
pub fn select(posts: &[Post], f: &Filters, now: i64, label: impl Fn(&Post) -> (String, String), keep: impl Fn(&Post) -> bool) -> Vec<usize> {
    let folded = fold(&f.query);
    let words: Vec<String> = folded.split_whitespace().take(WORDS).map(|w| w.chars().take(WORD_CHARS).collect()).collect();
    let since = f.age.millis().map(|m| now.saturating_sub(m));
    let mut out: Vec<usize> = (0..posts.len())
        .filter(|&i| {
            let p = &posts[i];
            if !keep(p) || (!f.channel.is_empty() && p.channel_id != f.channel) || (!f.author.is_empty() && p.user_id != f.author) || since.is_some_and(|s| p.create_at < s) {
                return false;
            }
            let files = &p.metadata.files;
            if (f.file && files.is_empty()) || (f.image && !files.iter().any(|x| x.mime_type.starts_with("image/"))) || (f.video && !files.iter().any(|x| x.mime_type.starts_with("video/"))) || (f.link && !has_link(p)) {
                return false;
            }
            if words.is_empty() {
                return true;
            }
            let (author, channel) = label(p);
            let hay = haystack(p, &author, &channel);
            words.iter().all(|w| hay.contains(w.as_str()))
        })
        .collect();
    out.sort_by_key(|&i| (posts[i].create_at, i)); // oldest first, ties in list order
    if f.sort == Sort::Newest {
        out.reverse();
    }
    out
}

/// Add a fetched page: posts with an unusable id are dropped, posts already held are skipped, and at most `KEEP_MAX` are kept.
/// Returns how many were added.
pub fn append(held: &mut Vec<Post>, page: Vec<Post>) -> usize {
    let mut have: HashSet<String> = held.iter().map(|p| p.id.clone()).collect();
    let before = held.len();
    for p in page {
        if held.len() >= KEEP_MAX {
            break;
        }
        if safe_id(&p.id).is_ok() && safe_id(&p.channel_id).is_ok() && have.insert(p.id.clone()) {
            held.push(p);
        }
    }
    held.len() - before
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(id: &str, at: i64, msg: &str) -> Post {
        serde_json::from_value(serde_json::json!({"id": id, "user_id": "u1", "channel_id": "c1", "message": msg, "create_at": at})).unwrap()
    }

    fn with_files(id: &str, at: i64, files: serde_json::Value) -> Post {
        serde_json::from_value(serde_json::json!({"id": id, "user_id": "u2", "channel_id": "c2", "message": "", "create_at": at, "metadata": {"files": files}})).unwrap()
    }

    fn names(p: &Post) -> (String, String) {
        (if p.user_id == "u1" { "Zoë Müller".into() } else { "Bob".into() }, if p.channel_id == "c1" { "General".into() } else { "Ops".into() })
    }

    fn run(posts: &[Post], f: &Filters) -> Vec<usize> {
        select(posts, f, 1_000_000_000, names, |_| true)
    }

    fn q(s: &str) -> Filters {
        Filters { query: s.into(), ..Default::default() }
    }

    #[test]
    fn folding_ignores_case_and_accents_in_both_forms() {
        assert_eq!(fold("Café ÉCOLE Łódź Ørsted"), "cafe ecole lodz orsted");
        assert_eq!(fold("cafe\u{301}"), "cafe"); // decomposed accent
        assert_eq!(fold("日本語 ΑΒΓ"), "日本語 αβγ");
        assert_eq!(fold(""), "");
        assert_eq!(fold("İstanbul Straße Æther Þor"), "istanbul strasse aether thor");
        assert_eq!(fold("Tiếng Việt Phở Ngữ Ĉu ĝi ŭ"), "tieng viet pho ngu cu gi u");
        assert_eq!(fold("Nǐ hǎo Ṣaḥīḥ ﬁn"), "ni hao sahih fin");
        assert_eq!(fold("한국 が क़ ≠"), "한국 が क़ ≠"); // no accents: other scripts and signs stay whole
        assert_eq!(fold("Ελλάδα Ώρα ΟΔΟΣ"), "ελλαδα ωρα οδοσ");
        assert_eq!(fold("Йод Ёлка"), "иод елка");
    }

    #[test]
    fn words_are_anded_over_text_author_channel_and_file_names() {
        let posts = [post("a", 1, "Deploy the café menu"), with_files("b", 2, serde_json::json!([{"id": "f", "name": "Report.PDF", "mime_type": "application/pdf"}]))];
        assert_eq!(run(&posts, &q("")), [1, 0]); // newest first
        assert_eq!(run(&posts, &q("CAFE deploy")), [0]);
        assert_eq!(run(&posts, &q("cafe missing")), Vec::<usize>::new());
        assert_eq!(run(&posts, &q("zoe muller")), [0]); // author, diacritics folded
        assert_eq!(run(&posts, &q("ops bob")), [1]); // channel and author
        assert_eq!(run(&posts, &q("report pdf")), [1]); // file name
        assert_eq!(run(&posts, &q("   ")), [1, 0]); // blank is empty
    }

    #[test]
    fn filters_narrow_and_combine() {
        let posts = [
            post("a", 10, "see https://example.com"),
            with_files("b", 20, serde_json::json!([{"id": "f", "name": "x.png", "mime_type": "image/png"}])),
            with_files("c", 30, serde_json::json!([{"id": "g", "name": "v.mp4", "mime_type": "video/mp4"}, {"id": "h", "name": "n.txt", "mime_type": "text/plain"}])),
        ];
        let f = |f: Filters| run(&posts, &f);
        assert_eq!(f(Filters { file: true, ..Default::default() }), [2, 1]);
        assert_eq!(f(Filters { image: true, ..Default::default() }), [1]);
        assert_eq!(f(Filters { video: true, ..Default::default() }), [2]);
        assert_eq!(f(Filters { link: true, ..Default::default() }), [0]);
        assert_eq!(f(Filters { channel: "c2".into(), sort: Sort::Oldest, ..Default::default() }), [1, 2]);
        assert_eq!(f(Filters { author: "u1".into(), ..Default::default() }), [0]);
        assert_eq!(f(Filters { video: true, image: true, ..Default::default() }), Vec::<usize>::new()); // AND
        // dates: now is 1e9 ms; a post 2 days old is out of "24 hours" but in "7 days"
        let old = [post("o", 1_000_000_000 - 2 * 86_400_000, "x"), post("n", 1_000_000_000 - 1000, "y")];
        assert_eq!(select(&old, &Filters { age: Age::Day, ..Default::default() }, 1_000_000_000, names, |_| true), [1]);
        assert_eq!(select(&old, &Filters { age: Age::Week, ..Default::default() }, 1_000_000_000, names, |_| true), [1, 0]);
        assert_eq!(select(&old, &Filters::default(), 1_000_000_000, names, |_| false), Vec::<usize>::new()); // keep() drops all
    }

    #[test]
    fn sort_is_stable_for_equal_times() {
        let posts = [post("a", 5, ""), post("b", 5, ""), post("c", 9, "")];
        assert_eq!(run(&posts, &Filters::default()), [2, 1, 0]);
        assert_eq!(run(&posts, &Filters { sort: Sort::Oldest, ..Default::default() }), [0, 1, 2]);
    }

    #[test]
    fn hostile_text_cannot_slow_or_break_the_filter() {
        let posts = [post("a", 1, &"é".repeat(100_000)), post("b", 2, "\u{0}\u{202E}x\u{301}\u{301}\u{301}")];
        let long_query = "é ".repeat(5000);
        assert_eq!(run(&posts, &q(&long_query)).len(), 2); // 8 words at most, so it ends quickly (the author "Zoë" holds an e too)
        assert_eq!(run(&posts, &q("x")), [1]);
        assert_eq!(run(&posts, &q("\u{0}")), [1]);
        assert_eq!(run(&[], &q("a")), Vec::<usize>::new());
        let word = "a".repeat(10_000);
        run(&posts, &q(&word));
    }

    #[test]
    fn active_ignores_blank_query_and_sort() {
        let mut f = Filters { sort: Sort::Oldest, query: "  ".into(), ..Default::default() };
        assert!(!f.active());
        f.link = true;
        assert!(f.active());
        f.clear();
        assert!(!f.active() && f.sort == Sort::Oldest && !f.link);
    }

    #[test]
    fn pages_merge_once_and_stay_bounded() {
        let mut held = vec![post("a", 1, "")];
        assert_eq!(append(&mut held, vec![post("a", 1, ""), post("b", 2, ""), post("../x", 3, ""), post("", 4, "")]), 1);
        assert_eq!(held.len(), 2);
        let many: Vec<Post> = (0..KEEP_MAX + 20).map(|i| post(&format!("p{i}"), i as i64, "")).collect();
        append(&mut held, many);
        assert_eq!(held.len(), KEEP_MAX);
        assert_eq!(append(&mut held, vec![post("zz", 1, "")]), 0);
    }
}
