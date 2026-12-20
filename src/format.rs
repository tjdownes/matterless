// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The formatting bar of the message box (spec 062): pure edits of the Markdown source. `apply` takes the text and the selection as
//! character indices (not bytes; a cursor is an empty selection) and returns the new text and selection. Any selection is accepted
//! (out of range ones are clamped, reversed ones are put in order), so nothing here can panic on a stale cursor.

/// What a button of the bar does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Bold,
    Italic,
    Strike,
    Code,
    Heading,
    Link,
    CodeBlock,
    Quote,
    Bullets,
    Numbers,
}

/// A selection: (start, end) in characters, start <= end.
pub type Sel = (usize, usize);

impl Kind {
    pub const ALL: [Kind; 10] = [Kind::Bold, Kind::Italic, Kind::Strike, Kind::Heading, Kind::Link, Kind::Code, Kind::CodeBlock, Kind::Quote, Kind::Bullets, Kind::Numbers];

    /// The name a screen reader and the tooltip use.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Bold => "Bold",
            Kind::Italic => "Italic",
            Kind::Strike => "Strikethrough",
            Kind::Code => "Inline code",
            Kind::Heading => "Heading",
            Kind::Link => "Link",
            Kind::CodeBlock => "Code block",
            Kind::Quote => "Quote",
            Kind::Bullets => "Bulleted list",
            Kind::Numbers => "Numbered list",
        }
    }

    /// The keys that do it, for the tooltip and the shortcut list ("" when there is none: lists, quote and heading have no shortcut).
    /// Cmd+Alt+letter on macOS; elsewhere Ctrl+Shift+letter (Ctrl+Alt is AltGr on many keyboards).
    pub fn keys(self) -> &'static str {
        let mac = cfg!(target_os = "macos");
        match (self, mac) {
            (Kind::Bold, true) => "Cmd+B",
            (Kind::Bold, false) => "Ctrl+B",
            (Kind::Italic, true) => "Cmd+I",
            (Kind::Italic, false) => "Ctrl+I",
            (Kind::Strike, true) => "Cmd+Shift+X",
            (Kind::Strike, false) => "Ctrl+Shift+X",
            (Kind::Link, true) => "Cmd+Alt+K",
            (Kind::Link, false) => "Ctrl+Shift+K",
            (Kind::Code, true) => "Cmd+Alt+E",
            (Kind::Code, false) => "Ctrl+Shift+E",
            (Kind::CodeBlock, true) => "Cmd+Alt+C",
            (Kind::CodeBlock, false) => "Ctrl+Shift+C",
            _ => "",
        }
    }

    /// The markers of a kind that wraps (the first is used; an italic next to a letter uses `*`, since `_` inside a word is no emphasis).
    fn markers(self) -> &'static [&'static str] {
        match self {
            Kind::Bold => &["**"],
            Kind::Italic => &["_", "*"],
            Kind::Strike => &["~~"],
            Kind::Code => &["`"],
            _ => &[],
        }
    }
}

/// Text and selection as characters, the selection clamped and ordered.
fn chars_sel(text: &str, sel: Sel) -> (Vec<char>, usize, usize) {
    let c: Vec<char> = text.chars().collect();
    let (a, b) = (sel.0.min(c.len()), sel.1.min(c.len()));
    (c, a.min(b), a.max(b))
}

fn string(c: &[char]) -> String {
    c.iter().collect()
}

fn starts_with(c: &[char], at: usize, m: &str) -> bool {
    let m: Vec<char> = m.chars().collect();
    c.len() >= at + m.len() && c[at..at + m.len()] == m[..]
}

fn ends_before(c: &[char], at: usize, m: &str) -> bool {
    let n = m.chars().count();
    at >= n && starts_with(c, at - n, m)
}

/// Apply a formatting button to the selection (toggling: pressing it again undoes it).
pub fn apply(kind: Kind, text: &str, sel: Sel) -> (String, Sel) {
    let (c, s, e) = chars_sel(text, sel);
    match kind {
        Kind::Link => link(&c, s, e),
        Kind::CodeBlock => code_block(&c, s, e),
        Kind::Heading | Kind::Quote | Kind::Bullets | Kind::Numbers => prefix_lines(kind, &c, s, e),
        _ => wrap(kind, &c, s, e),
    }
}

/// The markers stand just outside `s..e`. A one-character marker next to a second one of its own kind belongs to a longer marker
/// (`*` inside `**`) and does not count.
fn outside(c: &[char], s: usize, e: usize, m: &str) -> bool {
    let ch = m.chars().next().unwrap_or(' ');
    ends_before(c, s, m) && starts_with(c, e, m) && (m.chars().count() > 1 || (!(s >= 2 && c[s - 2] == ch) && c.get(e + 1) != Some(&ch)))
}

/// The selection holds its own markers.
fn inside(c: &[char], s: usize, e: usize, m: &str) -> bool {
    let (ml, ch) = (m.chars().count(), m.chars().next().unwrap_or(' '));
    e - s >= 2 * ml && starts_with(c, s, m) && ends_before(c, e, m) && (ml > 1 || (c.get(s + 1) != Some(&ch) && c[e - 2] != ch))
}

fn wrap(kind: Kind, c: &[char], mut s: usize, mut e: usize) -> (String, Sel) {
    let mut out = c.to_vec();
    // spaces at the ends stay outside the markers (`** a**` is no bold)
    while s < e && c[s].is_whitespace() {
        s += 1;
    }
    while e > s && c[e - 1].is_whitespace() {
        e -= 1;
    }
    for m in kind.markers() {
        let ml = m.chars().count();
        if outside(c, s, e, m) {
            out.drain(e..e + ml);
            out.drain(s - ml..s);
            return (string(&out), (s - ml, e - ml));
        }
        if inside(c, s, e, m) {
            out.drain(e - ml..e);
            out.drain(s..s + ml);
            return (string(&out), (s, e - 2 * ml));
        }
    }
    let word = |i: Option<&char>| i.is_some_and(|x| x.is_alphanumeric());
    let m = match kind.markers() {
        [_, star] if e > s && (word(s.checked_sub(1).and_then(|i| c.get(i))) || word(c.get(e))) => star,
        [first, ..] => first,
        [] => return (string(c), (s, e)),
    };
    let ml = m.chars().count();
    out.splice(e..e, m.chars());
    out.splice(s..s, m.chars());
    (string(&out), (s + ml, e + ml))
}

/// Which buttons are drawn pressed: the cursor or selection is inside text that button formats. Wrapping kinds look for a marker pair on
/// the cursor's own line; line kinds look at the prefix of every selected line.
pub fn active_kinds(text: &str, sel: Sel) -> [(Kind, bool); 10] {
    let (c, s, e) = chars_sel(text, sel);
    Kind::ALL.map(|k| (k, active_in(k, &c, s, e)))
}

#[cfg(test)]
pub fn active(kind: Kind, text: &str, sel: Sel) -> bool {
    let (c, s, e) = chars_sel(text, sel);
    active_in(kind, &c, s, e)
}

fn active_in(kind: Kind, c: &[char], s: usize, e: usize) -> bool {
    if !kind.markers().is_empty() {
        return kind.markers().iter().any(|m| {
            let (ls, le) = (line_start(c, s), line_end(c, e));
            outside(c, s, e, m) || inside(c, s, e, m) || (count_markers(c, ls, s, m) % 2 == 1 && count_markers(c, e, le, m) >= 1)
        });
    }
    match kind {
        Kind::Heading | Kind::Quote | Kind::Bullets | Kind::Numbers => {
            let (first, last) = line_span(c, s, e);
            lines_in(c, first, last).iter().filter(|(a, b)| a < b || first == last).all(|&(a, b)| prefix_len(kind, &c[a..b]).is_some())
        }
        _ => false,
    }
}

/// A one-character marker counts only where emphasis could start or end: not inside a word (`snake_case`), not alone between spaces
/// (`a * b`), and not as part of a longer run (`**`).
fn emphasis_like(c: &[char], i: usize, m: &str) -> bool {
    if m.chars().count() > 1 {
        return true;
    }
    let ch = m.chars().next().unwrap_or(' ');
    let (prev, next) = (i.checked_sub(1).map(|p| c[p]), c.get(i + 1).copied());
    let word = |x: Option<char>| x.is_some_and(|x| x.is_alphanumeric());
    let space = |x: Option<char>| x.is_none_or(|x| x.is_whitespace());
    !(word(prev) && word(next)) && !(space(prev) && space(next)) && prev != Some(ch) && next != Some(ch)
}

/// How many markers (not overlapping) stand in `from..to`.
fn count_markers(c: &[char], from: usize, to: usize, m: &str) -> usize {
    let ml = m.chars().count();
    let (mut i, mut n) = (from, 0);
    while i < to {
        if starts_with(c, i, m) && emphasis_like(c, i, m) {
            n += 1;
            i += ml;
        } else {
            i += 1;
        }
    }
    n
}

fn line_start(c: &[char], pos: usize) -> usize {
    c[..pos].iter().rposition(|&x| x == '\n').map_or(0, |p| p + 1)
}

/// The end of the line that holds `pos` (before its `\n` or `\r\n`).
fn line_end(c: &[char], pos: usize) -> usize {
    match c[pos..].iter().position(|&x| x == '\n') {
        Some(p) if p > 0 && c[pos + p - 1] == '\r' => pos + p - 1,
        Some(p) => pos + p,
        None => c.len(),
    }
}

/// How many characters the line break at `at` takes (2 for `\r\n`, 1 for `\n`, 0 at the end of the text).
fn break_len(c: &[char], at: usize) -> usize {
    match (c.get(at), c.get(at + 1)) {
        (Some('\r'), Some('\n')) => 2,
        (Some('\n'), _) => 1,
        _ => 0,
    }
}

/// (first line start, last line end) of the lines a selection touches; a selection that ends at the very start of a line does not touch it.
fn line_span(c: &[char], s: usize, e: usize) -> (usize, usize) {
    let mut e = e;
    if e > s && c[e - 1] == '\n' {
        e -= if e - 1 > s && c[e - 2] == '\r' { 2 } else { 1 };
    }
    (line_start(c, s), line_end(c, e))
}

/// The (start, end) of every line in `first..last`.
fn lines_in(c: &[char], first: usize, last: usize) -> Vec<(usize, usize)> {
    let mut v = vec![];
    let mut a = first;
    loop {
        let b = line_end(c, a).min(last);
        v.push((a, b));
        if b >= last {
            break;
        }
        a = b + break_len(c, b).max(1);
    }
    v
}

/// The length of the prefix of this kind at the start of a line, if it has one.
fn prefix_len(kind: Kind, line: &[char]) -> Option<usize> {
    match kind {
        Kind::Quote => (line.first() == Some(&'>')).then(|| if line.get(1) == Some(&' ') { 2 } else { 1 }),
        Kind::Bullets => (matches!(line.first(), Some('-' | '*' | '+')) && line.get(1) == Some(&' ')).then_some(2),
        Kind::Heading => {
            let n = line.iter().take_while(|&&x| x == '#').count();
            ((1..=6).contains(&n) && line.get(n) == Some(&' ')).then_some(n + 1)
        }
        Kind::Numbers => {
            let n = line.iter().take_while(|x| x.is_ascii_digit()).count();
            ((1..=9).contains(&n) && line.get(n) == Some(&'.') && line.get(n + 1) == Some(&' ')).then_some(n + 2)
        }
        _ => None,
    }
}

fn prefix_lines(kind: Kind, c: &[char], s: usize, e: usize) -> (String, Sel) {
    let (first, last) = line_span(c, s, e);
    let lines = lines_in(c, first, last);
    let many = lines.len() > 1;
    // blank lines in a longer selection are left alone
    let target: Vec<(usize, usize)> = lines.iter().copied().filter(|(a, b)| !many || a < b).collect();
    if target.is_empty() {
        return (string(c), (s, e));
    }
    let remove = target.iter().all(|&(a, b)| prefix_len(kind, &c[a..b]).is_some());
    // edits: (line start, chars removed, text inserted)
    let mut edits: Vec<(usize, usize, Vec<char>)> = vec![];
    for (n, &(a, b)) in target.iter().enumerate() {
        let old = prefix_len(kind, &c[a..b]);
        if remove {
            edits.push((a, old.unwrap_or(0), vec![]));
        } else {
            let new: String = match kind {
                Kind::Quote => "> ".into(),
                Kind::Bullets => "- ".into(),
                Kind::Heading => "### ".into(),
                _ => format!("{}. ", n + 1),
            };
            // a line that already has a prefix of this kind keeps it (a list that is only half numbered is renumbered)
            match old {
                Some(_) if kind != Kind::Numbers => {}
                _ => edits.push((a, old.unwrap_or(0), new.chars().collect())),
            }
        }
    }
    let mut out = c.to_vec();
    for (a, rem, ins) in edits.iter().rev() {
        out.splice(*a..*a + *rem, ins.iter().copied());
    }
    // a cursor (empty selection) at the start of a line ends up after the new prefix; a selection keeps covering it
    let cursor = s == e;
    let map = |pos: usize| -> usize {
        let mut off: isize = 0;
        for (a, rem, ins) in &edits {
            if *a > pos || (*a == pos && !cursor) {
                break;
            }
            if pos >= a + rem {
                off += ins.len() as isize - *rem as isize;
            } else {
                return (*a as isize + off) as usize + ins.len(); // inside what was removed
            }
        }
        (pos as isize + off) as usize
    };
    (string(&out), (map(s), map(e)))
}

fn link(c: &[char], s: usize, e: usize) -> (String, Sel) {
    let picked = string(&c[s..e]);
    let (insert, sel): (String, Sel) = if picked.is_empty() {
        ("[text](url)".into(), (1, 5))
    } else if picked.starts_with("http://") || picked.starts_with("https://") {
        (format!("[]({picked})"), (1, 1)) // an address: the words are still to be written
    } else {
        let n = picked.chars().count();
        (format!("[{picked}](url)"), (n + 3, n + 6))
    };
    let mut out = c.to_vec();
    out.splice(s..e, insert.chars());
    (string(&out), (s + sel.0, s + sel.1))
}

/// The length of the line break just before the line that starts at `at` (at least 1).
fn before(c: &[char], at: usize) -> usize {
    if at >= 2 && c[at - 2] == '\r' { 2 } else { 1 }
}

fn is_fence(line: &[char]) -> bool {
    let t = string(line);
    let t = t.trim_end();
    t.starts_with("```") && t.chars().all(|x| x == '`' || x.is_alphanumeric() || x == '-' || x == '+' || x == '#')
}

fn code_block(c: &[char], s: usize, e: usize) -> (String, Sel) {
    let (first, last) = line_span(c, s, e);
    // inside a fenced block (found by walking the fences from the top): take its two fence lines away
    let mut open: Option<(usize, usize)> = None;
    for (a, b) in lines_in(c, 0, c.len()) {
        if open.is_none() && is_fence(&c[a..b]) {
            open = Some((a, b));
        } else if let Some((oa, ob)) = open
            && string(&c[a..b]).trim_end() == "```"
        {
            if ob < first && last < a {
                let mut out = c.to_vec();
                out.drain(a - before(c, a)..b);
                let after = break_len(c, ob).max(1);
                out.drain(oa..ob + after);
                let cut = ob + after - oa;
                return (string(&out), (s.saturating_sub(cut), e.saturating_sub(cut)));
            }
            open = None;
        }
    }
    // the selection holds its own fences
    let lines = lines_in(c, first, last);
    if lines.len() >= 2 && s <= first && e >= last {
        let (fa, fb) = lines[0];
        let (la, lb) = lines[lines.len() - 1];
        if is_fence(&c[fa..fb]) && string(&c[la..lb]).trim_end() == "```" {
            let mut out = c.to_vec();
            let after = break_len(c, fb).max(1);
            out.drain(la - before(c, la)..lb);
            out.drain(fa..fb + after);
            let end = out.len().min(e.saturating_sub(fb + after - fa).saturating_sub(lb - (la - before(c, la))));
            return (string(&out), (fa, fa.max(end)));
        }
    }
    let lead = s > 0 && c[s - 1] != '\n';
    let trail = e < c.len() && c[e] != '\n';
    let mut ins = String::new();
    if lead {
        ins.push('\n');
    }
    ins.push_str("```\n");
    let inner = ins.chars().count();
    ins.push_str(&string(&c[s..e]));
    ins.push_str("\n```");
    if trail {
        ins.push('\n');
    }
    let mut out = c.to_vec();
    out.splice(s..e, ins.chars());
    (string(&out), (s + inner, s + inner + (e - s)))
}

/// Put `piece` (an emoji `:name:`) at the selection and the cursor after it.
pub fn insert(text: &str, sel: Sel, piece: &str) -> (String, usize) {
    let (mut c, s, e) = chars_sel(text, sel);
    c.splice(s..e, piece.chars());
    (string(&c), s + piece.chars().count())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(kind: Kind, text: &str, sel: Sel) -> (String, Sel) {
        apply(kind, text, sel)
    }

    #[test]
    fn bold_wraps_and_unwraps() {
        assert_eq!(run(Kind::Bold, "hello world", (6, 11)), ("hello **world**".into(), (8, 13)));
        assert_eq!(run(Kind::Bold, "hello **world**", (8, 13)), ("hello world".into(), (6, 11)));
        // the markers inside the selection
        assert_eq!(run(Kind::Bold, "hello **world**", (6, 15)), ("hello world".into(), (6, 11)));
    }

    #[test]
    fn empty_selection_puts_the_cursor_between() {
        assert_eq!(run(Kind::Italic, "ab", (1, 1)), ("a__b".into(), (2, 2)));
        assert_eq!(run(Kind::Italic, "a__b", (2, 2)), ("ab".into(), (1, 1)));
        assert_eq!(run(Kind::Code, "", (0, 0)), ("``".into(), (1, 1)));
        assert_eq!(run(Kind::Strike, "", (0, 0)), ("~~~~".into(), (2, 2)));
    }

    #[test]
    fn multibyte_and_emoji_use_character_positions() {
        assert_eq!(run(Kind::Bold, "héllo 😀 wörld", (6, 7)), ("héllo **😀** wörld".into(), (8, 9)));
        assert_eq!(run(Kind::Code, "日本語", (1, 2)), ("日`本`語".into(), (2, 3)));
        assert_eq!(run(Kind::Bold, "👨‍👩‍👧", (0, 5)).0, "**👨‍👩‍👧**");
        assert_eq!(run(Kind::Quote, "é\n😀", (0, 3)).0, "> é\n> 😀");
    }

    #[test]
    fn any_selection_is_safe() {
        for kind in Kind::ALL {
            for text in ["", "a", "é😀\n\n```\nx\n```\n- a\n1. b\n> q\n## h", "\n", "```", "**", "[](u)"] {
                let n = text.chars().count();
                for s in 0..=n + 2 {
                    for e in 0..=n + 2 {
                        let (t, (a, b)) = apply(kind, text, (s, e));
                        assert!(a <= b && b <= t.chars().count(), "{kind:?} {text:?} {s} {e}");
                        let _ = active(kind, text, (s, e));
                    }
                }
            }
        }
        assert_eq!(apply(Kind::Bold, "ab", (usize::MAX, 0)).0, "**ab**");
    }

    #[test]
    fn lists_and_quotes_apply_to_every_selected_line() {
        let (t, sel) = run(Kind::Bullets, "a\nb\nc", (0, 5));
        assert_eq!(t, "- a\n- b\n- c");
        assert_eq!(sel, (0, 11));
        assert_eq!(run(Kind::Bullets, &t, (0, 11)).0, "a\nb\nc");
        assert_eq!(run(Kind::Quote, "a\nb", (2, 3)).0, "a\n> b");
        // a selection that ends at the start of a line does not touch that line
        assert_eq!(run(Kind::Quote, "a\nb", (0, 2)).0, "> a\nb");
        assert_eq!(run(Kind::Quote, "> a\n> b", (0, 7)).0, "a\nb");
        // blank lines inside a selection are skipped; a cursor on a blank line gets the prefix
        assert_eq!(run(Kind::Bullets, "a\n\nb", (0, 4)).0, "- a\n\n- b");
        assert_eq!(run(Kind::Bullets, "", (0, 0)), ("- ".into(), (2, 2)));
        // already a bullet on one line: the other gets it, nothing is doubled
        assert_eq!(run(Kind::Bullets, "- a\nb", (0, 5)).0, "- a\n- b");
    }

    #[test]
    fn numbered_lists_count_and_renumber() {
        assert_eq!(run(Kind::Numbers, "a\nb\nc", (0, 5)).0, "1. a\n2. b\n3. c");
        assert_eq!(run(Kind::Numbers, "1. a\n2. b", (0, 9)).0, "a\nb");
        assert_eq!(run(Kind::Numbers, "1. a\nb\nc", (0, 8)).0, "1. a\n2. b\n3. c");
        assert_eq!(run(Kind::Numbers, "10. a", (0, 0)).0, "a");
    }

    #[test]
    fn heading_toggles_any_level() {
        assert_eq!(run(Kind::Heading, "title", (2, 2)), ("### title".into(), (6, 6)));
        assert_eq!(run(Kind::Heading, "## title", (4, 4)).0, "title");
        assert_eq!(run(Kind::Heading, "#nospace", (0, 0)).0, "### #nospace");
    }

    #[test]
    fn selection_maps_through_prefix_changes() {
        assert_eq!(run(Kind::Quote, "ab\ncd", (1, 4)), ("> ab\n> cd".into(), (3, 8)));
        // a cursor inside a removed prefix lands after it
        assert_eq!(run(Kind::Quote, "> ab", (1, 1)), ("ab".into(), (0, 0)));
    }

    #[test]
    fn link_selects_the_url_or_the_words() {
        assert_eq!(run(Kind::Link, "see docs now", (4, 8)), ("see [docs](url) now".into(), (11, 14)));
        assert_eq!(run(Kind::Link, "x", (1, 1)), ("x[text](url)".into(), (2, 6)));
        assert_eq!(run(Kind::Link, "https://a.b", (0, 11)), ("[](https://a.b)".into(), (1, 1)));
        assert_eq!(run(Kind::Link, "日本", (0, 2)), ("[日本](url)".into(), (5, 8)));
    }

    #[test]
    fn code_block_fences_stand_on_their_own_lines() {
        assert_eq!(run(Kind::CodeBlock, "x", (0, 1)), ("```\nx\n```".into(), (4, 5)));
        assert_eq!(run(Kind::CodeBlock, "say hi now", (4, 6)), ("say \n```\nhi\n```\n now".into(), (9, 11)));
        assert_eq!(run(Kind::CodeBlock, "", (0, 0)), ("```\n\n```".into(), (4, 4)));
        // pressing it again takes the fences away, with the cursor on the code or the selection holding the whole block
        assert_eq!(run(Kind::CodeBlock, "```\nx\n```", (4, 5)), ("x".into(), (0, 1)));
        assert_eq!(run(Kind::CodeBlock, "```\nx\n```", (0, 9)).0, "x");
        assert_eq!(run(Kind::CodeBlock, "a\n```rust\nx\ny\n```\nb", (11, 11)).0, "a\nx\ny\nb");
    }

    #[test]
    fn active_state_follows_the_cursor() {
        assert!(active(Kind::Bold, "a **b** c", (5, 5)));
        assert!(active(Kind::Bold, "a **b** c", (4, 5)));
        assert!(!active(Kind::Bold, "a **b** c", (8, 8)));
        assert!(!active(Kind::Bold, "plain", (2, 2)));
        assert!(!active(Kind::Bold, "", (0, 0)));
        assert!(active(Kind::Quote, "> a", (0, 0)));
        assert!(!active(Kind::Quote, "a", (0, 0)));
        assert!(active(Kind::Bullets, "- a\n- b", (0, 7)));
        assert!(!active(Kind::Bullets, "- a\nb", (0, 5)));
    }

    #[test]
    fn italics_never_use_an_underscore_inside_a_word() {
        assert_eq!(run(Kind::Italic, "a word here", (2, 6)).0, "a _word_ here");
        assert_eq!(run(Kind::Italic, "unbelievable", (2, 5)).0, "un*bel*ievable");
        assert_eq!(run(Kind::Italic, "un*bel*ievable", (3, 6)).0, "unbelievable");
        assert_eq!(run(Kind::Italic, "**bold**", (2, 6)).0, "**_bold_**", "the stars of a bold are not an italic");
        assert_eq!(run(Kind::Italic, "x", (1, 1)).0, "x__");
    }

    #[test]
    fn italic_is_not_active_in_identifiers_or_between_spaces() {
        assert!(!active(Kind::Italic, "snake_case_name", (7, 7)));
        assert!(!active(Kind::Italic, "a * b * c", (5, 5)));
        assert!(!active(Kind::Italic, "**bold** text", (4, 4)));
        assert!(active(Kind::Italic, "an _italic_ word", (6, 6)));
        assert!(active(Kind::Italic, "an *italic* word", (6, 6)));
    }

    #[test]
    fn spaces_stay_outside_the_markers() {
        assert_eq!(run(Kind::Bold, "a  b c", (1, 5)), ("a  **b** c".into(), (5, 6)));
        assert_eq!(run(Kind::Bold, "  ", (0, 2)).0, "  ****");
    }

    #[test]
    fn windows_line_breaks_count_as_one_break() {
        assert_eq!(run(Kind::Bullets, "a\r\nb\r\nc", (0, 8)).0, "- a\r\n- b\r\n- c");
        assert_eq!(run(Kind::Bullets, "a\r\n\r\nb", (0, 7)).0, "- a\r\n\r\n- b");
        assert_eq!(run(Kind::Quote, "a\r\nb", (0, 3)).0, "> a\r\nb");
        assert_eq!(run(Kind::CodeBlock, "```\r\nx\r\n```", (5, 5)).0, "x");
    }

    #[test]
    fn insert_replaces_the_selection() {
        assert_eq!(insert("ab", (1, 1), ":smile:"), ("a:smile:b".into(), 8));
        assert_eq!(insert("héllo", (1, 4), "😀"), ("h😀o".into(), 2));
        assert_eq!(insert("x", (9, 9), "y"), ("xy".into(), 2));
    }
}
