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
mod tests;
