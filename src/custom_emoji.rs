// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The server's custom emoji (spec 037): the list (names and ids), the pictures of the ones that are on screen, and name search for the
//! picker and the `:` autocomplete. Standard emoji stay in `emoji.rs`; `emoji::lookup` never returns a custom one.
//! Custom emoji are pictures, so they are drawn only where a picture fits (reaction chips, the picker); in message text `:name:` stays text.

use crate::api::{safe_id, valid_emoji_name};
use eframe::egui;
use std::cell::RefCell;
use std::collections::HashMap;

/// The list is read in pages of `PER_PAGE`, at most `MAX_PAGES` of them (a server with more has the rest left out).
pub const PER_PAGE: usize = 200;
pub const MAX_PAGES: usize = 10;
/// Decoded pictures kept in memory (64 x 64 RGBA at most, 16 KB each); the least recently drawn go first.
const MAX_TEXTURES: usize = 128;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Emoji {
    pub id: String,
    pub name: String,
}

/// One page of `GET /emoji`: `[{id, name, ...}]`. Entries with a bad id or name are dropped (both end up in a URL path), repeated names too.
pub fn parse(v: &serde_json::Value) -> Vec<Emoji> {
    let mut seen = std::collections::HashSet::new();
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| Some(Emoji { id: e["id"].as_str().filter(|i| safe_id(i).is_ok())?.to_string(), name: e["name"].as_str().filter(|n| valid_emoji_name(n))?.to_string() }))
        .filter(|e| seen.insert(e.name.clone()))
        .collect()
}

enum Pic {
    Loading,
    Ready(egui::TextureHandle),
    Missing,
}

#[derive(Default)]
pub struct State {
    loading: bool,
    /// None until the first answer; the error is the server's reason, shown only in the picker.
    list: Option<Result<Vec<Emoji>, String>>,
    id_of: HashMap<String, String>,
    /// By emoji id.
    pics: HashMap<String, Pic>,
    drawn: HashMap<String, u64>,
    /// Ids met while drawing this frame (wanted if not known yet / drawn now), handled by `tick`.
    want: RefCell<Vec<String>>,
    seen: RefCell<Vec<String>>,
}

impl State {
    pub fn needs_load(&self) -> bool {
        self.list.is_none() && !self.loading
    }

    pub fn started(&mut self) {
        self.loading = true;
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
        self.id_of.clear();
        if let Ok(l) = &r {
            self.id_of = l.iter().map(|e| (e.name.clone(), e.id.clone())).collect();
        }
        self.list = Some(r);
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

    pub fn texture(&self, name: &str) -> Option<&egui::TextureHandle> {
        let id = self.id_of.get(name)?;
        self.seen.borrow_mut().push(id.clone());
        match self.pics.get(id) {
            Some(Pic::Ready(t)) => Some(t),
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
        let ready: Vec<(String, u64)> = self.pics.iter().filter(|(_, p)| matches!(p, Pic::Ready(_))).map(|(id, _)| (id.clone(), self.drawn.get(id).copied().unwrap_or(0))).collect();
        for id in crate::pictures_to_evict(&ready, MAX_TEXTURES, frame, None) {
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

    fn all(&self) -> &[Emoji] {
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
        s.set_list(Ok(names.iter().enumerate().map(|(i, n)| Emoji { id: format!("id{i}"), name: n.to_string() }).collect()));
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
    }

    #[test]
    fn unknown_or_unloaded_pictures_are_not_requested() {
        let s = list(&["party"]);
        assert!(s.texture("nope").is_none() && !s.has_wants());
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
