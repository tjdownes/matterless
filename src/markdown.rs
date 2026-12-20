// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Message formatting: CommonMark (bold, italic, code, lists, quotes, links) plus `:emoji:` shortcodes.
//! Plain messages skip all of this and are drawn as simple text.
//!
//! Everything that decides what is "code", what is an image and where lines break is taken from the same CommonMark parser the viewer uses
//! (not from string matching), so the text we pass on is parsed the way we analysed it.

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

/// Longer messages (in characters) are drawn as plain text: layout of rich text is not free and every visible message is laid out each frame.
const MAX_RICH: usize = 8_000;

/// The same parser options the viewer uses (egui_commonmark_backend::parser_options).
fn opts() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_FOOTNOTES | Options::ENABLE_DEFINITION_LIST
}

/// True when `text` should be drawn as a plain label: nothing in it could be markdown or an emoji shortcode, or it is too long.
pub fn is_plain(text: &str) -> bool {
    if text.chars().count() > MAX_RICH {
        return true;
    }
    if text.chars().any(|c| "*_`~[]()<>#|!:\\&".contains(c)) {
        return false;
    }
    // list markers at the start of a line: "- ", "+ ", "1. "
    !text.lines().any(|l| {
        let t = l.trim_start();
        t.starts_with("- ") || t.starts_with("+ ") || t.split_once(". ").is_some_and(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// Byte ranges of code blocks and inline code in `text`, in order.
fn code_ranges(text: &str) -> Vec<Range<usize>> {
    Parser::new_ext(text, opts())
        .into_offset_iter()
        .filter_map(|(ev, r)| matches!(ev, Event::Start(Tag::CodeBlock(_)) | Event::Code(_)).then_some(r))
        .collect()
}

/// A single newline becomes a hard line break (Mattermost keeps the author's line breaks; CommonMark would join the lines).
/// Lines inside code are never touched.
fn hard_breaks(text: &str) -> String {
    let code = code_ranges(text);
    // `code` is sorted and non-overlapping, so a binary search is enough (a message of thousands of lines was quadratic)
    let in_code = |pos: usize| code.get(code.partition_point(|r| r.end <= pos)).is_some_and(|r| r.start <= pos);
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = String::with_capacity(text.len() + 16);
    let mut start = 0;
    for (i, line) in lines.iter().enumerate() {
        out.push_str(line);
        let next_start = start + line.len() + 1;
        let breaks = !line.trim().is_empty()
            && !line.ends_with("  ")
            && (line.len() - line.trim_end_matches('\\').len()) % 2 == 0 // an odd run of trailing backslashes is already a hard break
            && !in_code(start)
            && lines.get(i + 1).is_some_and(|n| !n.trim().is_empty())
            && !in_code(next_start);
        if breaks {
            out.push_str("  ");
        }
        if i + 1 < lines.len() {
            out.push('\n');
        }
        start = next_start;
    }
    out
}

/// Rewrite every image in `text` as a link, so nothing is ever loaded because of a message and a message cannot make this computer
/// read a file or call a URL. Done on what the parser actually sees as an image (not by looking for "!["), repeated because
/// removing one `!` can expose another image (`!![a](u)`). An empty alt text would give an invisible link, so it becomes "image".
fn images_to_links(text: &str) -> String {
    let mut current = text.to_string();
    for _ in 0..4 {
        let mut edits: Vec<(Range<usize>, String)> = vec![];
        for (ev, r) in Parser::new_ext(&current, opts()).into_offset_iter() {
            if !matches!(ev, Event::Start(Tag::Image { .. })) || edits.last().is_some_and(|(p, _)| r.start < p.end) {
                continue; // not an image, or nested inside one already rewritten
            }
            let src = &current[r.clone()];
            let lead = if current[..r.start].ends_with('!') { " " } else { "" }; // "!" + "[a](u)" would be an image again
            let new = match src.strip_prefix("![]") {
                Some(rest) => format!("{lead}[image]{rest}"),
                None => match src.strip_prefix("![") {
                    Some(rest) => format!("{lead}[{rest}"),
                    None => format!("{lead}{}", src.trim_start_matches('!')),
                },
            };
            edits.push((r, new));
        }
        if edits.is_empty() {
            return current;
        }
        let mut next = String::with_capacity(current.len() + 16);
        let mut pos = 0;
        for (r, new) in edits {
            next.push_str(&current[pos..r.start]);
            next.push_str(&new);
            pos = r.end;
        }
        next.push_str(&current[pos..]);
        current = next;
    }
    // Still images after several rounds: refuse to guess, break every possible image opener.
    current.replace("![", "! [")
}

/// Replace `:name:` with the emoji outside code. Unknown names are left as typed.
fn emoji_outside_code(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    for r in code_ranges(text) {
        if r.start < pos {
            continue;
        }
        out.push_str(&emoji_in(&text[pos..r.start], out.chars().next_back()));
        out.push_str(&text[r.clone()]);
        pos = r.end;
    }
    out.push_str(&emoji_in(&text[pos..], out.chars().next_back()));
    out
}

/// `prev` is the character just before `s` in the message. An opening colon right after a letter, digit or one of `/.(<:@#=?&%_-+`
/// is part of something else (a URL, `10:30:45`, `a:b:`), so it is not an emoji.
fn emoji_in(s: &str, prev: Option<char>) -> String {
    let blocks = |c: char| c.is_alphanumeric() || "/.(<:@#=?&%_-+".contains(c);
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    let mut before = prev;
    while let Some(start) = rest.find(':') {
        out.push_str(&rest[..start]);
        before = rest[..start].chars().next_back().or(before);
        let after = &rest[start + 1..];
        let name_end = after.find(':');
        let emoji = (!before.is_some_and(blocks))
            .then_some(name_end)
            .flatten()
            .filter(|&end| end > 0 && end <= 64 && after[..end].bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'-')))
            .and_then(|end| crate::emoji::lookup(&after[..end]).map(|e| (e.glyph.as_str(), end)));
        match emoji {
            Some((e, end)) => {
                out.push_str(e);
                before = e.chars().next_back();
                rest = &after[end + 1..];
            }
            None => {
                out.push(':');
                before = Some(':');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Deepest nesting of quotes and lists drawn as such; each level is a nested egui frame, so a hostile `>>>>>>…` must not recurse deeply.
const MAX_DEPTH: usize = 12;
/// Largest table drawn as a table (cells, and cells in one row): every cell is its own laid-out widget each frame.
const MAX_CELLS: usize = 300;
const MAX_COLS: usize = 20;

/// True when the message nests quotes/lists deeper than `MAX_DEPTH` or holds a table beyond the cell limits.
fn too_complex(text: &str) -> bool {
    let (mut depth, mut cells, mut cols_now) = (0usize, 0usize, 0usize);
    for ev in Parser::new_ext(text, opts()) {
        match ev {
            Event::Start(Tag::BlockQuote(_) | Tag::List(_)) => {
                depth += 1;
                if depth > MAX_DEPTH {
                    return true;
                }
            }
            Event::End(TagEnd::BlockQuote(_) | TagEnd::List(_)) => depth = depth.saturating_sub(1),
            Event::Start(Tag::TableRow | Tag::TableHead) => cols_now = 0,
            Event::Start(Tag::TableCell) => {
                cells += 1;
                cols_now += 1;
                if cells > MAX_CELLS || cols_now > MAX_COLS {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// `text` as one fenced code block (the fence is longer than any run of backticks inside), so it is shown verbatim and selectable.
fn as_code_block(text: &str) -> String {
    let (mut longest, mut run) = (0, 0);
    for c in text.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat((longest + 1).max(3));
    format!("{fence}\n{text}\n{fence}")
}

/// Messages longer than this many characters (or with this many lines) start folded behind "Show more".
const FOLD_CHARS: usize = 700;
const FOLD_LINES: usize = 15;

/// True when a message is long enough to fold. Decided on the text, not on layout, so it never flips between frames.
pub fn should_fold(text: &str) -> bool {
    text.chars().nth(FOLD_CHARS).is_some() || text.lines().nth(FOLD_LINES).is_some()
}

/// Turn a Mattermost message into the CommonMark the viewer should see.
pub fn prepare(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if too_complex(&text) {
        return as_code_block(&text);
    }
    // The image pass is LAST on purpose: any later change to the text (an emoji replacing `:name:`) could change how it parses and
    // bring an image back (`[ref]:pizza:![a](u)` is a reference definition until the emoji breaks it).
    images_to_links(&emoji_outside_code(&hard_breaks(&text)))
}

/// Only web links may be opened from a message. Anything else (file:, javascript:, custom app schemes, mailto: handlers that launch programs)
/// is refused, and so are addresses with an embedded login (`https://trusted.com@evil.example`) which are a common disguise.
pub fn safe_url(url: &str) -> bool {
    match url::Url::parse(url) {
        Ok(u) => matches!(u.scheme(), "http" | "https") && u.host_str().is_some() && u.username().is_empty() && u.password().is_none(),
        Err(_) => false,
    }
}

/// Drop any "open this URL" request that is not a safe web link. Call once per frame after drawing messages.
pub fn filter_open_url(ctx: &eframe::egui::Context) {
    ctx.output_mut(|o| o.commands.retain(|c| !matches!(c, eframe::egui::OutputCommand::OpenUrl(u) if !safe_url(&u.url))));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has_image(text: &str) -> bool {
        Parser::new_ext(text, opts()).any(|e| matches!(e, Event::Start(Tag::Image { .. })))
    }

    #[test]
    fn plain_text_skips_markdown() {
        assert!(is_plain("just a normal message, with punctuation. Really?"));
        assert!(!is_plain("some *bold* text"));
        assert!(!is_plain("see https://example.com"));
        assert!(!is_plain("lunch :pizza:"));
        assert!(!is_plain("todo:\n- one\n- two"));
        assert!(!is_plain("steps\n1. first"));
        assert!(is_plain(&"x".repeat(MAX_RICH + 1)) && is_plain(&format!("*{}*", "x".repeat(MAX_RICH)))); // too long for rich layout
    }

    #[test]
    fn emoji_shortcodes_are_replaced_outside_code_and_urls_only() {
        assert_eq!(prepare("hi :smile: there"), "hi 😄 there");
        assert_eq!(prepare(":+1:"), "👍");
        assert_eq!(prepare("`:smile:` stays"), "`:smile:` stays");
        assert_eq!(prepare("``:smile:`` stays"), "``:smile:`` stays");
        assert_eq!(prepare("```\n:smile:\n```"), "```\n:smile:\n```");
        assert_eq!(prepare("time 10:30:45 ok :notanemoji: :"), "time 10:30:45 ok :notanemoji: :");
        assert_eq!(prepare("[x](https://a.example/:tada:) and <https://b.example/:tada:>"), "[x](https://a.example/:tada:) and <https://b.example/:tada:>");
        assert_eq!(prepare("(:tada:)"), "(:tada:)"); // right after "(" is treated as a link target, so left as typed
        assert_eq!(prepare("(see :tada:)"), "(see 🎉)");
    }

    #[test]
    fn newlines_become_hard_breaks_but_code_is_untouched() {
        assert_eq!(prepare("a\nb"), "a  \nb");
        assert_eq!(prepare("a\r\nb"), "a  \nb"); // CRLF
        assert_eq!(prepare("a\n\nb"), "a\n\nb");
        assert_eq!(prepare("```\nx\ny\n```"), "```\nx\ny\n```");
        assert_eq!(prepare("before\n```\nx\n```\nafter"), "before\n```\nx\n```\nafter");
        assert_eq!(prepare("    code1\n    code2"), "    code1\n    code2"); // indented code
    }

    #[test]
    fn no_message_can_contain_an_image_after_prepare() {
        let attacks = [
            "![cat](https://x.example/cat.png)",
            "!![a](https://x.example/a.png)",
            "!!![a](https://x.example/a.png)",
            "`![a](https://x.example/a.png)",
            "    ```\n![a](https://x.example/a.png)",
            "``` `\n![a](https://x.example/a.png)\n```",
            "![a][ref]\n\n[ref]: https://x.example/a.png",
            "![][ref]\n\n[ref]: file:///etc/passwd",
            "![](file:///etc/passwd)",
            "[![badge](https://x.example/b.png)](https://x.example)",
            "![a ![b](https://x.example/b.png)](https://x.example/a.png)",
            "text ![a](u) more ![b](v)",
            "- ![a](https://x.example/a.png)",
            "[ref]:pizza:![cat](https://x.example/cat.png)+",
            "[a]:x:![a](https://x.example/a.png)",
            "[a]:smile:![a][ref]\n\n[ref]: https://x.example/a.png",
            "> ![a](https://x.example/a.png)",
        ];
        for a in attacks {
            let out = prepare(a);
            assert!(!has_image(&out), "image survived: {a:?} -> {out:?}");
        }
    }

    #[test]
    fn emoji_replacement_cannot_bring_an_image_back() {
        let out = prepare("[ref]:pizza:![cat](https://x.example/cat.png)+");
        assert!(!has_image(&out), "{out:?}");
        assert!(out.contains('🍕')); // the emoji still happened, and the image is a link
    }

    #[test]
    fn images_become_visible_links_and_code_is_left_alone() {
        assert_eq!(prepare("look ![cat](https://x.example/cat.png) here"), "look [cat](https://x.example/cat.png) here");
        assert_eq!(prepare("![](https://x.example/a.png)"), "[image](https://x.example/a.png)");
        assert_eq!(prepare("```\n![a](b)\n```"), "```\n![a](b)\n```");
        assert_eq!(prepare("`![a](b)`"), "`![a](b)`");
    }

    fn quick(f: impl FnOnce() -> String) -> String {
        let t = std::time::Instant::now();
        let out = f();
        assert!(t.elapsed().as_secs_f32() < 2.0, "too slow: {:?}", t.elapsed());
        out
    }

    #[test]
    fn supported_constructs_pass_through_unchanged() {
        for s in ["# Title", "~~gone~~ **b** *i*", "- [ ] a\n- [x] b", "> quote", "1. a\n2. b", "---", "<https://a.example>", "```rust\nfn main() {}\n```"] {
            assert!(!too_complex(s), "{s}");
        }
        let table = "| a | b |\n|---|---|\n| 1 | 2 |";
        // the hard-break spaces added to each row must not stop it being a table
        assert!(Parser::new_ext(&prepare(table), opts()).any(|e| matches!(e, Event::Start(Tag::Table(_)))));
        assert!(Parser::new_ext(&prepare("- [ ] a\n- [x] b"), opts()).any(|e| matches!(e, Event::TaskListMarker(true))));
        assert_eq!(prepare("- [ ] a\n- [x] b"), "- [ ] a  \n- [x] b"); // task markers survive (hard break after the first line)
        assert_eq!(prepare("```rust\nfn main() {}\n```"), "```rust\nfn main() {}\n```");
    }

    #[test]
    fn depth_limit_counts_levels_not_items() {
        let list = |n: usize| (0..n).map(|i| format!("{}- x", "  ".repeat(i))).collect::<Vec<_>>().join("\n");
        let quote = |n: usize| format!("{} q", "> ".repeat(n));
        for n in [5, 6, 10, 12] {
            assert!(!too_complex(&list(n)), "list {n}");
            assert!(!too_complex(&quote(n)), "quote {n}");
        }
        for n in [13, 20] {
            assert!(too_complex(&list(n)), "list {n}");
            assert!(too_complex(&quote(n)), "quote {n}");
        }
        assert!(!prepare(&list(6)).starts_with("```"));
        assert!(prepare(&list(13)).starts_with("```"));
    }

    #[test]
    fn trailing_backslash_is_not_given_spaces() {
        assert_eq!(prepare("a\\\nb"), "a\\\nb");
        assert_eq!(prepare("a\\\\\nb"), "a\\\\  \nb"); // escaped backslash: a normal line, gets the break
    }

    #[test]
    fn hostile_nesting_and_tables_become_a_code_block() {
        let quotes = format!("{} deep", ">".repeat(5000));
        let nested = (0..200).map(|i| format!("{}- x", "  ".repeat(i))).collect::<Vec<_>>().join("\n");
        let wide = format!("{}\n{}\n{}", "|a".repeat(2000) + "|", "|-".repeat(2000) + "|", "|b".repeat(2000) + "|");
        let big = format!("|a|b|\n|-|-|\n{}", "|1|2|\n".repeat(2000));
        for a in [quotes, nested, wide, big] {
            let out = quick(|| prepare(&a));
            assert!(out.starts_with("```\n") && out.ends_with("\n```"), "{:?}", &out[..40.min(out.len())]);
            assert!(!too_complex(&out));
        }
    }

    #[test]
    fn code_block_fence_outgrows_backticks_inside() {
        let out = as_code_block("a ```` b");
        assert!(out.starts_with("`````\n") && out.ends_with("\n`````"));
        assert!(!has_image(&as_code_block("![a](https://x.example/a.png)")));
    }

    #[test]
    fn pathological_inputs_stay_fast() {
        let inputs = [
            "`".repeat(1_000_000),
            "``` ".repeat(250_000),
            "*".repeat(1_000_000),
            "[".repeat(500_000),
            "![".repeat(300_000),
            "_a".repeat(400_000),
            "| a ".repeat(200_000),
            "- [ ] ".repeat(100_000),
            "> ".repeat(300_000),
            "<".repeat(500_000),
            ":a".repeat(500_000),
        ];
        for a in &inputs {
            let out = quick(|| prepare(a));
            assert!(!has_image(&out));
        }
        // messages that reach the viewer are at most MAX_RICH characters, so also try a few at that size with the stricter whole-pipeline check
        for a in ["[a](u) ".repeat(1000), "![a](u)".repeat(1000), "a\n".repeat(4000), "- a\n".repeat(2000)] {
            quick(|| prepare(&a));
        }
    }

    #[test]
    fn long_messages_fold() {
        assert!(!should_fold(&"x".repeat(700)));
        assert!(should_fold(&"x".repeat(701)));
        assert!(should_fold(&"a\n".repeat(20)));
        assert!(!should_fold("short"));
    }

    #[test]
    fn only_plain_web_links_may_be_opened() {
        assert!(safe_url("https://example.com/path?q=1"));
        assert!(safe_url("http://example.com"));
        for bad in ["file:///Applications/Calculator.app", "javascript:alert(1)", "ssh://host", "mailto:a@b.c", "https://trusted.com@evil.example/", "not a url", "slack://open"] {
            assert!(!safe_url(bad), "{bad}");
        }
    }
}
