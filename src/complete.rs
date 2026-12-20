// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Autocomplete in the message box: what is being typed at the cursor (`@name`, `:emoji`), and the matching suggestions.
//! Pure text logic; the window code only draws the list and applies a choice.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Mention,
    Emoji,
}

/// A word being completed: its kind, where it starts (in characters, at the `@` or `:`), and what follows the marker so far.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Token {
    pub kind: Kind,
    pub start: usize,
    pub prefix: String,
}

fn name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '-' | '+')
}

/// The word that ends at character position `cursor`, if it looks like `@prefix` or `:prefix` at the start of a word.
/// A `:` needs two letters after it (so "12:30" and a smiley do not trigger), an `@` can be bare.
pub fn token_at(text: &str, cursor: usize) -> Option<Token> {
    let chars: Vec<char> = text.chars().collect();
    let cursor = cursor.min(chars.len());
    let mut i = cursor;
    while i > 0 && name_char(chars[i - 1]) {
        i -= 1;
    }
    if i == 0 {
        return None;
    }
    let kind = match chars[i - 1] {
        '@' => Kind::Mention,
        ':' => Kind::Emoji,
        _ => return None,
    };
    let start = i - 1;
    if start > 0 && !chars[start - 1].is_whitespace() && !matches!(chars[start - 1], '(' | '"' | '\'') {
        return None; // in the middle of a word or an address ("name@host", "12:30")
    }
    let prefix: String = chars[i..cursor].iter().collect();
    if kind == Kind::Emoji && prefix.chars().count() < 2 {
        return None;
    }
    Some(Token { kind, start, prefix })
}

/// Up to `max` suggestions (`specials`: offer @channel, @all and @here, which make no sense in a direct message): (text to insert, label). Prefix matches first, then others containing the prefix; case-insensitive.
pub fn suggest(kind: Kind, prefix: &str, people: &[&str], specials: bool, max: usize) -> Vec<(String, String)> {
    let p = prefix.to_lowercase();
    if kind == Kind::Emoji {
        // every emoji, found by its GitHub name or its Unicode name; the name inserted is the one Mattermost most likely knows
        return crate::emoji::search(&p, max)
            .into_iter()
            .map(|e| (format!(":{}: ", e.send), format!("{}  :{}:", e.glyph, e.send)))
            .collect();
    }
    let mut names: Vec<(String, String)> = match kind {
        Kind::Mention => ["channel", "all", "here"].iter().copied().filter(|_| specials).chain(people.iter().copied()).map(|n| (format!("@{n} "), format!("@{n}"))).collect(),
        Kind::Emoji => Vec::new(), // handled above
    };
    let key = |s: &(String, String)| s.0.trim().trim_matches(':').trim_start_matches('@').to_lowercase();
    names.retain(|n| key(n).contains(&p));
    names.sort_by_key(|n| (!key(n).starts_with(&p), key(n).len(), key(n)));
    names.dedup_by(|a, b| a.0 == b.0);
    names.truncate(max);
    names
}

/// Replace the token that ends at `cursor` with `insert`; returns the new text and the cursor (in characters) after it.
pub fn apply(text: &str, t: &Token, cursor: usize, insert: &str) -> (String, usize) {
    let chars: Vec<char> = text.chars().collect();
    let cursor = cursor.min(chars.len());
    // a cursor in the middle of a word replaces the rest of that word too
    let mut end = cursor;
    while end < chars.len() && name_char(chars[end]) {
        end += 1;
    }
    let mut out: String = chars[..t.start.min(cursor)].iter().collect();
    // no second space when one already follows
    out.push_str(if chars.get(end).is_some_and(|c| c.is_whitespace()) { insert.trim_end_matches(' ') } else { insert });
    let at = out.chars().count();
    out.extend(chars[end..].iter());
    (out, at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_word_at_the_cursor() {
        assert_eq!(token_at("hi @al", 6), Some(Token { kind: Kind::Mention, start: 3, prefix: "al".into() }));
        assert_eq!(token_at("@", 1), Some(Token { kind: Kind::Mention, start: 0, prefix: String::new() }));
        assert_eq!(token_at("ok :sm", 6), Some(Token { kind: Kind::Emoji, start: 3, prefix: "sm".into() }));
        assert_eq!(token_at("(@bob", 5).map(|t| t.start), Some(1));
        assert_eq!(token_at("hi @al and", 6).map(|t| t.prefix), Some("al".into())); // cursor inside the line
    }

    #[test]
    fn ignores_what_is_not_a_trigger() {
        for (t, c) in [("12:30", 5), ("a :s", 4), ("mail me@host", 12), ("hello", 5), ("", 0), ("@bob ", 5), ("x:smile", 7)] {
            assert_eq!(token_at(t, c), None, "{t:?}");
        }
        assert_eq!(token_at("héllo @é", 8).map(|t| t.start), Some(6)); // positions are characters, not bytes
        assert_eq!(token_at("@bob", 99).map(|t| t.prefix), Some("bob".into())); // cursor past the end
    }

    #[test]
    fn suggests_prefix_matches_first() {
        let s = suggest(Kind::Mention, "al", &["bob", "malia", "alice", "al"], true, 5);
        let labels: Vec<_> = s.iter().map(|x| x.1.as_str()).collect();
        assert_eq!(labels, ["@al", "@all", "@alice", "@malia"]);
        assert_eq!(suggest(Kind::Mention, "", &[], true, 10).len(), 3); // the special mentions
        assert!(suggest(Kind::Mention, "", &[], false, 10).is_empty()); // none in a direct message
        let e = suggest(Kind::Emoji, "smil", &[], true, 4);
        assert!(!e.is_empty() && e.len() <= 4 && e[0].0.starts_with(":smil") && e[0].0.ends_with(": "));
        assert!(suggest(Kind::Emoji, "zzzzqq", &[], true, 5).is_empty());
        let r = suggest(Kind::Emoji, "rolling on the", &[], true, 3);
        assert_eq!(r.first().map(|x| x.0.as_str()), Some(":rolling_on_the_floor_laughing: ")); // found by its Unicode name, inserted as Mattermost names it
    }

    #[test]
    fn applies_a_choice_at_the_token() {
        let t = token_at("hi @al there", 6).unwrap();
        assert_eq!(apply("hi @al there", &t, 6, "@alice "), ("hi @alice there".to_string(), 9)); // no double space
        let t = token_at("@alice", 3).unwrap();
        assert_eq!(apply("@alice", &t, 3, "@bob "), ("@bob ".to_string(), 5)); // the rest of the word goes too
        let t = token_at("é :smi", 6).unwrap();
        assert_eq!(apply("é :smi", &t, 6, ":smile: "), ("é :smile: ".to_string(), 10));
    }
}
