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

    /// The keys that do it, for the tooltip and the shortcut list ("" when there is none).
    pub fn keys(self) -> &'static str {
        match self {
            Kind::Bold => "Cmd+B",
            Kind::Italic => "Cmd+I",
            Kind::Strike => "Cmd+Shift+X",
            Kind::Link => "Cmd+Alt+K",
            Kind::Code => "Cmd+Alt+E",
            Kind::CodeBlock => "Cmd+Alt+C",
            Kind::Quote => "Cmd+Shift+9",
            Kind::Bullets => "Cmd+Shift+8",
            Kind::Numbers => "Cmd+Shift+7",
            Kind::Heading => "",
        }
    }

    /// The marker of a kind that wraps the selection.
    fn marker(self) -> Option<&'static str> {
        match self {
            Kind::Bold => Some("**"),
            Kind::Italic => Some("_"),
            Kind::Strike => Some("~~"),
            Kind::Code => Some("`"),
            _ => None,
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
        _ => wrap(kind.marker().unwrap_or(""), &c, s, e),
    }
}

fn wrap(m: &str, c: &[char], s: usize, e: usize) -> (String, Sel) {
    let ml = m.chars().count();
    let mut out = c.to_vec();
    if ml == 0 {
        return (string(c), (s, e));
    }
    // the markers stand just outside the selection: take them away
    if ends_before(c, s, m) && starts_with(c, e, m) {
        out.drain(e..e + ml);
        out.drain(s - ml..s);
        return (string(&out), (s - ml, e - ml));
    }
    // the selection includes its own markers
    if e - s >= 2 * ml && starts_with(c, s, m) && ends_before(c, e, m) {
        out.drain(e - ml..e);
        out.drain(s..s + ml);
        return (string(&out), (s, e - 2 * ml));
    }
    let mv: Vec<char> = m.chars().collect();
    out.splice(e..e, mv.iter().copied());
    out.splice(s..s, mv.iter().copied());
    (string(&out), (s + ml, e + ml))
}

/// True when the cursor or selection is inside text this button formats (the button is drawn pressed). Wrapping kinds only; a
/// marker pair is looked for on the cursor's own line.
pub fn active(kind: Kind, text: &str, sel: Sel) -> bool {
    let (c, s, e) = chars_sel(text, sel);
    if let Some(m) = kind.marker() {
        let ml = m.chars().count();
        if (ends_before(&c, s, m) && starts_with(&c, e, m)) || (e - s >= 2 * ml && starts_with(&c, s, m) && ends_before(&c, e, m)) {
            return true;
        }
        let (ls, le) = (line_start(&c, s), line_end(&c, e));
        return count_markers(&c, ls, s, m) % 2 == 1 && count_markers(&c, e, le, m) >= 1;
    }
    match kind {
        Kind::Heading | Kind::Quote | Kind::Bullets | Kind::Numbers => {
            let (first, last) = line_span(&c, s, e);
            lines_in(&c, first, last).iter().filter(|(a, b)| a < b || first == last).all(|&(a, b)| prefix_len(kind, &c[a..b]).is_some())
        }
        _ => false,
    }
}

/// How many markers (not overlapping) stand in `from..to`.
fn count_markers(c: &[char], from: usize, to: usize, m: &str) -> usize {
    let ml = m.chars().count();
    let (mut i, mut n) = (from, 0);
    while i < to {
        if starts_with(c, i, m) {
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

fn line_end(c: &[char], pos: usize) -> usize {
    c[pos..].iter().position(|&x| x == '\n').map_or(c.len(), |p| pos + p)
}

/// (first line start, last line end) of the lines a selection touches; a selection that ends at the very start of a line does not touch it.
fn line_span(c: &[char], s: usize, e: usize) -> (usize, usize) {
    let e = if e > s && c[e - 1] == '\n' { e - 1 } else { e };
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
        a = b + 1;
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
                out.drain(a - 1..b);
                out.drain(oa..ob + 1);
                let cut = ob + 1 - oa;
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
            out.drain(la - 1..lb);
            out.drain(fa..fb + 1);
            let end = out.len().min(e.saturating_sub(fb + 1 - fa).saturating_sub(lb - (la - 1)));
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
    fn insert_replaces_the_selection() {
        assert_eq!(insert("ab", (1, 1), ":smile:"), ("a:smile:b".into(), 8));
        assert_eq!(insert("héllo", (1, 4), "😀"), ("h😀o".into(), 2));
        assert_eq!(insert("x", (9, 9), "y"), ("xy".into(), 2));
    }
}
