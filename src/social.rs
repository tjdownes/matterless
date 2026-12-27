// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! X post previews. X gives a server nothing to read, so the app asks its public oEmbed service itself. The reply is hostile input:
//! only plain text is taken from it, and its HTML is never rendered. (TikTok's service returns only a player, so it has no card.)

use crate::embeds::{Embed, guarded_link, plain};
use super::*;
use serde_json::Value;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

const MAX_CARDS: usize = 2;
const MAX_REPLY: u64 = 64 * 1024;
const MAX_FETCHING: usize = 4;
const MAX_KEPT: usize = 500;

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    author: String,
    text: String,
}

/// None while the fetch runs, Some(None) when it gave nothing.
static CACHE: Mutex<Option<HashMap<String, Option<Option<Card>>>>> = Mutex::new(None);
static ON: AtomicBool = AtomicBool::new(true);

pub fn set_on(v: bool) {
    ON.store(v, Ordering::Relaxed);
}

/// Sign-out: which links were in the messages.
pub fn forget() {
    *CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}

fn handle(s: &str) -> bool {
    !s.is_empty() && s.len() <= 30 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.len() <= 25 && s.bytes().all(|b| b.is_ascii_digit())
}

/// A link to a post, rebuilt from the checked parts, so no query (tracking tags) goes to X.
pub fn parse(address: &str) -> Option<String> {
    if address.len() > 2048 {
        return None;
    }
    let u = url::Url::parse(address).ok()?;
    if u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() || u.port().is_some() {
        return None;
    }
    if !matches!(u.host_str()?, "x.com" | "www.x.com" | "twitter.com" | "www.twitter.com" | "mobile.twitter.com") {
        return None;
    }
    let mut p = u.path_segments()?;
    let (who, kind, id) = (p.next()?, p.next()?, p.next()?);
    (handle(who) && kind == "status" && digits(id)).then(|| format!("https://x.com/{who}/status/{id}"))
}

/// The links of a message that get a card of ours: written in the text, and not already previewed by the server.
pub fn find(text: &str, embeds: &[Embed]) -> Vec<String> {
    if !text.contains("/status/") {
        return Vec::new();
    }
    let served: Vec<String> = embeds.iter().filter_map(|e| if let Embed::Card { url: Some(u), .. } = e { parse(u) } else { None }).collect();
    let mut out: Vec<String> = Vec::new();
    for l in crate::youtube::addresses(text).filter_map(parse) {
        if out.len() < MAX_CARDS && !out.iter().chain(&served).any(|o| id(o) == id(&l)) {
            out.push(l);
        }
    }
    out
}

fn entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // (only so far: looking for a `;` through the whole rest at every `&` was quadratic)
        let found = rest.bytes().take(11).position(|b| b == b';').and_then(|e| {
            let c = match &rest[1..e] {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "mdash" => '—',
                "nbsp" => ' ',
                n => {
                    let n = n.strip_prefix('#')?;
                    let code = match n.strip_prefix(['x', 'X']) {
                        Some(h) => u32::from_str_radix(h, 16).ok()?,
                        None => n.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((c, e))
        });
        match found {
            Some((c, e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The words of the first paragraph of X's embed snippet, tags dropped.
fn paragraph(html: &str) -> String {
    let body = html.split_once("<p").and_then(|(_, r)| r.split_once('>')).map(|(_, r)| r.split("</p>").next().unwrap_or(r)).unwrap_or("");
    let mut out = String::new();
    for (i, part) in body.split('<').enumerate() {
        match part.split_once('>') {
            Some((tag, after)) if i > 0 => {
                if tag.starts_with("br") {
                    out.push(' ');
                }
                out.push_str(after);
            }
            _ if i == 0 => out.push_str(part),
            _ => {} // an unclosed tag
        }
    }
    entities(&out)
}

fn read(reply: &[u8]) -> Option<Card> {
    let v: Value = serde_json::from_slice(reply).ok()?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("");
    let author = plain(s("author_name"), 60);
    let text = plain(&paragraph(s("html")), 300);
    (!author.is_empty()).then_some(Card { author, text })
}

fn endpoint(url: &str) -> String {
    let q: String = url::form_urlencoded::byte_serialize(url.as_bytes()).collect();
    format!("https://publish.x.com/oembed?omit_script=true&dnt=true&url={q}")
}

/// The post's number: the same post under another host or handle is the same post.
fn id(url: &str) -> &str {
    url.rsplit('/').next().unwrap_or(url)
}

/// The card for a link, starting its fetch if it was never asked for and `may_fetch`. At most `MAX_FETCHING` run at once; the rest ask again later.
fn card(ctx: &egui::Context, l: &str, may_fetch: bool) -> Option<Card> {
    let mut guard = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let cache = guard.get_or_insert_default();
    if let Some(state) = cache.get(l) {
        return state.clone().flatten();
    }
    if !may_fetch || cache.values().filter(|s| s.is_none()).count() >= MAX_FETCHING {
        return None;
    }
    if cache.len() >= MAX_KEPT {
        cache.retain(|_, s| s.is_none());
    }
    cache.insert(l.to_string(), None);
    let (link, ctx) = (l.to_string(), ctx.clone());
    std::thread::spawn(move || {
        // shortcut: a failed lookup stays failed until the app restarts; add a retry if that bites
        let got = api::direct_get(&endpoint(&link), MAX_REPLY).ok().and_then(|b| read(&b));
        // (not there any more: signed out meanwhile)
        if let Some(state) = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_default().get_mut(&link) {
            *state = Some(got);
        }
        ctx.request_repaint();
    });
    None
}

pub fn draw(ui: &mut egui::Ui, p: &Post, v: &PostView) {
    // an opened burn-on-read message is nobody else's business, and demo mode is offline
    if !ON.load(Ordering::Relaxed) || crate::settings::hide_link_previews() || crate::priority::is_burn(p) || crate::store::demo() {
        return;
    }
    for l in find(&p.message, &p.metadata.embeds) {
        // X is asked only about a message on screen; a card already fetched is always drawn, so row heights do not change with scrolling
        let visible = ui.is_rect_visible(egui::Rect::from_min_size(ui.cursor().min, vec2(1.0, 1.0)));
        let Some(c) = card(ui.ctx(), &l, visible) else { continue };
        let width = ui.available_width().clamp(48.0, 420.0);
        crate::embeds::frame().show(ui, |ui| {
            ui.set_max_width(width - 20.0);
            ui.label(RichText::new("X (x.com)").size(11.0).color(pal().faint));
            guarded_link(ui, v, RichText::new(&c.author).strong(), &c.author, &l);
            if !c.text.is_empty() {
                ui.label(RichText::new(&c.text).size(12.5).color(pal().muted));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entities_are_read_only_near_their_ampersand() {
        assert_eq!(entities("a &amp; b &#x41;&#66; &bogus; &é; & x &amp"), "a & b AB &bogus; &é; & x &amp");
        assert_eq!(entities("&#0000000065;"), "&#0000000065;", "too long to be one");
        let many = "&".repeat(200_000);
        let t = std::time::Instant::now();
        assert_eq!(entities(&many), many);
        assert!(t.elapsed().as_secs() < 2, "quadratic");
    }

    #[test]
    fn only_posts_on_x_are_taken() {
        assert_eq!(parse("https://twitter.com/jack/status/20?s=21&t=track#x").as_deref(), Some("https://x.com/jack/status/20"));
        for bad in ["http://x.com/a/status/1", "https://x.com.evil.com/a/status/1", "https://u@x.com/a/status/1", "https://x.com:444/a/status/1", "https://x.com/a/status/1x", "https://x.com/a"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert_eq!(find("see (https://x.com/a/status/1) and https://x.com/a/status/1.", &[]).len(), 1);
        let served = Embed::Card { site: String::new(), title: "t".into(), text: String::new(), url: Some("https://twitter.com/A/status/1?s=1".into()), image: None };
        assert!(find("https://x.com/a/status/1", &[served]).is_empty());
    }

    #[test]
    fn a_fetched_card_is_given_even_when_nothing_may_be_fetched() {
        let ctx = egui::Context::default();
        let l = "https://x.com/test/status/999";
        assert_eq!(card(&ctx, l, false), None);
        assert!(!CACHE.lock().unwrap().get_or_insert_default().contains_key(l), "nothing was started");
        let c = Card { author: "a".into(), text: String::new() };
        CACHE.lock().unwrap().get_or_insert_default().insert(l.into(), Some(Some(c.clone())));
        assert_eq!(card(&ctx, l, false), Some(c));
    }

    #[test]
    fn a_reply_gives_plain_text_only() {
        let x = br#"{"author_name":"jack","html":"<blockquote><p lang=\"en\">a &amp; b<br>&lt;script&gt; <a href=\"u\">pic</a></p>&mdash; jack</blockquote>"}"#;
        assert_eq!(read(x), Some(Card { author: "jack".into(), text: "a & b <script> pic".into() }));
        assert_eq!(read(b"not json"), None);
        assert_eq!(read(br#"{"html":"<p>x</p>"}"#), None);
        assert_eq!(entities("&#39;&#x41; &bogus; & é&"), "'A &bogus; & é&");
    }
}
