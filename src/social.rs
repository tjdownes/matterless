// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! X and TikTok previews. Those sites give a server nothing to read, so the app asks their public oEmbed services itself. The reply is
//! hostile input: only plain text and one picture address are taken from it, and its HTML is never rendered.

use crate::embeds::{Embed, guarded_link, plain};
use super::*;
use serde_json::Value;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

const MAX_CARDS: usize = 2;
const MAX_REPLY: u64 = 64 * 1024;
const MAX_FETCHING: usize = 4;
const MAX_KEPT: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Site {
    X,
    TikTok,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub site: Site,
    /// Rebuilt from the checked parts, so no query (tracking tags) goes to the site.
    pub url: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    author: String,
    text: String,
    image: Option<String>,
}

/// None while the fetch runs, Some(None) when it gave nothing.
static CACHE: Mutex<Option<HashMap<String, Option<Option<Card>>>>> = Mutex::new(None);
static ON: AtomicBool = AtomicBool::new(true);

pub fn set_on(v: bool) {
    ON.store(v, Ordering::Relaxed);
}

fn handle(s: &str) -> bool {
    !s.is_empty() && s.len() <= 30 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.len() <= 25 && s.bytes().all(|b| b.is_ascii_digit())
}

pub fn parse(address: &str) -> Option<Link> {
    if address.len() > 2048 {
        return None;
    }
    let u = url::Url::parse(address).ok()?;
    if u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() || u.port().is_some() {
        return None;
    }
    let mut p = u.path_segments()?;
    let (who, kind, id) = (p.next()?, p.next()?, p.next()?);
    if !digits(id) {
        return None;
    }
    match u.host_str()? {
        "x.com" | "www.x.com" | "twitter.com" | "www.twitter.com" | "mobile.twitter.com" if handle(who) && kind == "status" => {
            Some(Link { site: Site::X, url: format!("https://x.com/{who}/status/{id}") })
        }
        "tiktok.com" | "www.tiktok.com" | "m.tiktok.com" if who.strip_prefix('@').is_some_and(handle) && kind == "video" => {
            Some(Link { site: Site::TikTok, url: format!("https://www.tiktok.com/{who}/video/{id}") })
        }
        _ => None,
    }
}

/// The links of a message that get a card of ours: written in the text, and not already previewed by the server.
pub fn find(text: &str, embeds: &[Embed]) -> Vec<Link> {
    if !text.contains("/status/") && !text.contains("/video/") {
        return Vec::new();
    }
    let served: Vec<Link> = embeds.iter().filter_map(|e| if let Embed::Card { url: Some(u), .. } = e { parse(u) } else { None }).collect();
    let mut out: Vec<Link> = Vec::new();
    for l in crate::youtube::addresses(text).filter_map(parse) {
        if out.len() < MAX_CARDS && !out.contains(&l) && !served.contains(&l) {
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
        let found = rest.find(';').filter(|&e| e <= 10).and_then(|e| {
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

fn read(site: Site, reply: &[u8]) -> Option<Card> {
    let v: Value = serde_json::from_slice(reply).ok()?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("");
    let author = plain(s("author_name"), 60);
    let text = match site {
        Site::X => plain(&paragraph(s("html")), 300),
        Site::TikTok => plain(s("title"), 300),
    };
    let image = crate::embeds::web(s("thumbnail_url")).filter(|u| u.starts_with("https://"));
    (!author.is_empty()).then_some(Card { author, text, image })
}

fn endpoint(l: &Link) -> String {
    let q: String = url::form_urlencoded::byte_serialize(l.url.as_bytes()).collect();
    match l.site {
        Site::X => format!("https://publish.twitter.com/oembed?omit_script=true&dnt=true&url={q}"),
        Site::TikTok => format!("https://www.tiktok.com/oembed?url={q}"),
    }
}

/// The card for a link, starting its fetch if it was never asked for. At most `MAX_FETCHING` run at once; the rest ask again later.
fn card(ctx: &egui::Context, l: &Link) -> Option<Card> {
    let mut guard = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let cache = guard.get_or_insert_default();
    if let Some(state) = cache.get(&l.url) {
        return state.clone().flatten();
    }
    if cache.values().filter(|s| s.is_none()).count() >= MAX_FETCHING {
        return None;
    }
    if cache.len() >= MAX_KEPT {
        cache.retain(|_, s| s.is_none());
    }
    cache.insert(l.url.clone(), None);
    let (link, ctx) = (l.clone(), ctx.clone());
    std::thread::spawn(move || {
        // shortcut: a failed lookup stays failed until the app restarts; add a retry if that bites
        let got = api::direct_get(&endpoint(&link), MAX_REPLY).ok().and_then(|b| read(link.site, &b));
        CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_default().insert(link.url, Some(got));
        ctx.request_repaint();
    });
    None
}

pub fn draw(ui: &mut egui::Ui, p: &Post, v: &PostView) {
    if !ON.load(Ordering::Relaxed) || crate::settings::hide_link_previews() {
        return;
    }
    for l in find(&p.message, &p.metadata.embeds) {
        // nothing is asked of the site for a message that is not on screen
        if !ui.is_rect_visible(egui::Rect::from_min_size(ui.cursor().min, vec2(1.0, 1.0))) {
            return;
        }
        let Some(c) = card(ui.ctx(), &l) else { continue };
        let width = ui.available_width().clamp(48.0, 420.0);
        crate::embeds::frame().show(ui, |ui| {
            ui.set_max_width(width - 20.0);
            let (site, host) = match l.site {
                Site::X => ("X", "x.com"),
                Site::TikTok => ("TikTok", "tiktok.com"),
            };
            ui.label(RichText::new(format!("{site} ({host})")).size(11.0).color(pal().faint));
            let title = clean_to(&c.author, 60);
            guarded_link(ui, v, RichText::new(&title).strong(), &title, &l.url);
            if !c.text.is_empty() {
                ui.label(RichText::new(&c.text).size(12.5).color(pal().muted));
            }
            if let Some(u) = c.image.as_deref().filter(|_| !crate::settings::hide_inline_images()) {
                crate::embeds::picture(ui, v, u, 0, 0);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_posts_and_videos_of_the_real_sites_are_taken() {
        let l = parse("https://twitter.com/jack/status/20?s=21&t=track#x").unwrap();
        assert_eq!((l.site, l.url.as_str()), (Site::X, "https://x.com/jack/status/20"));
        assert_eq!(parse("https://www.tiktok.com/@a.b/video/123?_r=1").unwrap().url, "https://www.tiktok.com/@a.b/video/123");
        for bad in ["http://x.com/a/status/1", "https://x.com.evil.com/a/status/1", "https://u@x.com/a/status/1", "https://x.com:444/a/status/1", "https://x.com/a/status/1x", "https://x.com/a", "https://tiktok.com/a/video/1"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert_eq!(find("see (https://x.com/a/status/1) and https://x.com/a/status/1.", &[]).len(), 1);
        let served = Embed::Card { site: String::new(), title: "t".into(), text: String::new(), url: Some("https://x.com/a/status/1?s=1".into()), image: None };
        assert!(find("https://x.com/a/status/1", &[served]).is_empty());
    }

    #[test]
    fn a_reply_gives_plain_text_only() {
        let x = br#"{"author_name":"jack","html":"<blockquote><p lang=\"en\">a &amp; b<br>&lt;script&gt; <a href=\"u\">pic</a></p>&mdash; jack</blockquote>"}"#;
        assert_eq!(read(Site::X, x), Some(Card { author: "jack".into(), text: "a & b <script> pic".into(), image: None }));
        let t = br#"{"author_name":"s","title":"hi\nthere","thumbnail_url":"http://plain.example/a.jpg"}"#;
        assert_eq!(read(Site::TikTok, t), Some(Card { author: "s".into(), text: "hi there".into(), image: None }));
        assert_eq!(read(Site::X, b"not json"), None);
        assert_eq!(read(Site::X, br#"{"html":"<p>x</p>"}"#), None);
        assert_eq!(entities("&#39;&#x41; &bogus; & é&"), "'A &bogus; & é&");
    }
}
