// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The three-way merge of a draft changed on two devices at once (see `draftsync`): lines first, then the words of the lines both changed.
//! Where both changed the same words, both versions of those lines stay, one under the other. Every result is checked: if a word that one
//! side added is not in it, or the texts are too long to compare, both texts are kept whole. So something can come twice, but nothing typed
//! is dropped. The result does not depend on which side is called mine, so two devices that merge the same texts end with the same one.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use unicode_segmentation::UnicodeSegmentation;

/// Most steps of all comparisons of one merge. shortcut: past that (about 1,000 changed words on both sides) parts count as changed as a
/// whole and both versions are kept; use a linear-space diff if drafts get that long.
const MAX_CELLS: usize = 1 << 20;

/// Longest two texts (bytes, together) compared word by word: it is done between two frames. shortcut: longer ones are only looked for in
/// each other as a whole, else both are kept; merge on a worker thread if drafts get that long.
const MAX_LEN: usize = 16 << 10;

/// Is `part` in `text` as it is, not as a piece of longer words?
fn inside(text: &str, part: &str) -> bool {
    if part.is_empty() {
        return true;
    }
    let letter = |at: usize| text[at..].starts_with(|c: char| c.is_alphanumeric() && !no_spaces(c));
    let starts: Vec<usize> = if text.is_ascii() || !text.contains(part) { Vec::new() } else { text.grapheme_indices(true).map(|g| g.0).collect() };
    // where the character before `i` starts, if one ends there
    let before = |i: usize| if starts.is_empty() { Some(i - 1) } else if i == text.len() { starts.last().copied() } else { starts.binary_search(&i).ok().map(|n| starts[n - 1]) };
    let apart = |i: usize| i == 0 || before(i).is_some_and(|b| !(letter(b) && letter(i)));
    text.match_indices(part).any(|(i, _)| apart(i) && apart(i + part.len()))
}

/// What a merge comes to. There is no "nothing": giving up means both texts.
#[derive(Debug, PartialEq)]
pub enum Merged {
    /// Only my side changed (or neither).
    Mine,
    /// Only the other side changed.
    Theirs,
    /// Text of both; never blank.
    Both(String),
}

/// Bring `mine` and `theirs` together. `base` is the text both started from; `None` when it is not known: then a text that only goes on
/// from the other one replaces it, and lines that both have are kept once.
pub fn merge(base: Option<&str>, mine: &str, theirs: &str) -> Merged {
    if mine == theirs || base == Some(theirs) {
        return Merged::Mine;
    }
    if base == Some(mine) {
        return Merged::Theirs;
    }
    let (mine, theirs) = if mine <= theirs { (mine, theirs) } else { (theirs, mine) };
    if base.is_none() && theirs.starts_with(mine) && (mine.is_empty() || complete("", mine, theirs, theirs)) {
        return Merged::Both(theirs.to_string()); // (`mine` is the smaller one, so never the other way round)
    }
    if mine.len() + theirs.len() > MAX_LEN {
        let one = if inside(theirs, mine) { theirs } else if inside(mine, theirs) { mine } else { "" };
        return Merged::Both(if one.is_empty() { format!("{mine}\n{theirs}") } else { one.to_string() });
    }
    let left = Cell::new(MAX_CELLS);
    // every line begins with its line break, so that a line is the same one wherever it stands
    let own = |s: &str| if s.is_empty() { String::new() } else { format!("\n{s}") };
    let (m, t, b) = (own(mine), own(theirs), own(base.unwrap_or("")));
    let (ml, tl, mut bl) = (lines(&m), lines(&t), lines(&b));
    if base.is_none() {
        bl = matches(&ml, &tl, &left).into_iter().map(|(i, _)| ml[i]).collect();
    }
    let out = diff3(&bl, &ml, &tl, &left, &|b, m, t| Some(same_lines(b, m, t, &left)));
    let out = out.map(|o| o.strip_prefix('\n').map(String::from).unwrap_or(o));
    Merged::Both(out.filter(|o| !o.trim().is_empty() && complete(&bl.concat(), mine, theirs, o) && all_typed(mine, theirs, o)).unwrap_or_else(|| {
        if mine.trim().is_empty() { theirs.to_string() } else if theirs.trim().is_empty() { mine.to_string() } else { larger(&words(mine), &words(theirs), &left).unwrap_or_else(|| format!("{mine}\n{theirs}")) }
    }))
}

/// How often each word or sign is in a text. Of a script without spaces also each two characters side by side: the single ones are in many
/// texts, so they would not tell that what was typed is gone.
fn count(s: &str) -> HashMap<&str, usize> {
    #[cfg(test)]
    COUNTED.set(COUNTED.get() + 1);
    let mut n = HashMap::new();
    let (mut at, mut last) = (0, None);
    for w in words(s) {
        let (start, end) = (at + w.len() - w.trim_start().len(), at + w.len());
        if start < end {
            *n.entry(&s[start..end]).or_default() += 1;
            let single = s[start..].starts_with(no_spaces);
            if let Some(before) = last.filter(|_| single && start == at) {
                *n.entry(&s[before..end]).or_default() += 1;
            }
            last = single.then_some(start);
        }
        at = end;
    }
    n
}

/// Chinese, Japanese and Korean characters: each counts as a word.
fn no_spaces(c: char) -> bool {
    matches!(c, '\u{1100}'..='\u{11ff}' | '\u{3005}'..='\u{3007}' | '\u{3040}'..='\u{30ff}' | '\u{3130}'..='\u{318f}' | '\u{31f0}'..='\u{31ff}' | '\u{3400}'..='\u{4dbf}'
        | '\u{4e00}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}' | '\u{f900}'..='\u{faff}' | '\u{ff66}'..='\u{ff9f}' | '\u{20000}'..='\u{3ffff}')
}

/// Is every word that one side added still in `out`? (One that the other side took away may be missing once for each.)
fn complete(base: &str, m: &str, t: &str, out: &str) -> bool {
    let (b, m, t, out) = (count(base), count(m), count(t), count(out));
    let has = |n: &HashMap<&str, usize>, w: &str| n.get(w).copied().unwrap_or(0);
    let side = |s: &HashMap<&str, usize>, other| s.iter().all(|(w, n)| *n <= has(&b, w) || has(&out, w) + has(&b, w).saturating_sub(has(other, w)) >= *n);
    side(&m, &t) && side(&t, &m)
}

/// Is every word and sign of `mine` in `theirs`, as often? Then nothing is lost by taking it for a version written after mine.
/// Too long to tell: no.
pub fn holds_all(theirs: &str, mine: &str) -> bool {
    if theirs.len() + mine.len() > MAX_LEN || inside(theirs, mine) {
        return inside(theirs, mine);
    }
    let theirs = count(theirs);
    count(mine).iter().all(|(w, n)| theirs.get(w).is_some_and(|x| x >= n))
}

/// The words and signs of `s` that `text` still has (as often as it has them). Too long to tell: all.
pub fn still_in(s: &str, text: &str) -> String {
    if s.len() + text.len() > MAX_LEN {
        return s.to_string();
    }
    let mut there = count(text);
    let mut out = String::new();
    for w in words(s) {
        match there.get_mut(w.trim_start()).filter(|n| **n > 0) {
            Some(n) => {
                *n -= 1;
                out += w;
            }
            None => out.push(' '), // (its neighbours must not become one word)
        }
    }
    out
}

/// Lines that both sides changed: merged by words if they changed different ones, else both versions.
fn same_lines(b: &[&str], m: &[&str], t: &[&str], left: &Cell<usize>) -> String {
    let (b, m, t) = (b.concat(), m.concat(), t.concat());
    let (bw, mw, tw) = (words(&b), words(&m), words(&t));
    diff3(&bw, &mw, &tw, left, &|b, m, t| larger(m, t, left).or_else(|| if b.is_empty() { new_line(m, t) } else { extended(b, m, t, left) }))
        .or_else(|| larger(&mw, &tw, left))
        .filter(|out| complete(&b, &m, &t, out))
        .unwrap_or_else(|| m + &t)
}

/// Take `n` steps from what is left; `false` when they are not there.
fn spend(left: &Cell<usize>, n: usize) -> bool {
    let rest = left.get().checked_sub(n);
    left.set(rest.unwrap_or(left.get()));
    rest.is_some()
}

/// The side that holds all of the other one, if one does (white space aside, as in `matches`).
fn larger(m: &[&str], t: &[&str], left: &Cell<usize>) -> Option<String> {
    let holds = |a: &[&str], b: &[&str]| {
        b.is_empty() || (a.len() >= b.len() && spend(left, (a.len() - b.len() + 1).saturating_mul(b.len())) && a.windows(b.len()).any(|w| w.iter().zip(b).all(|(x, y)| x.trim_start() == y.trim_start())))
    };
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

/// One side only typed on in the words of `b` ("hel", "hello"), the other left them alone and added some around them: both changes.
fn extended(b: &[&str], m: &[&str], t: &[&str], left: &Cell<usize>) -> Option<String> {
    let one = |x: &[&str], y: &[&str]| {
        if x.len() != b.len() || !x.iter().zip(b).all(|(x, b)| x.trim_start().starts_with(b.trim_start())) || !spend(left, y.len().saturating_mul(b.len())) {
            return None;
        }
        let i = y.windows(b.len()).position(|w| w.iter().zip(b).all(|(y, b)| y.trim_start() == b.trim_start()))?;
        let gap = &y[i][..y[i].len() - y[i].trim_start().len()];
        Some(y[..i].concat() + gap + x.concat().trim_start() + &y[i + b.len()..].concat())
    };
    one(m, t).or_else(|| one(t, m))
}

/// What to do where both sides changed a part (what it was, mine, theirs).
type Clash<'a> = &'a dyn Fn(&[&str], &[&str], &[&str]) -> Option<String>;

/// The pieces of `b` that both sides still have stand; between two of them the side that changed wins, and `clash` decides when both did
/// (`None`: give up).
fn diff3(b: &[&str], m: &[&str], t: &[&str], left: &Cell<usize>, clash: Clash) -> Option<String> {
    let (bm, bt) = (matches(b, m, left), matches(b, t, left));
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
            if next.0 != next.1 && s < b.len() && !(breaks(next.0) && breaks(next.1)) {
                return None; // what follows no longer fits both (after a line break it does, however far it is indented)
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
fn matches(a: &[&str], b: &[&str], left: &Cell<usize>) -> Vec<(usize, usize)> {
    let (a, b): (Vec<&str>, Vec<&str>) = (a.iter().map(|w| w.trim_start()).collect(), b.iter().map(|w| w.trim_start()).collect());
    let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let end = a[start..].iter().rev().zip(b[start..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (n, w) = (a.len() - start - end, b.len() - start - end);
    let mut out: Vec<(usize, usize)> = (0..start).map(|i| (i, i)).collect();
    if n > 0 && w > 0 && spend(left, n.saturating_mul(w)) {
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

/// Words and single other characters, each with the white space before it. Never a part of a character made of several code points.
fn words(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    // where the piece began, whether it has more than white space, and whether it is a word that can go on
    let (mut start, mut full, mut open) = (0, false, false);
    for (i, g) in s.grapheme_indices(true) {
        let letter = g.starts_with(|c: char| c.is_alphanumeric() && !no_spaces(c));
        if full && !(open && letter) {
            out.push(&s[start..i]);
            (start, full) = (i, false);
        }
        if !g.trim().is_empty() {
            (full, open) = (true, letter);
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// Is every character of `out` one of `m` or `t`? Two pieces side by side can grow into one that nobody typed (two halves of a flag).
fn all_typed(m: &str, t: &str, out: &str) -> bool {
    out.is_ascii() || {
        let typed: HashSet<&str> = m.graphemes(true).chain(t.graphemes(true)).collect();
        out.graphemes(true).all(|g| typed.contains(g) || g.trim().is_empty())
    }
}

/// Where a cursor at character `pos` of `old` belongs in `new`: it stays with the text around it.
pub fn follow(old: &str, new: &str, pos: usize) -> usize {
    let (len, new_len) = (old.chars().count(), new.chars().count());
    let same = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).count();
    let tail = old.chars().rev().zip(new.chars().rev()).take_while(|(a, b)| a == b).count();
    if pos > same && len.saturating_sub(pos) <= tail { new_len - len.saturating_sub(pos) } else { pos.min(new_len) }
}

#[cfg(test)]
thread_local!(static COUNTED: Cell<usize> = const { Cell::new(0) });

#[cfg(test)]
mod tests {
    use super::*;

    fn merge(base: Option<&str>, mine: &str, theirs: &str) -> String {
        match super::merge(base, mine, theirs) {
            Merged::Mine => mine.to_string(),
            Merged::Theirs => theirs.to_string(),
            Merged::Both(s) => s,
        }
    }

    #[test]
    fn white_space_around_a_clash_never_costs_text() {
        assert_eq!(merge(Some("Plan:\n- call Ann\n- book room"), "Plan:\n- call Ann today\n  - book room", "Plan:\n- call Ann at noon\n- book room"), "Plan:\n- call Ann at noon\n- call Ann today\n  - book room");
        assert_eq!(merge(Some("Hi\n\nBye"), "Hi Bob\n \nBye", "Hi Eve\n\nBye"), "Hi Bob\nHi Eve\n \nBye");
        assert_eq!(merge(None, "note one\n  shared line", "note two\nshared line"), "note one\nnote two\nshared line");
        assert_eq!(merge(Some("( end"), "(end", "( foo end"), "( foo end\n(end", "a word must not grow together with the next");
        assert_eq!(merge(Some("a b"), "a", "b"), "a\nb", "each took the other's word away: nobody emptied the box");
        let out = merge(Some("a\n\nb"), "a\n", "\nb");
        assert!(out.contains('a') && out.contains('b'), "only the empty line is in both: {out:?}");
        assert_eq!(super::merge(Some("a"), "", "a"), Merged::Mine, "emptied here, not changed there");
    }

    #[test]
    fn repeated_signs_do_not_take_long() {
        let start = std::time::Instant::now();
        let dots = |n: usize| ".".repeat(n);
        for (m, t) in [(dots(16_000), dots(8_000) + "x"), (dots(130_000) + "a", dots(130_000) + "b" + &dots(100_000)), (". .\n".repeat(60_000), ".\n . x".repeat(40_000)), ((dots(1_500) + "\nk\n").repeat(80), (dots(1_400) + "y\nk\n").repeat(80))] {
            for base in [None, Some("start"), Some("k\nk\nk")] {
                let out = merge(base, &m, &t);
                assert!(out.len() >= m.len().max(t.len()));
            }
        }
        // (a fraction of this in a release build; generous for a busy test machine)
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    }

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
        assert_eq!(merge(None, "ab", "ab c"), "ab c");
        assert_eq!(merge(None, "a", "and more"), "a\nand more", "a word that only begins like another one");
        assert_eq!(merge(None, "", "abc"), "abc");
        assert_eq!(merge(None, "same\nmine", "same\ntheirs"), "same\nmine\ntheirs");
        assert_eq!(merge(None, "mine", "theirs"), "mine\ntheirs");
        assert_eq!(merge(None, "cat", "a category"), "a category\ncat", "part of a word is not the word");
    }

    /// The words are not counted then (every draft of the first read has an empty box here): counting them could only say the same.
    #[test]
    fn an_empty_side_without_a_known_start_gives_the_other_one_at_once() {
        for text in ["abc", " ", "\n", "a a\n\n b", "今天开会", "👨\u{200d}👩\u{200d}👧 \u{301}", &"some words ".repeat(3_000)] {
            assert!(complete("", "", text, text) && all_typed("", text, text), "{text:?}");
            let before = COUNTED.get();
            for (mine, theirs) in [("", text), (text, "")] {
                assert_eq!(super::merge(None, mine, theirs), Merged::Both(text.to_string()));
            }
            assert_eq!(COUNTED.get(), before, "no words are counted");
        }
        assert_eq!(super::merge(None, "", ""), Merged::Mine);
    }

    /// Found by the test below in round 94,458: the words only add up when the whole result is checked, not just each line.
    #[test]
    fn a_word_dropped_between_the_lines_is_noticed() {
        let (base, mine, yours) = ("(\n(\n\n👍 (\nthe\n-\n\n", "(\n(\n\n👍 (\nmine2\n\t-\n\nmine0. the\r\n", "yours0\n(\nyours1, 👍 (\nthe\n-\n\nthe\n\t");
        let out = merge(Some(base), mine, yours);
        assert!(complete(base, mine, yours, &out), "{out:?}");
    }

    #[test]
    fn a_script_without_spaces_is_merged_by_characters() {
        assert_eq!(merge(None, "今天开会", "今天开会吧"), "今天开会吧");
        assert_eq!(merge(Some("今天开会"), "今天下午开会", "今天开会吧"), "今天下午开会吧");
        assert_eq!(merge(Some("회의"), "오늘 회의", "회의 시작"), "오늘 회의 시작");
        assert!(holds_all("今天开会吧", "今天开会") && !holds_all("会不会开今天的", "今天开会"), "the characters alone say nothing");
    }

    #[test]
    fn a_word_typed_on_is_a_change_of_that_word() {
        assert_eq!(merge(Some("hel"), "hello", "hel there"), "hello there");
        assert_eq!(merge(Some("say hel"), "say hello", "now say hel again"), "now say hello again");
        assert_eq!(merge(Some("hel"), "hello", "help"), "hello\nhelp");
    }

    #[test]
    fn what_is_still_in_a_text_does_not_grow_together() {
        assert_eq!(still_in("the big cat", "the cat").split_whitespace().collect::<Vec<_>>(), ["the", "cat"]);
        assert_eq!(still_in("the.cat", "the cat").split_whitespace().collect::<Vec<_>>(), ["the", "cat"]);
        assert_eq!(still_in("a a b", "a"), "a  ");
    }

    /// Random edits of random texts (a fixed sequence, so a failure repeats).
    #[test]
    fn whatever_was_typed_the_rules_hold() {
        let mut seed = 7u64;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % n
        };
        const GAPS: [&str; 14] = [" ", " ", " ", " ", "\n", "\n\n", ", ", ". ", "\n  ", "\n \n", "\n\t", "\t", "\r\n", "\r\n  "];
        const OLD: [&str; 12] = ["the", "a", "é", "日本", "👍", "cat", "category", "-", "(", "👨\u{200d}👩\u{200d}👧", "\u{1112}\u{1161}\u{11ab}", "🇨🇦"];
        let rounds = std::env::var("MERGE_ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(20_000);
        for round in 0..rounds {
            let base: Vec<String> = (0..next(9)).map(|_| format!("{}{}", OLD[next(12)], GAPS[next(14)])).collect();
            let mut edit = |who: &str| {
                let mut v = base.clone();
                let mut typed = Vec::new();
                for n in 0..next(4) {
                    let at = next(v.len() + 1);
                    match next(3) {
                        0 if at < v.len() => drop(v.remove(at)),
                        kind => {
                            // now and then both type the same word
                            let word = match next(6) { 0 => "both".to_string(), 1 => "the".to_string(), _ => format!("{who}{n}") };
                            let piece = format!("{word}{}", GAPS[next(14)]);
                            if kind == 1 && at < v.len() { v[at] = piece } else { v.insert(at, piece) }
                            typed.push(word);
                        }
                    }
                }
                let text = v.concat();
                let start = base.concat();
                typed.retain(|w| count(&text).get(w.as_str()) > count(&start).get(w.as_str())); // (not one it typed over itself, or typed again in place of an old one)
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
            assert!(complete(&base, &a, &b, &out) && complete("", &a, &b, &blind), "{ctx} {blind:?}");
            assert!(all_typed(&a, &b, &out) && all_typed(&a, &b, &blind), "{ctx} {blind:?}");
            assert!((a.trim().is_empty() || b.trim().is_empty()) || !out.trim().is_empty(), "{ctx}");
        }
    }

    #[test]
    fn a_character_of_several_code_points_is_never_taken_apart() {
        for (base, mine, theirs) in [
            ("👨\u{200d}👩\u{200d}👧", "👴\u{200d}👩\u{200d}👧", "👨\u{200d}👩\u{200d}👶"),
            ("\u{1112}\u{1161}\u{11ab}", "\u{1112}\u{1161}\u{11bc}", "\u{1100}\u{1161}\u{11ab}"),
            ("🇨🇦", "🇨🇭", "🇺🇦"),
            ("は\u{3099} x", "は\u{309a} x", "ひ\u{3099} x"),
        ] {
            let out = merge(Some(base), mine, theirs);
            assert!(out.contains(mine.trim_end_matches(" x")) && out.contains(theirs.trim_end_matches(" x")) && all_typed(mine, theirs, &out), "{out:?}");
        }
        for (text, part) in [("👨\u{200d}👩\u{200d}👧", "👩"), ("👍🏽 ok", "👍"), ("cafe\u{301}s", "cafe\u{301}"), ("🇨🇦", "🇨")] {
            assert!(!holds_all(text, part) && !inside(text, part), "{part:?} in {text:?}");
        }
        assert!(holds_all("a 👍🏽👍", "👍") && inside("a 👍🏽👍", "👍") && inside("é cat", "cat"));
    }

    /// Any code points in any order, also halves of flags and lone marks: a merge never makes a character that is in neither text.
    #[test]
    fn no_merge_makes_a_character_nobody_typed() {
        const ANY: [&str; 22] = ["👨", "👩", "👧", "\u{200d}", "👍", "\u{1f3fd}", "\u{1f3ff}", "\u{1112}", "\u{1100}", "\u{1161}", "\u{11ab}", "\u{11bc}", "🇨", "🇦", "🇺", "e", "\u{301}", "は", "\u{3099}", " ", "\n", "\r"];
        let mut seed = 5u64;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % n
        };
        let rounds = std::env::var("MERGE_ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(20_000);
        for round in 0..rounds {
            let base: Vec<&str> = (0..next(10)).map(|_| ANY[next(22)]).collect();
            let mut edit = || {
                let mut v = base.clone();
                for _ in 0..next(4) {
                    let at = next(v.len() + 1);
                    match next(3) {
                        0 if at < v.len() => drop(v.remove(at)),
                        1 if at < v.len() => v[at] = ANY[next(22)],
                        _ => v.insert(at, ANY[next(22)]),
                    }
                }
                v.concat()
            };
            let (a, b, base) = (edit(), edit(), base.concat());
            for start in [Some(base.as_str()), None] {
                let out = merge(start, &a, &b);
                let ctx = format!("round {round}: {start:?} {a:?} {b:?} -> {out:?}");
                assert!(all_typed(&a, &b, &out), "{ctx}");
                assert!(complete(start.unwrap_or(""), &a, &b, &out), "{ctx}");
                assert_eq!(merge(start, &b, &a), out, "{ctx}");
            }
        }
    }

    #[test]
    fn long_texts_are_merged_in_time_or_kept_both() {
        let text = |n: usize, w: &str| (0..n).map(|i| format!("{w}{i} ")).collect::<String>();
        let out = merge(Some("start"), &text(9_000, "a"), &text(9_000, "b"));
        assert!(out.contains("a8999") && out.contains("b8999"));
        let base = text(1_200, "w");
        assert_eq!(merge(Some(&base), &format!("x {base}"), &format!("{base}y")), format!("x {base}y"));
    }

    #[test]
    fn only_a_text_with_all_my_words_and_signs_holds_mine() {
        assert!(holds_all("hello, world big. again", "hello big world.") && holds_all("the x  the", "x\nthe the"));
        for (mine, theirs) in [("hello world.", "hello there."), ("x the cat", "x the dog"), ("x the the", "x the dog"), ("hello world.", "hello world"), ("cat", "category")] {
            assert!(!holds_all(theirs, mine), "{mine} / {theirs}");
        }
    }

    #[test]
    fn texts_too_long_to_compare_are_never_taken_for_each_other() {
        let long = "some words ".repeat(3_000);
        assert!(holds_all(&format!("a {long}"), &long) && !holds_all(&format!("{long}and"), "a") && !holds_all(&long, "words some more"));
        assert_eq!(merge(None, "cat", &format!("{long}category")), format!("cat\n{long}category"));
        assert_eq!(merge(Some("x"), &long, &format!("a {long}")), format!("a {long}"));
        assert_eq!(merge(Some(&long), &format!("{long}a"), &format!("{long}b")), format!("{long}a\n{long}b"));
        assert_eq!(still_in(&long, "some"), long);
    }

    #[test]
    fn a_cursor_stays_with_its_text() {
        assert_eq!(follow("mine", "mine\ntheirs", 4), 4);
        assert_eq!(follow("mine", "above\nmine", 4), 10);
        assert_eq!(follow("a é c", "a é b c", 1), 1);
        assert_eq!((follow("abc", "", 2), follow("", "abc", 0)), (0, 0));
    }
}
