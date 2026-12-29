// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Link previews (spec 036): the server fetches OpenGraph data for links in a message and puts it in `post.metadata.embeds`. Everything in
//! it came from a third party, so it is parsed leniently, cleaned to plain text, capped, and only drawn as text. A preview image is
//! fetched on a click through the signed-in server's own image proxy (`/api/v4/image?url=`), so the other site sees the server, not you.
//! Without a click: from the hosts listed in the settings, YouTube thumbnails, and link pictures when the server has no image proxy and the
//! setting allows it. Straight from the site only without a proxy or after it failed (`plan`, `plan_no_proxy`). The pure rules are at the top, with tests; the drawing is below
//! (this module is a child of the crate root, so it can reach `PostView` and the palette).

use crate::botpost::BotProps;
use super::*;
use serde_json::Value;

/// Most previews shown under one message, and the longest address we keep.
pub const MAX_EMBEDS: usize = 3;
const MAX_URL: usize = 2048;
/// Prefix of the key a proxied image gets in the picture maps (a real file id can never contain ':').
pub const KEY_PREFIX: &str = "preview:";

#[derive(Clone, Debug, PartialEq)]
pub enum Embed {
    /// An OpenGraph card. `image` is the address of the preview picture, with the size the server saw.
    Card { site: String, title: String, text: String, url: Option<String>, image: Option<(String, i64, i64)> },
    /// A linked picture. `readable`: the server did not say that it is in a format this app cannot read (GIF, SVG, BMP, TIFF…).
    Image { url: String, width: i64, height: i64, readable: bool },
    /// A message linked by its permalink: who wrote it (user id), in which channel, and its first line.
    Quote { user: String, channel: String, text: String, bot: BotProps },
}

/// Plain text from a third party: one line, no control or invisible characters, at most `max` characters.
pub(crate) fn plain(t: &str, max: usize) -> String {
    let t = crate::text::one_line(t, max);
    if t.chars().any(char::is_alphanumeric) { t } else { String::new() } // only marks, spaces or invisible filler: nothing to show
}

/// Most characters of a host shown.
const HOST_MAX: usize = 60;

/// The host of `url` for the user to judge ("" when there is none). A long one loses its start, never its end: the end says whose it is.
pub(crate) fn host_of(url: &str) -> String {
    let host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(|h| clean_to(h, usize::MAX))).unwrap_or_default();
    match host.chars().rev().nth(HOST_MAX) {
        Some(_) => format!("…{}", host.chars().skip(host.chars().count() - HOST_MAX).collect::<String>()),
        None => host,
    }
}

/// A web address worth keeping, in its normalised form (the parser also drops tabs and newlines hidden inside it).
pub(crate) fn web(u: &str) -> Option<String> {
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

/// Whether the server did not say that the picture at `url` is in a format `decode_for` refuses (GIF among them).
fn readable(images: Option<&Value>, url: &str) -> bool {
    matches!(s(images.and_then(|m| m.get(url)).unwrap_or(&Value::Null), "format"), "" | "png" | "jpeg" | "webp")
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
                readable(images, &u).then(|| (u, int(i, "width"), int(i, "height")))
            });
            let url = web(s(e, "url")).or_else(|| web(s(data, "url")));
            Some(Embed::Card { site: plain(s(data, "site_name"), 60), title, text, url, image })
        }
        "image" => {
            let raw = s(e, "url");
            let url = web(raw)?;
            let dims = images.and_then(|m| m.get(raw)).unwrap_or(&Value::Null);
            Some(Embed::Image { url, width: int(dims, "width"), height: int(dims, "height"), readable: readable(images, raw) })
        }
        "permalink" => {
            let post = data.get("post")?;
            if s(post, "type") == "burn_on_read" {
                return None; // never quote a burn-on-read message
            }
            let cards = crate::cards::parse(&post["props"]["attachments"]);
            let said = s(post, "message").lines().map(str::trim).find(|l| !l.is_empty()).or_else(|| crate::cards::summary(&cards)).unwrap_or("");
            let text = plain(said, 200);
            let user = s(post, "user_id").to_string();
            if text.is_empty() || api::safe_id(&user).is_err() {
                return None;
            }
            Some(Embed::Quote { user, channel: plain(s(data, "channel_display_name"), 60), text, bot: BotProps::from_json(&post["props"]) })
        }
        _ => None, // "link" (nothing to show); "message_attachment" is drawn from the post's props (see `cards`)
    }
}

/// The address of the server's image proxy for `target`, or None when `target` is not a plain web address. The target is percent-encoded
/// as one query value, so nothing in it can add parameters or change the path.
#[cfg(test)]
pub fn proxy_url(base: &str, target: &str) -> Option<String> {
    proxy_urls(base, target).into_iter().next()
}

/// The ways to write the proxy request: the target fully percent-encoded (what the web app sends), then with `:` and `/` left as they
/// are (some servers or the proxies in front of them parse the query themselves), then not encoded at all (only for a target that has
/// no characters that would end or alter the query). The first is tried first; the others only after a "cannot be parsed" answer.
pub fn proxy_urls(base: &str, target: &str) -> Vec<String> {
    let Some(target) = web(target) else { return Vec::new() };
    let base = base.trim_end_matches('/');
    let full: String = url::form_urlencoded::byte_serialize(target.as_bytes()).collect();
    let mut v = vec![format!("{base}/api/v4/image?url={full}")];
    v.push(format!("{base}/api/v4/image?url={}", full.replace("%3A", ":").replace("%2F", "/")));
    if !target.contains(['&', '#', '+', '%', ' ', '?', ';']) {
        v.push(format!("{base}/api/v4/image?url={target}"));
    }
    v.dedup(); // (for a plain address the second and third forms are the same text)
    v
}

/// The address behind a picture-map key made by `key`.
pub fn target_of(key: &str) -> Option<&str> {
    key.strip_prefix(KEY_PREFIX).or_else(|| key.strip_prefix(ICON_PREFIX))
}

/// Keys of webhook pictures: apart from link pictures of the same address, as they are decoded small.
const ICON_PREFIX: &str = "icon:";
const DIRECT_ICON_PREFIX: &str = "direct-icon:";

pub(crate) fn is_icon_key(key: &str) -> bool {
    key.starts_with(ICON_PREFIX) || key.starts_with(DIRECT_ICON_PREFIX)
}

/// Decode what a link or webhook picture's address answered, at the size its key is for.
pub fn decode_for(key: &str, bytes: &[u8]) -> Result<crate::media::Rgba, String> {
    crate::media::decode(bytes, if is_icon_key(key) { &crate::media::ICON } else { &crate::media::PICTURE })
}

fn key(url: &str) -> String {
    format!("{KEY_PREFIX}{url}")
}

// ---- drawing ----

/// At most this many clicks on "Load" are remembered; then the older ones are forgotten (a picture already loaded stays).
const MAX_ALLOWED: usize = 256;

/// The previews of a message. An unknown author of a quoted message is pushed to `ask`.
pub fn draw(ui: &mut egui::Ui, p: &Post, v: &PostView, ask: &mut Vec<String>) {
    if p.saved_copy {
        return; // perhaps only this server cannot be reached: other sites are not asked about its messages meanwhile
    }
    // YouTube videos get their own card (spec 039); the server's plain preview of the same link is not drawn twice
    // a burn-on-read post loads no picture from elsewhere (the sender picks the address)
    let burn = crate::priority::is_burn(p);
    let videos = if burn || crate::settings::hide_link_previews() { Vec::new() } else {
        // (the text is compared: a plain or emoji-only edit leaves the old entry behind; plain and very long texts have none)
        let in_text = v.prepared.borrow().get(&p.id).filter(|c| c.text == p.message).map_or_else(|| youtube::in_text(&p.message), |c| c.videos.clone());
        youtube::with_previews(in_text, &p.metadata.embeds)
    };
    youtube::draw(ui, &p.id, &videos, &p.metadata.embeds, v);
    crate::social::draw(ui, p, v);
    // images written in the message: nothing is fetched before a click, whatever the settings say about link pictures
    if !burn && !crate::settings::hide_inline_images() {
        for u in v.prepared.borrow().get(&p.id).filter(|c| c.text == p.message).map_or(&[][..], |c| &c.images) {
            // (one the server also made a preview of is drawn below)
            if !p.metadata.embeds.iter().any(|e| matches!(e, Embed::Image { url, .. } if url == u)) {
                picture(ui, v, u, 0, 0, true);
            }
        }
    }
    for e in &p.metadata.embeds {
        match e {
            Embed::Card { .. } if crate::settings::hide_link_previews() => continue,
            Embed::Image { .. } if burn || crate::settings::hide_inline_images() => continue,
            _ => {}
        }
        if let Embed::Card { url: Some(u), .. } = e
            && youtube::parse(u).is_some_and(|x| videos.iter().any(|y| y.id == x.id))
        {
            continue;
        }
        let width = ui.available_width().clamp(48.0, 420.0);
        match e {
            Embed::Card { site, title, text, url, image } => {
                frame().show(ui, |ui| {
                    ui.set_max_width(width - 20.0);
                    // the site name is the third party's own claim: the real host (from the address) is always shown with it
                    let host = url.as_deref().map(host_of).unwrap_or_default();
                    let head = match (site.is_empty(), host.is_empty()) {
                        (false, false) => format!("{site} ({host})"),
                        (false, true) => site.clone(),
                        _ => host,
                    };
                    if !head.is_empty() {
                        ui.label(RichText::new(head).size(11.0).color(pal().faint));
                    }
                    match (title.is_empty(), url) {
                        (false, Some(u)) => guarded_link(ui, v, RichText::new(title).strong(), title, u),
                        (false, None) => {
                            ui.label(RichText::new(title).strong().color(pal().body));
                        }
                        _ => {}
                    }
                    if !text.is_empty() {
                        ui.label(RichText::new(text).size(12.5).color(pal().muted));
                    }
                    if let Some((u, w, h)) = image.as_ref().filter(|_| !burn) {
                        picture(ui, v, u, *w, *h, false);
                    }
                });
            }
            Embed::Image { url, width: w, height: h, readable } => {
                ui.label(RichText::new(clean_to(url, 90)).size(11.5).color(pal().faint));
                if *readable {
                    picture(ui, v, url, *w, *h, false);
                } else {
                    ui.label(RichText::new("A picture in a format this app cannot show: open the link to see it.").size(11.0).color(pal().faint));
                }
            }
            Embed::Quote { user, channel, text, bot } => {
                if !v.names.contains_key(user) {
                    ask.push(user.clone());
                }
                frame().show(ui, |ui| {
                    ui.set_max_width(width - 20.0);
                    let who = bot.name(v.caps).map_or_else(|| v.names.get(user).map_or_else(|| "Someone".to_string(), |n| clean_name(n)), str::to_string);
                    let place = if channel.is_empty() { String::new() } else { format!(" in {channel}") };
                    ui.horizontal_wrapped(|ui| {
                        if bot.bot {
                            crate::botpost::tag(ui);
                        }
                        ui.label(RichText::new(format!("{who}{place}")).size(11.0).color(pal().faint));
                    });
                    ui.label(RichText::new(text).size(12.5).color(pal().body));
                });
            }
        }
    }
}

/// A link whose words are a third party's: words that name another site than the link goes to are asked about, like a message link.
pub fn guarded_link(ui: &mut egui::Ui, v: &PostView, words: RichText, title: &str, url: &str) {
    watch(&mut v.guard.borrow_mut(), &mut v.prepared.borrow_mut(), title, url);
    ui.hyperlink_to(words, url);
}

fn watch<T>(guard: &mut HashMap<String, String>, prepared: &mut HashMap<String, T>, title: &str, url: &str) {
    if !markdown::disguises(title, url) {
        return;
    }
    if guard.len() > 4000 {
        // bounded, as in `post_view`: prepared messages go too, so they are prepared again and their links watched again
        guard.clear();
        prepared.clear();
    }
    guard.insert(url.to_string(), title.to_string());
}

pub fn frame() -> egui::Frame {
    egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border)).corner_radius(8).inner_margin(Margin::same(8))
}

/// Prefix of the picture-map key (and of the consent entry) for a picture loaded directly.
pub const DIRECT_PREFIX: &str = "direct:";

/// The address behind a picture-map key made by `direct_key`.
pub fn direct_target(key: &str) -> Option<&str> {
    key.strip_prefix(DIRECT_PREFIX).or_else(|| key.strip_prefix(DIRECT_ICON_PREFIX))
}

fn direct_key(url: &str) -> String {
    format!("{DIRECT_PREFIX}{url}")
}

/// A key of a picture that comes from a link (proxied or direct), as opposed to a file of the server.
pub fn is_link_key(key: &str) -> bool {
    target_of(key).is_some() || direct_target(key).is_some()
}

/// The address for a direct load, or None when it is not allowed: `https` only, port 443 only, no user info, a real host NAME (no IP
/// literal, no `localhost`, no single-label or local-network names such as `.local`, `.internal`, `.lan`). The addresses the name
/// resolves to are checked again, at connection time, by `public_ip` (see `api::direct_image`).
pub fn direct_ok(target: &str) -> Option<String> {
    let u = url::Url::parse(target).ok()?;
    if u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() || u.port().is_some() {
        return None;
    }
    let url::Host::Domain(host) = u.host()? else { return None };
    let local = host == "localhost" || [".localhost", ".local", ".internal", ".lan", ".home.arpa", ".localdomain", ".intranet", ".corp", ".home"].iter().any(|s| host.ends_with(s));
    if local || host.ends_with('.') || !host.contains('.') || host.parse::<std::net::IpAddr>().is_ok() || host.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    web(u.as_str())
}

/// May a direct load connect to this address? Only the public internet: not loopback, private, link-local, unique-local, shared
/// (CGNAT), multicast, unspecified, documentation, benchmarking, reserved or transition-mechanism addresses; v4-mapped v6 follows the v4 rules.
pub fn public_ip(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            !(a.is_unspecified()
                || a.is_loopback()
                || a.is_private()
                || a.is_link_local()
                || a.is_broadcast()
                || a.is_multicast()
                || o[0] == 0
                || (o[0] == 100 && (o[1] & 0xc0) == 64) // 100.64.0.0/10 shared address space
                || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0.0/24 protocol assignments
                || (o[0] == 192 && o[1] == 0 && o[2] == 2) // documentation
                || (o[0] == 198 && o[1] == 51 && o[2] == 100)
                || (o[0] == 203 && o[1] == 0 && o[2] == 113)
                || (o[0] == 198 && (o[1] & 0xfe) == 18) // 198.18.0.0/15 benchmarking
                || o[0] >= 240) // reserved
        }
        IpAddr::V6(a) => {
            if let Some(v4) = a.to_ipv4_mapped() {
                return public_ip(IpAddr::V4(v4));
            }
            let s = a.segments();
            // only global unicast 2000::/3, minus Teredo, documentation and 6to4 (which embed other addresses)
            (s[0] & 0xe000) == 0x2000 && !(s[0] == 0x2001 && (s[1] < 0x0200 || s[1] == 0x0db8)) && s[0] != 0x2002 && (s[0] & 0xfff0) != 0x3ff0
        }
    }
}

/// What a link picture is doing, as far as drawing cares.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pic {
    Loading,
    Ready,
    Missing,
}

/// What to do for one link picture (the keys are the picture-map keys).
#[derive(Clone, Debug, PartialEq)]
pub enum Plan {
    Show(String),
    Wait(String),
    Fetch(String),
    /// Nothing is fetched until the user clicks (the "Load preview image" button).
    Ask,
    /// Same, for a server without an image proxy: the click loads the picture straight from its site.
    AskDirect,
    /// The server's proxy could not give it. `can_direct`: the host is on the allow-list for a direct load (a click).
    ProxyFailed { can_direct: bool },
    DirectFailed,
}

/// The state machine of a link picture, pure. `proxy` and `direct` are the states under the two keys; `proxy_click` and `direct_click`
/// say whether the user chose a proxied or a direct load; `auto` loads through the proxy without a click, and straight from the image host if the proxy fails (YouTube cards).
/// A direct load never starts for an address that `direct_ok` refuses (only public `https` domain names); it starts by itself only for a YouTube card
/// whose proxy failed, or when the server has no proxy and the user left "Load link pictures straight from their sites" on; otherwise from a click.
pub fn plan(url: &str, proxy: Option<Pic>, direct: Option<Pic>, proxy_click: bool, direct_click: bool, auto: bool) -> Plan {
    let can_direct = direct_ok(url).is_some();
    match direct {
        Some(Pic::Ready) => return Plan::Show(direct_key(url)),
        Some(Pic::Loading) => return Plan::Wait(direct_key(url)),
        Some(Pic::Missing) => return Plan::DirectFailed,
        None if direct_click && can_direct => return Plan::Fetch(direct_key(url)),
        None => {}
    }
    match proxy {
        Some(Pic::Ready) => Plan::Show(key(url)),
        Some(Pic::Loading) => Plan::Wait(key(url)),
        // a YouTube card (`auto`) goes straight to the allow-listed image host when the server's proxy cannot give the picture
        Some(Pic::Missing) if auto && can_direct => Plan::Fetch(direct_key(url)),
        Some(Pic::Missing) => Plan::ProxyFailed { can_direct },
        None if auto || proxy_click => Plan::Fetch(key(url)),
        None => Plan::Ask,
    }
}

/// The plan when the server has no image proxy. `auto_direct`: the setting "Load link pictures straight from their sites" (default on).
/// `card_auto`: a YouTube card's thumbnail, which always loads by itself (it did before the setting existed, and the help says so).
pub fn plan_no_proxy(url: &str, direct: Option<Pic>, direct_click: bool, auto_direct: bool, card_auto: bool) -> Plan {
    match direct {
        Some(Pic::Ready) => Plan::Show(direct_key(url)),
        Some(Pic::Loading) => Plan::Wait(direct_key(url)),
        Some(Pic::Missing) => Plan::DirectFailed,
        None if direct_ok(url).is_none() => Plan::ProxyFailed { can_direct: false },
        None if auto_direct || card_auto || direct_click => Plan::Fetch(direct_key(url)),
        None => Plan::AskDirect,
    }
}

/// A server without an image proxy, and an address this computer will not load by itself: there is nothing a click could do.
fn unloadable(url: &str, no_proxy: bool) -> bool {
    no_proxy && direct_ok(url).is_none()
}

fn pic_of(s: Option<&PicState>) -> Option<Pic> {
    s.map(|s| match s {
        PicState::Loading => Pic::Loading,
        PicState::Ready(_) => Pic::Ready,
        PicState::Missing | PicState::Animated(_) => Pic::Missing,
    })
}

/// `click_only`: never start a direct load by itself, even when the server has no image proxy and the setting allows it for link pictures.
/// A picture of a host I listed in the settings counts as clicked (never as clicked to go around the server's proxy).
fn plan_for(v: &PostView, url: &str, auto: bool, click_only: bool) -> Plan {
    let clicks = v.previews.borrow();
    let listed = crate::settings::picture_host(url);
    if v.caps.no_image_proxy {
        // nothing to ask the proxy: go directly (a failed direct load stays failed until "Try again")
        return plan_no_proxy(url, pic_of(v.files.get(&direct_key(url))), listed || clicks.contains(&direct_key(url)), !click_only && DIRECT_AUTO.load(std::sync::atomic::Ordering::Relaxed), auto);
    }
    plan(url, pic_of(v.files.get(&key(url))), pic_of(v.files.get(&direct_key(url))), listed || clicks.contains(url), clicks.contains(&direct_key(url)), auto)
}

/// "Try again" clicks leave the address here for the app (it owns the picture map and the consent set).
fn retry_id() -> egui::Id {
    egui::Id::NULL.with("preview_retry")
}

pub fn take_retries(ctx: &egui::Context) -> Vec<String> {
    ctx.data_mut(|d| d.remove_temp::<Vec<String>>(retry_id())).unwrap_or_default()
}

/// Forget what happened to one link picture (state of both loads, and the direct-load choice), so it can be tried again.
pub fn forget(url: &str, files: &mut HashMap<String, PicState>, clicks: &mut HashSet<String>) {
    REASONS.with_borrow_mut(|r| r.retain(|(k, _)| *k != key(url) && *k != direct_key(url))); // an old reason must not outlive the retry
    files.remove(&key(url));
    files.remove(&direct_key(url));
    clicks.remove(&direct_key(url)); // (the choice to load through the proxy stays: Try again fetches at once)
}

/// Mirrors `!Settings::ask_before_direct_pictures` for the drawing code.
static DIRECT_AUTO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn set_direct_auto(v: bool) {
    DIRECT_AUTO.store(v, std::sync::atomic::Ordering::Relaxed);
}

thread_local! {
    /// Why the last load of a link picture failed, by picture key (a few dozen at most), for the card to show: without it a server that
    /// answers oddly is a mystery. Only the UI thread's: a worker sends its reason with the answer, so a late one of another server is dropped.
    static REASONS: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The reasons of one session are not the next one's.
pub fn forget_failures() {
    REASONS.with_borrow_mut(Vec::clear);
}

pub fn note_failure(key: &str, why: &str) {
    crate::store::debug(|| {
        // the host only (an address is taken from message text)
        let host = target_of(key).or_else(|| direct_target(key)).and_then(|t| url::Url::parse(t).ok()).and_then(|u| u.host_str().map(str::to_string));
        format!("picture from {} failed: {why}", host.as_deref().unwrap_or("(not a link)"))
    });
    REASONS.with_borrow_mut(|r| {
        r.retain(|(k, _)| k != key);
        r.push((key.to_string(), clean_to(why, 200)));
        if r.len() > 60 {
            r.remove(0);
        }
    });
}

pub fn why(key: &str) -> Option<String> {
    REASONS.with_borrow(|r| r.iter().find(|(k, _)| k == key).map(|(_, w)| w.clone()))
}

/// What to say, and the buttons, when a picture could not be had: never a dead end.
pub fn failure_ui(ui: &mut egui::Ui, v: &PostView, url: &str, plan: &Plan) {
    let text = match plan {
        Plan::ProxyFailed { .. } => "Your server could not fetch this picture (its image proxy may be switched off, or it is not a picture format this app reads: PNG, JPEG, GIF or WebP).",
        _ => "This picture could not be loaded.",
    };
    ui.label(RichText::new(text).size(12.0).color(pal().muted));
    let k = if matches!(plan, Plan::DirectFailed) { direct_key(url) } else { key(url) };
    if let Some(w) = why(&k) {
        ui.label(RichText::new(format!("Reason: {w}")).size(11.0).color(pal().faint));
    }
    ui.horizontal_wrapped(|ui| {
        if ui.button("Try again").clicked() && !v.modal_open {
            ui.ctx().data_mut(|d| d.get_temp_mut_or_default::<Vec<String>>(retry_id()).push(url.to_string()));
            ui.ctx().request_repaint();
        }
        if let Plan::ProxyFailed { can_direct: true } = plan {
            let host = host_of(url);
            if ui.button(format!("Load directly from {host} (that site will see your address)")).clicked() && !v.modal_open {
                v.previews.borrow_mut().insert(direct_key(url)); // (no cap: only a failed picture shows this button)
            }
        }
    });
}

/// A preview picture: a button until clicked, then fetched through the server's proxy. If that fails the picture's place stays, with
/// the reason and a way to retry (and, for a few well-known thumbnail hosts, to load it directly). `click_only`: see `plan_for`.
pub fn picture(ui: &mut egui::Ui, v: &PostView, url: &str, w: i64, h: i64, click_only: bool) {
    let (w, h) = media::fit_size(w, h, ui.available_width().clamp(48.0, 360.0), 240.0);
    let plan = plan_for(v, url, false, click_only);
    // an image written in a message takes one line until it is asked for (there may be several)
    if click_only {
        if unloadable(url, v.caps.no_image_proxy) {
            ui.label(RichText::new("This image cannot be loaded: your server has no image proxy, and only https addresses with a host name and the usual port are loaded directly.").size(11.0).color(pal().faint));
            return;
        }
        if matches!(plan, Plan::Ask | Plan::AskDirect) {
            ask(ui, v, url, plan == Plan::AskDirect, None);
            return;
        }
    }
    // a failure needs room for its message and buttons, on screen or off
    let h = if matches!(plan, Plan::ProxyFailed { .. } | Plan::DirectFailed) { h.max(100.0) } else { h };
    let slot = egui::Rect::from_min_size(ui.cursor().min, vec2(w, h));
    if !ui.is_rect_visible(slot) {
        ui.allocate_space(vec2(w, h));
        return;
    }
    match &plan {
        Plan::Show(k) => {
            v.seen_files.borrow_mut().push(k.clone());
            if let Some(PicState::Ready(t)) = v.files.get(k) {
                ui.add(egui::Image::new((t.id(), t.resolution_vec2())).fit_to_exact_size(vec2(w, h)).corner_radius(8));
            }
        }
        Plan::Wait(k) => {
            v.seen_files.borrow_mut().push(k.clone());
            placeholder(ui, w, h, "Loading preview…");
        }
        Plan::Fetch(k) => {
            v.seen_files.borrow_mut().push(k.clone());
            v.want_files.borrow_mut().push((k.clone(), Want::Picture));
            placeholder(ui, w, h, "Loading preview…");
        }
        Plan::Ask | Plan::AskDirect => ask(ui, v, url, plan == Plan::AskDirect, Some((w, h))),
        Plan::ProxyFailed { .. } | Plan::DirectFailed => {
            // the picture's place stays (same size), so the card keeps its shape and its buttons
            egui::Frame::new().fill(pal().panel).corner_radius(8).inner_margin(Margin::same(8)).show(ui, |ui| {
                ui.set_min_size(vec2((w - 16.0).max(1.0), (h - 16.0).max(1.0)));
                ui.set_max_width((w - 16.0).max(1.0));
                failure_ui(ui, v, url, &plan);
            });
        }
    }
}

/// The button that asks for a picture, and who will see the request. `size`: a preview's, held in place; None: one line.
fn ask(ui: &mut egui::Ui, v: &PostView, url: &str, direct: bool, size: Option<(f32, f32)>) {
    let host = host_of(url);
    let label = if size.is_some() { "Load preview image" } else { "Load image" };
    let button = egui::Button::new(RichText::new(label).color(pal().body)).fill(pal().panel).stroke(Stroke::new(1.0, pal().border)).corner_radius(8);
    let from = if direct {
        format!("Your server has no image proxy: loaded straight from {host}, which will see your address.")
    } else {
        format!("From {host}, fetched by your server so that site does not see you.")
    };
    let note = RichText::new(from).size(11.0).color(pal().faint);
    let clicked = match size {
        Some((w, h)) => {
            let r = ui.add_sized([w, h], button);
            ui.label(note);
            r.clicked()
        }
        None => ui.horizontal_wrapped(|ui| {
            let r = ui.add(button);
            ui.label(note);
            r.clicked()
        }).inner,
    };
    if clicked && !v.modal_open {
        allow(&mut v.previews.borrow_mut(), if direct { direct_key(url) } else { url.to_string() });
    }
}

fn allow(clicks: &mut HashSet<String>, key: String) {
    if clicks.len() >= MAX_ALLOWED {
        clicks.clear();
    }
    clicks.insert(key);
}

/// The plan for a webhook's override picture, which loads by itself: through the server's proxy ONLY when it has one (a failure never
/// falls back to the other site), else directly under the same rules as link pictures.
fn icon_plan(url: &str, proxy: Option<Pic>, direct: Option<Pic>, no_proxy: bool, auto_direct: bool) -> Plan {
    let plan = match no_proxy {
        true => plan_no_proxy(url, direct, false, auto_direct, false),
        false => plan(url, proxy, None, true, false, false),
    };
    // the same plan under the icon keys
    let own = |k: String| match direct_target(&k) {
        Some(u) => format!("{DIRECT_ICON_PREFIX}{u}"),
        None => format!("{ICON_PREFIX}{url}"),
    };
    match plan {
        Plan::Show(k) => Plan::Show(own(k)),
        Plan::Wait(k) => Plan::Wait(own(k)),
        Plan::Fetch(k) => Plan::Fetch(own(k)),
        p => p,
    }
}

/// Draw a webhook's override picture (decoded square) into `rect`. False: not (yet) there, the caller draws initials.
pub fn icon(ui: &mut egui::Ui, v: &PostView, url: &str, rect: egui::Rect) -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let no_proxy = v.caps.no_image_proxy;
    let (proxied, direct) = (format!("{ICON_PREFIX}{url}"), format!("{DIRECT_ICON_PREFIX}{url}"));
    let plan = icon_plan(url, pic_of(v.files.get(&proxied)), pic_of(v.files.get(&direct)), no_proxy, DIRECT_AUTO.load(Relaxed));
    // drawn, whatever its state (a failed one too): never evicted, and so never refetched, while on screen
    v.seen_files.borrow_mut().push(if no_proxy { direct } else { proxied });
    match plan {
        Plan::Show(k) => {
            let Some(PicState::Ready(t)) = v.files.get(&k) else { return false };
            egui::Image::new((t.id(), t.resolution_vec2())).corner_radius(8).paint_at(ui, rect);
            true
        }
        Plan::Fetch(k) => {
            v.want_files.borrow_mut().push((k, Want::Picture));
            false
        }
        _ => false,
    }
}

/// The picture of a YouTube card, drawn into `rect`: loaded by itself: through the server's image proxy, else straight from the allow-listed
/// image host (see `plan`). The card works without it. A 4:3 thumbnail has bars above and below the
/// 16:9 picture: they are cropped. Returns what happened, so the card can show a failure line.
pub fn thumbnail(ui: &mut egui::Ui, v: &PostView, url: &str, rect: egui::Rect) -> Plan {
    let plan = plan_for(v, url, true, false);
    match &plan {
        Plan::Show(k) => {
            v.seen_files.borrow_mut().push(k.clone());
            if let Some(PicState::Ready(t)) = v.files.get(k) {
                let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.125), egui::pos2(1.0, 0.875));
                egui::Image::new((t.id(), t.resolution_vec2())).uv(uv).corner_radius(8).paint_at(ui, rect);
            }
        }
        Plan::Wait(k) => v.seen_files.borrow_mut().push(k.clone()),
        Plan::Fetch(k) => {
            v.seen_files.borrow_mut().push(k.clone());
            v.want_files.borrow_mut().push((k.clone(), Want::Picture));
        }
        _ => {}
    }
    plan
}

fn placeholder(ui: &mut egui::Ui, w: f32, h: f32, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(8), pal().panel);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(12.0), pal().faint);
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_long_host_keeps_its_end() {
        use super::{HOST_MAX, host_of};
        assert_eq!(host_of("https://cdn.example.com/a.png"), "cdn.example.com");
        let shown = host_of(&format!("https://your-bank.com.{}.evil.example/p", ["a"; 4].map(|a| a.repeat(60)).join(".")));
        assert!(shown.starts_with('…') && shown.ends_with(".evil.example") && shown.chars().count() == HOST_MAX + 1, "{shown}");
        assert_eq!(host_of("not a url"), "");
    }

    #[test]
    fn a_full_link_guard_forgets_the_prepared_messages_with_it() {
        let mut guard: super::HashMap<String, String> = (0..4001).map(|i| (i.to_string(), String::new())).collect();
        let mut prepared: super::HashMap<String, ()> = [("p".to_string(), ())].into();
        super::watch(&mut guard, &mut prepared, "bank.com", "https://evil.com");
        assert!(prepared.is_empty() && guard.len() == 1 && guard.contains_key("https://evil.com"));
    }

    use super::*;
    use serde_json::json;

    #[test]
    fn without_a_proxy_some_addresses_cannot_be_loaded_at_all() {
        for u in ["http://x.example.com/a.png", "https://93.184.216.34/a.png", "https://x.example.com:8443/a.png"] {
            assert!(unloadable(u, true) && !unloadable(u, false), "{u}");
        }
        assert!(!unloadable("https://x.example.com/a.png", true));
    }

    #[test]
    fn a_webhook_picture_never_goes_around_the_server_proxy() {
        let u = "https://img.example.com/i.png";
        let (proxied, direct) = (format!("icon:{u}"), format!("direct-icon:{u}"));
        assert_eq!(icon_plan(u, None, None, false, true), Plan::Fetch(proxied.clone()));
        assert!(target_of(&proxied) == Some(u) && direct_target(&direct) == Some(u) && is_icon_key(&proxied) && is_icon_key(&direct) && !is_icon_key(&key(u)));
        assert_eq!(icon_plan(u, Some(Pic::Missing), None, false, true), Plan::ProxyFailed { can_direct: true }, "no direct load");
        assert_eq!(icon_plan(u, None, None, true, true), Plan::Fetch(direct));
        assert_eq!(icon_plan(u, None, None, true, false), Plan::AskDirect, "the setting is honoured");
        assert_eq!(icon_plan("https://127.0.0.1/i.png", None, None, true, true), Plan::ProxyFailed { can_direct: false });
    }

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
        assert_eq!(parse(&m), [Embed::Image { url: "https://a.com/x.png".into(), width: 0, height: -1, readable: true }]);
    }

    #[test]
    fn at_most_three_are_kept_and_sizes_come_from_images() {
        let many: Vec<Value> = (0..50).map(|i| json!({"type":"image","url":format!("https://a.com/{i}.png")})).collect();
        assert_eq!(parse(&json!({"embeds": many})).len(), MAX_EMBEDS);
        let m = json!({"embeds":[{"type":"image","url":"https://a.com/x.png"}],"images":{"https://a.com/x.png":{"width":640,"height":480,"format":"png"}}});
        assert_eq!(parse(&m), [Embed::Image { url: "https://a.com/x.png".into(), width: 640, height: 480, readable: true }]);
        for (format, reads) in [("jpeg", true), ("gif", false), ("webp", true), ("svg", false), ("tiff", false)] {
            let m = json!({"embeds":[{"type":"image","url":"https://a.com/x"}],"images":{"https://a.com/x":{"format":format}}});
            assert!(matches!(parse(&m)[..], [Embed::Image { readable, .. }] if readable == reads), "{format}");
            // a card's picture that would be refused is not offered at all
            let m = json!({"embeds":[{"type":"opengraph","data":{"title":"t","images":[{"url":"https://a.com/x"}]}}],"images":{"https://a.com/x":{"format":format}}});
            assert!(matches!(&parse(&m)[..], [Embed::Card { image, .. }] if image.is_some() == reads), "{format}");
        }
    }

    #[test]
    fn the_click_after_the_last_remembered_one_still_counts() {
        let mut clicks: HashSet<String> = (0..MAX_ALLOWED).map(|i| i.to_string()).collect();
        allow(&mut clicks, "new".into());
        assert_eq!(clicks, ["new".to_string()].into());
    }

    #[test]
    fn the_unknown_author_of_a_quoted_message_is_looked_up() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        let frame = |app: &mut App| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), ..Default::default() };
            ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
        };
        frame(&mut app);
        app.posts.last_mut().unwrap().metadata.embeds = parse(&json!({"embeds":[{"type":"permalink","data":{"post":{"user_id":"stranger","message":"hi"}}}]}));
        frame(&mut app);
        assert!(app.lookups.asked.contains("stranger"));
    }

    #[test]
    fn a_permalink_becomes_a_quote_with_its_first_line() {
        let m = json!({"embeds":[{"type":"permalink","data":{"channel_display_name":"Town Square","post":{"user_id":"abc123","message":"\n  first line\nsecond"}}}]});
        assert_eq!(parse(&m), [Embed::Quote { user: "abc123".into(), channel: "Town Square".into(), text: "first line".into(), bot: Default::default() }]);
        let mut hook = m.clone();
        hook["embeds"][0]["data"]["post"]["props"] = serde_json::json!({"from_webhook": "true"});
        assert!(matches!(&parse(&hook)[..], [Embed::Quote { bot, .. }] if bot.bot));
        let mut burn = m.clone();
        burn["embeds"][0]["data"]["post"]["type"] = serde_json::json!("burn_on_read");
        assert!(parse(&burn).is_empty(), "a burn-on-read message is never quoted");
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
    fn direct_loads_need_a_public_looking_https_name_on_port_443() {
        for ok in ["https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg", "https://www.meshamerica.com/a.png?x=1", "https://I.YTIMG.COM/a.jpg", "https://i.ytimg.com:443/a.jpg", "https://i.ytimg.com.evil.com/a.jpg"] {
            assert!(direct_ok(ok).is_some(), "{ok}"); // (a look-alike is just another public host; the user sees its name on the button)
        }
        for bad in [
            "https://user@example.com/a.jpg",
            "https://user:pw@example.com/a.jpg",
            "https://example.com@127.0.0.1/a.jpg",
            "https://example.com:8443/a.jpg",
            "https://example.com:80/a.jpg",
            "http://example.com/a.jpg",
            "ftp://example.com/a.jpg",
            "file:///etc/passwd",
            "https://127.0.0.1/a.jpg",
            "https://10.0.0.1/a.jpg",
            "https://[::1]/a.jpg",
            "https://[::ffff:127.0.0.1]/a.jpg",
            "https://2130706433/a.jpg",
            "https://0x7f.0.0.1/a.jpg",
            "https://localhost/a.jpg",
            "https://foo.localhost/a.jpg",
            "https://printer.local/a.jpg",
            "https://nas.lan/a.jpg",
            "https://db.internal/a.jpg",
            "https://router.home.arpa/a.jpg",
            "https://intranet/a.jpg",
            "https://example.com./a.jpg",
            "https://1.2.3.4/a.jpg",
            "not a url",
            "",
        ] {
            assert!(direct_ok(bad).is_none(), "{bad}");
        }
        assert!(direct_ok(&format!("https://example.com/{}", "x".repeat(3000))).is_none());
    }

    #[test]
    fn only_public_addresses_may_be_connected_to() {
        let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap();
        for ok in ["8.8.8.8", "1.1.1.1", "93.184.216.34", "172.32.0.1", "100.63.255.255", "100.128.0.1", "198.17.0.1", "198.20.0.1", "2606:4700::1111", "2a00:1450:4001::1", "::ffff:8.8.8.8"] {
            assert!(public_ip(ip(ok)), "{ok}");
        }
        for bad in [
            "0.0.0.0", "0.1.2.3", "127.0.0.1", "127.255.255.254", "10.0.0.1", "172.16.0.1", "172.31.255.255", "192.168.1.1", "169.254.169.254", "169.254.0.1",
            "100.64.0.1", "100.127.255.255", "192.0.0.1", "192.0.0.255", "192.0.2.1", "198.51.100.7", "203.0.113.9", "198.18.0.1", "198.19.255.255", "224.0.0.1",
            "239.255.255.255", "240.0.0.1", "255.255.255.255", "::", "::1", "fe80::1", "fc00::1", "fd12:3456::1", "ff02::1", "::ffff:127.0.0.1", "::ffff:10.1.2.3",
            "::ffff:169.254.169.254", "::ffff:0.0.0.0", "::192.168.0.1", "64:ff9b::7f00:1", "2001:db8::1", "2001::1", "2001:2::1", "3fff::1", "2002:7f00:1::1", "100::1",
        ] {
            assert!(!public_ip(ip(bad)), "{bad}");
        }
    }

    #[test]
    fn a_failed_picture_is_never_a_dead_end() {
        let yt = "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg";
        let other = "https://img.example.com/p.png";
        // a card picture: asks first, then loads through the proxy, then fails with the way out
        assert_eq!(plan(other, None, None, false, false, false), Plan::Ask);
        assert_eq!(plan(other, None, None, true, false, false), Plan::Fetch(key(other)));
        assert_eq!(plan(other, Some(Pic::Loading), None, true, false, false), Plan::Wait(key(other)));
        assert_eq!(plan(other, Some(Pic::Missing), None, true, false, false), Plan::ProxyFailed { can_direct: true });
        assert_eq!(plan("https://127.0.0.1/p.png", Some(Pic::Missing), None, true, false, false), Plan::ProxyFailed { can_direct: false });
        // a YouTube thumbnail loads by itself through the proxy
        assert_eq!(plan(yt, None, None, false, false, true), Plan::Fetch(key(yt)));
        assert_eq!(plan(yt, Some(Pic::Ready), None, false, false, true), Plan::Show(key(yt)));
        // a YouTube card tries the image host by itself when the proxy failed; an ordinary card never does
        assert_eq!(plan(yt, Some(Pic::Missing), None, false, false, true), Plan::Fetch(direct_key(yt)));
        assert_eq!(plan(other, Some(Pic::Missing), None, false, false, false), Plan::ProxyFailed { can_direct: true });
        // the direct load needs the click, and only exists for allow-listed hosts
        assert_eq!(plan(yt, Some(Pic::Missing), None, true, true, true), Plan::Fetch(direct_key(yt)));
        assert_eq!(plan(other, Some(Pic::Missing), None, true, true, false), Plan::Fetch(direct_key(other)));
        // never a direct load for an address that is not allowed, even with the click recorded
        assert_eq!(plan("https://127.0.0.1/p.png", Some(Pic::Missing), None, true, true, false), Plan::ProxyFailed { can_direct: false });
        assert_eq!(plan(yt, Some(Pic::Missing), Some(Pic::Loading), true, true, true), Plan::Wait(direct_key(yt)));
        assert_eq!(plan(yt, Some(Pic::Missing), Some(Pic::Ready), true, true, true), Plan::Show(direct_key(yt)));
        assert_eq!(plan(yt, Some(Pic::Missing), Some(Pic::Missing), true, true, true), Plan::DirectFailed);
        // "Try again" forgets both loads and both choices: back to the start
        let mut files = HashMap::new();
        files.insert(key(yt), PicState::Missing);
        files.insert(direct_key(yt), PicState::Missing);
        files.insert("other".to_string(), PicState::Missing);
        let mut clicks: HashSet<String> = [other.to_string(), direct_key(yt), "keep".to_string()].into();
        forget(yt, &mut files, &mut clicks);
        assert_eq!((files.len(), clicks.len()), (1, 2));
        assert_eq!(plan(other, None, None, true, false, false), Plan::Fetch(key(other))); // a card picture refetches at once
        assert_eq!(plan(yt, None, None, false, false, true), Plan::Fetch(key(yt)));
    }

    #[test]
    fn without_a_proxy_the_setting_decides_between_loading_and_asking() {
        let u = "https://img.example.com/p.png";
        assert_eq!(plan_no_proxy(u, None, false, true, false), Plan::Fetch(direct_key(u)));
        assert_eq!(plan_no_proxy(u, None, false, false, false), Plan::AskDirect);
        assert_eq!(plan_no_proxy(u, None, true, false, false), Plan::Fetch(direct_key(u)));
        assert_eq!(plan_no_proxy(u, Some(Pic::Missing), true, true, false), Plan::DirectFailed);
        assert_eq!(plan_no_proxy(u, Some(Pic::Ready), false, false, false), Plan::Show(direct_key(u)));
        // a YouTube card's thumbnail loads by itself even with the setting off; an ordinary card does not
        let yt = "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg";
        assert_eq!(plan_no_proxy(yt, None, false, false, true), Plan::Fetch(direct_key(yt)));
        // an address that may not be loaded directly is never fetched, whatever the setting says
        assert_eq!(plan_no_proxy("https://127.0.0.1/p.png", None, true, true, true), Plan::ProxyFailed { can_direct: false });
    }

    #[test]
    fn the_proxy_request_can_be_written_three_ways_all_to_the_users_own_server() {
        let all = proxy_urls("https://chat.example.com/", "https://i.ytimg.com/vi/abc/hqdefault.jpg");
        assert_eq!(all.len(), 2); // the second and third forms are the same for a plain address: one request, not two
        assert!(all.iter().all(|u| u.starts_with("https://chat.example.com/api/v4/image?url=")));
        assert!(all[0].contains("%3A%2F%2F") && all[1].contains("https://i.ytimg.com/vi/abc/hqdefault.jpg"));
        // an address with query characters is only ever sent encoded (no raw form that could add a parameter)
        let q = proxy_urls("https://chat.example.com", "https://x.example/a.png?w=1&url=https://evil/");
        assert!(q.iter().all(|u| !u.contains("&url=")) && q.iter().all(|u| u.matches("url=").count() == 1), "{q:?}");
        assert!(proxy_urls("https://chat.example.com", "ftp://x/a.png").is_empty());
    }

    #[test]
    fn keys_cannot_be_mistaken_for_file_ids() {
        assert!(api::safe_id(&direct_key("https://i.ytimg.com/a.jpg")).is_err());
        assert!(is_link_key(&direct_key("https://a.com/x.png")) && is_link_key(&key("https://a.com/x.png")) && !is_link_key("abcdef"));
        assert!(api::safe_id(&key("https://a.com/x.png")).is_err());
        assert_eq!(target_of(&key("https://a.com/x.png")), Some("https://a.com/x.png"));
        assert_eq!(target_of("abcdef"), None);
    }
}
