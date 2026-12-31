// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Message formatting: CommonMark (bold, italic, code, lists, quotes, links) plus `:emoji:` shortcodes.
//! Plain messages skip all of this and are drawn as simple text.
//!
//! Everything that decides what is "code", what is an image and where lines break is taken from the same CommonMark parser the viewer uses
//! (not from string matching), so the text we pass on is parsed the way we analysed it.

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::{collections::HashSet, ops::Range, rc::Rc};

/// What the app knows, so that `@name` and `~channel` are styled only when they are real. Names are lower case.
#[derive(Clone, Default)]
pub struct Known {
    /// (Shared, so that a copy with the names of one message costs next to nothing.)
    pub users: Rc<HashSet<String>>,
    /// My own username: a mention of me is drawn stronger.
    pub me: String,
    /// Names (not display names) of the public and private channels of this team that I am in.
    pub channels: Rc<HashSet<String>>,
    /// Server address and team URL name, to build the link a `~channel` opens (empty: channels are left alone).
    pub server: String,
    pub team: String,
    /// Channels I am not in that this one message names, by its own `props` (see `PostProps::channels`): (name, team URL name).
    pub named: Vec<(String, String)>,
}

/// Link target of an `@user` mention. It is not a web address: `take_mentions` takes it out of the frame's output, and
/// `filter_open_url` would drop it anyway.
pub const MENTION_SCHEME: &str = "ml-user:";

/// The same for a mention that notifies me (my name, `@channel`, `@all`, `@here`): it is highlighted (`mention_style`).
pub const MENTION_ME_SCHEME: &str = "ml-me:";

/// How the viewer draws a link's text (`egui_commonmark_backend::misc::LINK_STYLE`): `piece` of the link that reads `shown`. Anyone can
/// write an `ml-me:` link by hand, so only one that reads as the mention it is gets the highlight.
pub fn mention_style(destination: &str, shown: &str, piece: eframe::egui::RichText) -> eframe::egui::RichText {
    let mention = destination.strip_prefix(MENTION_ME_SCHEME).is_some_and(|name| shown.strip_prefix('@').is_some_and(|s| s.eq_ignore_ascii_case(name)));
    if !mention {
        return piece;
    }
    let piece = piece.background_color(crate::settings::pal().warn_bg);
    match crate::settings::extra().mention {
        Some(c) => piece.color(c),
        None => piece,
    }
}

/// Link target of a `#hashtag`: a click searches for it (see `take_tags`).
pub const TAG_SCHEME: &str = "ml-tag:";

/// A hashtag without its `#`, as the web app reads one: a letter, then letters, digits, `-`, `_` or `.`, ending in a letter or digit,
/// at least 3 and at most 64 characters.
/// shortcut: the server's `MinimumHashtagLength` is assumed to be its default 3; read it from the client config if one changes it.
fn is_tag(s: &str) -> bool {
    (3..=64).contains(&s.chars().count()) && s.chars().next().is_some_and(char::is_alphabetic) && s.chars().all(tag_char) && s.ends_with(char::is_alphanumeric)
}

fn tag_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_' | '.')
}

/// Longer messages (in characters) are drawn as plain text: layout of rich text is not free and every visible message is laid out each frame.
pub(crate) const MAX_RICH: usize = 8_000;

/// The same parser options the viewer uses (egui_commonmark_backend::parser_options).
pub(crate) fn opts() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_FOOTNOTES | Options::ENABLE_DEFINITION_LIST
}

/// The text of a Markdown message without its marks: "Build" of "[**Build**](https://...)".
pub fn text_of(text: &str) -> String {
    let mut out = String::new();
    for e in Parser::new_ext(text, opts()) {
        match e {
            Event::Text(t) | Event::Code(t) | Event::Html(t) | Event::InlineHtml(t) => out.push_str(&t),
            Event::SoftBreak | Event::HardBreak | Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::TableCell) => out.push(' '),
            _ => {}
        }
    }
    out
}

/// A message as plain text that keeps its lines, lists and quotes and says where each link and picture goes: "Build (https://…)".
/// Strikethrough, task boxes and definition lists stay as typed (their marks carry meaning).
pub fn readable(text: &str) -> String {
    let (mut out, mut links, mut lists, mut quote) = (String::new(), vec![], Vec::<Option<u64>>::new(), 0);
    let new_line = |out: &mut String| {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
    };
    for e in Parser::new_ext(text, Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES) {
        if matches!(e, Event::Text(_) | Event::Code(_) | Event::Html(_) | Event::InlineHtml(_) | Event::FootnoteReference(_) | Event::Start(Tag::Link { .. } | Tag::Image { .. })) && (out.is_empty() || out.ends_with('\n')) {
            out.push_str(&"> ".repeat(quote.min(8)));
        }
        match e {
            Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => links.push((out.len(), dest_url)),
            Event::End(TagEnd::Link | TagEnd::Image) => {
                if let Some((at, to)) = links.pop()
                    && out[at..] != *to
                {
                    out.push_str(&format!(" ({to})"));
                }
            }
            Event::Start(Tag::List(first)) => lists.push(first),
            Event::End(TagEnd::List(_)) => drop(lists.pop()),
            Event::Start(Tag::CodeBlock(_) | Tag::Heading { .. }) => new_line(&mut out),
            Event::Start(Tag::BlockQuote(_)) => {
                new_line(&mut out);
                quote += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => quote -= 1,
            Event::Start(Tag::FootnoteDefinition(label)) => {
                new_line(&mut out);
                out.push_str(&format!("[^{label}]: "));
            }
            Event::FootnoteReference(label) => out.push_str(&format!("[^{label}]")),
            Event::Rule => {
                new_line(&mut out);
                out.push_str("---\n");
            }
            Event::Start(Tag::Item) => {
                new_line(&mut out);
                out.push_str(&"> ".repeat(quote.min(8)));
                match lists.last_mut() {
                    Some(Some(n)) => {
                        out.push_str(&format!("{n}. "));
                        *n = n.saturating_add(1);
                    }
                    _ => out.push_str("• "),
                }
            }
            Event::Text(t) | Event::Code(t) | Event::Html(t) | Event::InlineHtml(t) => out.push_str(&t),
            Event::End(TagEnd::TableCell) => out.push(' '),
            Event::SoftBreak | Event::HardBreak | Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::TableHead | TagEnd::TableRow) if !out.ends_with('\n') => out.push('\n'),
            _ => {}
        }
    }
    out.trim_end().to_string()
}

/// The text of a prepared message on one line, in pieces: (text, where it links to, "" for none). Runs of spaces and line breaks are one space.
pub fn pieces(prepared: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    let (mut dest, mut spaced) = (String::new(), true);
    for e in Parser::new_ext(prepared, opts()) {
        let text = match e {
            Event::Start(Tag::Link { dest_url, .. }) => {
                dest = dest_url.into_string();
                continue;
            }
            Event::End(TagEnd::Link) => {
                dest.clear();
                continue;
            }
            Event::Text(t) | Event::Code(t) | Event::Html(t) | Event::InlineHtml(t) => t,
            Event::SoftBreak | Event::HardBreak | Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::TableCell) => " ".into(),
            _ => continue,
        };
        if out.last().is_none_or(|p| p.1 != dest) {
            out.push((String::new(), dest.clone()));
        }
        let Some((line, _)) = out.last_mut() else { continue };
        for c in text.chars() {
            let space = c.is_whitespace();
            if !(space && spaced) {
                line.push(if space { ' ' } else { c });
            }
            spaced = space;
        }
    }
    out.retain(|p| !p.0.is_empty());
    out
}

/// True when `text` should be drawn as a plain label: nothing in it could be markdown or an emoji shortcode, or it is too long.
pub fn is_plain(text: &str) -> bool {
    if text.chars().count() > MAX_RICH {
        return true;
    }
    if text.chars().any(|c| "*_`~[]()<>#|!:\\&@".contains(c)) {
        return false;
    }
    // list markers at the start of a line: "- ", "+ ", "1. "
    !text.lines().any(|l| {
        let t = l.trim_start();
        t.starts_with("- ") || t.starts_with("+ ") || t.split_once(". ").is_some_and(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// Byte ranges of code blocks and inline code in `text`, in order.
pub(crate) fn code_ranges(text: &str) -> Vec<Range<usize>> {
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
/// The link goes to the image's own address, not to the server's image proxy (see `unproxied`).
fn images_to_links(text: &str, server: &str) -> String {
    let mut current = text.to_string();
    for _ in 0..4 {
        let mut edits: Vec<(Range<usize>, String)> = vec![];
        let mut events = Parser::new_ext(&current, opts()).into_offset_iter();
        while let Some((ev, r)) = events.next() {
            let Event::Start(Tag::Image { dest_url, .. }) = ev else { continue };
            if edits.last().is_some_and(|(p, _)| r.start < p.end) {
                continue; // nested inside one already rewritten
            }
            let src = &current[r.clone()];
            let lead = if current[..r.start].ends_with('!') { " " } else { "" }; // "!" + "[a](u)" would be an image again
            if let Some(Some(to)) = unproxied(&dest_url, server) {
                let mut alt = String::new();
                let inside = events.by_ref().take_while(|(_, e)| e.end < r.end); // (its own end event spans all of it)
                inside.for_each(|(ev, _)| match ev {
                    Event::Text(t) | Event::Code(t) => alt.push_str(&t),
                    Event::SoftBreak | Event::HardBreak => alt.push(' '),
                    _ => {}
                });
                let alt = if alt.trim().is_empty() { "image".into() } else { escaped(alt.trim()).replace('<', "\\<").replace('&', "\\&") };
                let to = to.replace('\\', "%5C").replace('(', "%28").replace(')', "%29").replace('&', "&amp;");
                edits.push((r, format!("{lead}[{alt}]({to})")));
                continue;
            }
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

/// The original address in an image proxy address (`…/api/v4/image?url=…`), which a server with an image proxy writes in place of every
/// image's own (`Some(None)`: it is no web address). None for any other address, one of the same shape on another site included.
/// shortcut: a server that calls itself by another address than the one I use is not recognised; ask it for its `SiteURL` if that is met
fn unproxied(dest: &str, server: &str) -> Option<Option<String>> {
    let (u, s) = (url::Url::parse(dest).ok()?, url::Url::parse(server).ok()?);
    if u.origin() != s.origin() || u.path().strip_prefix(s.path().trim_end_matches('/')) != Some("/api/v4/image") {
        return None;
    }
    let (_, original) = u.query_pairs().find(|(k, _)| k == "url")?;
    Some(crate::embeds::web(&original))
}

/// Most pictures offered under one message.
const MAX_IMAGES: usize = 5;

/// The web addresses of the images written in a message, for the click-to-load pictures under it (the text itself only gets links, see
/// `images_to_links`), never the server's image proxy address (see `unproxied`).
pub fn image_urls(text: &str, server: &str) -> Vec<String> {
    let mut found: Vec<String> = vec![];
    let text = crate::text::clean(text);
    if !text.contains('!') || text.chars().count() > MAX_RICH || too_complex(&text) {
        return found;
    }
    for ev in Parser::new_ext(&text, opts()) {
        let Event::Start(Tag::Image { dest_url, .. }) = ev else { continue };
        if let Some(u) = unproxied(&dest_url, server).unwrap_or_else(|| crate::embeds::web(&dest_url))
            && !found.contains(&u)
        {
            found.push(u);
            if found.len() == MAX_IMAGES {
                break;
            }
        }
    }
    found
}

/// Replace `:name:` with the emoji outside code. Unknown names are left as typed.
fn emoji_outside_code(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    for r in code_ranges(text) {
        if r.start < pos {
            continue;
        }
        out.push_str(&emoji_in(&text[pos..r.start], out.chars().next_back(), standard));
        out.push_str(&text[r.clone()]);
        pos = r.end;
    }
    out.push_str(&emoji_in(&text[pos..], out.chars().next_back(), standard));
    out
}

/// `:name:`s of the server's own emoji (those `exists` says are) in a `prepare`d message that may be drawn as pictures: not in code,
/// links, HTML or reference definitions. At most `MAX_PICTURES`; none at all when putting pictures there would change anything but
/// pictures (see `pictured`).
pub fn emoji_spots(prepared: &str, exists: impl Fn(&str) -> bool) -> Vec<(Range<usize>, String)> {
    // shortcut: at most this many pictures in one message (the rest stay `:name:`), so one message cannot ask for thousands
    const MAX_PICTURES: usize = 64;
    let mut spots = vec![];
    if !prepared.contains(':') {
        return spots;
    }
    let skip = protected(prepared);
    let mut pos = 0;
    for r in skip.iter().cloned().chain(std::iter::once(prepared.len()..prepared.len())) {
        if r.start > pos {
            let prev = prepared[..pos].chars().next_back();
            emoji_in(&prepared[pos..r.start], prev, |at, name| {
                let at = pos + at.start..pos + at.end;
                if !exists(name) || prepared[..at.start].ends_with('\\') {
                    return None;
                }
                if spots.len() < MAX_PICTURES {
                    spots.push((at, name.to_string()));
                }
                Some("\u{fffc}".into())
            });
        }
        pos = pos.max(r.end);
    }
    if spots.is_empty() {
        return spots;
    }
    let all = pictured(prepared, &spots, |_| Some("ml-emoji://0".into()));
    let (links, images) = targets(&all);
    if links != targets(prepared).0 || images.len() != spots.len() || images.iter().any(|i| i != "ml-emoji://0") {
        spots.clear();
    }
    spots
}

/// `prepared` with a picture in place of each spot for which `uri` has one (`![:name:](uri)`). A name that starts with `$` is a formula
/// (`latex::prepare`; no emoji name does): its alt text is the source as typed.
pub fn pictured(prepared: &str, spots: &[(Range<usize>, String)], mut uri: impl FnMut(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(prepared.len() + spots.len() * 48);
    let mut pos = 0;
    for (r, name) in spots {
        if let Some(u) = uri(name) {
            out.push_str(&prepared[pos..r.start]);
            // the name is escaped: `_` in it must stay what was typed (it is the hover text)
            let alt = if name.starts_with('$') { crate::latex::escaped(name) } else { escaped(&format!(":{name}:")) };
            out.push_str(&format!("![{alt}]({u})"));
            pos = r.end;
        }
    }
    out.push_str(&prepared[pos..]);
    out
}

/// Destinations of the links and of the images of `text`, in order.
fn targets(text: &str) -> (Vec<String>, Vec<String>) {
    let (mut links, mut images) = (vec![], vec![]);
    for ev in Parser::new_ext(text, opts()) {
        match ev {
            Event::Start(Tag::Link { dest_url, .. }) => links.push(dest_url.into_string()),
            Event::Start(Tag::Image { dest_url, .. }) => images.push(dest_url.into_string()),
            _ => {}
        }
    }
    (links, images)
}

/// `prev` is the character just before `s` in the message. An opening colon right after a letter, digit or one of `/.(<:@#=?&%_-+`
/// is part of something else (a URL, `10:30:45`, `a:b:`), so it is not an emoji.
fn emoji_in(s: &str, prev: Option<char>, mut found: impl FnMut(Range<usize>, &str) -> Option<String>) -> String {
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
            .and_then(|end| {
                let at = s.len() - rest.len() + start;
                found(at..at + end + 2, &after[..end]).map(|e| (e, end))
            });
        match emoji {
            Some((e, end)) => {
                out.push_str(&e);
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

/// The built-in emoji of a name, for `emoji_in`.
fn standard(_: Range<usize>, name: &str) -> Option<String> {
    crate::emoji::lookup(name).map(|e| e.glyph.clone())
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
pub fn prepare(text: &str, known: &Known) -> String {
    let text = crate::text::clean(text).replace("\r\n", "\n").replace('\r', "\n");
    if too_complex(&text) {
        return as_code_block(&text);
    }
    // Names are rewritten before the image pass, which is LAST on purpose: any later change to the text (an emoji replacing `:name:`, a
    // mention becoming a link: `!@bob` would become the image `![@bob](..)`) could change how it parses and bring an image back
    // (`[ref]:pizza:![a](u)` is a reference definition until the emoji breaks it).
    images_to_links(&styled_names(&emoji_outside_code(&hard_breaks(&text)), known), &known.server)
}

/// True where `pos` is just after the start of the text, whitespace, or an opening `(`, `"`, `'`, `*`, `_`: a name stands alone there
/// (not in `medium.com/@user`, an address, `a@b`, or `x~y`).
fn starts_word(text: &str, pos: usize) -> bool {
    text[..pos].chars().next_back().is_none_or(|c| c.is_whitespace() || matches!(c, '(' | '"' | '\'' | '*' | '_'))
}

/// Characters of a username after the `@` (the server allows letters, digits, `.`, `-`, `_`).
fn user_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')
}

/// Escape what could mean something inside link text.
fn escaped(s: &str) -> String {
    s.chars().flat_map(|c| if matches!(c, '_' | '*' | '~' | '`' | '[' | ']' | '\\') { vec!['\\', c] } else { vec![c] }).collect()
}

/// Rewrite `@user` (a user I know, or `@channel` `@all` `@here`) and `~channel` (one I am in, or that the server names with the message) as
/// links, so they are drawn highlighted.
/// A mention of me is bold, and it and `@channel` `@all` `@here` are highlighted. Only text is touched: code, links, images, HTML and reference definitions are left exactly as they are
/// (found with the parser, as for emoji). A click on a user opens their card and on a channel opens it (see `take_mentions`, `permalink`).
fn styled_names(text: &str, k: &Known) -> String {
    if !text.contains('#') && (!text.contains(['@', '~']) || (k.users.is_empty() && k.channels.is_empty() && k.named.is_empty())) {
        return text.to_string();
    }
    let skip = protected(text);
    let mut out = String::with_capacity(text.len() + 32);
    let mut pos = 0; // everything before it is in `out`
    let mut s = skip.iter().peekable();
    let mut i = 0;
    let mut chunk = (0, usize::MAX); // the last `address_chunk` asked for
    while i < text.len() {
        while s.peek().is_some_and(|r| r.end <= i) {
            s.next();
        }
        if let Some(r) = s.peek().filter(|r| r.start <= i) {
            i = r.end.max(i + 1); // protected: step over all of it
            while i < text.len() && !text.is_char_boundary(i) {
                i += 1;
            }
            continue;
        }
        let c = text[i..].chars().next().unwrap_or(' ');
        let marker = matches!(c, '@' | '~' | '#');
        if marker && i >= chunk.0 {
            chunk = address_chunk(text, i);
        }
        // nothing is a tag or a name inside a bare address (`https://x.example/(#part)`, `www.x.example/_@bob`)
        let link = if marker && i < chunk.1 && starts_word(text, i) { name_link(text, i, c, k) } else { None };
        match link {
            Some((len, replacement)) => {
                out.push_str(&text[pos..i]);
                out.push_str(&replacement);
                i += len;
                pos = i;
            }
            None => i += c.len_utf8(),
        }
    }
    out.push_str(&text[pos..]);
    out
}

/// The ranges of `text` nothing may be rewritten in (code, links, images, HTML, reference definitions), sorted by start.
pub(crate) fn protected(text: &str) -> Vec<Range<usize>> {
    let mut skip: Vec<Range<usize>> = Parser::new_ext(text, opts())
        .into_offset_iter()
        .filter_map(|(ev, r)| {
            matches!(ev, Event::Start(Tag::CodeBlock(_) | Tag::Link { .. } | Tag::Image { .. } | Tag::HtmlBlock) | Event::Code(_) | Event::Html(_) | Event::InlineHtml(_) | Event::FootnoteReference(_)).then_some(r)
        })
        .collect();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let t = line.trim_start();
        if t.starts_with('[') && t.contains("]:") {
            skip.push(at..at + line.len()); // `[ref]: https://x.example/@name` is a definition, which the parser reports as nothing
        }
        at += line.len();
    }
    skip.sort_by_key(|r| r.start);
    skip
}

/// The whitespace-free chunk around `i`: where it ends, and from which byte on it is inside a bare address (just after the first `://`
/// or `www.`; `usize::MAX`: never). Looked up once per chunk, so many `#` in one long word stay cheap.
pub(crate) fn address_chunk(text: &str, i: usize) -> (usize, usize) {
    #[cfg(test)]
    CHUNKS_READ.with(|n| n.set(n.get() + 1));
    let start = i - text[..i].rsplit(char::is_whitespace).next().map_or(0, str::len);
    let end = text[i..].find(char::is_whitespace).map_or(text.len(), |n| i + n);
    let lower = text[start..end].to_ascii_lowercase();
    let from = ["://", "www."].iter().filter_map(|m| lower.find(m).map(|p| start + p + m.len())).min();
    (end, from.unwrap_or(usize::MAX))
}

#[cfg(test)]
thread_local!(static CHUNKS_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

/// If a mention or channel name starts at `i` (the `@` or `~`), the length of what to replace and the link that replaces it.
fn name_link(text: &str, i: usize, marker: char, k: &Known) -> Option<(usize, String)> {
    let rest = &text[i + 1..];
    if marker == '#' {
        let word = &rest[..rest.find(|c| !tag_char(c)).unwrap_or(rest.len())];
        let tag = word.trim_end_matches(['.', '-', '_']);
        return is_tag(tag).then(|| (tag.len() + 1, format!("[{}]({TAG_SCHEME}{tag})", escaped(&format!("#{tag}")))));
    }
    if marker == '@' {
        let mut name = &rest[..rest.find(|c| !user_char(c)).unwrap_or(rest.len())];
        loop {
            let lower = if name.len() <= 64 { name.to_ascii_lowercase() } else { String::new() }; // 64: the longest username; lowercasing every trim was quadratic
            if matches!(lower.as_str(), "channel" | "all" | "here") || k.users.contains(&lower) {
                let strong = lower == k.me;
                let scheme = if strong || matches!(lower.as_str(), "channel" | "all" | "here") { MENTION_ME_SCHEME } else { MENTION_SCHEME };
                let shown = escaped(&format!("@{name}"));
                let shown = if strong { format!("**{shown}**") } else { shown };
                return Some((name.len() + 1, format!("[{shown}]({scheme}{lower})")));
            }
            // "@tj." ends a sentence and "@tj-" is not a name either: try without the trailing punctuation
            match name.strip_suffix(['.', '-', '_']) {
                Some(shorter) if !shorter.is_empty() => name = shorter,
                _ => return None,
            }
        }
    }
    let name = &rest[..rest.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))).unwrap_or(rest.len())];
    let lower = name.to_ascii_lowercase();
    if name.is_empty() || rest[name.len()..].starts_with('~') {
        return None; // `~word~` (struck through)
    }
    let team = if k.channels.contains(&lower) { &k.team } else { &k.named.iter().find(|(n, _)| *n == lower)?.1 };
    let url = crate::permalink::channel_link(&k.server, team, &lower)?;
    Some((name.len() + 1, format!("[{}]({url})", escaped(&format!("~{name}")))))
}

/// Links whose visible text looks like a web address that is not where the link goes: `(destination, text shown)`. Looks at the text as
/// the viewer will see it (call it on `prepare`'s output). Opening such a link asks first (see `main`).
pub fn disguised_links(prepared: &str) -> Vec<(String, String)> {
    let mut found = vec![];
    let mut open: Option<(String, String)> = None;
    for ev in Parser::new_ext(prepared, opts()) {
        match ev {
            Event::Start(Tag::Link { dest_url, .. }) => open = Some((dest_url.to_string(), String::new())),
            Event::Text(t) | Event::Code(t) => {
                if let Some((_, shown)) = open.as_mut() {
                    shown.push_str(&t);
                }
            }
            Event::End(TagEnd::Link) => {
                if let Some((dest, shown)) = open.take().filter(|(d, s)| disguises(s, d)) {
                    found.push((dest, shown.trim().to_string()));
                }
            }
            _ => {}
        }
    }
    found
}

/// Top-level domains that people really write in link texts, and file extensions that are never taken for one (`.sh`, `.rs`, `.md`...).
const COMMON_TLDS: &[&str] = &[
    "com", "net", "org", "io", "co", "app", "dev", "edu", "gov", "info", "biz", "us", "uk", "de", "fr", "nl", "ru", "cn", "jp", "ch", "se", "no", "it", "es", "eu", "me", "tv", "xyz", "online", "site", "cloud", "ai", "ca", "au", "br", "in", "pl", "be", "at", "dk", "fi", "ie", "pt", "gr", "cz", "kr", "nz", "za", "mx", "ar", "tech", "store", "shop", "blog", "page", "link", "live", "news", "top", "club", "pro", "mobi", "name", "ly", "gg", "fm", "cc", "to",
];
const FILE_EXTENSIONS: &[&str] = &[
    "md", "rs", "py", "js", "ts", "sh", "txt", "rb", "go", "c", "h", "toml", "json", "yml", "yaml", "html", "css", "cpp", "java", "php", "so", "exe", "zip", "pl", "in", "cc", "to", "mp3", "mp4", "pdf", "png", "jpg", "gif", "log", "csv", "xml", "ini", "cfg", "lock", "mod", "sum", "bat", "ps1", "lua", "swift", "kt", "cs", "hs", "ml", "r", "m", "tar", "gz",
];

/// The host a visible link text names, when the text looks like an address: no spaces, a dotted host name with a letters-only ending
/// (`google.com`, `www.example.org/page`, `https://x.example`) or an IP address.
fn named_host(shown: &str) -> Option<String> {
    let mut t = shown.trim();
    if t.is_empty() || t.len() > 300 {
        return None;
    }
    // "https://paypal.com now": a first word that carries a scheme is the address the reader sees; other text with spaces is a sentence
    if let Some((first, _)) = t.split_once(char::is_whitespace) {
        if !first.contains("://") {
            return None;
        }
        t = first;
    }
    let defanged = t.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("hxxp")).then(|| format!("http{}", &t[4..])); // "hxxps://bank.com" is how people write a link they mean to be read
    let t = defanged.as_deref().unwrap_or(t);
    let u = url::Url::parse(&if t.contains("://") { t.to_string() } else { format!("https://{t}") }).ok()?;
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    match u.host()? {
        url::Host::Domain(d) => {
            let d = d.trim_end_matches('.');
            let tld = d.rsplit_once('.')?.1.to_ascii_lowercase();
            // `main.rs`, `README.md`, `index.js` are file names: a text counts as an address when it says so (a scheme, `www.`, a path after
            // a dotted host) or ends in a common real top-level domain that is not also a file extension
            let says_so = t.contains("://") || t.to_ascii_lowercase().starts_with("www.") || t.split_once('/').is_some_and(|(h, _)| h.contains('.'));
            let looks_real = COMMON_TLDS.contains(&tld.as_str()) && !FILE_EXTENSIONS.contains(&tld.as_str());
            ((says_so || looks_real) && !tld.bytes().all(|b| b.is_ascii_digit())).then(|| d.trim_start_matches("www.").to_string())
        }
        // "1.5" and "0x7f.1" are numbers to the URL parser (old-style IPv4), not addresses someone would write: only the dotted form counts
        url::Host::Ipv4(ip) => t.split("://").last().is_some_and(|b| b.starts_with(&ip.to_string())).then(|| ip.to_string()),
        h => t.split("://").last().is_some_and(|b| b.starts_with('[')).then(|| h.to_string()),
    }
}

/// Does a link show an address (`shown`) that is a different site from where it goes (`dest`)?
pub fn disguises(shown: &str, dest: &str) -> bool {
    let Ok(to) = url::Url::parse(dest) else { return false };
    if !matches!(to.scheme(), "http" | "https") {
        return false;
    }
    let shown = &*crate::text::clean_name(shown); // (a direction mark in it would keep the address from being read as one)
    shows_login(shown) || imitates(shown) || named_host(shown).is_some_and(|named| to.host_str().is_some_and(|h| h.trim_end_matches('.').trim_start_matches("www.") != named))
}

/// Is the address shown written with letters that only look like the usual ones (`pаypal.com` with a Cyrillic `а`)? Then it is asked about
/// also when the link goes exactly there: to `xn--pypal-4ve.com`, which nobody would take for the bank.
pub fn imitates(shown: &str) -> bool {
    let word = shown.split_whitespace().next().unwrap_or("");
    let host = word.split_once("://").map_or(word, |(_, rest)| rest).split(['/', '?', '#', ':']).next().unwrap_or("");
    named_host(shown).is_some() && crate::text::lookalike_host(host)
}

/// Does the shown address carry a login (`https://paypal.com@evil.example`, also `%40` or a full-width `＠` for the `@`)? Only the part
/// between `://` and the first `/`, `?` or `#` counts (`https://github.com/a@b` is a path). The URL parser takes what follows the `@` as
/// the host, so the host comparison alone would call it honest; and an odd spelling may not parse at all.
fn shows_login(shown: &str) -> bool {
    let t = shown.split_whitespace().next().unwrap_or(""); // (no scheme: `me.name@example.com` is an e-mail address, not a login)
    let Some((_, rest)) = t.split_once("://") else { return false };
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase();
    auth.contains(['@', '＠', '﹫']) || auth.contains("%40")
}

/// Take every request to open an `@user` link out of the frame's output and return the usernames (one click, one name).
pub fn take_mentions(ctx: &eframe::egui::Context) -> Vec<String> {
    let mut found = take_scheme(ctx, MENTION_SCHEME);
    found.extend(take_scheme(ctx, MENTION_ME_SCHEME));
    found.truncate(1);
    found
}

/// The same for `#hashtag` links. A message can write such a link by hand, so what is not a plain tag is dropped.
pub fn take_tags(ctx: &eframe::egui::Context) -> Vec<String> {
    let mut found = take_scheme(ctx, TAG_SCHEME);
    found.retain(|t| is_tag(t));
    found.truncate(1);
    found
}

fn take_scheme(ctx: &eframe::egui::Context, scheme: &str) -> Vec<String> {
    let mut found = vec![];
    ctx.output_mut(|o| {
        o.commands.retain(|c| match c {
            eframe::egui::OutputCommand::OpenUrl(u) if u.url.starts_with(scheme) => {
                found.push(u.url[scheme.len()..].to_string());
                false
            }
            _ => true,
        })
    });
    found
}

/// Take out of the frame's output the first request to open a link in `watched` (destination -> text it shows). The caller asks the
/// user, and on yes opens it again with `skip` set to it, so the question is not asked twice.
pub fn take_disguised(ctx: &eframe::egui::Context, watched: &std::collections::HashMap<String, String>, skip: Option<&str>) -> Option<(String, String)> {
    let mut found = None;
    ctx.output_mut(|o| {
        o.commands.retain(|c| match c {
            eframe::egui::OutputCommand::OpenUrl(u) if skip != Some(u.url.as_str()) && found.is_none() && watched.contains_key(&u.url) => {
                found = Some((watched[&u.url].clone(), u.url.clone()));
                false
            }
            _ => true,
        })
    });
    found
}

/// Only web links may be opened from a message. Anything else (file:, javascript:, custom app schemes, mailto: handlers that launch programs)
/// is refused, and so are addresses with an embedded login (`https://trusted.com@evil.example`) which are a common disguise.
pub fn safe_url(url: &str) -> bool {
    match url::Url::parse(url) {
        Ok(u) => matches!(u.scheme(), "http" | "https") && u.host_str().is_some() && u.username().is_empty() && u.password().is_none(),
        Err(_) => false,
    }
}

/// The address as the opener should get it: the parsed, normalised form (tabs, newlines and control characters the parser drops are gone,
/// so the opener sees exactly what `safe_url` checked), or None for anything that is not a safe web link.
pub fn opener_url(url: &str) -> Option<String> {
    safe_url(url).then(|| url::Url::parse(url).ok().map(String::from))?
}

/// Drop any "open this URL" request that is not a safe web link, and hand the others on in their normalised form. Call once per frame after drawing messages.
pub fn filter_open_url(ctx: &eframe::egui::Context) {
    ctx.output_mut(|o| {
        o.commands.retain_mut(|c| match c {
            eframe::egui::OutputCommand::OpenUrl(u) => match opener_url(&u.url) {
                Some(n) => {
                    u.url = n;
                    true
                }
                None => false,
            },
            _ => true,
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prep(text: &str) -> String {
        prepare(text, &Known::default())
    }

    fn has_image(text: &str) -> bool {
        Parser::new_ext(text, opts()).any(|e| matches!(e, Event::Start(Tag::Image { .. })))
    }

    #[test]
    fn the_opener_gets_the_normalised_address() {
        assert_eq!(opener_url("https://example.com/a b").as_deref(), Some("https://example.com/a%20b"));
        assert_eq!(opener_url("ht\ttps://exa\nmple.com/\tx").as_deref(), Some("https://example.com/x"));
        assert_eq!(opener_url("\u{1}\u{2} https://example.com").as_deref(), Some("https://example.com/"));
        assert_eq!(opener_url("HTTPS://EXAMPLE.com").as_deref(), Some("https://example.com/"));
        assert_eq!(opener_url("javascript:alert(1)"), None);
        assert_eq!(opener_url("https://a@evil.example/"), None);
    }

    #[test]
    fn a_header_is_reduced_to_its_text() {
        assert_eq!(text_of("Status: [**Build** ok](https://ci.example/a_b) | `v1.2`\n- one\n- two").split_whitespace().collect::<Vec<_>>().join(" "), "Status: Build ok | v1.2 one two");
        assert_eq!(text_of("a_b <b> 5 < 6 https://x.example/a_b").trim(), "a_b <b> 5 < 6 https://x.example/a_b", "nothing typed is lost");
    }

    #[test]
    fn readable_text_drops_the_marks_and_never_a_destination() {
        assert_eq!(readable("**Open** a [ticket](https://t.example/new)\nnow\n\n3. one\n4. `two`\n\n![logo](https://i.example/a.png)"), "Open a ticket (https://t.example/new)\nnow\n3. one\n4. two\nlogo (https://i.example/a.png)");
        assert_eq!(readable("see https://x.example/a_b and <https://y.example/>"), "see https://x.example/a_b and https://y.example/", "an address is not said twice");
        assert_eq!(readable("[https://good.example](https://evil.example)"), "https://good.example (https://evil.example)");
    }

    #[test]
    fn readable_text_keeps_what_would_change_the_meaning() {
        for typed in ["Status\n: approved", "~~not~~ approved", "[x] done [ ] open", "Signed[^1]\n[^1]: not by me", "> I approve\n> [this](https://a.example)", "> - one", "a\n---\nb"] {
            let want = match typed {
                "> I approve\n> [this](https://a.example)" => "> I approve\n> this (https://a.example)",
                "> - one" => "> • one",
                "a\n---\nb" => "a\nb", // a heading, not a rule
                t => t,
            };
            assert_eq!(readable(typed), want, "{typed:?}");
        }
        assert_eq!(readable("- [x] ship\n- [ ] tell"), "• [x] ship\n• [ ] tell");
        assert_eq!(readable("a\n\n***\n\nb"), "a\n---\nb");
    }

    #[test]
    fn plain_text_skips_markdown() {
        assert!(is_plain("just a normal message, with punctuation. Really?"));
        assert!(!is_plain("some *bold* text"));
        assert!(!is_plain("see https://example.com"));
        assert!(!is_plain("lunch :pizza:"));
        assert!(!is_plain("hi @tj")); // a name may need highlighting
        assert!(!is_plain("todo:\n- one\n- two"));
        assert!(!is_plain("steps\n1. first"));
        assert!(is_plain(&"x".repeat(MAX_RICH + 1)) && is_plain(&format!("*{}*", "x".repeat(MAX_RICH)))); // too long for rich layout
    }

    #[test]
    fn emoji_shortcodes_are_replaced_outside_code_and_urls_only() {
        assert_eq!(prep("hi :smile: there"), "hi 😄 there");
        assert_eq!(prep(":+1:"), "👍");
        assert_eq!(prep("`:smile:` stays"), "`:smile:` stays");
        assert_eq!(prep("``:smile:`` stays"), "``:smile:`` stays");
        assert_eq!(prep("```\n:smile:\n```"), "```\n:smile:\n```");
        assert_eq!(prep("time 10:30:45 ok :notanemoji: :"), "time 10:30:45 ok :notanemoji: :");
        assert_eq!(prep("[x](https://a.example/:tada:) and <https://b.example/:tada:>"), "[x](https://a.example/:tada:) and <https://b.example/:tada:>");
        assert_eq!(prep("(:tada:)"), "(:tada:)"); // right after "(" is treated as a link target, so left as typed
        assert_eq!(prep("(see :tada:)"), "(see 🎉)");
    }

    #[test]
    fn server_emoji_become_pictures_only_in_plain_text() {
        let shown = |t: &str| {
            let p = prep(t);
            let spots = emoji_spots(&p, |n| n == "party_parrot" || n == "zz");
            pictured(&p, &spots, |n| Some(format!("ml-emoji://{n}")))
        };
        assert_eq!(shown("hi :party_parrot:!"), "hi ![:party\\_parrot:](ml-emoji://party_parrot)!");
        assert_eq!(shown(":zz::zz:").matches("ml-emoji").count(), 2);
        assert_eq!(shown("**:zz:** and *:zz:*").matches("ml-emoji").count(), 2);
        for t in ["`:zz:`", "```\n:zz:\n```", "[:zz:](https://x.example)", "<https://x.example/:zz:>", "x:zz: 10:zz:", "\\:zz:", ":nope:", "[r]: https://x.example/ \":zz:\""] {
            assert_eq!(shown(t), prep(t), "{t:?}");
        }
        // only the ones that are ready are replaced
        let p = prep(":zz: :party_parrot:");
        let spots = emoji_spots(&p, |_| true);
        assert_eq!(pictured(&p, &spots, |n| (n == "zz").then(|| "ml-emoji://1".into())), "![:zz:](ml-emoji://1) :party_parrot:");
        assert_eq!(emoji_spots(&":zz: ".repeat(500), |_| true).len(), 64);
    }

    #[test]
    fn pictures_never_add_links_or_foreign_images() {
        let pieces = [":zz:", "!", "[", "]", "(https://x.example/a.png)", "[r]", ":", " ", "\n", "`", "*", "_", "\\", "<", ">", "\"", "[r]: u", "![a](https://x.example/a.png)", "|", "- "];
        let mut seed = 11u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize
        };
        let mut replaced = 0;
        for _ in 0..20000 {
            let t: String = (0..(next() % 10 + 1)).map(|_| pieces[next() % pieces.len()]).collect();
            let p = prep(&t);
            let spots = emoji_spots(&p, |n| n == "zz");
            // any subset may be ready
            let mut i = 0;
            let out = pictured(&p, &spots, |_| {
                i += 1;
                (next() % 3 != 0).then(|| format!("ml-emoji://{i}"))
            });
            let (links, images) = targets(&out);
            replaced += images.len();
            assert!(images.iter().all(|u| u.starts_with("ml-emoji://")), "{t:?} -> {out:?}");
            assert_eq!(links, targets(&p).0, "{t:?} -> {out:?}");
        }
        assert!(replaced > 1000, "{replaced}");
    }

    #[test]
    fn newlines_become_hard_breaks_but_code_is_untouched() {
        assert_eq!(prep("a\nb"), "a  \nb");
        assert_eq!(prep("a\r\nb"), "a  \nb"); // CRLF
        assert_eq!(prep("a\n\nb"), "a\n\nb");
        assert_eq!(prep("```\nx\ny\n```"), "```\nx\ny\n```");
        assert_eq!(prep("before\n```\nx\n```\nafter"), "before\n```\nx\n```\nafter");
        assert_eq!(prep("    code1\n    code2"), "    code1\n    code2"); // indented code
    }

    #[test]
    fn no_message_can_contain_an_image_after_prep() {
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
            let out = prep(a);
            assert!(!has_image(&out), "image survived: {a:?} -> {out:?}");
        }
    }

    #[test]
    fn emoji_replacement_cannot_bring_an_image_back() {
        let out = prep("[ref]:pizza:![cat](https://x.example/cat.png)+");
        assert!(!has_image(&out), "{out:?}");
        assert!(out.contains('🍕')); // the emoji still happened, and the image is a link
    }

    #[test]
    fn image_addresses_are_found_for_click_to_load() {
        assert_eq!(image_urls("![a](https://x.example/a.png) [![b](https://y.example/b.png)](https://y.example)", "https://chat.example.com/sub"), ["https://x.example/a.png", "https://y.example/b.png"]);
        assert_eq!(image_urls("![r][i]\n\n[i]: https://x.example/r.png", "https://chat.example.com/sub"), ["https://x.example/r.png"]);
        // as a server with an image proxy rewrites it
        assert_eq!(image_urls("![a](https://chat.example.com/sub/api/v4/image?url=https%3A%2F%2Fx.example%2Fa.png%3Fs%3D1)", "https://chat.example.com/sub"), ["https://x.example/a.png?s=1"]);
        for t in ["`![a](https://x.example/a.png)`", "```\n![a](https://x.example/a.png)\n```", "[a](https://x.example/a.png)", "![a](file:///etc/passwd)", "![a](data:image/png;base64,AA==)", "![a](/api/v4/files/x)", "![a](https://u@x.example/a.png)", "![a](https://chat.example.com/sub/api/v4/image?url=file%3A%2F%2F%2Fx)"] {
            assert!(image_urls(t, "https://chat.example.com/sub").is_empty(), "{t:?}");
        }
        let many: String = (0..20).map(|i| format!("![a](https://x.example/{i}.png) ![a](https://x.example/{i}.png)")).collect();
        assert_eq!(image_urls(&many, "").len(), MAX_IMAGES);
    }

    #[test]
    fn an_image_link_goes_to_the_image_and_not_to_the_servers_proxy() {
        let prep = |t: &str| prepare(t, &Known { server: "https://chat.example.com/sub/".into(), ..Default::default() });
        let links = |t: &str| targets(&prep(t)).0;
        // the same shape on another site, or elsewhere on this one, is a link like any other
        for u in ["https://evil.example/sub/api/v4/image?url=https%3A%2F%2Fx.example%2F", "https://chat.example.com/x/sub/api/v4/image?url=https%3A%2F%2Fx.example%2F", "http://chat.example.com/sub/api/v4/image?url=https%3A%2F%2Fx.example%2F"] {
            assert_eq!(links(&format!("![a]({u})")), [u]);
        }
        let proxied = |u: &str| format!("https://chat.example.com/sub/api/v4/image?url={}", url::form_urlencoded::byte_serialize(u.as_bytes()).collect::<String>());
        for u in ["https://x.example/a.png", "https://x.example/a.png?s=1&lt=2&amp;b=3", "https://x.example/a_b_c*d*.png"] {
            let m = proxied(u);
            assert_eq!(links(&format!("see ![a cat]({m} \"title\") there")), [u]);
            assert_eq!(links(&format!("![a cat][r]\n\n[r]: {m}")), [u], "by reference");
        }
        assert_eq!(links(&format!("![a]({})", proxied("https://x.example/a(1)\\b).png?q=\\)"))), ["https://x.example/a%281%29/b%29.png?q=%5C%29"], "cannot end the link early");
        let odd = prep(&format!("![<b>x</b> `c` [y] ![in]({m}) z]({m}) ![]({m})", m = proxied("https://x.example/a.png")));
        assert!(!has_image(&odd) && targets(&odd).0.len() == 2 && odd.ends_with("[image](https://x.example/a.png)"), "{odd}");
        assert!(!odd.contains("api/v4/image"), "{odd}");
        // the words are checked against the real site, and what is no web address stays as it came
        assert_eq!(disguised_links(&prep(&format!("![https://bank.com]({})", proxied("https://evil.example/a.png")))).len(), 1);
        assert!(links(&format!("![a]({})", proxied("javascript:alert(1)")))[0].starts_with("https://chat.example.com/"));
    }

    #[test]
    fn images_become_visible_links_and_code_is_left_alone() {
        assert_eq!(prep("look ![cat](https://x.example/cat.png) here"), "look [cat](https://x.example/cat.png) here");
        assert_eq!(prep("![](https://x.example/a.png)"), "[image](https://x.example/a.png)");
        assert_eq!(prep("```\n![a](b)\n```"), "```\n![a](b)\n```");
        assert_eq!(prep("`![a](b)`"), "`![a](b)`");
    }

    fn quick(f: impl FnOnce() -> String) -> String {
        let t = std::time::Instant::now();
        let out = f();
        // a quadratic blow-up takes minutes; 10 s leaves room for a loaded CI runner (Windows once took 2.2 s)
        assert!(t.elapsed().as_secs_f32() < 10.0, "too slow: {:?}", t.elapsed());
        out
    }

    #[test]
    fn supported_constructs_pass_through_unchanged() {
        for s in ["# Title", "~~gone~~ **b** *i*", "- [ ] a\n- [x] b", "> quote", "1. a\n2. b", "---", "<https://a.example>", "```rust\nfn main() {}\n```"] {
            assert!(!too_complex(s), "{s}");
        }
        let table = "| a | b |\n|---|---|\n| 1 | 2 |";
        // the hard-break spaces added to each row must not stop it being a table
        assert!(Parser::new_ext(&prep(table), opts()).any(|e| matches!(e, Event::Start(Tag::Table(_)))));
        assert!(Parser::new_ext(&prep("- [ ] a\n- [x] b"), opts()).any(|e| matches!(e, Event::TaskListMarker(true))));
        assert_eq!(prep("- [ ] a\n- [x] b"), "- [ ] a  \n- [x] b"); // task markers survive (hard break after the first line)
        assert_eq!(prep("```rust\nfn main() {}\n```"), "```rust\nfn main() {}\n```");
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
        assert!(!prep(&list(6)).starts_with("```"));
        assert!(prep(&list(13)).starts_with("```"));
    }

    #[test]
    fn trailing_backslash_is_not_given_spaces() {
        assert_eq!(prep("a\\\nb"), "a\\\nb");
        assert_eq!(prep("a\\\\\nb"), "a\\\\  \nb"); // escaped backslash: a normal line, gets the break
    }

    #[test]
    fn hostile_nesting_and_tables_become_a_code_block() {
        let quotes = format!("{} deep", ">".repeat(5000));
        let nested = (0..200).map(|i| format!("{}- x", "  ".repeat(i))).collect::<Vec<_>>().join("\n");
        let wide = format!("{}\n{}\n{}", "|a".repeat(2000) + "|", "|-".repeat(2000) + "|", "|b".repeat(2000) + "|");
        let big = format!("|a|b|\n|-|-|\n{}", "|1|2|\n".repeat(2000));
        for a in [quotes, nested, wide, big] {
            let out = quick(|| prep(&a));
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
            let out = quick(|| prep(a));
            assert!(!has_image(&out));
        }
        // messages that reach the viewer are at most MAX_RICH characters, so also try a few at that size with the stricter whole-pipeline check
        for a in ["[a](u) ".repeat(1000), "![a](u)".repeat(1000), "a\n".repeat(4000), "- a\n".repeat(2000)] {
            quick(|| prep(&a));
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

    fn known() -> Known {
        Known { named: vec![],
            users: Rc::new(["tj", "bob", "ann_lee", "tj.smith"].map(String::from).into()),
            me: "tj".into(),
            channels: Rc::new(["town-square", "dev_ops"].map(String::from).into()),
            server: "https://chat.example.com".into(),
            team: "main".into(),
        }
    }

    fn styled(t: &str) -> String {
        prepare(t, &known())
    }

    #[test]
    fn hashtags_become_search_links_only_where_they_are_hashtags() {
        let k = Known::default(); // no names known: tags are still linked
        assert_eq!(styled_names("#bug and (#v1.2), #été.", &k), "[#bug](ml-tag:bug) and ([#v1.2](ml-tag:v1.2)), [#été](ml-tag:été).");
        assert_eq!(styled_names("_#dev_ops_", &k), "_[#dev\\_ops](ml-tag:dev_ops)_");
        for plain in ["#ab", "#123", "# heading", "a#bug", "https://x.example/#anchor", "https://x.example/(#anchor)", "see http://x.example/a_#anchor", "WWW.x.example/?q='#anchor", "`#code`", "```\n#code\n```", "[#no](https://x.example)", "&#39;"] {
            assert_eq!(styled_names(plain, &k), plain);
        }
        assert!(prepare("#bug", &k).contains("ml-tag:bug"));
    }

    #[test]
    fn a_channel_the_server_names_with_the_message_is_a_link_to_this_server() {
        let props = crate::priority::PostProps::from_json(&serde_json::json!({"channel_mentions": {
            "plans": {"display_name": "Plans", "team_name": "ops"}, "bad": {"team_name": "../x"}, "odd": 7, "town-square": {"team_name": "other"}}}));
        let k = Known { named: props.channels, users: Rc::default(), channels: Rc::new(["town-square".to_string()].into()), server: "https://chat.example.com".into(), team: "team".into(), me: String::new() };
        assert_eq!(prepare("see ~Plans.", &k), "see [\\~Plans](https://chat.example.com/ops/channels/plans).");
        assert_eq!(prepare("~town-square", &k), "[\\~town-square](https://chat.example.com/team/channels/town-square)", "the one I am in");
        for t in ["~bad", "~odd", "~other", "`~plans`"] {
            assert_eq!(prepare(t, &k), t);
        }
        assert_eq!(prepare("~plans", &Known { named: vec![], ..k }), "~plans");
    }

    #[test]
    fn each_word_is_checked_for_an_address_once() {
        let text = format!("{} https://x.example/{} ok #yes", "(#aaa".repeat(3000), "(#bbb".repeat(3000));
        CHUNKS_READ.with(|n| n.set(0));
        let out = prepare(&text, &Known::default());
        assert_eq!(CHUNKS_READ.with(|n| n.get()), 3);
        assert_eq!(out.matches("ml-tag:aaa").count(), 3000);
        assert!(!out.contains("ml-tag:bbb") && out.contains("ml-tag:yes"));
        // only what follows the marker is inside the address
        assert!(prepare("(#abc)www.x.example", &Known::default()).contains("ml-tag:abc"));
    }

    #[test]
    fn a_handwritten_tag_link_cannot_search_for_anything_else() {
        let ctx = eframe::egui::Context::default();
        ctx.begin_pass(Default::default());
        for dest in ["ml-tag:from:bob", "ml-tag:a b c", "ml-tag:x", "ml-tag:good_one", "https://example.com/"] {
            ctx.output_mut(|o| o.commands.push(eframe::egui::OutputCommand::OpenUrl(eframe::egui::OpenUrl::new_tab(dest))));
        }
        assert_eq!(take_tags(&ctx), ["good_one"]);
        assert_eq!(ctx.output(|o| o.commands.len()), 1, "only the web link is left");
        ctx.end_pass().textures_delta.clear();
    }

    #[test]
    fn known_names_become_links_and_mine_is_bold() {
        assert_eq!(styled("hi @bob"), "hi [@bob](ml-user:bob)");
        assert_eq!(styled("hi @BOB!"), "hi [@BOB](ml-user:bob)!");
        assert_eq!(styled("@tj look"), "[**@tj**](ml-me:tj) look");
        assert_eq!(styled("ping @here and @channel, @all"), "ping [@here](ml-me:here) and [@channel](ml-me:channel), [@all](ml-me:all)");
        assert_eq!(styled("(@ann_lee)"), "([@ann\\_lee](ml-user:ann_lee))");
        assert_eq!(styled("thanks @bob."), "thanks [@bob](ml-user:bob).");
        for address in ["https://x.example/a_@bob", "https://x.example/(@bob)", "www.x.example/_~town-square"] {
            assert_eq!(styled(address), address, "a name in a bare address belongs to it");
        }
        assert_eq!(styled("https://x.example/a @bob"), "https://x.example/a [@bob](ml-user:bob)");
        assert_eq!(styled("**@bob**"), "**[@bob](ml-user:bob)**");
        assert_eq!(styled("@tj.smith and @tj"), "[@tj.smith](ml-user:tj.smith) and [**@tj**](ml-me:tj)");
    }

    #[test]
    fn unknown_or_embedded_names_are_left_alone() {
        for t in ["@nobody here", "mail me at bob@bob.example", "https://medium.com/@bob", "a@bob", "@tjohnson", "@tj.", "x~town-square", "@@bob", "5 @ 3"] {
            let out = styled(t);
            if t == "@tj." {
                assert_eq!(out, "[**@tj**](ml-me:tj).");
            } else {
                assert_eq!(out, t, "{t:?}");
            }
        }
    }

    #[test]
    fn channels_i_am_in_become_links_that_open_them() {
        assert_eq!(styled("see ~town-square"), "see [\\~town-square](https://chat.example.com/main/channels/town-square)");
        assert_eq!(styled("~dev_ops, then ~other"), "[\\~dev\\_ops](https://chat.example.com/main/channels/dev_ops), then ~other");
        assert_eq!(styled("~town-square~ struck"), "~town-square~ struck");
        assert_eq!(styled("~~town-square~~"), "~~town-square~~");
        let none = Known { server: String::new(), ..known() };
        assert_eq!(prepare("~town-square", &none), "~town-square");
    }

    #[test]
    fn code_links_images_and_html_are_never_rewritten() {
        for t in [
            "`@bob` and `~town-square`",
            "``@bob``",
            "```\n@bob ~town-square\n```",
            "    @bob indented code",
            "[@bob](https://x.example)",
            "[say @bob here](https://x.example)",
            "<https://x.example/@bob>",
            "<span title=\"@bob\">x</span>",
            "[ref]: https://x.example/@bob",
            "[a][ref]\n\n[ref]: https://x.example/@bob",
            "![@bob](https://x.example/a.png)",
        ] {
            let out = styled(t);
            // images are turned into links by the image pass, which is the only change allowed
            let expect = if t.starts_with("![") { "[@bob](https://x.example/a.png)".to_string() } else { t.to_string() };
            assert_eq!(out, expect, "{t:?}");
        }
        // text around code is rewritten, the code is byte for byte what it was
        assert_eq!(styled("@bob `@bob` @bob"), "[@bob](ml-user:bob) `@bob` [@bob](ml-user:bob)");
    }

    #[test]
    fn a_name_cannot_bring_an_image_back_or_nest_a_link() {
        for t in ["!@bob", "!!@bob", "!~town-square", "![x](@bob)", "[a](u)@bob", "!(@bob)", "![@bob][r]\n\n[r]: https://x.example/a.png", "[!@bob](https://x.example)"] {
            let out = styled(t);
            assert!(!has_image(&out), "image: {t:?} -> {out:?}");
            assert!(!has_nested_link(&out), "nested link: {t:?} -> {out:?}");
        }
    }

    fn has_nested_link(text: &str) -> bool {
        let mut depth = 0;
        for e in Parser::new_ext(text, opts()) {
            match e {
                Event::Start(Tag::Link { .. }) => {
                    depth += 1;
                    if depth > 1 {
                        return true;
                    }
                }
                Event::End(TagEnd::Link) => depth -= 1,
                _ => {}
            }
        }
        false
    }

    /// Every outcome of `styled_names` is checked against the original on a grid of awkward pieces: the code in the output equals the code
    /// in the input, no image and no nested link appears, and without any known name nothing changes.
    #[test]
    fn mixed_pieces_keep_code_and_never_make_images_or_nested_links() {
        let pieces = ["@bob", "~town-square", "`", "``", "```\n", "!", "[", "](https://x.example)", "](ml-user:bob)", "<", ">", "*", "_", "\\", " ", "\n", "[r]: u", "\n\n", "    ", "@tj", ":smile:", "~", "(", ")"];
        let mut n = 0u32;
        let mut seed = 7u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize
        };
        for _ in 0..4000 {
            let t: String = (0..(next() % 9 + 1)).map(|_| pieces[next() % pieces.len()]).collect();
            let code = |x: &str| -> Vec<String> { code_ranges(x).iter().map(|r| x[r.clone()].to_string()).collect() };
            let out = prepare(&t, &known());
            assert!(!has_image(&out), "image: {t:?} -> {out:?}");
            assert!(!has_nested_link(&out), "nested link: {t:?} -> {out:?}");
            // the code is the code it was without any name rewriting
            assert_eq!(code(&out), code(&prep(&t)), "code changed: {t:?} -> {out:?}");
            n += 1;
        }
        assert_eq!(n, 4000);
    }

    #[test]
    fn links_that_show_another_address_are_found() {
        let d = |t: &str| disguised_links(&prep(t));
        assert_eq!(d("[google.com](https://evil.example/login)"), vec![("https://evil.example/login".to_string(), "google.com".to_string())]);
        assert_eq!(d("[https://www.bank.com/a](https://bank.evil.example)").len(), 1);
        assert_eq!(d("[ `paypal.com` ](https://evil.example)").len(), 1);
        assert_eq!(d("[example.org](https://example.org/page)"), vec![]); // same site
        assert_eq!(d("[www.example.org](https://example.org/x)"), vec![]); // www is the same site
        assert_eq!(d("[https://example.org](https://EXAMPLE.org:443/x)"), vec![]);
        assert_eq!(d("<https://example.org/x>"), vec![]);
        assert_eq!(d("[click here](https://evil.example)"), vec![]); // text that is not an address
        assert_eq!(d("[the docs for v1.2](https://x.example)"), vec![]);
        assert_eq!(d("[e.g.](https://x.example)"), vec![]);
        // file names are not addresses; real ones still are
        for f in ["main.rs", "README.md", "config.py", "index.js", "app.sh", "Cargo.toml", "run.pl", "notes.txt", "src/main.rs", "a.tar.gz"] {
            assert_eq!(d(&format!("[{f}](https://github.com/x/y/blob/main/{f})")), vec![], "{f}");
        }
        for t in ["github.com", "example.io", "www.example.xyz", "x.example/page", "https://a.b", "site.dev"] {
            assert_eq!(d(&format!("[{t}](https://evil.example)")).len(), 1, "{t}");
        }
        assert_eq!(d("[1.5](https://x.example)"), vec![]);
        assert_eq!(d("[mailto me](mailto:a@b.example)"), vec![]);
        assert_eq!(d("[good.com](https://good.com@evil.example/)").len(), 1); // login in the address: the host is evil.example
        assert_eq!(d("[trusted.com@evil.example](https://evil.example)"), vec![]); // text shows the real host (an email-looking text)
        assert_eq!(d("[10.0.0.1](https://evil.example)").len(), 1);
        assert_eq!(d("[ref][r]\n\n[r]: https://evil.example").len(), 0);
        assert_eq!(d("[bank.com][r]\n\n[r]: https://evil.example").len(), 1);
        // an invisible mark does not hide the address from the check
        for t in ["bank.com\u{200E}", "\u{200F}https://bank.com", "bank\u{200B}.com"] {
            assert_eq!(d(&format!("[{t}](https://evil.example)")).len(), 1, "{t:?}");
        }
        assert_eq!(d("[bank.com\u{200E}](https://bank.com)"), vec![]);
        // look-alike letters are asked about even when the link goes where it says
        for t in ["pаypal.com", "https://pаypal.com:443/x", "www.сосо.com"] {
            assert_eq!(d(&format!("[{t}](https://pаypal.com/x)")).len(), 1, "{t}");
        }
        assert_eq!(d("<https://pаypal.com/x>").len(), 1);
        assert!(imitates("сосо。com") && imitates("https://www．сосо．com/x"), "the other dots separate the parts too");
        assert_eq!(d("[https://почта.рф/a](https://почта.рф/a) [pаypal](https://x.example) [https://müller.de](https://müller.de)"), vec![]);
        // an image that was turned into a link is a link like any other
        assert_eq!(d("![bank.com](https://evil.example/x.png)").len(), 1);
    }

    #[test]
    fn a_destination_with_percent_encoding_or_a_trailing_slash_is_still_matched() {
        // the watched key is the destination exactly as the parser reports it, which is what the renderer hands to the opener
        for dest in ["https://evil.example/a%20b/", "https://evil.example/p%C3%A4th?q=%2F#x", "https://evil.example", "https://evil.example/dir/"] {
            let found = disguised_links(&prep(&format!("[bank.com]({dest})")));
            assert_eq!(found.len(), 1, "{dest}");
            let ctx = eframe::egui::Context::default();
            let watched: std::collections::HashMap<String, String> = found.into_iter().collect();
            ctx.output_mut(|o| o.commands.push(eframe::egui::OutputCommand::OpenUrl(eframe::egui::OpenUrl::new_tab(dest))));
            assert!(take_disguised(&ctx, &watched, None).is_some(), "{dest}");
        }
    }

    #[test]
    fn shown_text_with_a_login_or_a_second_word_is_still_checked() {
        let bad = |shown: &str, dest: &str| assert!(disguises(shown, dest), "{shown} -> {dest}");
        let ok = |shown: &str, dest: &str| assert!(!disguises(shown, dest), "{shown} -> {dest}");
        bad("https://paypal.com@evil.com", "https://evil.com"); // same host after the @, but the reader sees paypal.com first
        bad("https://paypal.com:x@evil.com/", "https://evil.com/");
        bad("https://user:pw@evil.com", "https://evil.com");
        bad("https://paypal.com%40evil.com", "https://evil.com"); // each spelling of the @
        bad("https://paypal.com＠evil.com", "https://evil.com");
        bad("https://paypal.com﹫evil.com/x", "https://evil.com");
        bad("hxxps://paypal.com/login", "https://evil.example/");
        bad("https://paypal.com /login", "https://evil.example/"); // whitespace inside the shown address
        ok("https://github.com/a@b", "https://github.com/a@b"); // an @ in the path is not a login
        bad("https://paypal.com now", "https://evil.example/"); // a second word does not hide the address
        bad("HTTPS://PayPal.COM./login", "https://evil.example/"); // capitals and a trailing dot
        bad("https://pаypal.com", "https://paypal.com"); // Cyrillic a: punycode differs from the destination
        bad("https://xn--pypal-4ve.com", "https://paypal.com");
        ok("HTTPS://PayPal.COM./login", "https://paypal.com/login"); // same site, however written
        ok("https://bücher.example", "https://xn--bcher-kva.example/");
        ok("https://www.paypal.com ", "https://paypal.com/");
        ok("john.doe@example.com", "https://example.com/contact"); // an e-mail address is not a login
        ok("see https://paypal.com for details", "https://evil.example/"); // a sentence, not an address
        assert_eq!(disguised_links(&prep("[https://paypal.com@evil.com](https://evil.com)")).len(), 1);
    }

    #[test]
    fn intercepting_a_disguised_link_asks_once() {
        let ctx = eframe::egui::Context::default();
        let watched: std::collections::HashMap<String, String> = [("https://evil.example/".to_string(), "bank.com".to_string())].into();
        let open = |u: &str| ctx.output_mut(|o| o.commands.push(eframe::egui::OutputCommand::OpenUrl(eframe::egui::OpenUrl::new_tab(u))));
        open("https://fine.example/");
        open("https://evil.example/");
        assert_eq!(take_disguised(&ctx, &watched, None), Some(("bank.com".to_string(), "https://evil.example/".to_string())));
        assert_eq!(ctx.output(|o| o.commands.len()), 1); // the other link is still there for the filter
        open("https://evil.example/");
        assert_eq!(take_disguised(&ctx, &watched, Some("https://evil.example/")), None); // confirmed: passes
        assert_eq!(ctx.output(|o| o.commands.len()), 2);
        open("ml-user:bob");
        assert_eq!(take_mentions(&ctx), vec!["bob".to_string()]);
        open("ml-me:tj");
        assert_eq!(take_mentions(&ctx), vec!["tj".to_string()]);
    }

    /// Where the viewer paints the cells of a table, by its `:-:` row; also after a wide cell became narrow.
    #[test]
    fn table_columns_are_aligned() {
        let ctx = eframe::egui::Context::default();
        let mut md = egui_commonmark::CommonMarkCache::default();
        let mut draw = |text: &str| {
            let mut found = std::collections::HashMap::new();
            for _ in 0..3 {
                let mut out = ctx.run_ui(Default::default(), |ui| {
                    egui_commonmark::CommonMarkViewer::new().show(ui, &mut md, text);
                });
                out.textures_delta.clear();
                for s in &out.shapes {
                    if let eframe::egui::Shape::Text(t) = &s.shape {
                        found.insert(t.galley.text().to_string(), t.visual_bounding_rect());
                    }
                }
            }
            found
        };
        let near = |a: f32, b: f32| (a - b).abs() < 3.0;
        for wide in ["a very wide cell indeed", "less wide"] {
            let at = draw(&format!("|l{wide}|c{wide}|r{wide}|n{wide}|\n|:--|:-:|--:|---|\n|la|ca|ra|na|"));
            let (cell, head) = (|c: &str| at[&format!("{c}a")], |c: &str| at[&format!("{c}{wide}")]);
            assert!(near(cell("l").left(), head("l").left()) && near(cell("n").left(), head("n").left()), "{at:?}");
            assert!(near(cell("c").center().x, head("c").center().x), "{at:?}");
            assert!(near(cell("r").right(), head("r").right()), "{at:?}");
            assert!(head("n").left() - head("r").right() < 30.0, "a column stayed wide: {at:?}");
        }
    }

    #[test]
    fn pieces_are_one_line_with_their_links() {
        let all = |t: &str| pieces(t).into_iter().map(|(t, d)| if d.is_empty() { t } else { format!("<{t}|{d}>") }).collect::<Vec<_>>().concat();
        assert_eq!(all("# Build  [**all** `ok`](https://a.example/)\n\n- one\n- [two](https://b.example/)[three](https://c.example/)"), "Build <all ok|https://a.example/> one <two|https://b.example/><three|https://c.example/> ");
        assert_eq!(all("[](https://a.example/) \n\n"), "");
    }
}
