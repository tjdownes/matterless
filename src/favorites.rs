// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Favorite and muted channels (spec 029). The pure rules are at the top, with tests; the handlers are an `impl App` block (this module
//! is a child of the crate root, so it can reach `App`'s private fields).

use super::*;

/// The sidebar sections, in display order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    Favorites,
    Unreads,
    Channels,
    Direct,
}

/// Where a channel is listed. A favorite stays in Favorites even when it has unread messages (its badge shows there, so the list does not
/// jump); other unread channels go to Unreads.
pub fn section_of(kind: &str, favorite: bool, unread: bool) -> Section {
    match (favorite, unread, kind) {
        (true, _, _) => Section::Favorites,
        (_, true, _) => Section::Unreads,
        (_, _, "D" | "G") => Section::Direct,
        _ => Section::Channels,
    }
}

/// "Filter by unread" keeps a channel that is unread or open.
pub fn filter_keeps(unread: bool, current: bool) -> bool {
    unread || current
}

/// Whether a new message may raise the unread mark: a muted channel only does for a mention.
pub fn counts_unread(muted: bool, mentioned: bool) -> bool {
    !muted || mentioned
}

/// Add the server's favorites unless my own request for that channel is the last word (`touched`), within `FLAGS_MAX`. Returns whether it changed.
fn merge_favs(favs: &mut HashSet<String>, touched: &HashSet<String>, ids: impl IntoIterator<Item = String>) -> bool {
    let before = favs.len();
    for id in ids {
        if favs.len() < FLAGS_MAX && !touched.contains(&id) {
            favs.insert(id);
        }
    }
    favs.len() != before
}

/// Everything about favorite and muted channels that lives for one session.
#[derive(Default)]
pub struct FavState {
    /// Ids of my favorite channels.
    pub favs: crate::sidebar::Tracked<HashSet<String>>,
    /// Channels I (un)favorited myself this session: a late copy of the server's list must not undo them.
    touched: HashSet<String>,
    asked: bool,
    loaded: bool,
    /// Ids of muted channels, from the member objects of the current team (rebuilt at every refresh).
    pub muted: HashSet<String>,
    /// Requests in flight, "fav:<id>" and "mute:<id>": a second click waits for the first answer.
    busy: HashSet<String>,
}

impl FavState {
    /// A request for this key ("mute:<channel>") is in flight.
    pub fn is_busy(&self, key: &str) -> bool {
        self.busy.contains(key)
    }

    pub fn begin(&mut self, key: String) {
        self.busy.insert(key);
    }

    /// The request ended; false if it was not in flight (a session that ended).
    pub fn end(&mut self, key: &str) -> bool {
        self.busy.remove(key)
    }

    /// Take the mute state from a fresh list of my channel memberships; a channel whose mute request is in flight keeps what the click set.
    pub fn apply_members(&mut self, ms: &[Member]) {
        let busy = &self.busy;
        let keep: HashSet<String> = self.muted.iter().filter(|id| busy.contains(&format!("mute:{id}"))).cloned().collect();
        self.muted = ms.iter().filter(|m| m.muted() && !busy.contains(&format!("mute:{}", m.channel_id))).map(|m| m.channel_id.clone()).chain(keep).collect();
    }
}

impl App {
    /// Ask for my favorites once per session (retried at the next channel refresh after a failure).
    /// Ask for the favorites again (the server's categories stopped being the source).
    pub fn reload_favs(&mut self) {
        self.fav.loaded = false;
        self.fav.asked = false;
        self.load_favs();
    }

    pub fn load_favs(&mut self) {
        if !self.fav.loaded && !self.fav.asked {
            self.fav.asked = true;
            self.cmd(Cmd::Favs);
        }
    }

    pub fn on_favs(&mut self, result: Result<Vec<String>, String>) {
        if !std::mem::take(&mut self.fav.asked) {
            return; // an answer for a session that ended
        }
        if let Ok(ids) = result {
            self.fav.loaded = true;
            if self.cats.favorites_id().is_some() {
                return; // the Favorites category says which channels are favorites
            }
            merge_favs(&mut self.fav.favs, &self.fav.touched, ids);
        }
    }

    /// Make the channel a favorite, or take it back. Shown at once, undone if the server refuses.
    pub fn toggle_favorite(&mut self, id: String) {
        let key = format!("fav:{id}");
        let me = self.my_id().to_string();
        if me.is_empty() || self.fav.busy.contains(&key) || safe_id(&id).is_err() {
            return;
        }
        if self.cats.active() && self.cats_toggle_favorite(&id) {
            return; // the server's Favorites category is the one source of truth (it keeps the preference in step)
        }
        let on = !self.fav.favs.contains(&id);
        self.fav.busy.insert(key);
        self.fav.touched.insert(id.clone());
        if on {
            self.fav.favs.insert(id.clone());
        } else {
            self.fav.favs.remove(&id);
        }
        self.cmd(Cmd::Favorite { me, id, on });
    }

    pub fn on_favorite_result(&mut self, id: String, on: bool, error: Option<String>) {
        if !self.fav.busy.remove(&format!("fav:{id}")) {
            return; // not ours (a session that ended)
        }
        if let Some(e) = error {
            if on {
                self.fav.favs.remove(&id);
            } else {
                self.fav.favs.insert(id);
            }
            self.status = format!("Could not {} the channel: {}", if on { "favorite" } else { "unfavorite" }, clean_to(&e, 200));
        }
    }

    /// Mute the channel, or unmute it. Shown at once, undone if the server refuses.
    pub fn toggle_mute(&mut self, id: String) {
        let key = format!("mute:{id}");
        if self.fav.busy.contains(&key) || safe_id(&id).is_err() {
            return;
        }
        let on = !self.fav.muted.contains(&id);
        self.fav.busy.insert(key);
        self.set_muted_here(&id, on);
        self.cmd(Cmd::Mute { id, on });
    }

    pub fn set_muted_here(&mut self, id: &str, on: bool) {
        if on {
            self.fav.muted.insert(id.to_string());
            if self.unread.get(id).is_some_and(|u| u.1 == 0) {
                self.unread.remove(id); // a muted channel keeps only its mentions
            }
        } else {
            self.fav.muted.remove(id);
        }
    }

    /// A live membership change. My own click still in flight wins: its answer settles it.
    pub fn on_member_muted(&mut self, id: &str, user: &str, on: bool) {
        if user == self.my_id() && !self.fav.is_busy(&format!("mute:{id}")) {
            self.set_muted_here(id, on);
        }
    }

    pub fn on_mute_result(&mut self, id: String, on: bool, error: Option<String>) {
        if !self.fav.busy.remove(&format!("mute:{id}")) {
            return;
        }
        if let Some(e) = error {
            if on {
                self.fav.muted.remove(&id);
            } else {
                self.fav.muted.insert(id);
            }
            self.status = format!("Could not {} the channel: {}", if on { "mute" } else { "unmute" }, clean_to(&e, 200));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(id: &str, props: &str) -> Member {
        serde_json::from_str(&format!(r#"{{"channel_id":"{id}","msg_count":0,"mention_count":0,"notify_props":{props}}}"#)).unwrap()
    }

    #[test]
    fn favorites_stay_put_and_unreads_leave_their_lists() {
        assert_eq!(section_of("O", true, true), Section::Favorites);
        assert_eq!(section_of("D", true, false), Section::Favorites);
        assert_eq!(section_of("P", false, true), Section::Unreads);
        assert_eq!(section_of("O", false, false), Section::Channels);
        assert_eq!(section_of("P", false, false), Section::Channels);
        assert_eq!(section_of("D", false, false), Section::Direct);
        assert_eq!(section_of("G", false, false), Section::Direct);
    }

    #[test]
    fn muted_channels_count_only_mentions() {
        assert!(counts_unread(false, false));
        assert!(counts_unread(true, true));
        assert!(!counts_unread(true, false));
    }

    #[test]
    fn server_favorites_never_undo_my_own_clicks_and_are_capped() {
        let mut favs: HashSet<String> = ["a".to_string()].into();
        let touched: HashSet<String> = ["b".to_string()].into();
        assert!(merge_favs(&mut favs, &touched, ["a".to_string(), "b".to_string(), "c".to_string()]));
        assert_eq!(favs.len(), 2);
        assert!(favs.contains("c") && !favs.contains("b"));
        assert!(!merge_favs(&mut favs, &touched, ["c".to_string()]));
        let mut full: HashSet<String> = (0..FLAGS_MAX).map(|i| i.to_string()).collect();
        assert!(!merge_favs(&mut full, &HashSet::new(), ["x".to_string()]));
    }

    #[test]
    fn mute_state_follows_the_server_except_while_my_request_is_in_flight() {
        let mut f = FavState::default();
        f.apply_members(&[member("a", r#"{"mark_unread":"mention"}"#), member("b", r#"{"mark_unread":"all"}"#), member("c", "null")]);
        assert_eq!(f.muted, ["a".to_string()].into());
        f.muted.insert("b".into());
        f.busy.insert("mute:b".into()); // I just muted b; the server's copy is older
        f.busy.insert("mute:a".into()); // I just unmuted a
        f.muted.remove("a");
        f.apply_members(&[member("a", r#"{"mark_unread":"mention"}"#), member("b", r#"{"mark_unread":"all"}"#)]);
        assert_eq!(f.muted, ["b".to_string()].into());
    }
}
