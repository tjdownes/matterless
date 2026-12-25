// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The three-way merge of a draft changed on two devices at once (see `draftsync`): lines first, then the words of the lines both changed.
//! Where both changed the same words, both versions of those lines stay, one under the other: nothing typed is ever dropped. The result does
//! not depend on which side is called mine, so two devices that merge the same texts end with the same one.

use std::collections::HashSet;

/// Most cells of a comparison table. shortcut: a changed part of more than about 2,000 words on both sides counts as one change, and both
/// versions are kept; use a linear-space diff if drafts get that long.
const MAX_CELLS: usize = 4 << 20;

/// `mine` and `theirs` as one text. `base` is the text both started from; `None` when it is not known: then a text that only goes on
/// from the other one replaces it, and lines that both have are kept once.
pub fn merge(base: Option<&str>, mine: &str, theirs: &str) -> String {
    if mine == theirs || base == Some(theirs) {
        return mine.to_string();
    }
    if base == Some(mine) {
        return theirs.to_string();
    }
    let (mine, theirs) = if mine <= theirs { (mine, theirs) } else { (theirs, mine) };
    // every line begins with its line break, so that a line is the same one wherever it stands
    let own = |s: &str| if s.is_empty() { String::new() } else { format!("\n{s}") };
    let (m, t, b) = (own(mine), own(theirs), own(base.unwrap_or("")));
    let (ml, tl, mut bl) = (lines(&m), lines(&t), lines(&b));
    if bl.is_empty() {
        if theirs.starts_with(mine) {
            return theirs.to_string(); // (`mine` is the smaller one, so never the other way round)
        }
        bl = matches(&ml, &tl).into_iter().map(|(i, _)| ml[i]).collect();
    }
    let out = diff3(&bl, &ml, &tl, &|b, m, t| Some(same_lines(b, m, t))).unwrap_or_default();
    out.strip_prefix('\n').map(String::from).unwrap_or(out)
}

/// Does `theirs` have any of the words that are new in `mine`, compared with the `earlier` versions? (Yes when there are none.)
pub fn knows<'a>(earlier: impl Iterator<Item = &'a str>, mine: &'a str, theirs: &'a str) -> bool {
    let bare = |s| words(s).into_iter().map(str::trim_start);
    let (old, there): (HashSet<&str>, HashSet<&str>) = (earlier.flat_map(bare).collect(), bare(theirs).collect());
    let mut new = bare(mine).filter(|w| !w.is_empty() && !old.contains(w)).peekable();
    new.peek().is_none() || new.any(|w| there.contains(w))
}

/// Lines that both sides changed: merged by words if they changed different ones, else both versions.
fn same_lines(b: &[&str], m: &[&str], t: &[&str]) -> String {
    let (b, m, t) = (b.concat(), m.concat(), t.concat());
    let (bw, mw, tw) = (words(&b), words(&m), words(&t));
    diff3(&bw, &mw, &tw, &|b, m, t| larger(m, t).or_else(|| if b.is_empty() { new_line(m, t) } else { None })).or_else(|| larger(&mw, &tw)).unwrap_or_else(|| m + &t)
}

/// The side that holds all of the other one, if one does (white space aside, as in `matches`).
fn larger(m: &[&str], t: &[&str]) -> Option<String> {
    let holds = |a: &[&str], b: &[&str]| b.is_empty() || a.windows(b.len()).any(|w| w.iter().zip(b).all(|(x, y)| x.trim_start() == y.trim_start()));
    if holds(t, m) { Some(t.concat()) } else { holds(m, t).then(|| m.concat()) }
}

/// Does this text begin on a new line?
fn breaks(s: &[&str]) -> bool {
    s.first().is_some_and(|w| w[..w.len() - w.trim_start().len()].contains('\n'))
}

/// Two insertions at one place, when at least one of them begins a new line: that one goes last.
fn new_line(m: &[&str], t: &[&str]) -> Option<String> {
    let (first, last) = if breaks(t) { (m, t) } else { (t, m) };
    breaks(last).then(|| first.concat() + &last.concat())
}

/// What to do where both sides changed a part (what it was, mine, theirs).
type Clash<'a> = &'a dyn Fn(&[&str], &[&str], &[&str]) -> Option<String>;

/// The pieces of `b` that both sides still have stand; between two of them the side that changed wins, and `clash` decides when both did
/// (`None`: give up).
fn diff3(b: &[&str], m: &[&str], t: &[&str], clash: Clash) -> Option<String> {
    let (bm, bt) = (matches(b, m), matches(b, t));
    let at = |list: &[(usize, usize)], s: usize| list.binary_search_by_key(&s, |p| p.0).ok().map(|n| list[n].1);
    let mut out = String::new();
    let (mut i, mut j, mut k) = (0, 0, 0);
    for s in 0..=b.len() {
        let (x, y) = if s == b.len() {
            (m.len(), t.len())
        } else if let (Some(x), Some(y)) = (at(&bm, s), at(&bt, s)) {
            (x, y)
        } else {
            continue;
        };
        let (cb, cm, ct) = (&b[i..s], &m[j..x], &t[k..y]);
        let next = (m.get(x..=x).unwrap_or_default(), t.get(y..=y).unwrap_or_default());
        if cm == cb || cm == ct {
            out += &ct.concat();
        } else if ct == cb {
            out += &cm.concat();
        } else if cb.is_empty() && breaks(next.0) != breaks(next.1) && breaks(if breaks(next.1) { cm } else { ct }) {
            // one added lines above, the other added words to the line that follows
            let (above, words, line) = if breaks(next.1) { (ct, cm, m[x]) } else { (cm, ct, t[y]) };
            out += &(above.concat() + &words.concat() + line);
            (i, j, k) = (s + 1, x + 1, y + 1);
            continue;
        } else {
            out += &clash(cb, cm, ct)?;
            if next.0 != next.1 && s < b.len() {
                return None; // what follows no longer fits both
            }
        }
        if let Some(old) = b.get(s) {
            // the piece itself is the same, the white space before it may not be
            out += if m[x] == *old { t[y] } else if t[y] == *old { m[x] } else { m[x].min(t[y]) };
        }
        (i, j, k) = (s + 1, x + 1, y + 1);
    }
    Some(out)
}

/// The longest common subsequence of `a` and `b`, as pairs of places. The white space before a piece does not count: a word typed before
/// the first one of a line does not make that one another word.
fn matches(a: &[&str], b: &[&str]) -> Vec<(usize, usize)> {
    let (a, b): (Vec<&str>, Vec<&str>) = (a.iter().map(|w| w.trim_start()).collect(), b.iter().map(|w| w.trim_start()).collect());
    let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let end = a[start..].iter().rev().zip(b[start..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (n, w) = (a.len() - start - end, b.len() - start - end);
    let mut out: Vec<(usize, usize)> = (0..start).map(|i| (i, i)).collect();
    if n.saturating_mul(w) <= MAX_CELLS {
        let (a, b) = (&a[start..start + n], &b[start..start + w]);
        let cell = |i: usize, j: usize| i * (w + 1) + j;
        let mut len = vec![0u32; (n + 1) * (w + 1)];
        for i in (0..n).rev() {
            for j in (0..w).rev() {
                len[cell(i, j)] = if a[i] == b[j] { len[cell(i + 1, j + 1)] + 1 } else { len[cell(i + 1, j)].max(len[cell(i, j + 1)]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < w {
            if a[i] == b[j] {
                out.push((start + i, start + j));
                (i, j) = (i + 1, j + 1);
            } else if len[cell(i + 1, j)] >= len[cell(i, j + 1)] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    out.extend((0..end).map(|i| (start + n + i, start + w + i)));
    out
}

/// The lines of a text that begins with a line break (or is empty), each with the line break before it.
fn lines(s: &str) -> Vec<&str> {
    let mut at: Vec<usize> = s.match_indices('\n').map(|(i, _)| i).collect();
    at.push(s.len());
    at.windows(2).map(|w| &s[w[0]..w[1]]).collect()
}

/// Words and single other characters, each with the white space before it.
fn words(mut s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    while !s.is_empty() {
        let gap = s.find(|c: char| !c.is_whitespace()).unwrap_or(s.len());
        let word = &s[gap..];
        let len = word.find(|c: char| !c.is_alphanumeric()).unwrap_or(word.len()).max(word.chars().next().map_or(0, char::len_utf8));
        let (w, rest) = s.split_at(gap + len);
        out.push(w);
        s = rest;
    }
    out
}

/// Where a cursor at character `pos` of `old` belongs in `new`: it stays with the text around it.
pub fn follow(old: &str, new: &str, pos: usize) -> usize {
    let (len, new_len) = (old.chars().count(), new.chars().count());
    let same = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).count();
    let tail = old.chars().rev().zip(new.chars().rev()).take_while(|(a, b)| a == b).count();
    if pos > same && len.saturating_sub(pos) <= tail { new_len - len.saturating_sub(pos) } else { pos.min(new_len) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_in_different_places_are_joined() {
        assert_eq!(merge(Some("hello world"), "hello world, and more", "hello there\nhello world"), "hello there\nhello world, and more");
        assert_eq!(merge(Some("we meet at noon today"), "we meet at one today", "we will meet at noon today"), "we will meet at one today");
        assert_eq!(merge(Some("a\nb\nc"), "a\nc", "a\nb\nc\nd"), "a\nc\nd", "a line removed here stays removed");
        assert_eq!(merge(Some("x"), "new\nx", "x\nlast"), "new\nx\nlast");
        assert_eq!(merge(Some("end"), "my end", "top\nend"), "top\nmy end", "a line above, and a word in the line");
    }

    #[test]
    fn changes_in_one_place_keep_both_versions_of_the_line_and_nothing_twice() {
        assert_eq!(merge(Some("hello"), "hello world", "hello there"), "hello there\nhello world");
        assert_eq!(merge(Some("top\nhello\nend"), "top\nhello world\nend", "top\nhello there\nend"), "top\nhello there\nhello world\nend");
        assert_eq!(merge(Some("a"), "a\nb", "a\nc"), "a\nb\nc");
        assert_eq!(merge(Some("a"), "a\nb", "a c"), "a c\nb", "one goes on in the line, one begins a new one");
        assert_eq!(merge(Some("hello"), "hello world", "hello world again"), "hello world again", "typed on from my words");
        assert_eq!(merge(Some("hello"), "", "hello you"), "hello you", "cleared here, typed on there");
        assert_eq!(merge(Some("a cat"), "a dog", "a category"), "a category\na dog");
    }

    #[test]
    fn without_a_known_start_common_lines_are_kept_once() {
        assert_eq!(merge(None, "ab", "abc"), "abc");
        assert_eq!(merge(None, "", "abc"), "abc");
        assert_eq!(merge(None, "same\nmine", "same\ntheirs"), "same\nmine\ntheirs");
        assert_eq!(merge(None, "mine", "theirs"), "mine\ntheirs");
        assert_eq!(merge(None, "cat", "a category"), "a category\ncat", "part of a word is not the word");
    }

    /// Random edits of random texts (a fixed sequence, so a failure repeats).
    #[test]
    fn whatever_was_typed_the_rules_hold() {
        let mut seed = 7u64;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % n
        };
        const GAPS: [&str; 6] = [" ", " ", " ", "\n", "\n\n", ", "];
        const OLD: [&str; 8] = ["the", "a", "é", "日本", "👍", "cat", "category", "-"];
        for round in 0..20_000 {
            let base: Vec<String> = (0..next(9)).map(|_| format!("{}{}", OLD[next(8)], GAPS[next(6)])).collect();
            let mut edit = |who: &str| {
                let mut v = base.clone();
                let mut typed = Vec::new();
                for n in 0..next(4) {
                    let at = next(v.len() + 1);
                    match next(3) {
                        0 if at < v.len() => drop(v.remove(at)),
                        kind => {
                            // now and then both type the same word
                            let word = if next(4) == 0 { "both".to_string() } else { format!("{who}{n}") };
                            let piece = format!("{word}{}", GAPS[next(6)]);
                            if kind == 1 && at < v.len() { v[at] = piece } else { v.insert(at, piece) }
                            typed.push(word);
                        }
                    }
                }
                let text = v.concat();
                typed.retain(|w| text.contains(w.as_str())); // (one it typed over itself is gone)
                (text, typed)
            };
            let ((a, typed_a), (b, typed_b)) = (edit("mine"), edit("yours"));
            let base = base.concat();
            let out = merge(Some(&base), &a, &b);
            let ctx = format!("round {round}: {base:?} {a:?} {b:?} -> {out:?}");
            assert_eq!(merge(Some(&base), &a, &base), a, "{ctx}");
            assert_eq!(merge(Some(&base), &base, &b), b, "{ctx}");
            assert_eq!(merge(Some(&base), &a, &a), a, "{ctx}");
            assert_eq!(merge(Some(&base), &b, &a), out, "the same on both devices: {ctx}");
            assert_eq!(merge(Some(&b), &out, &b), out, "theirs again: {ctx}");
            let blind = merge(None, &a, &b);
            for w in typed_a.iter().chain(&typed_b) {
                let has = |s: &str| s.split(|c: char| !c.is_alphanumeric()).any(|x| x == w);
                assert!(has(&out) && has(&blind), "{w} lost, {ctx} {blind:?}");
            }
        }
    }

    #[test]
    fn long_texts_are_merged_in_time_or_kept_both() {
        let text = |n: usize, w: &str| (0..n).map(|i| format!("{w}{i} ")).collect::<String>();
        let out = merge(Some("start"), &text(9_000, "a"), &text(9_000, "b"));
        assert!(out.contains("a8999") && out.contains("b8999"));
        let base = text(40_000, "w");
        assert_eq!(merge(Some(&base), &format!("x {base}"), &format!("{base}y")), format!("x {base}y"));
    }

    #[test]
    fn a_text_that_has_a_word_of_mine_knows_it() {
        let knows = |earlier: &[&str], mine, theirs| knows(earlier.iter().copied(), mine, theirs);
        assert!(knows(&["hello"], "hello big world", "hello, world") && knows(&["hello"], "hello", "x") && knows(&["a b"], "a", "a b"));
        assert!(!knows(&["hello"], "hello world", "hello there") && !knows(&[], "mine", "theirs") && !knows(&["a b", "a"], "a b c", "a b"));
    }

    #[test]
    fn a_cursor_stays_with_its_text() {
        assert_eq!(follow("mine", "mine\ntheirs", 4), 4);
        assert_eq!(follow("mine", "above\nmine", 4), 10);
        assert_eq!(follow("a é c", "a é b c", 1), 1);
        assert_eq!((follow("abc", "", 2), follow("", "abc", 0)), (0, 0));
    }
}
