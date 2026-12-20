// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Link previews (spec 036): the server fetches OpenGraph data for links in a message and puts it in `post.metadata.embeds`. Everything in
//! it came from a third party, so it is parsed leniently, cleaned to plain text, capped, and only drawn as text. A preview image is never
//! loaded by itself and never from the third party: on a click it is fetched through the signed-in server's own image proxy
//! (`/api/v4/image?url=`), so the other site sees the server, not you. The pure rules are at the top, with tests; the drawing is below
//! (this module is a child of the crate root, so it can reach `PostView` and the palette).

use super::*;
use serde_json::Value;

/// Most previews shown under one message, and the longest address we keep.
pub const MAX_EMBEDS: usize = 3;
const MAX_URL: usize = 2048;
/// Prefix of the key a proxied image gets in the picture maps (a real file id can never contain ':').
pub const KEY_PREFIX: &str = "preview:";

#[derive(Clone, Debug, PartialEq)]
pub enum Embed {
    /// An OpenGraph card. `image` is the address of the preview picture (never fetched by us directly), with the size the server saw.
    Card { site: String, title: String, text: String, url: Option<String>, image: Option<(String, i64, i64)> },
    /// A linked picture.
    Image { url: String, width: i64, height: i64 },
    /// A message linked by its permalink: who wrote it (user id), in which channel, and its first line.
    Quote { user: String, channel: String, text: String },
}

/// Plain text from a third party: one line, no control or invisible characters, at most `max` characters.
fn plain(t: &str, max: usize) -> String {
    let bounded: String = t.chars().take(max * 4).map(|c| if c.is_whitespace() { ' ' } else { c }).collect();
    let squeezed = bounded.split_whitespace().collect::<Vec<_>>().join(" ");
    let t = clean_to(&squeezed, max);
    if t.chars().any(char::is_alphanumeric) { t } else { String::new() } // only marks, spaces or invisible filler: nothing to show
}

/// A web address worth keeping, in its normalised form (the parser also drops tabs and newlines hidden inside it).
fn web(u: &str) -> Option<String> {
    if u.len() > MAX_URL || !markdown::safe_url(u) {
        return None;
    }
    url::Url::parse(u).ok().map(String::from).filter(|n| n.len() <= MAX_URL / 2) // the proxy address carries it percent-encoded again
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn int(v: &Value, k: &str) -> i64 {
    v.get(k).and_then(Value::as_i64).unwrap_or(0)
}

/// The previews of one post from its metadata (`embeds`, and `images` for the sizes of linked pictures). Anything odd is skipped.
pub fn parse(meta: &Value) -> Vec<Embed> {
    let images = meta.get("images");
    let Some(list) = meta.get("embeds").and_then(Value::as_array) else { return vec![] };
    // only the first few entries are even looked at, so a post with thousands of them costs nothing
    list.iter().take(MAX_EMBEDS * 4).filter_map(|e| one(e, images)).take(MAX_EMBEDS).collect()
}

fn one(e: &Value, images: Option<&Value>) -> Option<Embed> {
    let data = e.get("data").unwrap_or(&Value::Null);
    match s(e, "type") {
        "opengraph" => {
            let title = plain(s(data, "title"), 200);
            let text = plain(s(data, "description"), 300);
            if title.is_empty() && text.is_empty() {
                return None;
            }
            let image = data.get("images").and_then(Value::as_array).and_then(|a| a.first()).and_then(|i| {
                let u = web(s(i, "secure_url")).or_else(|| web(s(i, "url")))?;
                Some((u, int(i, "width"), int(i, "height")))
            });
            let url = web(s(e, "url")).or_else(|| web(s(data, "url")));
            Some(Embed::Card { site: plain(s(data, "site_name"), 60), title, text, url, image })
        }
        "image" => {
            let raw = s(e, "url");
            let url = web(raw)?;
            let dims = images.and_then(|m| m.get(raw)).unwrap_or(&Value::Null);
            Some(Embed::Image { url, width: int(dims, "width"), height: int(dims, "height") })
        }
        "permalink" => {
            let post = data.get("post")?;
            let text = plain(s(post, "message").lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or(""), 200);
            let user = s(post, "user_id").to_string();
            if text.is_empty() || api::safe_id(&user).is_err() {
                return None;
            }
            Some(Embed::Quote { user, channel: plain(s(data, "channel_display_name"), 60), text })
        }
        _ => None, // "link" (nothing to show) and "message_attachment" (not carried in metadata) are not drawn
    }
}

/// The address of the server's image proxy for `target`, or None when `target` is not a plain web address. The target is percent-encoded
/// as one query value, so nothing in it can add parameters or change the path.
pub fn proxy_url(base: &str, target: &str) -> Option<String> {
    let target = web(target)?;
    Some(format!("{}/api/v4/image?url={}", base.trim_end_matches('/'), url::form_urlencoded::byte_serialize(target.as_bytes()).collect::<String>()))
}

/// The address behind a picture-map key made by `key`.
pub fn target_of(key: &str) -> Option<&str> {
    key.strip_prefix(KEY_PREFIX)
}

fn key(url: &str) -> String {
    format!("{KEY_PREFIX}{url}")
}

// ---- drawing ----

/// At most this many pictures may be marked "load" in one session (a click each; this only stops a runaway).
const MAX_ALLOWED: usize = 256;

pub fn draw(ui: &mut egui::Ui, p: &Post, v: &PostView) {
    for e in &p.metadata.embeds {
        let width = ui.available_width().clamp(48.0, 420.0);
        match e {
            Embed::Card { site, title, text, url, image } => {
                frame().show(ui, |ui| {
                    ui.set_max_width(width - 20.0);
                    // the site name is the third party's own claim: the real host (from the address) is always shown with it
                    let host = url.as_deref().and_then(|u| url::Url::parse(u).ok()).and_then(|u| u.host_str().map(|h| clean_to(h, 60))).unwrap_or_default();
                    let head = match (site.is_empty(), host.is_empty()) {
                        (false, false) => format!("{site} ({host})"),
                        (false, true) => site.clone(),
                        _ => host,
                    };
                    if !head.is_empty() {
                        ui.label(RichText::new(head).size(11.0).color(FAINT));
                    }
                    match (title.is_empty(), url) {
                        (false, Some(u)) => {
                            ui.hyperlink_to(RichText::new(title).strong(), u);
                        }
                        (false, None) => {
                            ui.label(RichText::new(title).strong().color(BODY));
                        }
                        _ => {}
                    }
                    if !text.is_empty() {
                        ui.label(RichText::new(text).size(12.5).color(MUTED));
                    }
                    if let Some((u, w, h)) = image {
                        picture(ui, v, u, *w, *h, false);
                    }
                });
            }
            Embed::Image { url, width: w, height: h } => {
                ui.label(RichText::new(clean_to(url, 90)).size(11.5).color(FAINT));
                picture(ui, v, url, *w, *h, true);
            }
            Embed::Quote { user, channel, text } => {
                frame().show(ui, |ui| {
                    ui.set_max_width(width - 20.0);
                    let who = v.names.get(user).map_or_else(|| "Someone".to_string(), |n| clean_name(n));
                    let place = if channel.is_empty() { String::new() } else { format!(" in {channel}") };
                    ui.label(RichText::new(format!("{who}{place}")).size(11.0).color(FAINT));
                    ui.label(RichText::new(text).size(12.5).color(BODY));
                });
            }
        }
    }
}

fn frame() -> egui::Frame {
    egui::Frame::new().fill(PANEL).stroke(Stroke::new(1.0, BORDER)).corner_radius(8).inner_margin(Margin::same(8))
}

/// A preview picture: a button until clicked, then fetched through the server's proxy. `alone` (a linked picture, not part of a card)
/// says so when it cannot be had; inside a card a failure just leaves the plain card.
fn picture(ui: &mut egui::Ui, v: &PostView, url: &str, w: i64, h: i64, alone: bool) {
    let (w, h) = media::fit_size(w, h, ui.available_width().clamp(48.0, 360.0), 240.0);
    let k = key(url);
    if !alone && matches!(v.files.get(&k), Some(PicState::Missing)) {
        return; // a card without its picture takes no room, on screen or off
    }
    let slot = egui::Rect::from_min_size(ui.cursor().min, vec2(w, h));
    if !ui.is_rect_visible(slot) {
        ui.allocate_space(vec2(w, h));
        return;
    }
    v.seen_files.borrow_mut().push(k.clone());
    let wanted = v.previews.borrow().contains(url);
    match v.files.get(&k) {
        Some(PicState::Ready(t)) => {
            ui.add(egui::Image::new((t.id(), t.resolution_vec2())).fit_to_exact_size(vec2(w, h)).corner_radius(8));
        }
        Some(PicState::Missing) if alone => {
            ui.label(RichText::new("The preview picture is not available (your server could not fetch it, or it is not a PNG or JPEG).").size(12.0).color(MUTED));
        }
        Some(PicState::Missing | PicState::Animated(_)) => {} // (a preview picture is never animated)
        Some(PicState::Loading) => placeholder(ui, w, h, "Loading preview…"),
        None if wanted => {
            v.want_files.borrow_mut().push((k, Want::Picture));
            placeholder(ui, w, h, "Loading preview…");
        }
        None => {
            let host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(|h| clean_to(h, 60))).unwrap_or_default();
            let r = ui.add_sized([w, h], egui::Button::new(RichText::new("Load preview image").color(BODY)).fill(PANEL).stroke(Stroke::new(1.0, BORDER)).corner_radius(8));
            ui.label(RichText::new(format!("From {host}, fetched by your server so that site does not see you.")).size(11.0).color(FAINT));
            if r.clicked() && !v.modal_open {
                let mut set = v.previews.borrow_mut();
                if set.len() < MAX_ALLOWED {
                    set.insert(url.to_string());
                }
            }
        }
    }
}

fn placeholder(ui: &mut egui::Ui, w: f32, h: f32, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(8), PANEL);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(12.0), FAINT);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_opengraph_card_is_cleaned_and_capped() {
        let long = "x".repeat(5000);
        let m = json!({"embeds":[{"type":"opengraph","url":"https://example.com/a","data":{"title":"Hi\u{202E}\nthere","description":long,"site_name":"Ex","images":[{"secure_url":"https://img.example.com/p.png","width":800,"height":400}]}}]});
        let e = parse(&m);
        let Embed::Card { site, title, text, url, image } = &e[0] else { panic!("{e:?}") };
        assert_eq!((site.as_str(), title.as_str()), ("Ex", "Hi there"));
        assert!(text.chars().count() <= 301);
        assert_eq!(url.as_deref(), Some("https://example.com/a"));
        assert_eq!(image, &Some(("https://img.example.com/p.png".to_string(), 800, 400)));
    }

    #[test]
    fn text_with_nothing_visible_is_empty() {
        assert_eq!(plain("\u{3164}\u{2800} \u{200B}", 50), "");
        assert_eq!(plain("  a \n b", 50), "a b");
    }

    #[test]
    fn odd_and_hostile_data_is_skipped_never_fatal() {
        for m in [json!({}), json!({"embeds":null}), json!({"embeds":"x"}), json!({"embeds":[1,null,"a",{"type":5},{"type":"opengraph"},{"type":"opengraph","data":"x"},{"type":"image"},{"type":"permalink","data":{"post":{"message":"hi","user_id":"../x"}}}]}), json!({"embeds":[{"type":"link","url":"https://a.com"},{"type":"message_attachment"}]})] {
            assert!(parse(&m).is_empty(), "{m}");
        }
        // unsafe addresses: the card stays (text only) but without a link or picture; a linked picture is dropped
        let m = json!({"embeds":[{"type":"opengraph","url":"javascript:alert(1)","data":{"title":"t","images":[{"url":"file:///etc/passwd"}]}},{"type":"image","url":"https://a@evil.example/x.png"}]});
        let e = parse(&m);
        assert_eq!(e.len(), 1);
        assert!(matches!(&e[0], Embed::Card { url: None, image: None, .. }));
        // wrong types for width, height and images are ignored
        let m = json!({"embeds":[{"type":"image","url":"https://a.com/x.png"}],"images":{"https://a.com/x.png":{"width":"big","height":-1}}});
        assert_eq!(parse(&m), [Embed::Image { url: "https://a.com/x.png".into(), width: 0, height: -1 }]);
    }

    #[test]
    fn at_most_three_are_kept_and_sizes_come_from_images() {
        let many: Vec<Value> = (0..50).map(|i| json!({"type":"image","url":format!("https://a.com/{i}.png")})).collect();
        assert_eq!(parse(&json!({"embeds": many})).len(), MAX_EMBEDS);
        let m = json!({"embeds":[{"type":"image","url":"https://a.com/x.png"}],"images":{"https://a.com/x.png":{"width":640,"height":480,"format":"png"}}});
        assert_eq!(parse(&m), [Embed::Image { url: "https://a.com/x.png".into(), width: 640, height: 480 }]);
    }

    #[test]
    fn a_permalink_becomes_a_quote_with_its_first_line() {
        let m = json!({"embeds":[{"type":"permalink","data":{"channel_display_name":"Town Square","post":{"user_id":"abc123","message":"\n  first line\nsecond"}}}]});
        assert_eq!(parse(&m), [Embed::Quote { user: "abc123".into(), channel: "Town Square".into(), text: "first line".into() }]);
    }

    #[test]
    fn the_proxy_address_encodes_the_target_as_one_value() {
        let u = proxy_url("https://chat.example.com/", "https://img.example.com/a b.png?x=1&y=2#f").unwrap();
        assert!(u.starts_with("https://chat.example.com/api/v4/image?url=https%3A%2F%2Fimg.example.com%2Fa%2520b.png%3Fx%3D1%26y%3D2"), "{u}");
        let parsed = url::Url::parse(&u).unwrap();
        assert_eq!(parsed.path(), "/api/v4/image");
        assert_eq!(parsed.query_pairs().count(), 1); // the target's own & and ? did not become parameters
        assert!(!u.contains("&y=2"));
        for bad in ["file:///etc/passwd", "javascript:1", "ftp://a.com/x", "https://u:p@a.com/", "not a url", "", &format!("https://a.com/{}", "x".repeat(3000))] {
            assert!(proxy_url("https://chat.example.com", bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn keys_cannot_be_mistaken_for_file_ids() {
        assert!(api::safe_id(&key("https://a.com/x.png")).is_err());
        assert_eq!(target_of(&key("https://a.com/x.png")), Some("https://a.com/x.png"));
        assert_eq!(target_of("abcdef"), None);
    }
}
