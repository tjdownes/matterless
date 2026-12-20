// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Autocomplete in the message box: what is being typed at the cursor (`@name`, `:emoji`), and the matching suggestions.
//! Pure text logic; the window code only draws the list and applies a choice.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Mention,
    Emoji,
    /// `~channel`
    Channel,
    /// `/command`, only as the first word of the message.
    Command,
}

/// A word being completed: its kind, where it starts (in characters, at the `@` or `:`), and what follows the marker so far.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Token {
    pub kind: Kind,
    pub start: usize,
    pub prefix: String,
}

/// Most rows the list shows.
pub const MAX_ROWS: usize = 8;
/// Longest name taken from the server (user names are 22 characters, channel names 64).
const MAX_NAME: usize = 64;
/// Longest description after a name.
const MAX_DESC: usize = 40;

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
        '~' => Kind::Channel,
        '/' => Kind::Command,
        _ => return None,
    };
    let start = i - 1;
    if kind == Kind::Command && start != 0 {
        return None; // a command is the first word of the message ("/usr/bin", "and/or" are not)
    }
    if start > 0 && !chars[start - 1].is_whitespace() && !matches!(chars[start - 1], '(' | '"' | '\'') {
        return None; // in the middle of a word or an address ("name@host", "12:30")
    }
    let prefix: String = chars[i..cursor].iter().collect();
    if kind == Kind::Channel && prefix.is_empty() {
        return None; // a lone "~" ("about ~5") must not take Enter
    }
    if kind == Kind::Emoji && prefix.chars().count() < 2 {
        return None;
    }
    Some(Token { kind, start, prefix })
}

/// Up to `max` suggestions (`specials`: offer @channel, @all and @here, which make no sense in a direct message): (text to insert, label). Prefix matches first, then others containing the prefix; case-insensitive.
pub fn suggest(kind: Kind, prefix: &str, people: &[&str], specials: bool, max: usize) -> Vec<(String, String)> {
    let p = prefix.to_lowercase();
    if matches!(kind, Kind::Channel | Kind::Command) {
        return Vec::new(); // see `suggest_channels` and `suggest_commands`: they need other data
    }
    if kind == Kind::Emoji {
        // every emoji, found by its GitHub name or its Unicode name; the name inserted is the one Mattermost most likely knows
        return crate::emoji::search(&p, max)
            .into_iter()
            .map(|e| (format!(":{}: ", e.send), format!("{}  :{}:", e.glyph, e.send)))
            .collect();
    }
    let mut names: Vec<(String, String)> = match kind {
        Kind::Mention => ["channel", "all", "here"].iter().copied().filter(|_| specials).chain(people.iter().copied()).map(|n| (format!("@{n} "), format!("@{n}"))).collect(),
        Kind::Emoji | Kind::Channel | Kind::Command => Vec::new(), // handled above
    };
    let key = |s: &(String, String)| s.0.trim().trim_matches(':').trim_start_matches('@').to_lowercase();
    names.retain(|n| key(n).contains(&p));
    names.sort_by_key(|n| (!key(n).starts_with(&p), key(n).len(), key(n)));
    names.dedup_by(|a, b| a.0 == b.0);
    names.truncate(max);
    names
}

/// Standard and custom emoji suggestions in one list: names that start with `prefix` first (standard before custom), then the others.
pub fn merge_emoji(standard: Vec<(String, String)>, custom: Vec<(String, String)>, prefix: &str, max: usize) -> Vec<(String, String)> {
    let p = prefix.to_lowercase();
    let mut all: Vec<(String, String)> = standard.into_iter().chain(custom).collect();
    all.sort_by_key(|i| !i.0.trim().trim_matches(':').to_lowercase().starts_with(&p)); // stable: the order inside each group stays
    let mut seen = std::collections::HashSet::new();
    all.retain(|i| seen.insert(i.0.clone()));
    all.truncate(max);
    all
}

/// Up to `max` channels for `~prefix` from (URL name, display name) pairs: (text to insert, label). Prefix matches (of either name) first.
pub fn suggest_channels(prefix: &str, channels: &[(String, String)], max: usize) -> Vec<(String, String)> {
    let p = prefix.to_lowercase();
    let mut hits: Vec<(bool, usize, &(String, String))> = channels
        .iter()
        .filter(|(n, d)| n.to_lowercase().contains(&p) || d.to_lowercase().contains(&p))
        .map(|c| (!(c.0.to_lowercase().starts_with(&p) || c.1.to_lowercase().starts_with(&p)), c.0.len(), c))
        .collect();
    hits.sort_by(|a, b| (a.0, a.1, &a.2.0).cmp(&(b.0, b.1, &b.2.0)));
    hits.dedup_by(|a, b| a.2.0 == b.2.0);
    hits.into_iter().take(max).map(|(_, _, (n, d))| (format!("~{n} "), if d.eq_ignore_ascii_case(n) || d.is_empty() { format!("~{n}") } else { format!("~{n}  {d}") })).collect()
}

/// Up to `max` commands for `/prefix` from (trigger, hint, description): (text to insert, label). Prefix matches first, then the rest of the
/// triggers that contain the prefix, each alphabetical.
pub fn suggest_commands(prefix: &str, commands: &[(String, String, String)], max: usize) -> Vec<(String, String)> {
    let p = prefix.to_lowercase();
    let mut hits: Vec<&(String, String, String)> = commands.iter().filter(|c| c.0.contains(&p)).collect();
    hits.sort_by_key(|c| (!c.0.starts_with(&p), c.0.clone()));
    hits.dedup_by(|a, b| a.0 == b.0);
    let label = |(t, h, d): &(String, String, String)| {
        let mut l = format!("/{t}");
        if !h.is_empty() {
            l.push(' ');
            l.push_str(h);
        }
        if !d.is_empty() {
            l.push_str("  -  ");
            l.push_str(d);
        }
        l
    };
    hits.into_iter().take(max).map(|c| (format!("/{} ", c.0), label(c))).collect()
}

/// A server-sent word is only offered when it is made of characters the box would read back as one word (so a hostile name cannot smuggle spaces or markup).
fn plain_name(n: &str) -> bool {
    !n.is_empty() && n.chars().count() <= MAX_NAME && n.chars().all(name_char)
}

fn short(s: &str) -> String {
    crate::text::clean_name(s).split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_DESC).collect()
}

/// A person the server found: (text to insert, label), or None for a user name that is not a plain word. `full` is the real name, may be empty.
pub fn person_item(username: &str, full: &str) -> Option<(String, String)> {
    plain_name(username).then(|| {
        let f = short(full);
        (format!("@{username} "), if f.is_empty() { format!("@{username}") } else { format!("@{username}  {f}") })
    })
}

/// A channel the server found, as `suggest_channels` shows one.
pub fn channel_item(name: &str, display: &str) -> Option<(String, String)> {
    plain_name(name).then(|| {
        let d = short(display);
        (format!("~{name} "), if d.is_empty() || d.eq_ignore_ascii_case(name) { format!("~{name}") } else { format!("~{name}  {d}") })
    })
}

/// The rows for `@prefix`: @channel, @all, @here; then people of this channel (`in_channel`, the server's order); then people seen in this
/// session (`local`); then people outside the channel (`others`). No repeats, at most `max`.
pub fn mention_items(prefix: &str, specials: bool, local: &[&str], in_channel: &[(String, String)], others: &[(String, String)], max: usize) -> Vec<(String, String)> {
    let mine = suggest(Kind::Mention, prefix, local, specials, usize::MAX);
    let is_special = |i: &(String, String)| specials && matches!(i.0.as_str(), "@channel " | "@all " | "@here ");
    let (special, seen): (Vec<_>, Vec<_>) = mine.into_iter().partition(is_special);
    let mut seen_text = std::collections::HashSet::new();
    let mut all: Vec<(String, String)> = special.into_iter().chain(in_channel.iter().cloned()).chain(seen).chain(others.iter().cloned()).collect();
    all.retain(|i| seen_text.insert(i.0.to_lowercase()));
    all.truncate(max);
    all
}

/// Where the highlight goes when the rows are rebuilt: on the row that inserts the same text as before, else the first (a late answer never changes what Enter inserts).
pub fn keep_selection(old: &[(String, String)], sel: usize, new: &[(String, String)]) -> usize {
    old.get(sel).and_then(|o| new.iter().position(|n| n.0 == o.0)).unwrap_or(0)
}

/// `local` rows followed by the server's `remote` ones that are not there yet, at most `max`.
pub fn append_new(local: Vec<(String, String)>, remote: &[(String, String)], max: usize) -> Vec<(String, String)> {
    let mut seen: std::collections::HashSet<String> = local.iter().map(|i| i.0.to_lowercase()).collect();
    let mut all = local;
    all.extend(remote.iter().filter(|i| seen.insert(i.0.to_lowercase())).cloned());
    all.truncate(max);
    all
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
    fn accepting_a_row_replaces_the_word_for_every_kind_with_multibyte_neighbours() {
        // (text, cursor in characters, row to insert, expected text, expected cursor)
        for (text, cur, row, want, at) in [
            ("héllo @al", 9, "@alice ", "héllo @alice ", 13),
            ("日本 @al 語", 6, "@alice ", "日本 @alice 語", 9),
            ("a 😀 :sm", 8, ":smile: ", "a 😀 :smile: ", 12),
            ("😀 :sm x", 5, ":smile: ", "😀 :smile: x", 9),
            ("go ~tow now", 7, "~town-square ", "go ~town-square now", 15),
        ] {
            let t = token_at(text, cur).unwrap_or_else(|| panic!("no word in {text:?}"));
            assert_eq!(apply(text, &t, cur, row), (want.to_string(), at), "{text:?}");
        }
    }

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
    fn finds_channel_and_command_words() {
        assert_eq!(token_at("see ~tow", 8), Some(Token { kind: Kind::Channel, start: 4, prefix: "tow".into() }));
        assert_eq!(token_at("~", 1), None);
        assert_eq!(token_at("/sh", 3), Some(Token { kind: Kind::Command, start: 0, prefix: "sh".into() }));
        assert_eq!(token_at("/", 1).map(|t| t.kind), Some(Kind::Command));
        for (t, c) in [("a /sh", 5), ("/usr/bin", 8), ("//sh", 4), ("and/or", 6), (" /sh", 4), ("/sh ", 4), ("x~y", 3), ("/shrug hi", 9)] {
            assert_eq!(token_at(t, c), None, "{t:?}");
        }
        assert_eq!(token_at("/shrug hi", 3).map(|t| t.prefix), Some("sh".into())); // cursor in the first word of a longer message
        assert_eq!(token_at("hi (~ab", 7).map(|t| t.start), Some(4));
    }

    #[test]
    fn suggests_channels_and_commands() {
        let ch: Vec<(String, String)> = [("town-square", "Town Square"), ("off-topic", "Off-Topic"), ("tools", "Tools"), ("t", "T")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let s = suggest_channels("to", &ch, 5);
        assert_eq!(s.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["~tools ", "~town-square ", "~off-topic "]); // prefix matches, shortest first; "off-topic" contains "to"
        assert_eq!(s[1].1, "~town-square  Town Square");
        assert_eq!(suggest_channels("", &ch, 2).len(), 2); // capped
        assert_eq!(suggest_channels("t", &ch, 5)[0].1, "~t"); // same name and display: no repeat
        assert!(suggest_channels("zzz", &ch, 5).is_empty());
        let c: Vec<(String, String, String)> = [("shrug", "[message]", "Adds a shrug"), ("away", "", "Set away"), ("search", "", ""), ("msg", "@user", "DM")].iter().map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string())).collect();
        let s = suggest_commands("s", &c, 8);
        assert_eq!(s.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["/search ", "/shrug ", "/msg "]); // prefix matches first, then others containing it
        assert_eq!(suggest_commands("sh", &c, 8)[0].1, "/shrug [message]  -  Adds a shrug");
        assert_eq!(suggest_commands("", &c, 2).len(), 2);
        assert_eq!(suggest_commands("away", &c, 8)[0].1, "/away  -  Set away");
        assert!(suggest(Kind::Command, "s", &[], true, 5).is_empty());
    }

    #[test]
    fn merges_custom_emoji_into_the_suggestions() {
        let it = |n: &str| (format!(":{n}: "), n.to_string());
        let m = merge_emoji(vec![it("grin"), it("pa_x")], vec![it("party"), it("PAx"), it("grin")], "pa", 3);
        assert_eq!(m.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(), ["pa_x", "party", "PAx"]); // prefix matches first, standard before custom, capped
        assert_eq!(merge_emoji(vec![], vec![it("a")], "a", 5).len(), 1);
        assert!(merge_emoji(vec![], vec![], "a", 5).is_empty());
    }

    #[test]
    fn server_words_are_cleaned_and_ranked() {
        assert_eq!(person_item("bob", "Bob  Smith"), Some(("@bob ".into(), "@bob  Bob Smith".into())));
        assert_eq!(person_item("bob", ""), Some(("@bob ".into(), "@bob".into())));
        for bad in ["", "a b", "a\nb", "x@y", &"a".repeat(65)] {
            assert_eq!(person_item(bad, ""), None, "{bad:?}");
        }
        assert_eq!(person_item("é.-_+", "").map(|x| x.0), Some("@é.-_+ ".into()));
        assert_eq!(person_item("bob", &"x".repeat(500)).unwrap().1.chars().count(), 6 + MAX_DESC);
        assert_eq!(channel_item("town-square", "Town Square").unwrap().1, "~town-square  Town Square");
        assert_eq!(channel_item("a", "A").unwrap().1, "~a");
        assert_eq!(channel_item("a b", ""), None);
        let it = |n: &str| person_item(n, "").unwrap();
        let m = mention_items("al", true, &["alan", "malia"], &[it("zeal"), it("alan")], &[it("alf"), it("zeal")], 6);
        assert_eq!(m.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["@all ", "@zeal ", "@alan ", "@malia ", "@alf "]); // special, this channel, seen, others; no repeats
        assert_eq!(mention_items("", true, &[], &[], &[], 5).len(), 3);
        assert_eq!(mention_items("a", false, &[], &[it("a1"), it("a2"), it("a3")], &[], 2).len(), 2); // capped
        let c = append_new(vec![("~a ".into(), "~a".into())], &[("~A ".into(), "~A".into()), ("~b ".into(), "~b".into())], 8);
        assert_eq!(c.len(), 2);
    }

    #[test]
    fn the_highlight_follows_the_row_not_the_place() {
        let r = |n: &[&str]| n.iter().map(|x| (format!("@{x} "), x.to_string())).collect::<Vec<_>>();
        assert_eq!(keep_selection(&r(&["a", "b", "c"]), 1, &r(&["x", "a", "b"])), 2);
        assert_eq!(keep_selection(&r(&["a", "b"]), 1, &r(&["x", "y"])), 0); // gone: back to the first
        assert_eq!(keep_selection(&[], 0, &r(&["x"])), 0);
        assert_eq!(person_item("bob", "Bo\u{202e}b\u{200b} X\u{7}").unwrap().1, "@bob  Bob X"); // bidi, zero-width and control characters go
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
