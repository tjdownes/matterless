// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Drafts that survive a channel switch and a restart (spec 049). The storage rules (bounds, owner) are in `store::Drafts`, with tests; this
//! is the app side. The live text stays where it always was (`App::draft`, `State::others`, a thread's `draft`, `ui_thread::Panel::drafts`): once a frame the
//! saved copy is brought in line with it, and the settings file is written by the same throttled path as the remembered channel.
//! (This module is a child of the crate root, so it can reach `App`'s private fields.)

use super::*;
use draftsync::BoxKey;

/// The texts of the boxes that are not open, by channel or thread root id. A change is counted and its id noted, so that a frame looks
/// only at what changed instead of hashing every text. (No `DerefMut`: every change goes through a method here.)
#[derive(Default)]
pub(crate) struct DraftMap {
    map: HashMap<String, String>,
    changed: HashSet<String>,
    rev: u64,
}

impl std::ops::Deref for DraftMap {
    type Target = HashMap<String, String>;
    fn deref(&self) -> &Self::Target {
        &self.map
    }
}

impl DraftMap {
    fn note(&mut self, id: &str) {
        self.rev += 1;
        if !self.changed.contains(id) {
            self.changed.insert(id.to_string());
        }
    }

    pub(crate) fn insert(&mut self, id: String, text: String) {
        self.note(&id);
        self.map.insert(id, text);
    }

    pub(crate) fn remove(&mut self, id: &str) -> Option<String> {
        let text = self.map.remove(id);
        if text.is_some() {
            self.note(id);
        }
        text
    }

    pub(crate) fn get_or_default(&mut self, id: String) -> &mut String {
        self.note(&id);
        self.map.entry(id).or_default()
    }

    pub(crate) fn clear(&mut self) {
        self.rev += 1;
        self.changed.extend(self.map.drain().map(|(id, _)| id));
    }

    pub(crate) fn take_changed(&mut self) -> HashSet<String> {
        std::mem::take(&mut self.changed)
    }
}

/// Hashes of everything the saved drafts are made from, so a frame where nothing was typed costs no allocation: first all but the text of
/// the open boxes (of which only whether it is blank), then that text. The other boxes count by their change number (`DraftMap`).
fn fingerprint(owner: &str, current: &str, draft: &str, thread: (&str, &str), keep: bool, revs: (u64, u64)) -> (u64, u64) {
    use std::hash::{Hash, Hasher};
    let hash = |x: &dyn Fn(&mut std::collections::hash_map::DefaultHasher)| {
        let mut d = std::collections::hash_map::DefaultHasher::new();
        x(&mut d);
        d.finish()
    };
    let blank = |t: &str| t.trim_start().is_empty();
    (hash(&|d| (owner, current, blank(draft), thread.0, blank(thread.1), keep, revs).hash(d)), hash(&|d| (draft, thread.1).hash(d)))
}

/// The channel id of a saved channel draft; the list leaves thread drafts out.
fn channel_of(key: &str) -> Option<String> {
    BoxKey::parse(key)?.channel().map(String::from)
}

/// The first non-blank line of a draft, cleaned and cut to `PREVIEW_CHARS` (only the start of the line is walked).
const PREVIEW_CHARS: usize = 60;
pub(crate) fn preview(text: &str) -> String {
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or_default().trim();
    crate::post_view::clean_to(&line.chars().take(PREVIEW_CHARS * 4).collect::<String>(), PREVIEW_CHARS)
}

/// Unsent text, beside what is in the open box (`App::draft`).
#[derive(Default)]
pub struct State {
    /// Unsent text per channel, so a failed send or a channel switch never moves text to another channel.
    pub others: drafts::DraftMap,
    /// Unsent text that is kept between runs (see `drafts`).
    pub store: store::Drafts,
    /// Fingerprint of the draft texts at the last `sync_drafts` (None: sync on the next call).
    pub fp: Option<(u64, u64)>,
    /// The sidebar's Drafts entry is unfolded (this session only).
    pub unfolded: bool,
}

impl App {
    /// Recent mentions: the ordinary message search for `@me`, started at once (spec 069).
    pub(crate) fn open_mentions(&mut self) {
        if self.find.open.is_some() {
            return; // the search window is open: what was typed there stays
        }
        // the server's own username (the login text may be an email, or empty for a token sign-in)
        let (Some(name), true) = (self.me.as_ref().map(|m| m.username.clone()).filter(|n| !n.is_empty()), self.team_id().is_some()) else {
            self.status = "Recent mentions: your username or team is not known yet.".into();
            return;
        };
        self.open_search(format!("@{name}"));
    }

    /// Open the search window on `query` and search at once. Not remembered as a recent search: the user did not type it.
    pub(crate) fn open_search(&mut self, query: String) {
        let mut s = PostSearch { query, quiet: true, ..Default::default() };
        self.run_search(&mut s, 0);
        self.find.open = Some(s);
    }

    /// The two entries at the top of the sidebar list: Recent mentions, and Drafts (count) with the unsent messages of channels, newest
    /// first, while there are any. A click on a draft opens its channel (which puts the text back in the box); the "x" deletes it.
    pub(crate) fn sidebar_entries(&self, ui: &mut egui::Ui, fa: &mut FrameActs) {
        let entry = |ui: &mut egui::Ui, text: String| ui.horizontal(|ui| { ui.add_space(10.0); ui.selectable_label(false, RichText::new(text).size(13.0).color(pal().muted)) }).inner;
        if entry(ui, "@ Recent mentions".into()).on_hover_text("Messages that mention you").clicked() {
            fa.open_mentions = true;
        }
        self.scheduled_entries(ui, fa);
        let n = self.drafts.store.items.iter().filter(|d| channel_of(&d.key).is_some()).count();
        if n == 0 {
            return;
        }
        if entry(ui, format!("Drafts ({n}) {}", if self.drafts.unfolded { "▾" } else { "▸" })).on_hover_text("Unsent messages").clicked() {
            fa.toggle_drafts = true;
        }
        if !self.drafts.unfolded {
            return;
        }
        let now = store::unix_now();
        for d in self.drafts.store.items.iter().rev() {
            let Some(id) = channel_of(&d.key) else { continue };
            let chan = self.channels.iter().find(|c| c.id == id);
            let title = chan.map_or_else(|| "Unavailable channel".to_string(), |c| clean_name(&self.label(c)));
            ui.horizontal(|ui| {
                ui.add_space(22.0);
                // the x is placed first, from the right, so a long text can never push it out of the row
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let failed = self.send.unsent.iter().any(|u| u.channel == id && u.root.is_empty() && u.error.is_some() && !u.opts.burn);
                    let tip = if failed { "Delete this draft. This also discards the message that failed to send, and its files" } else { "Delete this draft" };
                    let x = ui.small_button("x").on_hover_text(tip);
                    crate::a11y::name_with(&x, || format!("Delete the draft in {title}"));
                    if x.clicked() {
                        fa.delete_draft = Some(id.to_string());
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let text = format!("{title}  {}", preview(&d.text));
                        let r = ui.add_enabled(chan.is_some(), egui::Button::new(RichText::new(text).size(12.0).color(pal().muted)).frame(false).truncate());
                        let tip = if chan.is_some() { format!("{title}, {}", update::age(d.at, now)) } else { "Not in the open team, or you left or archived it".to_string() };
                        if r.on_hover_text(tip).clicked() {
                            fa.pick_channel = Some(id.to_string());
                        }
                    });
                });
            });
        }
    }

    /// Apply what `sidebar_entries` asked for.
    pub(crate) fn apply_entries(&mut self, fa: &mut FrameActs) {
        if std::mem::take(&mut fa.open_mentions) {
            self.open_mentions();
        }
        self.drafts.unfolded ^= std::mem::take(&mut fa.toggle_drafts);
        if let Some((channel, root)) = fa.schedule.take() {
            self.open_schedule(channel, root);
        }
        if let Some(act) = fa.sched.take() {
            self.sched_side(act);
        }
        if let Some(id) = fa.delete_draft.take() {
            // a burn-on-read draft is not in the list, so the "x" (on a failed message of that channel) leaves it alone
            if self.send.burn_channels().all(|c| c != id) {
                if self.current.as_deref() == Some(id.as_str()) {
                    self.draft.clear();
                }
                self.drafts.others.remove(&id);
                self.dismiss_mine(&BoxKey::Channel(id.clone()));
                self.send.kept.remove(&id);
            }
            self.send.unsent.retain(|u| u.error.is_none() || u.opts.burn || !u.root.is_empty() || u.channel != id); // only what the list shows
            self.sync_drafts();
        }
    }

    /// Whom the saved drafts belong to: this server and this user id. `None` until both are known.
    fn drafts_owner(&self) -> Option<String> {
        (self.logged_in && !self.server.is_empty() && !self.my_id().is_empty()).then(|| format!("{}\n{}", self.server, self.my_id()))
    }

    /// Drafts are written only when the setting allows it and "Stay signed in" is on (without it nothing of the session is kept).
    pub fn keeps_drafts(&self) -> bool {
        !self.settings.forget_drafts && self.login.stay
    }

    /// The last searches go with the drafts, unless they alone are not wanted.
    pub(crate) fn keeps_searches(&self) -> bool {
        self.keeps_drafts() && !self.settings.forget_searches
    }

    /// Bring the saved copy in line with the text in the message boxes (cheap; a write is only asked for when something changed).
    pub fn sync_drafts(&mut self) {
        let Some(owner) = self.drafts_owner() else { return };
        // nothing allocated while nothing changed: a fingerprint of everything the saved copy is made from (entry order does not matter)
        let (fp, open) = fingerprint(&owner, self.current.as_deref().unwrap_or(""), &self.draft, self.thread.as_ref().map_or(("", ""), |t| (t.root.as_str(), t.draft.as_str())), self.keeps_drafts(), (self.drafts.others.rev, self.panel.drafts.rev));
        let failed = || self.send.unsent.iter().filter(|u| u.error.is_some() && !u.opts.burn && !u.msg.is_empty()); // burn-on-read text never reaches the disk
        let fp = failed().fold(fp, |a, u| {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (&u.pending_id, &u.msg).hash(&mut h);
            a.wrapping_add(h.finish())
        });
        let fp = self.send.burn_channels().fold(fp, |a, c| {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            ("burn", c).hash(&mut h);
            a.wrapping_add(h.finish())
        });
        let fp = std::iter::once(&self.send.opts).chain(self.send.kept.values()).fold(fp, |a, o| {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (&o.channel, o.prio.level.label(), o.prio.ack, o.prio.persistent).hash(&mut h);
            a.wrapping_add(h.finish())
        });
        let fp = self.all_atts().fold(fp, |a, f| {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (f.uid, matches!(f.up, crate::attach::Up::Done(_))).hash(&mut h);
            a.wrapping_add(h.finish())
        });
        let before = self.drafts.fp.replace((fp, open));
        if before == Some((fp, open)) {
            return;
        }
        // (`None`: the server's word changed it, not the keyboard)
        if before.is_some() && self.dsync.open == self.open_boxes() {
            self.dsync.typed = Some(self.now);
        }
        self.dsync.dirty = true;
        // a key typed in an open box touches that draft only, however many there are (a held one keeps its mark: below)
        if before.is_some_and(|(rest, _)| rest == fp) && failed().next().is_none() && !self.open_boxes().iter().any(|k| self.dsync.held.contains_key(k)) {
            let channel = self.current.as_ref().map(|c| (BoxKey::Channel(c.clone()), &self.draft));
            for (key, text) in channel.into_iter().chain(self.thread.as_ref().map(|t| (BoxKey::Thread(t.root.clone()), &t.draft))) {
                if self.keeps_drafts() && !text.trim().is_empty() && !self.burns(&key) {
                    self.last.dirty |= self.drafts.store.put(&key.to_string(), text);
                }
            }
            return;
        }
        let burning: Vec<BoxKey> = self.dsync.kept.keys().filter(|k| self.burns(k)).cloned().collect();
        for k in burning {
            self.dsync.kept.entry(k).and_modify(|k| k.burns = true); // for good: switching it off must not save that text again
        }
        if !self.keeps_drafts() {
            // (it waited on the disk for my return; now it would only stop every switch of servers, with no box to clear it in)
            for c in std::mem::take(&mut self.dsync.left) {
                self.forget_kept_in(&c);
            }
            let mut keep = store::Drafts::default();
            keep.owner = owner;
            if self.login.stay {
                keep.server = self.server_copies(true);
            }
            let keep = keep.without_text();
            if self.drafts.store != keep {
                self.drafts.store = keep; // nothing unsent stays on the disk
                self.last.dirty = true;
            }
            return;
        }
        let mut live: Vec<(BoxKey, &str)> = Vec::with_capacity(self.drafts.others.len() + self.panel.drafts.len() + 2);
        if let Some(c) = &self.current {
            live.push((BoxKey::Channel(c.clone()), self.draft.as_str()));
        }
        if let Some(th) = &self.thread {
            live.push((BoxKey::Thread(th.root.clone()), th.draft.as_str()));
        }
        live.extend(self.drafts.others.iter().filter(|(c, _)| self.current.as_ref() != Some(*c)).map(|(c, t)| (BoxKey::Channel(c.clone()), t.as_str())));
        live.extend(self.panel.drafts.iter().filter(|(r, _)| self.thread.as_ref().is_none_or(|th| th.root != **r)).map(|(r, t)| (BoxKey::Thread(r.clone()), t.as_str())));
        // text typed with burn-on-read on stays in memory: it is never written
        live.retain(|(key, _)| !self.burns(key));
        // messages that failed to send are unsent text too: they come back in their box after a restart, ahead of what is typed there
        let mut kept: Vec<(BoxKey, String)> = Vec::new();
        for u in failed() {
            let key = BoxKey::of(&u.channel, &u.root);
            match kept.iter_mut().find(|k| k.0 == key) {
                Some(k) => k.1 = format!("{}\n{}", k.1, u.msg),
                None => kept.push((key, u.msg.clone())),
            }
        }
        for (key, text) in &mut kept {
            if let Some(i) = live.iter().position(|l| l.0 == *key) {
                let typed = live.swap_remove(i).1;
                if !typed.is_empty() {
                    *text = format!("{text}\n{typed}");
                }
            }
        }
        live.extend(kept.iter().map(|(k, t)| (k.clone(), t.as_str())));
        // saved text of a box that now has burn-on-read on
        let burnt: Vec<store::Draft> = self.drafts.store.items.iter().filter(|d| BoxKey::parse(&d.key).is_some_and(|k| self.burns(&k))).cloned().collect();
        let live: Vec<(String, &str)> = live.into_iter().map(|(k, t)| (k.to_string(), t)).collect();
        let changed = self.drafts.store.update(&owner, &live);
        for i in 0..self.drafts.store.items.len() {
            let d = &self.drafts.store.items[i];
            let Some(key) = BoxKey::parse(&d.key) else { continue };
            let plain = !self.left_by_old_version(&key);
            if d.plain != plain {
                self.drafts.store.items[i].plain = plain;
                self.last.dirty = true;
            }
            if let Some(c) = key.root().and_then(|_| self.key_channel(&key)).filter(|c| *c != self.drafts.store.items[i].channel) {
                self.drafts.store.items[i].channel = c;
                self.last.dirty = true;
            }
        }
        let (kept_changed, went) = self.drafts.store.set_kept(self.dsync.kept.values().filter(|k| !k.burns).map(|k| &k.draft).collect());
        let held = self.holds_to_save();
        self.last.dirty |= kept_changed || self.drafts.store.held != held;
        self.drafts.store.held = held;
        let copies = self.server_copies(false);
        if self.drafts.store.server != copies {
            self.drafts.store.server = copies;
            self.last.dirty = true;
        }
        if changed {
            self.last.dirty = true;
            if burnt.iter().any(|old| !self.drafts.store.items.iter().any(|d| d.key == old.key && d.text == old.text)) {
                self.flush_remembered(true); // it must leave the disk now, not after the throttle
            }
        }
        if went {
            self.flush_remembered(true); // the same for a text that was restored or dismissed, or whose box burns now
        }
    }

    /// After sign-in: put back what this user left unsent on this server. Run before the first channel opens (which takes its draft from here).
    pub fn restore_drafts(&mut self) {
        let Some(owner) = self.drafts_owner() else { return };
        let keep = self.keeps_drafts();
        let saved: Vec<store::Draft> = self.drafts.store.for_owner(&owner).into_iter().filter(|_| keep).cloned().collect();
        if self.drafts.store.owner == owner {
            self.restore_server_copies(&saved);
            if keep {
                self.dsync.restore(&self.drafts.store);
            }
        }
        for d in saved {
            let key = BoxKey::parse(&d.key);
            let (map, id) = match key.clone() {
                Some(BoxKey::Channel(id)) => (&mut self.drafts.others, id),
                Some(BoxKey::Thread(id)) => {
                    if safe_id(&d.channel).is_ok() {
                        self.dsync.threads.insert(id.clone(), d.channel.clone());
                    }
                    (&mut self.panel.drafts, id)
                }
                None => continue, // a damaged or edited file
            };
            if !map.contains_key(&id) {
                map.insert(id, d.text.clone());
            }
            if let Some(key) = key.filter(|_| !d.plain) {
                self.hold_old(key);
            }
        }
        self.sync_drafts(); // another owner's drafts are dropped here
    }

    /// Signing out on purpose: nothing unsent stays on the disk.
    pub fn wipe_drafts(&mut self) -> Option<String> {
        self.drafts.others.clear();
        self.draft.clear();
        self.send.unsent.clear();
        self.panel.drafts.clear();
        if let Some(th) = self.thread.as_mut() {
            th.draft.clear();
        }
        self.drafts.store = store::Drafts::default();
        self.dsync = Default::default(); // signing out deletes nothing on the account
        self.last.dirty = false;
        if self.server.is_empty() { None } else { self.config(&self.server).save().err() } // the caller shows a failure: the drafts are then still on the disk
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_and_keys() {
        assert_eq!(preview("\n  \nhello\nsecond"), "hello");
        assert_eq!(preview(&"é".repeat(100)).chars().count(), PREVIEW_CHARS + 1); // cut, with the ellipsis
        assert_eq!(preview("a\u{202e}b\u{7}c"), "abc"); // no reordering or control characters
        assert_eq!(preview(""), "");
        assert_eq!((channel_of("c:abc"), channel_of("t:abc"), channel_of("c:")), (Some("abc".into()), None, None));
    }

    #[test]
    fn the_entries_delete_a_draft_everywhere_and_open_the_mentions_search() {
        let mut app = demo::app(&egui::Context::default(), "main");
        app.me = Some(demo::me());
        (app.logged_in, app.login.stay, app.server, app.login.user) = (true, true, "https://x.test".into(), "a@b.c".into());
        app.current = Some("c1".into());
        app.draft = "now".into();
        app.drafts.others.insert("c2".into(), "later".into());
        app.sync_drafts();
        assert_eq!(app.drafts.store.items.len(), 2);
        let mut fa = FrameActs { delete_draft: Some("c2".into()), toggle_drafts: true, ..Default::default() };
        app.apply_entries(&mut fa);
        assert!(app.drafts.unfolded && app.drafts.others.is_empty());
        assert_eq!(app.drafts.store.items.iter().map(|d| d.key.as_str()).collect::<Vec<_>>(), ["c:c1"]);
        fa.delete_draft = Some("c1".into()); // the open channel's box is emptied too
        app.apply_entries(&mut fa);
        assert!(app.draft.is_empty() && app.drafts.store.items.is_empty());
        fa.open_mentions = true;
        app.apply_entries(&mut fa);
        assert!(app.find.open.is_none() && app.status.contains("not known"), "no team: a note, not a silent nothing");
        app.teams = demo::teams();
        app.team = 0;
        fa.open_mentions = true;
        app.apply_entries(&mut fa);
        assert_eq!(app.find.open.as_ref().map(|s| s.query.as_str()), Some("@tj"), "the server's username, not the login text");
        assert!(app.find.recent.is_empty(), "the mention search is not a recent search");
        app.find.open.as_mut().unwrap().query = "typed".into();
        fa.open_mentions = true;
        app.apply_entries(&mut fa);
        assert_eq!(app.find.open.as_ref().map(|s| s.query.as_str()), Some("typed"), "an open search keeps its text");
    }

    #[test]
    fn burn_stays_with_its_draft_across_a_switch_and_is_never_saved() {
        let mut app = demo::app(&egui::Context::default(), "main");
        (app.me, *app.channels) = (Some(demo::me()), demo::channels());
        (app.logged_in, app.login.stay, app.server) = (true, true, "https://x.test".into());
        app.open_channel("c-engineering".into());
        app.draft = "secret".into();
        app.sync_drafts();
        assert_eq!(app.drafts.store.items.len(), 1);
        (app.now, app.last.saved_at) = (100.0, 99.0); // the throttle would still wait
        app.send.opts.burn = true; // turned on after typing: the saved copy goes away
        app.sync_drafts();
        assert!(app.drafts.store.items.is_empty() && !app.last.dirty, "written at once");
        app.open_channel("c-design".into());
        assert!(!app.send.opts.burn && app.draft.is_empty(), "nothing is carried into another channel");
        app.give_up_pending(); // quitting from another channel
        app.sync_drafts();
        assert!(app.drafts.store.items.is_empty());
        app.open_channel("c-engineering".into());
        assert!(app.send.opts.burn && app.draft == "secret");
        app.sync_drafts(); // quitting from that channel
        assert!(app.drafts.store.items.is_empty());
        app.send.opts.burn = false;
        app.sync_drafts();
        assert_eq!(app.drafts.store.items[0].text, "secret", "an ordinary draft is saved again");
    }

    #[test]
    fn the_x_of_a_failed_message_leaves_a_hidden_burn_draft() {
        let mut app = demo::app(&egui::Context::default(), "main");
        (app.me, *app.channels) = (Some(demo::me()), demo::channels());
        (app.logged_in, app.login.stay, app.server) = (true, true, "https://x.test".into());
        app.open_channel("c-engineering".into());
        app.post_message("c-engineering".into(), String::new(), "failed".into(), vec![], Default::default());
        app.give_up_pending();
        app.draft = "secret".into();
        app.send.opts.burn = true;
        app.sync_drafts();
        assert_eq!(app.drafts.store.items[0].text, "failed");
        app.apply_entries(&mut FrameActs { delete_draft: Some("c-engineering".into()), ..Default::default() });
        assert!(app.send.unsent.is_empty() && app.drafts.store.items.is_empty());
        assert!(app.draft == "secret" && app.send.opts.burn);
    }

    #[test]
    fn undo_never_brings_text_into_another_channel_or_back_after_a_send() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        let frame = crate::demo::frame;
        let key = |key, modifiers| vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }];
        // type (so the box has an undo history), leave by switching or by sending, then Cmd+Z in the box
        for send in [false, true] {
            frame(&mut app, vec![]);
            app.open_channel("c-engineering".into());
            app.caps.burn = true;
            app.send.opts.burn = true;
            app.draft = "secret".into();
            ctx.memory_mut(|m| m.request_focus(app.boxes.ids[0].unwrap()));
            frame(&mut app, vec![]);
            frame(&mut app, vec![]);
            if send {
                frame(&mut app, key(egui::Key::Enter, egui::Modifiers::NONE));
            } else {
                app.open_channel("c-design".into());
            }
            assert!(app.draft.is_empty(), "send {send}");
            ctx.memory_mut(|m| m.request_focus(app.boxes.ids[0].unwrap()));
            frame(&mut app, vec![]);
            frame(&mut app, key(egui::Key::Z, egui::Modifiers::COMMAND));
            assert_eq!(app.draft, "", "send {send}");
            frame(&mut app, key(egui::Key::ArrowUp, egui::Modifiers::COMMAND));
            assert_eq!(app.draft, "", "send {send}: a burn-on-read text is never recalled");
            app.draft.clear();
            app.send = Default::default();
        }
    }

    #[test]
    fn the_fingerprint_changes_with_any_text_and_a_map_change_is_noted() {
        let base = fingerprint("o", "c1", "hi", ("", ""), true, (1, 0));
        assert_eq!(base, fingerprint("o", "c1", "hi", ("", ""), true, (1, 0)));
        for o in [("o", "hi!", ("", ""), true, (1, 0)), ("o", "hi", ("r", "t"), true, (1, 0)), ("o", "hi", ("", ""), false, (1, 0)), ("o", "hi", ("", ""), true, (2, 0)), ("o", "hi", ("", ""), true, (1, 1))] {
            assert_ne!(base, fingerprint(o.0, "c1", o.1, o.2, o.3, o.4));
        }
        let mut m = DraftMap::default();
        m.insert("a".into(), "x".into());
        m.get_or_default("b".into()).push('y');
        assert_eq!((m.rev, m.take_changed().len()), (2, 2));
        assert!(m.remove("zz").is_none() && m.rev == 2, "nothing there, nothing changed");
        m.clear();
        assert!(m.is_empty() && m.rev == 3 && m.take_changed().len() == 2);
    }
}
