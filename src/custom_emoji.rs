// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The server's custom emoji (spec 037): the list (names and ids), the pictures of the ones that are on screen, and name search for the
//! picker and the `:` autocomplete. Standard emoji stay in `emoji.rs`; `emoji::lookup` never returns a custom one.
//! Custom emoji are pictures: reaction chips and the picker draw them themselves; message text shows them through the Markdown viewer,
//! which gets `ml-emoji://` image links that `Loader` resolves to the textures already held here (nothing is fetched by the viewer).

use crate::api::{safe_id, valid_emoji_name};
use eframe::egui;
use std::cell::RefCell;
use std::collections::HashMap;

/// The list is read in pages of `PER_PAGE`, at most `MAX_PAGES` of them (a server with more has the rest left out).
pub const PER_PAGE: usize = 200;
pub const MAX_PAGES: usize = 10;
const REREAD_SECS: f64 = 600.0;
/// Decoded pictures kept in memory (64 x 64 RGBA at most, 16 KB each); the least recently drawn go first.
const MAX_TEXTURES: usize = 128;
/// Of those, about this many may be animations (up to 40 frames of 16 KB each): the ones not drawn in the last frames are dropped first, so
/// animations that are on screen are never dropped for newer ones (which would fetch and drop each other endlessly); never more than `HARD_ANIMATED`.
const MAX_ANIMATED: usize = 32;
const HARD_ANIMATED: usize = 96;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Emoji {
    pub id: String,
    pub name: String,
    /// Who added it (empty when the server sent none that looks like an id).
    pub creator_id: String,
}

/// One page of `GET /emoji`: `[{id, name, ...}]`. Entries with a bad id or name are dropped (both end up in a URL path), repeated names too.
pub fn parse(v: &serde_json::Value) -> Vec<Emoji> {
    let mut seen = std::collections::HashSet::new();
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(parse_one)
        .filter(|e| seen.insert(e.name.clone()))
        .collect()
}

/// One emoji object of the server.
pub fn parse_one(e: &serde_json::Value) -> Option<Emoji> {
    let id = e["id"].as_str().filter(|i| safe_id(i).is_ok())?.to_string();
    let name = e["name"].as_str().filter(|n| valid_emoji_name(n))?.to_string();
    Some(Emoji { id, name, creator_id: e["creator_id"].as_str().filter(|i| safe_id(i).is_ok()).unwrap_or("").to_string() })
}

pub const SCHEME: &str = "ml-emoji://";
/// The size of a picture in message text (points): the height of a line, as the standard emoji. Taller, the text after it sits lower than
/// the text before it (egui places what comes first before it knows the line grows).
const INLINE: f32 = 16.0;

/// The image address that shows `t` in message text.
pub fn uri(t: &egui::TextureHandle) -> String {
    let [w, h] = t.resolution();
    let (w, h) = crate::media::fit_size(w as i64, h as i64, INLINE * 1.5, INLINE);
    sized_uri(t, w, h)
}

/// The same for any texture of the app at a size in points (also formulas, `latex`).
pub fn sized_uri(t: &egui::TextureHandle, w: f32, h: f32) -> String {
    let egui::TextureId::Managed(id) = t.id() else { return String::new() };
    format!("{SCHEME}{id}/{w}/{h}")
}

/// Resolves `uri`'s addresses: no state and nothing fetched, the address names a texture this state already holds. Only the app writes
/// these addresses (every image in a message is turned into a link by `markdown::prepare`).
pub struct Loader;

impl egui::load::TextureLoader for Loader {
    fn id(&self) -> &str {
        concat!(module_path!(), "::Loader")
    }

    fn load(&self, _: &egui::Context, uri: &str, _: egui::TextureOptions, _: egui::load::SizeHint) -> egui::load::TextureLoadResult {
        let mut parts = uri.strip_prefix(SCHEME).ok_or(egui::load::LoadError::NotSupported)?.split('/');
        let mut n = || parts.next().and_then(|p| p.parse::<f32>().ok().map(|v| (p, v)));
        let (id, w, h) = (n(), n(), n());
        match (id.and_then(|(p, _)| p.parse::<u64>().ok()), w, h) {
            (Some(id), Some((_, w)), Some((_, h))) => Ok(egui::load::TexturePoll::Ready { texture: egui::load::SizedTexture::new(egui::TextureId::Managed(id), egui::vec2(w, h)) }),
            _ => Err(egui::load::LoadError::Loading("bad emoji address".into())),
        }
    }

    fn forget(&self, _: &str) {}
    fn forget_all(&self) {}
    fn byte_size(&self) -> usize {
        0
    }
}

enum Pic {
    Loading,
    Ready(egui::TextureHandle),
    /// The frames of an animated emoji and how long each shows (milliseconds).
    Animated(Vec<egui::TextureHandle>, Vec<u32>),
    Missing,
}

#[derive(Default)]
pub struct State {
    loading: bool,
    /// Additions were announced (or may have been missed) while a read was under way: it may not hold them, so read once more.
    stale: bool,
    /// The connection was lost and came back since the last read.
    missed: bool,
    /// Not read again for a reconnect before this time.
    next_read: f64,
    /// Changes with the list, for whoever keeps something derived from it.
    version: u64,
    /// None until the first answer; the error is the server's reason, shown only in the picker.
    list: Option<Result<Vec<Emoji>, String>>,
    id_of: HashMap<String, String>,
    /// By emoji id.
    pics: HashMap<String, Pic>,
    drawn: HashMap<String, u64>,
    /// The frame number of the last `tick` (how recent "drawn" is).
    frame: u64,
    /// Ids met while drawing this frame (wanted if not known yet / drawn now), handled by `tick`.
    want: RefCell<Vec<String>>,
    seen: RefCell<Vec<String>>,
    /// The soonest an animated emoji drawn this frame needs its next frame (seconds), for the app to ask for a repaint.
    repaint: std::cell::Cell<Option<f64>>,
}

impl State {
    pub fn needs_load(&self) -> bool {
        self.list.is_none() && !self.loading
    }

    pub fn started(&mut self) {
        self.loading = true;
    }

    /// After a reconnect additions may have been missed: the list is read again, but at most every `REREAD_SECS` (up to `MAX_PAGES` requests
    /// each time, and a bad line reconnects often).
    pub fn reconnected(&mut self) {
        self.missed = true;
    }

    /// Once per frame, `now` in seconds: true (and marked as under way) when the read owed since a reconnect is due.
    pub fn reread_due(&mut self, now: f64) -> bool {
        if !self.missed || now < self.next_read {
            return false;
        }
        (self.missed, self.next_read) = (false, now + REREAD_SECS);
        self.reread()
    }

    fn reread(&mut self) -> bool {
        self.stale |= self.loading; // asked again once the read under way has landed
        let due = !self.loading && self.list.is_some();
        if due {
            self.started(); // the old list stays meanwhile
        }
        due
    }

    /// Call after `set_list`: true (and marked as under way) when that read may have missed an addition.
    pub fn reread_if_stale(&mut self) -> bool {
        std::mem::take(&mut self.stale) && self.reread()
    }

    /// One announced by the server (`emoji_added`), up to as many as a full read keeps: a server that keeps announcing emoji cannot grow
    /// the list without end.
    pub fn add_live(&mut self, e: Emoji) {
        self.stale |= self.loading;
        if self.all().len() < MAX_PAGES * PER_PAGE {
            self.add(e);
        }
    }

    /// A failed list is asked for again when the picker is opened.
    pub fn retry(&mut self) -> bool {
        let due = !self.loading && matches!(self.list, Some(Err(_)));
        if due {
            self.list = None;
            self.started();
        }
        due
    }

    pub fn set_list(&mut self, r: Result<Vec<Emoji>, String>) {
        self.loading = false;
        if r.is_err() && matches!(self.list, Some(Ok(_))) {
            return; // a failed re-read keeps what we have
        }
        self.version += 1;
        self.id_of.clear();
        if let Ok(l) = &r {
            self.id_of = l.iter().map(|e| (e.name.clone(), e.id.clone())).collect();
        }
        self.list = Some(r);
    }

    /// One just added (from the server's answer), kept in name order.
    pub fn add(&mut self, e: Emoji) {
        if let Some(Ok(l)) = &mut self.list {
            l.retain(|x| x.name != e.name && x.id != e.id);
            let at = l.partition_point(|x| x.name < e.name);
            self.id_of.insert(e.name.clone(), e.id.clone());
            l.insert(at, e);
            self.version += 1;
        }
    }

    /// One just deleted: forgotten, with its picture.
    pub fn remove(&mut self, id: &str) {
        if let Some(Ok(l)) = &mut self.list {
            l.retain(|x| x.id != id);
            self.version += 1;
            self.id_of.retain(|_, v| v != id);
            self.pics.remove(id);
            self.drawn.remove(id);
        }
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn error(&self) -> Option<&str> {
        match &self.list {
            Some(Err(e)) => Some(e),
            _ => None,
        }
    }

    pub fn loading(&self) -> bool {
        self.loading
    }

    /// The picture of custom emoji `name`, if it is one and its picture is ready. Asks for it (once) when not known yet.
    /// The server's id of a custom emoji by name.
    pub fn id(&self, name: &str) -> Option<&str> {
        self.id_of.get(name).map(String::as_str)
    }

    /// Like `texture`, but an animated emoji gives the frame for `now` (egui seconds) and notes when the next one is due.
    pub fn texture_at(&self, name: &str, now: f64, visible: bool) -> Option<&egui::TextureHandle> {
        let id = self.id_of.get(name)?;
        if let Some(Pic::Animated(frames, delays)) = self.pics.get(id) {
            self.seen.borrow_mut().push(id.clone());
            if crate::settings::still() {
                return frames.first(); // reduced motion: the first frame, and no repaint is asked for
            }
            let (i, wait) = crate::media::frame_at(delays, now);
            if visible {
                self.repaint.set(Some(self.repaint.get().map_or(wait, |w| w.min(wait)))); // only a drawn one asks for its next frame
            }
            return frames.get(i.min(frames.len().saturating_sub(1)));
        }
        self.texture(name)
    }

    /// When the app should draw again for the animated emoji of the last frame (taken once).
    pub fn take_repaint(&self) -> Option<std::time::Duration> {
        self.repaint.take().map(|w| std::time::Duration::from_secs_f64(w.clamp(0.02, 5.0)))
    }

    /// The picture if it is already here, for a row out of view: neither asked for nor counted as drawn, so it can be evicted.
    pub fn loaded(&self, name: &str) -> Option<&egui::TextureHandle> {
        match self.pics.get(self.id_of.get(name)?)? {
            Pic::Ready(t) => Some(t),
            Pic::Animated(frames, _) => frames.first(),
            _ => None,
        }
    }

    pub fn texture(&self, name: &str) -> Option<&egui::TextureHandle> {
        let id = self.id_of.get(name)?;
        self.seen.borrow_mut().push(id.clone());
        match self.pics.get(id) {
            Some(Pic::Ready(t)) => Some(t),
            Some(Pic::Animated(frames, _)) => frames.first(), // (a caller without a clock sees the first frame)
            Some(_) => None,
            None => {
                self.want.borrow_mut().push(id.clone());
                None
            }
        }
    }

    pub fn has_wants(&self) -> bool {
        !self.want.borrow().is_empty()
    }

    /// Once per frame: the ids whose pictures must be fetched now; marks the drawn ones and drops the least recently drawn pictures.
    pub fn tick(&mut self, frame: u64) -> Vec<String> {
        self.frame = frame;
        let mut fetch = vec![];
        for id in std::mem::take(&mut *self.want.borrow_mut()) {
            if let std::collections::hash_map::Entry::Vacant(e) = self.pics.entry(id.clone()) {
                e.insert(Pic::Loading);
                self.drawn.insert(id.clone(), frame);
                fetch.push(id);
            }
        }
        for id in std::mem::take(&mut *self.seen.borrow_mut()) {
            self.drawn.insert(id, frame);
        }
        let ready: Vec<(String, u64)> = self.pics.iter().filter(|(_, p)| matches!(p, Pic::Ready(_) | Pic::Animated(..))).map(|(id, _)| (id.clone(), self.drawn.get(id).copied().unwrap_or(0))).collect();
        for id in crate::pics::pictures_to_evict(&ready, MAX_TEXTURES, frame, None) {
            self.pics.remove(&id);
            self.drawn.remove(&id);
        }
        fetch
    }

    /// A fetched picture (None: failed or unsupported, then the `:name:` text stays). Only for ids that were asked for.
    pub fn on_picture(&mut self, id: String, texture: Option<egui::TextureHandle>) {
        if let Some(slot) = self.pics.get_mut(&id) {
            *slot = texture.map_or(Pic::Missing, Pic::Ready);
        }
    }

    /// Forget a picture that failed, so the next draw asks again.
    pub fn forget_missing(&mut self, id: &str) {
        if matches!(self.pics.get(id), Some(Pic::Missing)) {
            self.pics.remove(id);
        }
    }

    /// A fetched animated emoji. Only a few animations are kept (they are heavier than a picture): the least recently drawn go first.
    pub fn on_animation(&mut self, id: String, frames: Vec<egui::TextureHandle>, delays: Vec<u32>) {
        if !self.pics.contains_key(&id) || frames.is_empty() {
            return;
        }
        let mut animated: Vec<(u64, String)> = self.pics.iter().filter(|(_, p)| matches!(p, Pic::Animated(..))).map(|(k, _)| (self.drawn.get(k).copied().unwrap_or(0), k.clone())).collect();
        animated.sort();
        // drop the oldest ones that are no longer drawn; never one that is on screen
        while animated.len() >= MAX_ANIMATED && animated.first().is_some_and(|(last, _)| last + 3 < self.frame) {
            let (_, k) = animated.remove(0);
            self.pics.remove(&k);
            self.drawn.remove(&k);
        }
        if animated.len() >= HARD_ANIMATED {
            // too many on screen at once: this one stands still (its first frame)
            let first = frames.into_iter().next();
            self.pics.insert(id, first.map_or(Pic::Missing, Pic::Ready));
            return;
        }
        self.pics.insert(id, Pic::Animated(frames, delays));
    }

    pub fn all(&self) -> &[Emoji] {
        match &self.list {
            Some(Ok(l)) => l,
            _ => &[],
        }
    }

    /// The first `max` of the list (as the server sorts it: by name).
    pub fn first(&self, max: usize) -> Vec<&Emoji> {
        self.all().iter().take(max).collect()
    }

    /// Emoji whose name contains `q` (case-insensitive), prefix matches first, then by name; at most `max`.
    pub fn search(&self, q: &str, max: usize) -> Vec<&Emoji> {
        let q = q.trim().trim_matches(':').to_lowercase();
        if q.is_empty() {
            return vec![];
        }
        let mut hits: Vec<(bool, String, &Emoji)> = self.all().iter().filter_map(|e| {
            let n = e.name.to_lowercase();
            n.contains(&q).then(|| (!n.starts_with(&q), n, e))
        }).collect();
        hits.sort_by(|a, b| (a.0, a.1.len(), &a.1).cmp(&(b.0, b.1.len(), &b.1)));
        hits.into_iter().take(max).map(|h| h.2).collect()
    }

    /// Autocomplete items for `:prefix` as (text to insert, label), like `complete::suggest`.
    pub fn suggest(&self, prefix: &str, max: usize) -> Vec<(String, String)> {
        self.search(prefix, max).into_iter().map(|e| (format!(":{}: ", e.name), format!(":{}:  (custom)", e.name))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn list(names: &[&str]) -> State {
        let mut s = State::default();
        s.set_list(Ok(names.iter().enumerate().map(|(i, n)| Emoji { id: format!("id{i}"), name: n.to_string(), creator_id: String::new() }).collect()));
        s
    }

    #[test]
    fn parses_the_server_list_and_drops_bad_entries() {
        let v = json!([
            {"id": "abc123", "name": "party_parrot", "creator_id": "u1"},
            {"id": "def456", "name": "PartyParrot"},
            {"id": "ghi789", "name": "party_parrot"}, // repeated name
            {"id": "../x", "name": "evil"},
            {"id": "ok1", "name": "bad name"},
            {"id": "ok2", "name": "a/b"},
            {"id": "ok3", "name": ""},
            {"id": "ok4", "name": "x".repeat(65)},
            {"name": "noid"},
            {"id": 5, "name": "num"},
            "junk"
        ]);
        let got: Vec<_> = parse(&v).into_iter().map(|e| e.name).collect();
        assert_eq!(got, ["party_parrot", "PartyParrot"]);
        assert!(parse(&json!({"message": "not enabled"})).is_empty());
        assert!(parse(&serde_json::Value::Null).is_empty());
    }

    #[test]
    fn searches_prefix_first_case_insensitive_and_capped() {
        let s = list(&["thumbs_parrot", "Parrot", "party", "dance", "parrot_wave"]);
        let n = |q: &str, max| s.search(q, max).into_iter().map(|e| e.name.clone()).collect::<Vec<_>>();
        assert_eq!(n("par", 9), ["party", "Parrot", "parrot_wave", "thumbs_parrot"]);
        assert_eq!(n(":PARROT:", 2), ["Parrot", "parrot_wave"]);
        assert!(n("", 5).is_empty() && n("zzz", 5).is_empty());
        assert_eq!(s.first(2).len(), 2);
    }

    #[test]
    fn suggests_custom_names_to_insert() {
        let s = list(&["party"]);
        assert_eq!(s.suggest("par", 5), [(":party: ".to_string(), ":party:  (custom)".to_string())]);
        assert!(State::default().suggest("par", 5).is_empty()); // list not loaded
    }

    #[test]
    fn list_state_and_retry() {
        let mut s = State::default();
        assert!(s.needs_load());
        s.started();
        assert!(!s.needs_load() && !s.retry());
        s.set_list(Err("501: custom emoji are disabled".into()));
        assert_eq!(s.error(), Some("501: custom emoji are disabled"));
        assert!(!s.needs_load());
        assert!(s.retry() && s.loading() && s.error().is_none()); // asked again, once
        assert!(!s.retry());
        s.set_list(Ok(vec![]));
        assert!(!s.retry() && s.error().is_none());
        s.set_list(Err("timeout".into()));
        assert!(s.error().is_none(), "a failed re-read keeps the list");
    }

    #[test]
    fn reconnects_read_the_list_again_at_most_every_ten_minutes() {
        let mut s = State::default();
        s.started();
        s.set_list(Ok(vec![]));
        assert!(!s.reread_due(50.0), "no reconnect, no read");
        s.reconnected();
        assert!(s.reread_due(100.0), "the first one at once");
        s.set_list(Ok(vec![]));
        s.reconnected();
        s.reconnected();
        assert!(!s.reread_due(100.0 + REREAD_SECS - 1.0));
        assert!(s.reread_due(100.0 + REREAD_SECS), "owed, not forgotten");
        s.set_list(Ok(vec![]));
        assert!(!s.reread_due(1e9));
    }

    #[test]
    fn an_addition_during_a_read_is_read_again() {
        let e = |n: &str| Emoji { id: n.into(), name: n.into(), creator_id: String::new() };
        let mut s = State::default();
        s.started(); // the first read
        s.add_live(e("new"));
        s.set_list(Ok(Vec::new())); // asked for before the addition
        assert!(s.reread_if_stale() && s.loading());
        s.add_live(e("late")); // during the second read
        s.set_list(Ok(vec![e("new")]));
        assert!(s.reread_if_stale());
        s.set_list(Ok(vec![e("late"), e("new")]));
        assert!(!s.reread_if_stale());
        s.add_live(e("last")); // nothing under way: added, no read
        assert!(s.id("last").is_some() && !s.reread_if_stale());
    }

    #[test]
    fn adds_in_order_and_removes_with_the_name() {
        let mut s = list(&["a", "c"]);
        s.add(Emoji { id: "new".into(), name: "b".into(), creator_id: "u1".into() });
        assert_eq!(s.all().iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
        assert_eq!(s.id("b"), Some("new"));
        s.remove("new");
        assert!(s.id("b").is_none() && s.all().len() == 2);
        let mut unloaded = State::default();
        unloaded.add(Emoji { id: "x".into(), name: "x".into(), creator_id: String::new() });
        assert!(unloaded.id("x").is_none() && unloaded.needs_load());
    }

    #[test]
    fn the_viewer_loader_answers_only_its_own_addresses() {
        use egui::load::{LoadError, TextureLoader, TexturePoll};
        let ctx = egui::Context::default();
        let load = |u: &str| Loader.load(&ctx, u, Default::default(), Default::default());
        assert!(matches!(load("ml-emoji://7/20/20"), Ok(TexturePoll::Ready { texture }) if texture.id == egui::TextureId::Managed(7) && texture.size == egui::vec2(20.0, 20.0)));
        assert!(matches!(load("https://x.example/a.png"), Err(LoadError::NotSupported)));
        assert!(matches!(load("ml-emoji://x/1/1"), Err(LoadError::Loading(_))));
    }

    #[test]
    fn a_picture_is_drawn_inside_message_text() {
        let ctx = egui::Context::default();
        ctx.add_texture_loader(std::sync::Arc::new(Loader));
        let tex = ctx.load_texture("party", egui::ColorImage::filled([8, 8], egui::Color32::RED), Default::default());
        let text = crate::markdown::pictured("hi :party: there", &[(3..10, "party".into())], |_| Some(uri(&tex)));
        let mut md = egui_commonmark::CommonMarkCache::default();
        let mut drawn = false;
        for _ in 0..2 {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                egui_commonmark::CommonMarkViewer::new().show(ui, &mut md, &text);
            });
            out.textures_delta.clear();
            fn has(s: &egui::Shape, id: egui::TextureId) -> bool {
                match s {
                    egui::Shape::Vec(v) => v.iter().any(|s| has(s, id)),
                    egui::Shape::Mesh(m) => m.texture_id == id,
                    egui::Shape::Rect(r) => r.brush.as_ref().is_some_and(|b| b.fill_texture_id == id),
                    _ => false,
                }
            }
            drawn = out.shapes.iter().any(|c| has(&c.shape, tex.id()));
        }
        assert!(drawn);
    }

    #[test]
    fn the_preview_of_the_message_box_asks_for_the_picture() {
        let ctx = egui::Context::default();
        let custom = list(&["party"]);
        let (known, md, guard) = Default::default();
        let mut draft = "hi :party: and :other:".to_string();
        ctx.run_ui(Default::default(), |ui| {
            let env = crate::composer::Env { known: &known, md: &md, guard: &guard, custom: &custom };
            let mut core = crate::composer::Core { id: egui::Id::unique("box"), draft: &mut draft, atts: &mut vec![], hint: "", preview: true, format_on: true, keep_keys: false, modal: false, focused: false, compact: false, locked: false, env, schedule: false, send: None };
            crate::composer::show(ui, &mut core);
        })
        .textures_delta
        .clear();
        assert!(custom.has_wants());
    }

    #[test]
    fn a_status_picture_is_held_back_only_for_a_row_out_of_view() {
        use crate::custom_status::{picture, row_in_view, row_picture};
        let ctx = egui::Context::default();
        let at = |top: f32, row: bool| {
            let s = list(&["party"]);
            ctx.run_ui(Default::default(), |ui| {
                let clip = ui.clip_rect();
                let place = egui::Rect::from_min_size(egui::pos2(clip.left(), clip.top() + top), egui::vec2(200.0, 40.0));
                let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(place));
                ui.set_clip_rect(clip);
                if row {
                    let in_view = row_in_view(ui);
                    row_picture(ui, "party", 15.0, &s, in_view);
                } else {
                    picture(ui, "party", 15.0, &s);
                }
            })
            .textures_delta
            .clear();
            s.has_wants()
        };
        assert!(at(100_000.0, false), "the sidebar footer: the cursor is below what it paints into");
        assert!(!at(100_000.0, true), "a row out of view");
        assert!(at(-20.0, true), "a row half in view");
    }

    #[test]
    fn unknown_or_unloaded_pictures_are_not_requested() {
        let s = list(&["party"]);
        assert!(s.texture("nope").is_none() && !s.has_wants());
        assert!(s.loaded("party").is_none() && !s.has_wants()); // a row out of view asks for nothing
        assert!(s.texture("party").is_none() && s.has_wants()); // known name, no picture yet: wanted
        let mut s = s;
        assert_eq!(s.tick(1), ["id0"]);
        assert!(s.texture("party").is_none());
        assert!(s.tick(2).is_empty()); // Loading: not asked again
        s.on_picture("other".into(), None); // never asked for: ignored
        s.on_picture("id0".into(), None);
        assert!(s.texture("party").is_none());
        assert!(s.tick(3).is_empty()); // Missing: never retried
    }
}
