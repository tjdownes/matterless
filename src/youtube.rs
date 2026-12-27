// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! YouTube links (spec 039): a preview card under a message and an in-window player. Finding the links and judging addresses is pure
//! and tested here; the web view itself is in `webplayer`. Nothing in this file contacts YouTube or Google itself: the
//! thumbnail loads by itself, through the signed-in server's image proxy, or straight from `i.ytimg.com` when the proxy is missing or fails (see
//! `embeds::plan`); the player only starts after a click.

use super::*;
use crate::embeds::Embed;

/// Most video cards under one message.
pub const MAX_CARDS: usize = 2;
/// Most addresses looked at in one message's text (a message of thousands of links costs nothing more).
const MAX_CANDIDATES: usize = 50;
/// A start time past 12 hours is taken as nonsense and ignored.
const MAX_START: u32 = 12 * 3600;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Video {
    /// Exactly 11 characters of `[A-Za-z0-9_-]`, so it is safe in any address.
    pub id: String,
    /// Seconds to start at (0 = the beginning).
    pub start: u32,
}

fn valid_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// "90", "90s", "1m30s", "1h2m3s" as seconds. Anything else, or more than 12 hours, is None.
fn seconds(t: &str) -> Option<u32> {
    if t.is_empty() || t.len() > 12 {
        return None;
    }
    if t.bytes().all(|b| b.is_ascii_digit()) {
        return t.parse().ok().filter(|n| *n <= MAX_START);
    }
    let (mut total, mut num, mut seen_digit) = (0u32, 0u32, false);
    for c in t.chars() {
        match c {
            '0'..='9' => {
                num = num.checked_mul(10)?.checked_add(c.to_digit(10)?)?;
                seen_digit = true;
            }
            'h' | 'm' | 's' if seen_digit => {
                total = total.checked_add(num.checked_mul(match c { 'h' => 3600, 'm' => 60, _ => 1 })?)?;
                (num, seen_digit) = (0, false);
            }
            _ => return None,
        }
    }
    if seen_digit { None } else { Some(total).filter(|n| *n <= MAX_START) } // a trailing number without a unit is not a time
}

/// The video a web address points at: `https` only, exactly one of the YouTube hosts (no user info, no odd port), an id of 11 allowed
/// characters. Anything else is None.
pub fn parse(address: &str) -> Option<Video> {
    if address.len() > 2048 {
        return None;
    }
    let u = url::Url::parse(address).ok()?;
    if u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() || u.port().is_some() {
        return None;
    }
    let mut parts = u.path_segments()?.filter(|s| !s.is_empty()); // (a trailing slash is allowed)
    let (first, second, third) = (parts.next(), parts.next(), parts.next());
    let id = match u.host_str()? {
        "youtu.be" => match (first, second) {
            (Some(id), None) => id.to_string(),
            _ => return None,
        },
        "www.youtube.com" | "youtube.com" | "m.youtube.com" | "music.youtube.com" => match (first, second, third) {
            (Some("watch"), None, _) => u.query_pairs().find(|(k, _)| k == "v")?.1.into_owned(),
            (Some("shorts" | "embed"), Some(id), None) => id.to_string(),
            _ => return None,
        },
        _ => return None,
    };
    if !valid_id(&id) {
        return None;
    }
    let start = u.query_pairs().find(|(k, _)| k == "t" || k == "start").and_then(|(_, v)| seconds(&v)).unwrap_or(0);
    Some(Video { id, start })
}

/// The first few web addresses written in a message (a markdown link's target and a `<...>` address included).
pub(crate) fn addresses(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices("https://").take(MAX_CANDIDATES).map(move |(i, _)| {
        let rest = &text[i..];
        let end = rest.find(|c: char| c.is_whitespace() || matches!(c, ')' | '>' | '<' | ']' | '"' | '\'' | '|' | '`')).unwrap_or(rest.len());
        rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '*'])
    })
}

/// The videos a message shows cards for, in the order they appear, each once: those written in the text, then those in the server's
/// link previews.
pub fn find(text: &str, embeds: &[Embed]) -> Vec<Video> {
    with_previews(in_text(text), embeds)
}

/// The first half of `find`: slow for a long text, so `Prepared` keeps the result.
pub fn in_text(text: &str) -> Vec<Video> {
    if text.contains("youtu") { addresses(text).filter_map(parse).fold(vec![], dedupe) } else { vec![] }
}

/// The second half: previews can come later than the text, so this is done every time.
pub fn with_previews(mut out: Vec<Video>, embeds: &[Embed]) -> Vec<Video> {
    for e in embeds {
        if let Embed::Card { url: Some(u), .. } = e
            && let Some(v) = parse(u)
        {
            out = dedupe(out, v);
        }
    }
    out.truncate(MAX_CARDS);
    out
}

fn dedupe(mut list: Vec<Video>, v: Video) -> Vec<Video> {
    if !list.iter().any(|o| o.id == v.id) {
        list.push(v);
    }
    list
}

/// The site and title the server's preview gives for this video, if it has one (already cleaned text).
pub fn card_text<'a>(id: &str, embeds: &'a [Embed]) -> Option<(&'a str, &'a str)> {
    embeds.iter().find_map(|e| match e {
        Embed::Card { site, title, url: Some(u), .. } if parse(u).is_some_and(|v| v.id == id) => Some((site.as_str(), title.as_str())),
        _ => None,
    })
}

/// The picture shown on the card. It loads by itself: through the server's image proxy, or directly when that is missing or fails (see `embeds`).
pub fn thumbnail(id: &str) -> String {
    format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg")
}

/// The page to open in the browser.
pub fn watch_url(v: &Video) -> String {
    if v.start > 0 { format!("https://www.youtube.com/watch?v={}&t={}s", v.id, v.start) } else { format!("https://www.youtube.com/watch?v={}", v.id) }
}

/// The address the player loads (YouTube's embedded player on its no-cookie host).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // only the macOS web view uses it
pub fn embed_url(v: &Video) -> String {
    let mut s = format!("https://www.youtube-nocookie.com/embed/{}?autoplay=1&rel=0&playsinline=1", v.id);
    if v.start > 0 {
        s.push_str(&format!("&start={}", v.start));
    }
    s
}

/// May the player's web view go to this address? Only https on the hosts the embedded player needs: the player pages, its video and
/// picture servers, and the one Google page it asks. Exact host names or `.suffix` of a name: `youtube.com.evil.com` and
/// `evil.com/?x=youtube.com` are not YouTube. `about:blank` is what an empty frame starts as.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn nav_allowed(address: &str) -> bool {
    let Ok(u) = url::Url::parse(address) else { return false };
    if matches!(u.scheme(), "about") {
        return matches!(u.as_str(), "about:blank" | "about:srcdoc");
    }
    if u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() || u.port().is_some() {
        return false;
    }
    let Some(host) = u.host_str() else { return false };
    matches!(host, "www.youtube-nocookie.com" | "youtube-nocookie.com" | "www.youtube.com" | "youtube.com" | "www.google.com")
        || [".googlevideo.com", ".ytimg.com", ".gstatic.com"].iter().any(|s| host.len() > s.len() && host.ends_with(s))
}

/// Where the web view goes, in the window's logical coordinates, from the player's rectangle in egui points. egui's point is
/// `zoom` logical points (the user's interface zoom); the origin is the window's content area, which is what a child view uses.
/// None for a rectangle that is not finite or has no area.
pub fn bounds(min: (f32, f32), size: (f32, f32), zoom: f32) -> Option<[f64; 4]> {
    let all = [min.0, min.1, size.0, size.1, zoom];
    if all.iter().any(|v| !v.is_finite()) || size.0 < 1.0 || size.1 < 1.0 || zoom <= 0.0 {
        return None;
    }
    let z = f64::from(zoom);
    Some([f64::from(min.0) * z, f64::from(min.1) * z, f64::from(size.0) * z, f64::from(size.1) * z])
}

// ---- the player window ----

/// The open player: which video, the rectangle of the picture this frame, and what went wrong (if anything).
pub struct Open {
    pub video: Video,
    title: String,
    /// Where the picture is this frame (set while drawing, taken by `App::ui` to move the web view); only after the layout has settled.
    pub rect: Option<egui::Rect>,
    frames: u32,
    pub error: Option<String>,
}

impl Open {
    pub fn new(video: Video, title: String) -> Open {
        Open { video, title, rect: None, frames: 0, error: None }
    }

    /// Draw the window. Returns true when it should close (Esc, a click outside, or the close button).
    pub fn show(&mut self, ctx: &egui::Context) -> bool {
        let screen = ctx.content_rect().size();
        let mut close = false;
        let fit = crate::player::fit_box(16.0 / 9.0, vec2((screen.x * 0.82).max(360.0), (screen.y * 0.66).max(200.0)));
        let width = fit.x.max(380.0);
        let resp = egui::Modal::new(egui::Id::NULL.with("youtube_player"))
            .frame(egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border)).corner_radius(12).inner_margin(Margin::same(12)))
            .show(ctx, |ui| {
                ui.set_width(width);
                crate::a11y::window(ui, &format!("YouTube, {}", self.title));
                // the header sits above the picture, never over it: the web view is a native layer above everything egui draws
                ui.horizontal(|ui| {
                    // the close button first, from the right, so a long title is cut instead of pushing it out
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        close |= crate::icons::action(ui, crate::icons::Icon::Close, "Close", "Close (Esc)").clicked();
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add(egui::Label::new(RichText::new(clean_to(&self.title, 90)).strong().color(pal().text)).truncate()));
                    });
                });
                ui.add_space(6.0);
                let (rect, _) = ui.allocate_exact_size(vec2(width, width * 9.0 / 16.0), Sense::hover());
                ui.painter().rect_filled(rect, CornerRadius::same(8), Color32::BLACK);
                let say = |text: &str, color: Color32| ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(13.0), color);
                match &self.error {
                    Some(why) => {
                        say(&format!("Could not start the player. {why}"), Color32::from_rgb(0xff, 0xb0, 0xa8));
                    }
                    None => {
                        say("Starting the player…", pal().faint);
                        self.frames += 1;
                        if self.frames >= 2 {
                            self.rect = Some(rect); // (the first frame of a window is only for measuring)
                        } else {
                            ui.ctx().request_repaint();
                        }
                    }
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(RichText::new("Open in browser").color(pal().accent)).fill(pal().raised)).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(watch_url(&self.video))); // checked by `markdown::filter_open_url` like every link
                    }
                    ui.label(RichText::new("Playing contacts YouTube and Google.").size(12.0).color(pal().muted));
                });
            });
        close || resp.should_close()
    }
}

/// What a click inside a card or its button row asks for. The cards are drawn deep inside the message list, so the answer is left in
/// the context for the app to pick up.
#[derive(Clone, Debug, Default)]
pub enum Click {
    /// Play in place in the message list (`post` is the message the card is under).
    Inline { post: String, video: Video, title: String },
    /// Open the player window (cards outside the main list, e.g. in the thread panel).
    Modal { video: Video, title: String },
    /// The in-place player's "Larger" button.
    Larger,
    /// The in-place player's "Stop" button.
    #[default]
    Stop,
}

fn click_id() -> egui::Id {
    egui::Id::NULL.with("youtube_play_click")
}

pub fn take_click(ctx: &egui::Context) -> Option<Click> {
    ctx.data_mut(|d| d.remove_temp::<Click>(click_id()))
}

fn send(ctx: &egui::Context, c: Click) {
    ctx.data_mut(|d| d.insert_temp(click_id(), c));
}

// ---- the in-place player (spec 042) ----

/// Space kept free at the edges of the visible list for the web view to show: it is a native layer and would paint over the scroll bar.
const EDGE: f32 = 4.0;
const SCROLL_BAR: f32 = 12.0;
/// How long "Larger" waits for the page to tell the current time.
pub const TIME_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);

/// The in-place player: which message's card it sits in, the video, and the state of the hand-over to the player window.
pub struct Inline {
    pub post: String,
    pub video: Video,
    pub title: String,
    pub error: Option<String>,
    /// Where the picture was last frame: the web view is only shown once the picture has stood still for a frame.
    pub last: Option<egui::Rect>,
    /// "Larger" was pressed: the answer to "what time is it at" and when it was asked.
    pub larger: Option<(std::sync::mpsc::Receiver<Option<u32>>, std::time::Instant)>,
}

impl Inline {
    pub fn new(post: String, video: Video, title: String) -> Inline {
        Inline { post, video, title, error: None, last: None, larger: None }
    }
}

/// What the message list is told about the in-place player while it draws (the draw code only has `&PostView`, hence the cells).
pub struct Slot {
    pub post: String,
    pub video: String,
    pub error: Option<String>,
    /// The picture and the visible part of the list, if the card was drawn this frame.
    seen: std::cell::RefCell<Option<(egui::Rect, egui::Rect)>>,
    /// Places in the same row where egui draws something the web view must not cover (the hover bar).
    avoid: std::cell::RefCell<Vec<egui::Rect>>,
}

/// Where the in-place picture is this frame (None when its row was not drawn).
pub struct Placed {
    pub rect: egui::Rect,
    pub clip: egui::Rect,
    pub avoid: Vec<egui::Rect>,
}

impl Slot {
    pub fn new(i: &Inline) -> Slot {
        Slot { post: i.post.clone(), video: i.video.id.clone(), error: i.error.clone(), seen: Default::default(), avoid: Default::default() }
    }
    pub fn avoid(&self, r: egui::Rect) {
        self.avoid.borrow_mut().push(r);
    }
    pub fn take(self) -> Option<Placed> {
        let (rect, clip) = self.seen.into_inner()?;
        Some(Placed { rect, clip, avoid: self.avoid.into_inner() })
    }
}

/// Is the picture where it was last frame (to within half a pixel)?
pub fn same(last: Option<egui::Rect>, rect: egui::Rect) -> bool {
    last.is_some_and(|l| (l.min - rect.min).abs().max_elem() < 0.5 && (l.max - rect.max).abs().max_elem() < 0.5)
}

/// Is the picture of the in-place player to be covered by the web view this frame? Only when all of it is inside the visible part of
/// the list (less a margin and the scroll bar), it has not moved since last frame (while the list scrolls or the window resizes the
/// native view would trail the picture by a frame, so it hides until things hold still), and nothing egui draws above it overlaps.
pub fn shown(rect: egui::Rect, clip: egui::Rect, last: Option<egui::Rect>, covers: &[egui::Rect]) -> bool {
    let safe = egui::Rect::from_min_max(clip.min + vec2(EDGE, EDGE), clip.max - vec2(EDGE + SCROLL_BAR, EDGE));
    safe.contains_rect(rect) && same(last, rect) && !covers.iter().any(|c| c.intersects(rect))
}

/// Is something egui draws above the list over this rectangle: a menu, a tooltip, a window, a picker? (Layers other than the panels.)
pub fn covered(ctx: &egui::Context, rect: egui::Rect) -> bool {
    egui::Popup::is_any_open(ctx)
        || ctx.memory(|m| m.layer_ids().any(|l| l.order != egui::Order::Background && m.areas().is_visible(&l) && m.area_rect(l.id).is_some_and(|a| a.intersects(rect))))
}

/// The seconds the page reports ("123.456"): a finite number from 0 to 12 hours, else None (the page is not trusted).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn parse_time(reply: &str) -> Option<u32> {
    let t: f64 = reply.trim().trim_matches('"').parse().ok()?;
    (t.is_finite() && (0.0..=f64::from(MAX_START)).contains(&t)).then_some(t as u32)
}

/// The preview cards for the videos in this message. A server preview card for the same video is replaced by these. The card whose video
/// is playing in place (`v.inline`) shows its picture as the place for the web view, with a row of buttons under it.
pub fn draw(ui: &mut egui::Ui, post: &str, videos: &[Video], embeds: &[Embed], v: &PostView) {
    for video in videos {
        let (site, title) = card_text(&video.id, embeds).unwrap_or(("", ""));
        let title = if title.is_empty() { "YouTube video".to_string() } else { title.to_string() };
        let width = ui.available_width().clamp(120.0, 360.0);
        let playing = v.inline.filter(|s| s.post == post && s.video == video.id);
        crate::embeds::frame().show(ui, |ui| {
            ui.set_max_width(width);
            ui.label(RichText::new(if site.is_empty() { "YouTube".to_string() } else { format!("{site} (youtube.com)") }).size(11.0).color(pal().faint));
            ui.label(RichText::new(&title).strong().color(pal().body));
            let size = vec2(width - 16.0, (width - 16.0) * 9.0 / 16.0);
            let (rect, resp) = ui.allocate_exact_size(size, if playing.is_some() { Sense::hover() } else { Sense::click() });
            ui.painter().rect_filled(rect, CornerRadius::same(8), Color32::BLACK);
            if ui.is_rect_visible(rect) {
                crate::embeds::thumbnail(ui, v, &thumbnail(&video.id), rect);
            }
            if let Some(s) = playing {
                // the web view covers this rectangle when it can; this is what shows while it cannot (scrolled partly out, covered, starting)
                *s.seen.borrow_mut() = Some((rect, ui.clip_rect()));
                let text = match &s.error {
                    Some(why) => format!("Could not start the player. {why}"),
                    None => "Playing…".into(),
                };
                // clipped to the box: a long line must not poke out at the sides of the video
                ui.painter_at(rect).text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(12.0), Color32::from_rgb(0xe0, 0xe0, 0xe0));
                ui.horizontal_wrapped(|ui| {
                    let btn = |t: &str, c: Color32| egui::Button::new(RichText::new(t).color(c)).fill(pal().raised);
                    if ui.add(btn("Larger", pal().body)).on_hover_text("Open the bigger player window").clicked() && !v.modal_open {
                        send(ui.ctx(), Click::Larger);
                    }
                    if ui.add(btn("Open in browser", pal().accent)).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(watch_url(video))); // checked by `markdown::filter_open_url` like every link
                    }
                    if ui.add(btn("Stop", pal().body)).on_hover_text("Stop the video and its sound").clicked() && !v.modal_open {
                        send(ui.ctx(), Click::Stop);
                    }
                });
                ui.label(RichText::new("Playing contacts YouTube and Google. Over the video the wheel scrolls the video, not the list.").size(11.0).color(pal().muted));
            } else {
                let hot = resp.hovered();
                ui.painter().circle_filled(rect.center(), 24.0, Color32::from_black_alpha(if hot { 220 } else { 160 }));
                let c = rect.center();
                ui.painter().add(egui::Shape::convex_polygon(vec![c + vec2(-7.0, -11.0), c + vec2(-7.0, 11.0), c + vec2(11.0, 0.0)], Color32::WHITE, Stroke::NONE));
                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(if crate::webplayer::SUPPORTED { "Play here" } else { "Open in browser" });
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Play video, {title}")));
                crate::kit::focus_ring(ui, &resp);
                if resp.clicked() && !v.modal_open {
                    if !crate::webplayer::SUPPORTED {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(watch_url(video)));
                    } else if v.inline_ok {
                        send(ui.ctx(), Click::Inline { post: post.to_string(), video: video.clone(), title: title.clone() });
                    } else {
                        send(ui.ctx(), Click::Modal { video: video.clone(), title: title.clone() });
                    }
                }
            }
            // a thumbnail that cannot be loaded leaves the dark box: the card still plays, and the player shows its own picture
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(u: &str) -> Option<String> {
        parse(u).map(|v| v.id)
    }

    #[test]
    fn the_usual_addresses_are_found() {
        for u in [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtube.com/watch?v=dQw4w9WgXcQ&feature=share",
            "https://www.youtube.com/watch?feature=x&v=dQw4w9WgXcQ",
            "https://m.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://music.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ/",
            "https://youtu.be/dQw4w9WgXcQ?si=abc",
            "https://www.youtube.com/shorts/dQw4w9WgXcQ",
            "https://www.youtube.com/embed/dQw4w9WgXcQ",
            "https://WWW.YOUTUBE.COM/watch?v=dQw4w9WgXcQ",
            "https://www.youtube.com:443/watch?v=dQw4w9WgXcQ",
        ] {
            assert_eq!(id(u).as_deref(), Some("dQw4w9WgXcQ"), "{u}");
        }
    }

    #[test]
    fn look_alikes_and_odd_addresses_are_refused() {
        for u in [
            "https://youtube.com.evil.com/watch?v=dQw4w9WgXcQ",
            "https://evil.com/youtube.com/watch?v=dQw4w9WgXcQ",
            "https://evil.com/watch?v=dQw4w9WgXcQ&x=https://www.youtube.com/",
            "https://notyoutube.com/watch?v=dQw4w9WgXcQ",
            "https://www.youtube.com.evil.com/watch?v=dQw4w9WgXcQ",
            "https://youtu.be.evil.com/dQw4w9WgXcQ",
            "https://xyoutu.be/dQw4w9WgXcQ",
            "https://youtube.com./watch?v=dQw4w9WgXcQ",
            "https://a.youtube.com/watch?v=dQw4w9WgXcQ",
            "http://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://www.youtube.com:8443/watch?v=dQw4w9WgXcQ",
            "https://user@www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://www.youtube.com@evil.com/watch?v=dQw4w9WgXcQ",
            "https://user:pw@youtu.be/dQw4w9WgXcQ",
            "ftp://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "javascript:alert(1)",
            "https://www.youtube.com/watch",
            "https://www.youtube.com/watch/dQw4w9WgXcQ",
            "https://www.youtube.com/playlist?list=PLabcdefghijk",
            "https://www.youtube.com/shorts/dQw4w9WgXcQ/extra",
            "https://youtu.be/dQw4w9WgXcQ/extra",
            "https://youtu.be/",
            "https://youtu.be",
            "not a url",
            "",
        ] {
            assert_eq!(parse(u), None, "{u}");
        }
    }

    #[test]
    fn ids_are_exactly_eleven_safe_characters() {
        for bad in ["short", "dQw4w9WgXcQx", "dQw4w9WgXc", "dQw4w9WgXc!", "dQw4w9Wg/cQ", "dQw4w9Wg cQ", "dQw4w9WgXc%", "..%2f..%2fabc", "dQw4w9WgXc\u{e9}", "<script>aaaa", ""] {
            assert_eq!(parse(&format!("https://youtu.be/{bad}")), None, "{bad}");
            assert_eq!(parse(&format!("https://www.youtube.com/watch?v={bad}")), None, "{bad}");
        }
        assert_eq!(id("https://youtu.be/a-_Z09a-_Z0").as_deref(), Some("a-_Z09a-_Z0"));
        // a percent-encoded id decodes, then must still pass the check
        assert_eq!(id("https://www.youtube.com/watch?v=dQw4w9WgXc%51").as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(id("https://www.youtube.com/watch?v=dQw4w9WgXc%2F"), None);
        assert_eq!(id("https://www.youtube.com/watch?v=dQw4w9WgXc%26"), None);
    }

    #[test]
    fn start_times_are_read_and_bounded() {
        let t = |q: &str| parse(&format!("https://youtu.be/dQw4w9WgXcQ?{q}")).unwrap().start;
        assert_eq!(t("t=90"), 90);
        assert_eq!(t("t=90s"), 90);
        assert_eq!(t("t=1m30s"), 90);
        assert_eq!(t("t=1h2m3s"), 3723);
        assert_eq!(t("start=45"), 45);
        assert_eq!(t("t=0"), 0);
        assert_eq!(t("t=43200"), 43200);
        for bad in ["t=43201", "t=99999999999999", "t=-5", "t=abc", "t=1m30", "t=m", "t=1x", "t=", "t=1h99999999999999999m", "t=1.5", "t=%20"] {
            assert_eq!(t(bad), 0, "{bad}");
        }
    }

    #[test]
    fn messages_are_searched_for_links() {
        let a = "https://youtu.be/aaaaaaaaaaa";
        let b = "https://www.youtube.com/watch?v=bbbbbbbbbbb";
        assert_eq!(find(&format!("look {a}."), &[]).len(), 1);
        assert_eq!(find(&format!("[x]({b}) and <{a}>, and \"{a}\""), &[]).iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["bbbbbbbbbbb", "aaaaaaaaaaa"]);
        // at most two cards, each video once
        let many = (0..10).map(|i| format!("https://youtu.be/{i:011}")).collect::<Vec<_>>().join(" ");
        assert_eq!(find(&many, &[]).len(), MAX_CARDS);
        assert_eq!(find(&format!("{a} {a} {a}"), &[]).len(), 1);
        assert!(find("no links at all, youtube is great", &[]).is_empty());
        assert!(find("http://youtu.be/aaaaaaaaaaa https://evil.com/?u=https://youtu.be.evil.com/aaaaaaaaaaa", &[]).is_empty());
        // a link followed by punctuation or markdown
        assert_eq!(find("**https://youtu.be/aaaaaaaaaaa**", &[]).len(), 1);
        assert_eq!(find("see https://youtu.be/abcdefghij_ now", &[])[0].id, "abcdefghij_"); // an id may end in _
        assert_eq!(find("(https://youtu.be/aaaaaaaaaaa)!", &[]).len(), 1);
        // a huge message with thousands of candidates is bounded
        assert!(find(&"https://x.example/ ".repeat(100_000), &[]).is_empty());
    }

    #[test]
    fn server_previews_add_cards_and_titles() {
        let card = |u: &str, title: &str| Embed::Card { site: "YouTube".into(), title: title.into(), text: String::new(), url: Some(u.into()), image: None };
        let e = [card("https://www.youtube.com/watch?v=aaaaaaaaaaa", "A title"), card("https://evil.com/watch?v=bbbbbbbbbbb", "Fake"), Embed::Image { url: "https://youtu.be/ccccccccccc".into(), width: 1, height: 1, readable: true }];
        let found = find("", &e);
        assert_eq!(found, [Video { id: "aaaaaaaaaaa".into(), start: 0 }]);
        assert_eq!(card_text("aaaaaaaaaaa", &e), Some(("YouTube", "A title")));
        assert_eq!(card_text("bbbbbbbbbbb", &e), None);
        // the same video in the text and in the preview is one card
        assert_eq!(find("https://youtu.be/aaaaaaaaaaa?t=5", &e).len(), 1);
    }

    #[test]
    fn addresses_we_build_are_exact() {
        let v = Video { id: "dQw4w9WgXcQ".into(), start: 0 };
        assert_eq!(embed_url(&v), "https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ?autoplay=1&rel=0&playsinline=1");
        let v = Video { id: "dQw4w9WgXcQ".into(), start: 90 };
        assert_eq!(embed_url(&v), "https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ?autoplay=1&rel=0&playsinline=1&start=90");
        assert_eq!(watch_url(&v), "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=90s");
        assert_eq!(thumbnail("dQw4w9WgXcQ"), "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg");
        // what we build is accepted by what we check, and the thumbnail can go through the proxy
        assert!(nav_allowed(&embed_url(&v)));
        assert!(markdown::safe_url(&watch_url(&v)) && parse(&watch_url(&v)) == Some(v.clone()));
        assert!(crate::embeds::proxy_url("https://chat.example.com", &thumbnail("dQw4w9WgXcQ")).is_some());
    }

    #[test]
    fn the_web_view_may_only_go_to_youtube_hosts() {
        for ok in [
            "https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ?autoplay=1",
            "https://youtube-nocookie.com/embed/x",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtube.com/",
            "https://rr1---sn-abc.googlevideo.com/videoplayback?x=1",
            "https://i.ytimg.com/vi/x/hq.jpg",
            "https://s.ytimg.com/yts/jsbin/x.js",
            "https://www.gstatic.com/x",
            "https://www.google.com/js/x",
            "https://WWW.YOUTUBE-NOCOOKIE.COM/embed/x",
            "https://www.youtube.com:443/x",
            "about:blank",
        ] {
            assert!(nav_allowed(ok), "{ok}");
        }
        for bad in [
            "https://youtube.com.evil.com/",
            "https://www.youtube.com.evil.com/embed/x",
            "https://evil.com/?x=youtube.com",
            "https://evil.com/youtube.com",
            "https://evil.com/#https://www.youtube.com/",
            "https://evil.com@www.youtube.com/",
            "https://www.youtube.com@evil.com/",
            "https://www.youtube.com:evil@evil.com/",
            "https://notgooglevideo.com/",
            "https://googlevideo.com.evil.com/",
            "https://evilytimg.com/",
            "https://ytimg.com/",
            "https://gstatic.com/",
            "https://accounts.google.com/",
            "https://google.com/",
            "https://mail.google.com/",
            "https://www.youtube.com:8443/",
            "https://www.youtube.com./",
            "http://www.youtube.com/",
            "http://www.youtube-nocookie.com/embed/x",
            "file:///etc/passwd",
            "data:text/html,hi",
            "javascript:alert(1)",
            "blob:https://www.youtube.com/abc",
            "ftp://www.youtube.com/",
            "about:config",
            "about:blank#x",
            "https:///",
            "https://",
            "",
            "www.youtube.com",
        ] {
            assert!(!nav_allowed(bad), "{bad}");
        }
    }

    #[test]
    fn bounds_follow_the_interface_zoom() {
        assert_eq!(bounds((10.0, 20.0), (400.0, 225.0), 1.0), Some([10.0, 20.0, 400.0, 225.0]));
        assert_eq!(bounds((10.0, 20.0), (400.0, 200.0), 1.5), Some([15.0, 30.0, 600.0, 300.0]));
        assert_eq!(bounds((f32::NAN, 0.0), (10.0, 10.0), 1.0), None);
        assert_eq!(bounds((0.0, 0.0), (f32::INFINITY, 10.0), 1.0), None);
        assert_eq!(bounds((0.0, 0.0), (0.0, 10.0), 1.0), None);
        assert_eq!(bounds((0.0, 0.0), (10.0, 10.0), 0.0), None);
        assert_eq!(bounds((-5.0, -5.0), (10.0, 10.0), 1.0), Some([-5.0, -5.0, 10.0, 10.0]));
    }

    #[test]
    fn the_web_view_shows_only_when_the_picture_is_whole_still_and_uncovered() {
        use egui::{Rect, pos2};
        let clip = Rect::from_min_max(pos2(0.0, 100.0), pos2(800.0, 600.0));
        let pic = Rect::from_min_size(pos2(60.0, 200.0), vec2(320.0, 180.0));
        assert!(shown(pic, clip, Some(pic), &[]));
        assert!(!shown(pic, clip, None, &[]), "first frame: not yet");
        assert!(!shown(pic, clip, Some(pic.translate(vec2(0.0, 3.0))), &[]), "moved since last frame (scrolling)");
        assert!(shown(pic, clip, Some(pic.translate(vec2(0.0, 0.2))), &[]), "sub-pixel noise is still");
        let high = Rect::from_min_size(pos2(60.0, 102.0), vec2(320.0, 180.0));
        assert!(!shown(high, clip, Some(high), &[]), "touches the top edge: partly scrolled out");
        let low = Rect::from_min_size(pos2(60.0, 430.0), vec2(320.0, 180.0));
        assert!(!shown(low, clip, Some(low), &[]), "partly below the list");
        let wide = Rect::from_min_size(pos2(500.0, 200.0), vec2(300.0, 180.0));
        assert!(!shown(wide, clip, Some(wide), &[]), "under the scroll bar");
        let bar = Rect::from_min_size(pos2(300.0, 150.0), vec2(240.0, 60.0));
        assert!(!shown(pic, clip, Some(pic), &[bar]), "the hover bar is over it");
        let far = Rect::from_min_size(pos2(300.0, 500.0), vec2(40.0, 20.0));
        assert!(shown(pic, clip, Some(pic), &[far]));
        let none = Rect::from_min_max(pos2(0.0, 0.0), pos2(5.0, 5.0));
        assert!(!shown(pic, none, Some(pic), &[]), "a list too small to hold it");
    }

    #[test]
    fn the_page_time_is_a_bounded_number() {
        assert_eq!(parse_time("123.456"), Some(123));
        assert_eq!(parse_time("0"), Some(0));
        assert_eq!(parse_time(" 59.9 "), Some(59));
        assert_eq!(parse_time("43200"), Some(43200));
        for bad in ["", "undefined", "null", "NaN", "inf", "-1", "43201", "1e9", "12;alert(1)", "\"x\"", "0x10"] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }
        let v = Video { id: "dQw4w9WgXcQ".into(), start: parse_time("95.2").unwrap() };
        assert!(embed_url(&v).ends_with("&start=95"));
    }

    #[test]
    fn the_in_place_picture_follows_the_zoom() {
        // an interface zoom of 1.25: egui point 100 is logical window point 125
        assert_eq!(bounds((100.0, 40.0), (320.0, 180.0), 1.25), Some([125.0, 50.0, 400.0, 225.0]));
    }

    /// What is kept for a message (`Prepared::videos`) goes with its text, and a preview that comes later still counts.
    #[test]
    fn the_cards_follow_an_edit_and_a_late_preview() {
        fn cards(s: &egui::Shape, out: &mut Vec<String>) {
            match s {
                egui::Shape::Vec(v) => v.iter().for_each(|s| cards(s, out)),
                egui::Shape::Text(t) if t.galley.text().starts_with("Card") || t.galley.text() == "YouTube video" => out.push(t.galley.text().to_string()),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        let mut app = crate::demo::app(&ctx, "main");
        let mut shown = |edit: Option<(&str, Vec<Embed>)>| {
            if let Some((message, embeds)) = edit {
                let last = app.posts.last_mut().expect("demo posts");
                (last.message, last.metadata.embeds) = (message.into(), embeds);
            }
            let mut out = vec![];
            for _ in 0..6 {
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 2400.0))), ..Default::default() };
                let mut frame = ctx.run_ui(input, |ui| app.main_ui(ui));
                frame.textures_delta.clear();
                out.clear();
                frame.shapes.iter().for_each(|s| cards(&s.shape, &mut out));
            }
            out
        };
        let preview = |id: &str| Embed::Card { site: String::new(), title: format!("Card {id}"), text: String::new(), url: Some(format!("https://youtu.be/{id}")), image: None };
        let before = shown(None).len();
        let mut last = |message: &str, embeds| shown(Some((message, embeds))).split_off(before);
        assert_eq!(last("see https://youtu.be/aaaaaaaaaaa", vec![]), ["YouTube video"]);
        assert_eq!(last("see https://youtu.be/bbbbbbbbbbb", vec![preview("bbbbbbbbbbb")]), ["Card bbbbbbbbbbb"]);
        assert_eq!(last("see https://youtu.be/bbbbbbbbbbb", vec![preview("bbbbbbbbbbb"), preview("ccccccccccc")]), ["Card bbbbbbbbbbb", "Card ccccccccccc"]);
        assert!(last("nothing", vec![]).is_empty());
        assert_eq!(last(&format!("{} https://youtu.be/aaaaaaaaaaa", "word ".repeat(2000)), vec![]), ["YouTube video"]); // too long to be prepared
    }
}
