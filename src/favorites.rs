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
    /// The list changed on the server while it was on its way: ask once more.
    again: bool,
    loaded: bool,
    /// Ids of muted channels, from the member objects of the current team (rebuilt at every refresh).
    pub muted: HashSet<String>,
    /// Requests in flight, "fav:<id>" and "mute:<id>": a second click waits for the first answer.
    busy: HashSet<String>,
    /// Mute changes the server just accepted: channel -> when. A member list asked for before the change may still arrive.
    // shortcut: a timer, not "the list was asked for after the change"; raise it if member reads ever take longer.
    settled: HashMap<String, std::time::Instant>,
}

/// How long my accepted mute change outranks a member list.
const SETTLE: std::time::Duration = std::time::Duration::from_secs(10);

impl FavState {
    /// A request for this key ("mute:<channel>") is in flight.
    pub fn is_busy(&self, key: &str) -> bool {
        self.busy.contains(key)
    }

    pub fn begin(&mut self, key: String) {
        self.busy.insert(key);
    }

    /// My word on this channel's mute beats a member list: a request is in flight, or was accepted moments ago.
    pub fn holds_mute(&self, id: &str) -> bool {
        self.settled.get(id).is_some_and(|t| t.elapsed() < SETTLE) || self.is_busy(&format!("mute:{id}"))
    }

    /// The request ended; false if it was not in flight (a session that ended).
    pub fn end(&mut self, key: &str) -> bool {
        self.busy.remove(key)
    }

    /// Take the mute state from a fresh list of my channel memberships; a channel whose mute I just changed keeps what the click set.
    pub fn apply_members(&mut self, ms: &[Member]) {
        self.settled.retain(|_, t| t.elapsed() < SETTLE);
        let keep: HashSet<String> = self.muted.iter().filter(|id| self.holds_mute(id)).cloned().collect();
        self.muted = ms.iter().filter(|m| m.muted() && !self.holds_mute(&m.channel_id)).map(|m| m.channel_id.clone()).chain(keep).collect();
    }
}

impl App {
    /// Ask for the favorites again: the server's categories stopped being the source, or changed on another device (the web app favorites
    /// through them, and no preference event tells of it). The answer replaces what is here, except clicks made after this.
    pub fn reload_favs(&mut self) {
        self.fav.again = self.fav.asked;
        self.fav.loaded = false;
        let FavState { touched, busy, .. } = &mut self.fav;
        touched.retain(|id| busy.contains(&format!("fav:{id}")));
        self.load_favs();
    }

    /// Ask for my favorites once per session (retried at the next channel refresh after a failure).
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
                self.fav.again = false;
                return; // the Favorites category says which channels are favorites
            }
            let FavState { favs, touched, .. } = &mut self.fav;
            let mut new: HashSet<String> = favs.intersection(touched).cloned().collect();
            merge_favs(&mut new, touched, ids);
            if new != **favs {
                **favs = new;
            }
        }
        if std::mem::take(&mut self.fav.again) {
            self.reload_favs();
        }
    }

    /// A `favorite_channel` preference changed on another device. My own click still in flight wins; with the server's categories in use
    /// they say which channels are favorites.
    pub fn on_favorite_live(&mut self, id: &str, on: bool) {
        if safe_id(id).is_err() || self.cats.favorites_id().is_some() || self.fav.is_busy(&format!("fav:{id}")) {
            return;
        }
        // capped both ways: a server that keeps inventing channels cannot grow these without end
        if self.fav.touched.len() < FLAGS_MAX {
            self.fav.touched.insert(id.to_string()); // a late copy of the list must not undo it
        }
        if !on {
            self.fav.favs.remove(id);
        } else if self.fav.favs.len() < FLAGS_MAX {
            self.fav.favs.insert(id.to_string());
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

    pub fn on_mute_result(&mut self, id: String, on: bool, error: Option<String>) {
        if !self.fav.busy.remove(&format!("mute:{id}")) {
            return;
        }
        let prev = crate::notify::ChannelProps { mark_mentions_only: !on, ..self.props_of(&id) };
        if self.change_failed(&id, prev, error.is_some(), |p| p.muted() == on) && let Some(e) = error {
            self.status = format!("Could not {} the channel: {}", if on { "mute" } else { "unmute" }, clean_to(&e, 200));
        } else {
            self.fav.settled.insert(id, std::time::Instant::now());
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

    /// The web app favorites through the sidebar categories: the only event is one about them, also for an app with its own groups.
    #[test]
    fn a_favorite_changed_through_the_categories_elsewhere_is_followed() {
        let mut app = crate::demo::app(&egui::Context::default(), "main");
        app.settings.server_categories = Some(false);
        app.cats.reset();
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        let asked = || rx.try_iter().filter(|c| matches!(c, Cmd::Favs)).count();
        let favs = |app: &App| { let mut f: Vec<String> = app.fav.favs.iter().cloned().collect(); f.sort(); f };
        app.fav = FavState { asked: true, ..Default::default() };
        app.on_favs(Ok(vec!["a".into(), "b".into()]));
        app.on_favorite_live("c", true);
        app.reload_favs();
        app.reload_favs(); // two events in a row: the second asks again when the answer to the first is here
        assert_eq!(asked(), 1);
        app.on_favs(Ok(vec!["a".into(), "b".into()]));
        assert_eq!((asked(), favs(&app)), (1, vec!["a".to_string(), "b".into()]));
        app.fav.touched.insert("b".into()); // my own click while the answer is on its way
        app.fav.favs.remove("b");
        app.on_favs(Ok(vec!["b".into()]));
        assert_eq!((asked(), favs(&app).len()), (0, 0), "a is gone, and b is as I left it");
    }

    #[test]
    fn mute_state_follows_the_server_except_while_my_request_is_in_flight() {
        let mut f = FavState::default();
        f.apply_members(&[member("a", r#"{"mark_unread":"mention"}"#), member("b", r#"{"mark_unread":"all"}"#), member("c", "null")]);
        assert_eq!(f.muted, ["a".to_string()].into());
        f.muted.insert("b".into());
        f.settled.insert("d".into(), std::time::Instant::now()); // unmuted and confirmed; a list asked for earlier still says muted
        f.apply_members(&[member("a", r#"{"mark_unread":"mention"}"#), member("d", r#"{"mark_unread":"mention"}"#)]);
        assert_eq!(f.muted, ["a".to_string()].into());
        f.muted.insert("b".into());
        f.busy.insert("mute:b".into()); // I just muted b; the server's copy is older
        f.busy.insert("mute:a".into()); // I just unmuted a
        f.muted.remove("a");
        f.apply_members(&[member("a", r#"{"mark_unread":"mention"}"#), member("b", r#"{"mark_unread":"all"}"#)]);
        assert_eq!(f.muted, ["b".to_string()].into());
    }
}
