// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Message search, the pure parts: reading Mattermost's search syntax (`from:`, `in:`, `on:`, `before:`, `after:`, `-term`,
//! "phrase", `term*`, `#tag`) for hints, highlighting and autocomplete; the request body; the list of recent searches.
//! The terms are always sent to the server exactly as typed (trimmed and capped); nothing here changes what is searched.
use serde_json::{Value, json};
use std::ops::Range;

/// Results asked for per page, and the most results kept over all pages.
pub const PER_PAGE: u32 = 50;
pub const MAX_RESULTS: usize = 200;
/// Longest search text (characters), and how many searches are remembered.
pub const MAX_QUERY: usize = 256;
pub const MAX_RECENT: usize = 10;
/// Highlight limits: terms taken from a query, ranges kept per result.
const MAX_TERMS: usize = 12;
const MAX_RANGES: usize = 64;

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub enum Op {
    From,
    In,
    On,
    Before,
    After,
}

#[derive(PartialEq, Eq, Clone, Debug)]
pub enum Token {
    Word(String),
    Phrase(String),
    /// `term*` (the text without the star)
    Prefix(String),
    /// `#tag` (with the `#`)
    Hashtag(String),
    /// `-term` or `-"phrase"` (the text without the dash)
    Exclude(String),
    /// An operator and its value; for the date operators `ok` says whether the value is a real `YYYY-MM-DD` date.
    Operator { op: Op, value: String, ok: bool },
}

/// The search text as it is sent: trimmed and cut to `MAX_QUERY` characters.
pub fn normalize(q: &str) -> String {
    q.trim().chars().take(MAX_QUERY).collect::<String>().trim_end().to_string()
}

fn op_of(name: &str) -> Option<Op> {
    Some(match name.to_ascii_lowercase().as_str() {
        "from" => Op::From,
        "in" => Op::In,
        "on" => Op::On,
        "before" => Op::Before,
        "after" => Op::After,
        _ => return None,
    })
}

/// `YYYY-MM-DD` and a real calendar date.
pub fn valid_date(s: &str) -> bool {
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok() && s.len() == 10
}

/// Split into tokens. A quote opens a phrase that runs to the next quote (or the end); anything odd is just a word.
pub fn parse(q: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut rest = q;
    while out.len() < 64 {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        let (neg, body) = match rest.strip_prefix('-') {
            Some(b) if !b.is_empty() && !b.starts_with(char::is_whitespace) => (true, b),
            _ => (false, rest),
        };
        if let Some(p) = body.strip_prefix('"') {
            let (text, after) = p.split_once('"').unwrap_or((p, ""));
            rest = after;
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if text.is_empty() {
                continue;
            }
            out.push(if neg { Token::Exclude(text) } else { Token::Phrase(text) });
            continue;
        }
        let end = body.find(char::is_whitespace).unwrap_or(body.len());
        let (word, after) = body.split_at(end);
        rest = after;
        out.push(if neg {
            Token::Exclude(word.to_string())
        } else if let Some((name, value)) = word.split_once(':').and_then(|(n, v)| Some((op_of(n)?, v))) {
            let ok = !matches!(name, Op::On | Op::Before | Op::After) || valid_date(value);
            Token::Operator { op: name, value: value.to_string(), ok }
        } else if let Some(w) = word.strip_suffix('*').filter(|w| !w.is_empty()) {
            Token::Prefix(w.to_string())
        } else if word.starts_with('#') && word.len() > 1 {
            Token::Hashtag(word.to_string())
        } else {
            Token::Word(word.to_string())
        });
    }
    out
}

/// A problem worth telling the user about before they search (a date the server would not understand).
pub fn problem(q: &str) -> Option<String> {
    parse(q).into_iter().find_map(|t| match t {
        Token::Operator { op, ok: false, value } if matches!(op, Op::On | Op::Before | Op::After) => {
            let name = match op { Op::On => "on", Op::Before => "before", _ => "after" };
            let shown: String = value.chars().take(20).collect();
            Some(format!("{name}: wants a date like 2026-12-31 (got \"{shown}\")"))
        }
        _ => None,
    })
}

/// The request body for a search. `terms` is sent as typed; `page` counts from 0.
/// `tz_offset` is seconds east of UTC: the server needs it to read `on:`/`before:`/`after:` as my local days, like the web app.
pub fn request_body(terms: &str, page: u32, include_deleted: bool, tz_offset: i32) -> Value {
    json!({"terms": normalize(terms), "is_or_search": false, "page": page.min(MAX_RESULTS as u32 / PER_PAGE), "per_page": PER_PAGE, "include_deleted_channels": include_deleted, "time_zone_offset": tz_offset})
}

/// Which operator the last word of the query is completing, and what has been typed after the colon.
pub fn completing(q: &str) -> Option<(Op, &str)> {
    if q.ends_with(char::is_whitespace) {
        return None;
    }
    let last = q.rsplit(char::is_whitespace).next()?;
    let (name, prefix) = last.split_once(':')?;
    match op_of(name)? {
        op @ (Op::From | Op::In) if !prefix.contains('"') => Some((op, prefix)),
        _ => None,
    }
}

/// The query with its last word (`from:ma`) replaced by the chosen completion and a space.
pub fn apply(q: &str, op: Op, value: &str) -> String {
    let start = q.rfind(char::is_whitespace).map_or(0, |i| i + q[i..].chars().next().map_or(1, char::len_utf8));
    let name = if op == Op::From { "from" } else { "in" };
    format!("{}{name}:{value} ", &q[..start])
}

/// Characters that belong to a word: letters, digits, `_`, and combining marks (so `e` does not match half of `é`).
fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || matches!(c, '\u{300}'..='\u{36F}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20FF}' | '\u{FE20}'..='\u{FE2F}' | '\u{200D}')
}

fn fold(s: &str) -> Vec<char> {
    s.chars().flat_map(char::to_lowercase).collect()
}

/// What to highlight: every plain word, phrase, `term*` and `#tag` of the query (never exclusions or operators), as (text, may continue the word).
pub fn terms(q: &str) -> Vec<(String, bool)> {
    parse(q)
        .into_iter()
        .filter_map(|t| match t {
            Token::Word(w) | Token::Phrase(w) | Token::Hashtag(w) => Some((w, false)),
            Token::Prefix(w) => Some((w, true)),
            _ => None,
        })
        .take(MAX_TERMS)
        .collect()
}

/// Byte ranges of `text` to highlight: whole-word, case-insensitive matches of `terms`, merged, always on character boundaries.
/// Case folding can change the length (`İ` becomes `i` and a combining dot), so the match runs on the folded characters and is
/// mapped back; a match that would end inside one original character is refused.
pub fn highlight(text: &str, terms: &[(String, bool)]) -> Vec<Range<usize>> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    // folded char -> index of the original char it came from
    let mut hay: Vec<char> = Vec::new();
    let mut from: Vec<usize> = Vec::new();
    for (i, (_, c)) in chars.iter().enumerate() {
        for f in c.to_lowercase() {
            hay.push(f);
            from.push(i);
        }
    }
    let mut found: Vec<Range<usize>> = Vec::new();
    for (term, open_end) in terms {
        let needle = fold(term);
        if needle.is_empty() || needle.len() > hay.len() {
            continue;
        }
        for s in 0..=hay.len() - needle.len() {
            if hay[s..s + needle.len()] != needle[..] {
                continue;
            }
            let e = s + needle.len(); // exclusive, in folded chars
            if (s > 0 && from[s - 1] == from[s]) || (e < hay.len() && from[e] == from[e - 1]) {
                continue; // starts or ends inside one original character
            }
            let (a, b) = (from[s], if e < hay.len() { from[e] } else { chars.len() });
            if a > 0 && word_char(chars[a - 1].1) && word_char(chars[a].1) {
                continue;
            }
            if !open_end && b < chars.len() && word_char(chars[b].1) && word_char(chars[b - 1].1) {
                continue;
            }
            // a prefix match runs to the end of the word
            let mut b = b;
            if *open_end {
                while b < chars.len() && word_char(chars[b].1) {
                    b += 1;
                }
            }
            let end = chars.get(b).map_or(text.len(), |x| x.0);
            found.push(chars[a].0..end);
            if found.len() >= MAX_RANGES * 2 {
                break;
            }
        }
    }
    found.sort_by_key(|r| (r.start, r.end));
    let mut out: Vec<Range<usize>> = Vec::new();
    for r in found {
        match out.last_mut() {
            Some(l) if r.start <= l.end => l.end = l.end.max(r.end),
            _ => out.push(r),
        }
    }
    out.truncate(MAX_RANGES);
    out
}

/// Remember a search at the front of the list: no empty ones, no duplicates, at most `MAX_RECENT`.
/// Returns whether the list changed.
pub fn push_recent(list: &mut Vec<String>, q: &str) -> bool {
    let q = normalize(q);
    if q.is_empty() || q.chars().any(char::is_control) || list.first() == Some(&q) {
        return false;
    }
    list.retain(|x| *x != q);
    list.insert(0, q);
    list.truncate(MAX_RECENT);
    true
}

/// The list belongs to one server and user (`owner`): for anyone else it is emptied. Returns whether anything changed.
pub fn claim_recent(list: &mut Vec<String>, saved_owner: &mut String, owner: &str) -> bool {
    if saved_owner == owner {
        return false;
    }
    let changed = !list.is_empty() || !saved_owner.is_empty();
    list.clear();
    *saved_owner = owner.to_string();
    changed
}

/// What goes into the config file: the list and its owner, or nothing when drafts are not kept (the list then lives in memory only).
pub fn persisted(keep: bool, list: &[String], owner: &str) -> (Vec<String>, String) {
    if keep { (list.to_vec(), owner.to_string()) } else { (Vec::new(), String::new()) }
}

/// A list read from the config file, made safe: control characters dropped, cut, no empties or duplicates, bounded.
pub fn clean_recent(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in list {
        let s = normalize(&s.chars().filter(|c| !c.is_control()).collect::<String>());
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
        if out.len() >= MAX_RECENT {
            break;
        }
    }
    out
}

/// A chip label: at most 32 characters.
pub fn chip(s: &str) -> String {
    if s.chars().count() > 32 { format!("{}…", s.chars().take(31).collect::<String>()) } else { s.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hl(text: &str, q: &str) -> Vec<String> {
        highlight(text, &terms(q)).into_iter().map(|r| text[r].to_string()).collect()
    }

    #[test]
    fn parses_every_operator() {
        let t = parse(r#"from:ann in:town-square on:2026-01-02 -spam "red car" mo* #tag hello"#);
        assert_eq!(t.len(), 8);
        assert_eq!(t[0], Token::Operator { op: Op::From, value: "ann".into(), ok: true });
        assert_eq!(t[2], Token::Operator { op: Op::On, value: "2026-01-02".into(), ok: true });
        assert_eq!(t[3], Token::Exclude("spam".into()));
        assert_eq!(t[4], Token::Phrase("red car".into()));
        assert_eq!(t[5], Token::Prefix("mo".into()));
        assert_eq!(t[6], Token::Hashtag("#tag".into()));
        assert_eq!(t[7], Token::Word("hello".into()));
    }

    #[test]
    fn odd_input_does_not_panic() {
        for q in ["", "-", "--", "\"", "\"\"", "-\"", "from:", "*", "#", "a\"b", "before:\u{1F600}", "in:\"x y\" z", "  \t ", "-from:x"] {
            let _ = parse(q);
            let _ = problem(q);
            let _ = completing(q);
        }
        assert_eq!(parse("\"open phrase here"), vec![Token::Phrase("open phrase here".into())]);
        assert_eq!(parse("-"), vec![Token::Word("-".into())]);
        assert_eq!(parse("*"), vec![Token::Word("*".into())]);
        assert!(parse(&"a ".repeat(1000)).len() <= 64);
    }

    #[test]
    fn dates_are_checked() {
        assert!(valid_date("2026-02-28"));
        assert!(!valid_date("2026-02-30"));
        assert!(!valid_date("2026-2-3"));
        assert!(!valid_date("+2026-02-03"));
        assert_eq!(problem("hi before:2026-13-01").unwrap(), "before: wants a date like 2026-12-31 (got \"2026-13-01\")");
        assert!(problem("on:2026-01-01 from:x").is_none());
        assert!(problem("after:\u{202E}evil").unwrap().len() < 100);
    }

    #[test]
    fn body_is_bounded_and_complete() {
        let b = request_body(&format!("  {}  ", "x".repeat(1000)), 2, true, 3600);
        assert_eq!(b["time_zone_offset"], 3600);
        assert_eq!(b["terms"].as_str().unwrap().chars().count(), MAX_QUERY);
        assert_eq!(b["page"], 2);
        assert_eq!(b["per_page"], PER_PAGE);
        assert_eq!(b["is_or_search"], false);
        assert_eq!(b["include_deleted_channels"], true);
        assert_eq!(request_body("a", 99, false, -18000)["page"], 4);
        assert_eq!(request_body("héllo wörld", 0, false, 0)["terms"], "héllo wörld");
        assert_eq!(request_body("a", 0, false, -18000)["time_zone_offset"], -18000);
    }

    #[test]
    fn completion_context() {
        assert_eq!(completing("hi from:an"), Some((Op::From, "an")));
        assert_eq!(completing("FROM:"), Some((Op::From, "")));
        assert_eq!(completing("in:tow"), Some((Op::In, "tow")));
        assert_eq!(completing("from:ann "), None);
        assert_eq!(completing("on:2026"), None);
        assert_eq!(completing("hello"), None);
        assert_eq!(completing("from:\"a"), None);
        assert_eq!(apply("hi from:an", Op::From, "ann"), "hi from:ann ");
        assert_eq!(apply("in:t", Op::In, "town"), "in:town ");
        assert_eq!(apply("é in:t", Op::In, "town"), "é in:town ");
    }

    #[test]
    fn highlights_whole_words_case_insensitively() {
        assert_eq!(hl("Hello world, hello!", "hello"), vec!["Hello", "hello"]);
        assert!(hl("shelling", "hell").is_empty());
        assert_eq!(hl("the red car is red", "\"red car\""), vec!["red car"]);
        assert_eq!(hl("moon and moose, remo", "mo*"), vec!["moon", "moose"]);
        assert_eq!(hl("a #Rust day, rust.", "#rust rust"), vec!["#Rust", "rust"]);
        assert!(hl("spam here", "-spam from:bob in:x").is_empty());
        assert_eq!(hl("overlap overlapping", "overlap overlap*"), vec!["overlap", "overlapping"]);
    }

    #[test]
    fn highlight_is_safe_on_odd_unicode() {
        // emoji around and inside the match
        let t = "\u{1F600}hi\u{1F600} \u{1F468}\u{200D}\u{1F469} hi";
        assert_eq!(hl(t, "hi"), vec!["hi", "hi"]);
        assert_eq!(hl(t, "\u{1F600}hi\u{1F600}"), vec!["\u{1F600}hi\u{1F600}"]);
        // combining marks: "e" is not half of "e\u{301}"
        assert!(hl("cafe\u{301} ok", "cafe").is_empty());
        assert_eq!(hl("cafe\u{301} ok", "cafe\u{301}"), vec!["cafe\u{301}"]);
        assert_eq!(hl("caf\u{e9} ok", "CAF\u{c9}"), vec!["caf\u{e9}"]);
        // Turkish dotted capital I folds to two chars: never cut in the middle
        assert!(hl("\u{130}", "i").is_empty());
        assert_eq!(hl("\u{130}STANBUL x", "\u{130}stanbul"), vec!["\u{130}STANBUL"]);
        assert_eq!(hl("x \u{130}", "\u{130}"), vec!["\u{130}"]);
        // German sharp s, final sigma, empty and huge inputs
        let _ = hl("Stra\u{df}e \u{3a3}\u{3af}\u{3c3}\u{3c5}\u{3c6}\u{3bf}\u{3c2}", "strasse \u{3c3}\u{3af}\u{3c3}\u{3c5}\u{3c6}\u{3bf}\u{3c2}");
        assert!(hl("", "a").is_empty());
        assert!(highlight("abc", &[(String::new(), false)]).is_empty());
        let big = "a ".repeat(5000);
        assert!(highlight(&big, &terms("a")).len() <= MAX_RANGES);
    }

    #[test]
    fn ranges_are_always_char_boundaries() {
        let t = "\u{130}i\u{307} \u{1F600}e\u{301}\u{1F468}\u{200D}\u{1F469} Z\u{3a3}";
        for q in ["i", "\u{130}", "e", "e\u{301}", "z", "\u{3c3}", "\u{1F600}", "i\u{307}", "\u{130}*", "i*", "e*"] {
            for r in highlight(t, &terms(q)) {
                assert!(t.is_char_boundary(r.start) && t.is_char_boundary(r.end) && r.start < r.end, "{q}");
            }
        }
    }

    #[test]
    fn recent_list_is_bounded_and_deduped() {
        let mut l = Vec::new();
        for i in 0..15 {
            push_recent(&mut l, &format!("q{i}"));
        }
        assert_eq!(l.len(), MAX_RECENT);
        assert_eq!(l[0], "q14");
        assert!(push_recent(&mut l, "q10"));
        assert!(!push_recent(&mut l, "q10"));
        assert_eq!(l[0], "q10");
        assert_eq!(l.iter().filter(|x| *x == "q10").count(), 1);
        push_recent(&mut l, "   ");
        push_recent(&mut l, "a\nb");
        assert_eq!(l[0], "q10");
        push_recent(&mut l, &"é".repeat(400));
        assert_eq!(l[0].chars().count(), MAX_QUERY);
        assert_eq!(l.len(), MAX_RECENT);
    }

    #[test]
    fn recent_searches_are_written_only_when_drafts_are_kept() {
        let l = vec!["a".to_string()];
        assert_eq!(persisted(true, &l, "s|u"), (l.clone(), "s|u".to_string()));
        assert_eq!(persisted(false, &l, "s|u"), (Vec::new(), String::new()));
    }

    #[test]
    fn list_belongs_to_one_owner() {
        let (mut l, mut o) = (vec!["a".to_string()], String::new());
        assert!(claim_recent(&mut l, &mut o, "s|u1")); // unknown owner: not trusted
        assert!(l.is_empty());
        push_recent(&mut l, "x");
        assert!(!claim_recent(&mut l, &mut o, "s|u1"));
        assert_eq!(l, ["x"]);
        assert!(claim_recent(&mut l, &mut o, "s|u2"));
        assert!(l.is_empty() && o == "s|u2");
    }

    #[test]
    fn config_list_is_cleaned() {
        let raw = vec!["ok".into(), "ok".into(), "".into(), "a\u{7}b".into(), "x".repeat(900)];
        let c = clean_recent(raw);
        assert_eq!(c[0], "ok");
        assert_eq!(c[1], "ab");
        assert_eq!(c[2].chars().count(), MAX_QUERY);
        assert_eq!(c.len(), 3);
        assert_eq!(clean_recent((0..50).map(|i| i.to_string()).collect()).len(), MAX_RECENT);
    }

    #[test]
    fn chip_is_short() {
        assert_eq!(chip("abc"), "abc");
        assert_eq!(chip(&"é".repeat(40)).chars().count(), 32);
    }
}
