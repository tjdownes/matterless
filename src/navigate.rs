// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Moving between channels, threads and teams: opening, closing, stepping, and remembering where I was.

use super::*;

impl App {
    /// Alt+Up / Alt+Down: the previous / next channel as the sidebar shows them; with `unread_only` (Alt+Shift) the next one with unread messages.
    pub(crate) fn step_channel(&mut self, forward: bool, unread_only: bool) {
        let filter = std::mem::take(&mut self.unread_only); // stepping walks the whole list: the order must not jump under the key
        self.step_channel_all(forward, unread_only);
        self.unread_only = filter;
    }

    fn step_channel_all(&mut self, forward: bool, unread_only: bool) {
        // Plain stepping walks channels then direct messages by name, ignoring the Unreads section: opening a channel clears its unread
        // mark, which would move it between sections and make the order jump under the key.
        if self.cats.active() {
            let ids = self.cats_step_ids();
            if let Some(id) = step_target(&ids, self.current.as_deref(), forward, unread_only) {
                self.open_channel(id);
            }
            return;
        }
        let [f, u, c, d] = self.sidebar_lists();
        let by_name = |kinds: &[&str]| {
            let bits = [settings::FOLD_FAVORITES, 0, settings::FOLD_CHANNELS, settings::FOLD_DIRECT];
            let mut v: Vec<(String, String, bool)> = [&f, &u, &c, &d].into_iter().zip(bits).flat_map(|(l, b)| l.iter().map(move |r| (r, b))).filter(|((_, ch), b)| !self.fold_hides(*b, &ch.id) && kinds.contains(&ch.kind.as_str())).map(|(r, _)| r).map(|(l, ch)| (l.to_lowercase(), ch.id.clone(), self.unread.contains_key(&ch.id))).collect();
            v.sort();
            v
        };
        let ids: Vec<(String, bool)> = by_name(&["O", "P"]).into_iter().chain(by_name(&["D", "G"])).map(|(_, id, unread)| (id, unread)).collect();
        if let Some(id) = step_target(&ids, self.current.as_deref(), forward, unread_only) {
            self.open_channel(id);
        }
    }

    /// The open channel is left, for another one or another team: its windows close, and its unsent text and files are kept for its return.
    fn close_channel(&mut self) {
        self.save_copy();
        self.drop_editor();
        self.close_thread();
        self.edit.confirm = None;
        self.post_dlg = None;
        self.history.open = None;
        self.media.viewer = None; // it may show a burn-on-read file, whose post is no longer watched here
        self.fl.zoom = Default::default(); // and ends its download
        self.media.player = None; // another channel: the video stops
        self.close_youtube();
        self.picker = None;
        self.details = None;
        self.pins.close_lists();
        self.fl.close();
        self.fl.note = None;
        self.comp.open = None;
        (self.comp.remote, self.comp.sent, self.comp.due) = (None, None, None);
        self.boxes.preview = [false; 2];
        if let Some(cur) = self.current.take() {
            if !self.draft.is_empty() {
                self.drafts.others.insert(cur.clone(), std::mem::take(&mut self.draft));
            }
            if !self.attach.open.is_empty() {
                self.attach.stash.insert(cur, std::mem::take(&mut self.attach.open));
            }
        }
    }

    /// Drop everything that belongs to the open team (before another team opens, or when none is left). Unsent text and attachments of the
    /// open channel are kept per channel, like on a channel switch.
    pub(crate) fn drop_team_view(&mut self) {
        self.away_leaves();
        self.drafts_stale(); // back in this team, its list is read again and every draft looked at
        self.close_channel();
        self.chan.unknown.clear();
        self.missed.team_left();
        self.close_notif_dialog_for(None); // its channel belongs to the team that is being left
        self.unread.clear(); // counted for the old team's channels; the new team's member list rebuilds it (other teams' counts are on the rail)
        self.find.open = None;
        self.chan.dlg = None;
        self.profile.close(); // an upload on its way stays counted
        if self.jump.take().is_some() && self.status.ends_with('…') {
            self.status.clear();
        }
        self.chan.confirm = None;
        self.cats.reset(); // another team has its own categories; answers for this one are dropped by team id
        self.channels.clear();
        self.chan.server.clear();
        self.forget_history();
        self.unread_state.reset(false);
    }

    pub(crate) fn select_team(&mut self, i: usize) {
        self.drop_team_view();
        self.team = i;
        self.team_state.unread.remove(&self.teams[i].id); // the open team shows no count
        self.team_state.unread_soon = true; // the team I left shows its count now
        self.remember(Some(self.teams[i].id.clone()), None);
        self.last.restore = true; // this team's list will reopen the channel I last had here
        self.cmd(Cmd::Channels(self.teams[i].id.clone()));
        self.cats_request();
        self.load_commands();
        self.threads_switch(); // after `self.team = i`: the list is for the new team
        self.list_copies();
    }

    pub(crate) fn open_thread(&mut self, root: String) {
        let Some(channel) = self.current.clone() else { return };
        let seed: Vec<Post> = self.posts.iter().filter(|p| p.id == root).cloned().collect();
        self.close_thread();
        self.panel.heights.clear(); // heights of the last thread are of no use (and must not pile up)
        let draft = self.panel.drafts.remove(&root).unwrap_or_default();
        self.boxes.preview[1] = false;
        self.forget_undo(1);
        let attachments = self.attach.threads.remove(&root).unwrap_or_default();
        self.thread = Some(Thread { root: root.clone(), channel, posts: seed, draft, attachments, error: String::new(), cap: THREAD_CAP, cut: false, newest_missing: false, filling: None });
        self.show_thread_copy();
        self.cmd(Cmd::Thread(root.clone(), THREAD_CAP));
        self.thread_opened(&root);
    }

    /// Close the thread panel, keeping any unsent reply.
    pub(crate) fn close_thread(&mut self) {
        if self.comp.open.as_ref().is_some_and(|c| c.thread) {
            self.comp.open = None;
        }
        self.boxes.preview[1] = false;
        self.offline.thread = None;
        if let Some(th) = self.thread.take() {
            self.panel.last = Some((th.channel.clone(), th.root.clone()));
            motion::reset(&self.ctx, egui::Id::NULL.with("m_thread"));
            if !th.attachments.is_empty() {
                self.attach.threads.insert(th.root.clone(), th.attachments);
            }
            if !th.draft.is_empty() {
                self.panel.drafts.insert(th.root, th.draft);
            }
        }
    }

    /// Close the editor; unsaved changes are kept for the next time that message is edited.
    pub(crate) fn drop_editor(&mut self) {
        if let Some((id, text, _)) = self.edit.open.borrow_mut().take() {
            let changed = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).find(|p| p.id == id).is_some_and(|p| p.message != text);
            if changed && self.edit.stash.len() < 50 {
                self.edit.stash.insert(id, text);
            }
        }
    }

    /// Remember the open team and channel for the next launch (ids only, in the settings file).
    fn remember(&mut self, team: Option<String>, channel: Option<String>) {
        if let Some(t) = team {
            self.last.team = t;
        }
        if let (Some(c), Some(t)) = (channel, self.team_id().map(String::from)) {
            self.last.channels.insert(t, c);
            if self.last.channels.len() > 50 {
                let keep = self.last.team.clone();
                self.last.channels.retain(|k, _| *k == keep);
            }
        }
        self.last.dirty = true; // written a moment later (see `flush_remembered`), not on every key repeat
    }

    /// Write the remembered team and channel if they changed and the last write was at least 2 seconds ago (or `force`).
    pub(crate) fn flush_remembered(&mut self, force: bool) {
        if !self.last.dirty || self.server.is_empty() {
            return;
        }
        if !force && self.now - self.last.saved_at < 5.0 {
            self.ctx.request_repaint_after(std::time::Duration::from_millis(5100)); // the last change must not wait for the next key press
            return;
        }
        self.last.dirty = false;
        self.last.saved_at = self.now;
        if let Err(e) = self.config(&self.server).save()
            && !std::mem::replace(&mut self.last.warned, true)
        {
            self.status = e; // once: a read-only settings folder must not hide every other message
        }
    }

    pub(crate) fn open_channel(&mut self, id: String) {
        self.open_channel_at(id, true);
    }

    /// `latest`: its newest messages will be shown, so it is read. If not (a link to a message, see `around::Window::seeking`), it is read
    /// when they are.
    pub(crate) fn open_channel_at(&mut self, id: String, latest: bool) {
        self.reopen_conversation(&id);
        self.remember(None, Some(id.clone()));
        if let Some(t) = self.teams.get(self.team) {
            self.visits.visit(&t.id, &id);
        }
        self.close_channel();
        self.fl.preview = None;
        self.edit.backup.clear();
        self.dels.ids.clear();
        self.list.counted.clear();
        self.attach.open = self.attach.stash.remove(&id).unwrap_or_default();
        self.draft = self.drafts.others.remove(&id).unwrap_or_default();
        self.forget_undo(0);
        self.send.switch_box(&id); // its priority and burn-on-read come back with the text
        self.current = Some(id.clone());
        self.load_rights_for(&id);
        self.load_bookmarks(&id);
        self.forget_history();
        self.prepared.borrow_mut().clear();
        self.links.guard.borrow_mut().clear();
        // not seen behind the Admin console (a link, or the open channel was archived): read on the way out
        let copy = latest && self.show_copy(); // (a copy is not read: that waits for the server's messages, see `on_posts`)
        let seen = latest && !copy && !self.chat_hidden();
        if seen && self.window_focused {
            self.unread.remove(&id);
        }
        self.unread_opened();
        if seen {
            self.auto_read(&id);
        }
        self.cmd(Cmd::Posts(id));
    }
}
