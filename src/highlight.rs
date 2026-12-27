// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Syntax colours for code blocks in languages egui_extras' small highlighter does not know (it has C/C++, JS/TS, JSON, Python, Rust,
//! shell, SQL, TOML and YAML). A few comment, string and keyword rules per language instead of a highlighting library (syntect adds MBs).
//! shortcut: no nesting, interpolation, heredocs or raw strings; use syntect if colours that are sometimes wrong start to matter.
//! The vendored markdown viewer calls `job` through `egui_commonmark_backend::misc::HIGHLIGHT`. Code is hostile input: one pass, linear.

use eframe::egui::{self, text::LayoutJob};
use egui_extras::syntax_highlighting::{CodeTheme, TokenType};
use std::ops::Range;

struct Lang {
    /// What may follow the opening fence, lower case, space separated.
    names: &'static str,
    line: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    /// Longer first. One that is longer than a character, or a backtick, may span lines.
    strings: &'static [&'static str],
    keywords: &'static str,
}

const C_LINE: &[&str] = &["//"];
const C_BLOCK: Option<(&str, &str)> = Some(("/*", "*/"));
const QUOTES: &[&str] = &["\"", "'"];
/// Markup: strings only inside tags, and the word after `<` is the tag name.
const MARKUP: &str = "html xml svg xhtml vue";
const DIFF: &str = "diff patch";

#[rustfmt::skip]
const LANGS: &[Lang] = &[
    Lang { names: "go golang", line: C_LINE, block: C_BLOCK, strings: &["\"", "'", "`"], keywords: "break case chan const continue default defer else fallthrough for func go goto if import interface map package range return select struct switch type var true false nil iota" },
    Lang { names: "java", line: C_LINE, block: C_BLOCK, strings: &["\"\"\"", "\"", "'"], keywords: "abstract assert boolean break byte case catch char class const continue default do double else enum extends final finally float for if implements import instanceof int interface long native new package private protected public record return short static super switch synchronized this throw throws transient try var void volatile while yield true false null" },
    Lang { names: "csharp cs c#", line: C_LINE, block: C_BLOCK, strings: &["\"\"\"", "\"", "'"], keywords: "abstract as async await base bool break byte case catch char class const continue decimal default delegate do double else enum event explicit false finally float for foreach get goto if implicit in int interface internal is lock long namespace new null object out override params private protected public readonly record ref return sealed set short sizeof static string struct switch this throw true try typeof uint ulong using var virtual void volatile when where while yield" },
    Lang { names: "kotlin kt kts", line: C_LINE, block: C_BLOCK, strings: &["\"\"\"", "\"", "'"], keywords: "abstract as break by catch class companion const continue data do else enum false final finally for fun if import in init inline interface internal is lateinit null object open operator out override package private protected public return sealed super suspend this throw true try typealias val var when where while" },
    Lang { names: "swift", line: C_LINE, block: C_BLOCK, strings: &["\"\"\"", "\""], keywords: "actor as associatedtype async await break case catch class continue default defer deinit do else enum extension false fileprivate final for func guard if import in init inout internal is let nil open private protocol public return self Self some static struct subscript super switch throw throws true try typealias var weak where while" },
    Lang { names: "scala dart groovy gradle", line: C_LINE, block: C_BLOCK, strings: &["\"\"\"", "\"", "'"], keywords: "abstract as assert async await break case catch class const continue def default do else enum extends false final finally for if implements implicit import in interface is lazy late match mixin new null object override package private protected required return sealed static super switch this throw trait true try type val var void while with yield" },
    Lang { names: "php", line: &["//", "#"], block: C_BLOCK, strings: QUOTES, keywords: "abstract and array as break case catch class clone const continue declare default do echo else elseif empty enum extends false final finally fn for foreach function global goto if implements include instanceof interface isset match namespace new null or print private protected public readonly require return static switch throw trait true try unset use var while xor yield" },
    Lang { names: "ruby rb", line: &["#"], block: None, strings: QUOTES, keywords: "alias and begin break case class def defined do else elsif end ensure false for if in module next nil not or redo rescue retry return self super then true undef unless until when while yield require attr_reader attr_accessor" },
    Lang { names: "lua", line: &["--"], block: Some(("--[[", "]]")), strings: QUOTES, keywords: "and break do else elseif end false for function goto if in local nil not or repeat return then true until while" },
    Lang { names: "powershell ps1", line: &["#"], block: Some(("<#", "#>")), strings: QUOTES, keywords: "begin break catch class continue data do else elseif end enum exit filter finally for foreach from function if in param process return switch throw trap try until using while" },
    Lang { names: "dockerfile docker", line: &["#"], block: None, strings: QUOTES, keywords: "ADD ARG AS CMD COPY ENTRYPOINT ENV EXPOSE FROM HEALTHCHECK LABEL RUN SHELL STOPSIGNAL USER VOLUME WORKDIR" },
    Lang { names: "hcl terraform tf", line: &["#", "//"], block: C_BLOCK, strings: &["\""], keywords: "resource data variable output module provider terraform locals for for_each count in if true false null" },
    Lang { names: "css scss less", line: &[], block: C_BLOCK, strings: QUOTES, keywords: "important media import keyframes supports font-face" },
    Lang { names: MARKUP, line: &[], block: Some(("<!--", "-->")), strings: QUOTES, keywords: "" },
];

fn named(names: &str, lang: &str) -> bool {
    names.split(' ').any(|n| n.eq_ignore_ascii_case(lang))
}

/// The pieces of `code` with their kinds, covering all of it in order. None: not one of the languages here.
fn tokens(lang: &str, code: &str) -> Option<Vec<(Range<usize>, TokenType)>> {
    let l = LANGS.iter().find(|l| named(l.names, lang))?;
    let markup = l.names == MARKUP;
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out: Vec<(Range<usize>, TokenType)> = vec![];
    let (mut i, mut in_tag) = (0, false);
    while let Some(c) = code[i..].chars().next() {
        let rest = &code[i..];
        let line_end = || rest.find('\n').unwrap_or(rest.len());
        let (len, kind) = if let Some((open, close)) = l.block.filter(|(open, _)| rest.starts_with(open)) {
            (rest[open.len()..].find(close).map_or(rest.len(), |n| open.len() + n + close.len()), TokenType::Comment)
        } else if l.line.iter().any(|m| rest.starts_with(m)) {
            (line_end(), TokenType::Comment)
        } else if let Some(q) = l.strings.iter().find(|q| (!markup || in_tag) && rest.starts_with(**q)) {
            (string_len(rest, q), TokenType::StringLiteral)
        } else if word(c) {
            let n = rest.find(|c: char| !word(c)).unwrap_or(rest.len());
            let w = &rest[..n];
            let tag = markup && (code[..i].ends_with('<') || code[..i].ends_with("</"));
            let kind = if tag || l.keywords.split(' ').any(|k| k == w) {
                TokenType::Keyword
            } else if rest[n..].starts_with('(') && !c.is_ascii_digit() {
                TokenType::Function
            } else {
                TokenType::Literal
            };
            (n, kind)
        } else {
            in_tag = markup && c != '>' && (in_tag || c == '<');
            (c.len_utf8(), if c.is_whitespace() { TokenType::Whitespace } else { TokenType::Punctuation })
        };
        match out.last_mut() {
            Some((r, k)) if *k == kind => r.end = i + len, // fewer sections to lay out
            _ => out.push((i..i + len, kind)),
        }
        i += len;
    }
    Some(out)
}

/// Bytes of the string that starts `rest` (with `quote`), both quotes included. A backslash escapes the next character. Unterminated:
/// to the end of the line, or of everything for a quote that may span lines.
fn string_len(rest: &str, quote: &str) -> usize {
    let spans = quote.len() > 1 || quote == "`";
    let mut chars = rest.char_indices().skip(quote.len()); // the quotes are ASCII
    while let Some((i, c)) = chars.next() {
        if c == '\\' && quote != "`" {
            chars.next();
        } else if rest[i..].starts_with(quote) {
            return i + quote.len();
        } else if c == '\n' && !spans {
            return i;
        }
    }
    rest.len()
}

/// A diff is coloured by line: added, removed, and hunk headers.
fn diff_job(code: &str, font: &egui::FontId, dark: bool, plain: egui::Color32) -> LayoutJob {
    let rgb = egui::Color32::from_rgb;
    let (add, del, hunk) = if dark { (rgb(126, 211, 134), rgb(255, 133, 133), rgb(135, 180, 255)) } else { (rgb(20, 110, 40), rgb(175, 30, 30), rgb(30, 80, 170)) };
    let mut job = LayoutJob::default();
    for line in code.split_inclusive('\n') {
        let color = match line.as_bytes().first() {
            Some(b'+') => add,
            Some(b'-') => del,
            Some(b'@') => hunk,
            _ => plain,
        };
        job.append(line, 0.0, egui::TextFormat::simple(font.clone(), color));
    }
    job
}

fn build(theme: &CodeTheme, lang: &str, code: &str, font: &egui::FontId, dark: bool, plain: egui::Color32) -> Option<LayoutJob> {
    if named(DIFF, lang) {
        return Some(diff_job(code, font, dark, plain));
    }
    let mut theme = theme.clone();
    let mut job = LayoutJob::default();
    for (range, kind) in tokens(lang, code)? {
        job.append(&code[range], 0.0, theme.format_mut(kind).clone());
    }
    Some(job)
}

#[derive(Default)]
struct Highlighter;

type Key<'a> = (&'a CodeTheme, &'a str, &'a str, &'a egui::FontId, bool, egui::Color32);

impl egui::cache::ComputerMut<Key<'_>, Option<LayoutJob>> for Highlighter {
    fn compute(&mut self, (theme, lang, code, font, dark, plain): Key<'_>) -> Option<LayoutJob> {
        build(theme, lang, code, font, dark, plain)
    }
}

/// The coloured layout of a code block, or None for a language this module leaves to egui_extras. Cached while it is on screen.
pub fn job(ui: &egui::Ui, lang: &str, code: &str) -> Option<LayoutJob> {
    let style = ui.style();
    let theme = CodeTheme::from_style(style);
    let font = egui::TextStyle::Monospace.resolve(style);
    let key = (&theme, lang, code, &font, style.visuals.dark_mode, style.visuals.text_color());
    ui.memory_mut(|m| m.caches.cache::<egui::cache::FrameCache<Option<LayoutJob>, Highlighter>>().get(key).clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use TokenType as T;

    fn of(lang: &str, code: &str) -> Vec<(String, TokenType)> {
        tokens(lang, code).unwrap().into_iter().filter(|(_, k)| !matches!(k, T::Whitespace | T::Punctuation)).map(|(r, k)| (code[r].to_string(), k)).collect()
    }

    fn has(lang: &str, code: &str, piece: &str, kind: TokenType) -> bool {
        of(lang, code).iter().any(|(s, k)| s == piece && *k == kind)
    }

    #[test]
    fn comments_strings_and_keywords() {
        let go = "func main() { // hi\n\ts := \"a\\\"b\" /* c\nd */ }";
        for (piece, kind) in [("func", T::Keyword), ("main", T::Function), ("// hi", T::Comment), ("\"a\\\"b\"", T::StringLiteral), ("/* c\nd */", T::Comment)] {
            assert!(has("GoLang", go, piece, kind), "{piece}");
        }
        assert!(has("ruby", "def x # y", "# y", T::Comment));
        assert!(has("lua", "--[[ a\nb ]] local", "--[[ a\nb ]]", T::Comment));
        assert!(has("kotlin", "\"\"\"a\nb\"\"\" val", "\"\"\"a\nb\"\"\"", T::StringLiteral));
        assert!(has("java", "'x\nclass", "class", T::Keyword), "an open quote ends with its line");
        assert!(has("html", "<a href=\"x\">don't</a>", "a", T::Keyword) && has("html", "<a href=\"x\">don't</a>", "\"x\"", T::StringLiteral));
        assert!(of("html", "<p>don't</p>").iter().all(|(_, k)| *k != T::StringLiteral));
        assert!(tokens("rust", "fn x()").is_none() && tokens("", "x").is_none() && tokens("brainfuck", "x").is_none());
    }

    #[test]
    fn every_byte_is_kept_in_order_for_hostile_code() {
        let pieces = ["\"", "'", "`", "\"\"\"", "\\", "/*", "*/", "<!--", "<", ">", "//", "#", "--[[", "\n", "é", "😀", " ", "a", "(", "-"];
        let mut seed = 5u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize
        };
        for n in 0..3000 {
            let code: String = (0..next() % 16).map(|_| pieces[next() % pieces.len()]).collect();
            let lang = LANGS[n % LANGS.len()].names.split(' ').next().unwrap();
            let mut at = 0;
            for (r, _) in tokens(lang, &code).unwrap() {
                assert_eq!(r.start, at, "{lang} {code:?}");
                assert!(code.get(r.clone()).is_some() && !r.is_empty(), "{lang} {code:?}");
                at = r.end;
            }
            assert_eq!(at, code.len(), "{lang} {code:?}");
        }
        let t = std::time::Instant::now();
        for lang in ["go", "html", "java"] {
            tokens(lang, &"\"\\".repeat(200_000));
            tokens(lang, &"/*<!--".repeat(100_000));
        }
        assert!(t.elapsed().as_secs() < 10);
    }

    #[test]
    fn diff_lines_are_coloured() {
        let job = diff_job("@@ x\n+a\n-b\n c", &egui::FontId::monospace(12.0), true, egui::Color32::GRAY);
        let colors: Vec<_> = job.sections.iter().map(|s| s.format.color).collect();
        assert_eq!(job.text, "@@ x\n+a\n-b\n c");
        assert!(colors[0] != colors[1] && colors[1] != colors[2] && colors[3] == egui::Color32::GRAY);
    }
}
