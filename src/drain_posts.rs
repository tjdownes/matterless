// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Events about messages and the channel list: new, changed, deleted and burned messages, a sent post, edits and reactions that failed, a page of posts or threads, the channel list and its members.

use super::*;

/// How many more times the channel list is read for a new direct message that it does not have yet.
pub(crate) const UNKNOWN_RETRIES: u8 = 2;

/// What is known of deleted messages in the open channel.
#[derive(Default)]
pub struct Deletes {
    /// Ids deleted in this channel since it was opened: a refetch that started before the delete must not bring them back.
    pub ids: std::collections::HashSet<String>,
    /// Every delete in the open channel up to this server time is known: the newest post of its first page, or heard live since.
    pub known: i64,
    /// How often the live connection dropped, and up to which drop the missed deletes are known. While these differ, what is heard live
    /// says nothing about what was missed.
    pub drops: u32,
    pub healed: u32,
}

impl App {
    pub(crate) fn on_post_sent(&mut self, p: Post, send_id: u64) {
        self.send.unsent.retain(|u| u.send_id != send_id);
        self.send.echo_warn.remove(&send_id);
        if let Some(o) = self.send.in_flight.remove(&send_id) {
            self.warn_unapplied(&o, &p);
        }
        self.on_posted(p, None);
    }

    /// Say what the server left out of a message of mine.
    pub(crate) fn warn_unapplied(&mut self, o: &priority::SendOpts, p: &Post) {
        let Some(warn) = priority::unapplied(o, p) else { return };
        self.status = warn;
        // a plain post that was meant to burn: offer to take it back (another warning must not clear an earlier offer)
        if o.burn && !priority::is_burn(p) && !p.id.is_empty() {
            self.burn.unburned = Some((p.channel_id.clone(), p.id.clone()));
        }
    }

    pub(crate) fn on_revealed(&mut self, p: Box<Post>, server_now: Option<i64>) {
        self.note_burn_files(&p);
        // the time left is the server's `expire_at` against the server's own clock, kept as a deadline (and never more than
        // the configured duration); only for a post that is still here and not burned already
        let here = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).any(|x| x.id == p.id);
        let cap = if p.props.read_ms > 0 { p.props.read_ms } else { i64::from(self.caps.burn_secs) * 1000 }; // this post's own reading time first
        let left = priority::remaining_ms(p.metadata.expire_at, server_now, cap);
        if let Some(n) = server_now {
            self.burn.note_server_time(n);
            self.burn_chips_changed();
        }
        if here && !self.burn.burned.contains(&p.id) && self.start_burn(&p.id, left) {
            self.burn.opened.get_mut().insert(p.id.clone(), priority::burn_note(&p));
            self.on_edited(*p);
        }
    }

    /// Run `f` on my own burn-on-read post `id` wherever it is shown; true when there was one.
    fn with_my_burn(&mut self, id: &str, f: impl Fn(&mut Post)) -> bool {
        let me = self.my_id().to_string();
        let mine = |p: &&mut Post| p.id == id && p.user_id == me && priority::is_burn(p);
        let a = self.posts.iter_mut().filter(mine).map(&f).count();
        let b = self.thread.as_mut().map_or(0, |t| t.posts.iter_mut().filter(mine).map(&f).count());
        if a + b > 0 {
            self.list.heights.remove(id);
        }
        a + b > 0
    }

    /// Someone opened my burn-on-read post (live): they join its readers.
    pub(crate) fn on_burn_read(&mut self, id: &str, who: &[String]) {
        self.with_my_burn(id, |p| priority::add_recipients(&mut p.metadata.recipients, who));
    }

    /// Everyone opened my burn-on-read post: the server's time when it is deleted for everyone starts its countdown.
    pub(crate) fn on_burn_all_read(&mut self, id: &str, at: i64) {
        self.with_my_burn(id, |p| p.metadata.expire_at = at);
    }

    /// The size of a channel and the server's clock, for the author's view.
    pub(crate) fn on_burn_info(&mut self, channel: String, members: i64, server_now: Option<i64>) {
        self.mass_members(&channel, members);
        self.burn.set_info(channel, members, server_now);
        self.burn_chips_changed();
    }

    /// The author's chips may read differently (a new count or clock): their rows are measured again.
    fn burn_chips_changed(&mut self) {
        let me = self.my_id().to_string();
        let ids: Vec<String> = self.posts.iter().filter(|p| p.user_id == me && priority::is_burn(p)).map(|p| p.id.clone()).collect();
        for id in ids {
            self.list.heights.remove(&id);
        }
    }

    /// My own burn-on-read post is shown: ask once in a while how many people its channel has, and the server's clock.
    pub(crate) fn want_burn_info(&mut self, channel: &str) {
        if self.burn.ask_members(channel) {
            self.cmd(Cmd::MemberCount(channel.to_string()));
        }
    }

    pub(crate) fn on_ack_changed(&mut self, add: bool, a: priority::Ack) {
        let in_channel = posts::apply_ack(&mut self.posts, &a, add);
        let in_thread = self.thread.as_mut().is_some_and(|t| posts::apply_ack(&mut t.posts, &a, add));
        if in_channel || in_thread {
            self.list.heights.remove(&a.post_id);
        }
    }

    pub(crate) fn on_reaction_failed(&mut self, reaction: Reaction, add: bool, error: String) {
        self.status = format!("Could not change your reaction: {error}");
        if self.reactions_in_flight.finish(&reaction) {
            self.apply_reaction_everywhere(&reaction, !add); // undo what was shown optimistically
            // and ask the server what the truth is, in case quick clicks left the screen guessing
            if let Some(ch) = self.current.clone() {
                self.cmd(Cmd::Posts(ch));
            }
            self.fetch_thread();
        }
    }

    pub(crate) fn on_edit_failed(&mut self, id: String, message: String, error: String) {
        // put the old text back (the new one was shown optimistically)
        if let Some(original) = self.edit.backup.remove(&id) {
            set_message(&mut self.posts, &id, &original);
            if let Some(t) = self.thread.as_mut() {
                set_message(&mut t.posts, &id, &original);
            }
        }
        let on_screen = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).any(|p| p.id == id);
        let reopen = on_screen && self.edit.open.borrow().is_none();
        if reopen {
            *self.edit.open.borrow_mut() = Some((id, message.clone(), true)); // give the user's text back
        }
        self.status = edit_failure_message(&error, &message, reopen);
    }

    pub(crate) fn on_channels(&mut self, c: Vec<Channel>) {
        let me = self.my_id().to_string();
        for ch in c.iter().filter(|c| c.kind == "D") {
            if let Some(o) = dm_other(&ch.name, &me) {
                self.lookup(o);
            }
        }
        let listed: HashSet<&str> = c.iter().map(|n| n.id.as_str()).collect(); // thousands on both sides: not a search each
        // a new conversation this answer does not list yet: ask again (throttled in `frame_start`), a few times
        for (id, left) in &mut self.chan.unknown {
            if *left > 0 && !listed.contains(id.as_str()) {
                *left -= 1;
                self.chan.refresh = true;
            }
        }
        // A group message being made into a channel (`chan.converting`: false while the request runs, true once done) may be missing from a
        // list without being gone: its unsent text stays. A list that shows it as a channel ends that.
        self.chan.converting.retain(|id, _| !c.iter().any(|n| &n.id == id && n.kind == "P"));
        // Gone = in the last list the server gave, not in this one (a channel I just joined or opened is not yet in an older list).
        let gone: Vec<String> = self.chan.server.iter().filter(|o| !self.chan.converting.contains_key(*o) && !listed.contains(o.as_str())).cloned().collect();
        let local: Vec<Channel> = self.channels.iter().filter(|o| (!self.chan.server.contains(&o.id) || self.chan.converting.get(&o.id) == Some(&false)) && !listed.contains(o.id.as_str())).cloned().collect();
        self.chan.server = c.iter().map(|n| n.id.clone()).collect();
        *self.channels = c;
        self.channels.extend(local); // joined or opened here, not in this (older) answer yet
        // a channel I was in is gone elsewhere (removed, archived, deleted): never leave me reading it
        let lost = self.current.as_ref().is_some_and(|id| gone.contains(id));
        let had_draft = lost && self.leave_current();
        for g in &gone {
            self.forget_channel(g);
        }
        if lost {
            self.status = format!("That channel was removed, archived or deleted.{}", if had_draft { " Your unsent text was dropped." } else { "" });
        }
        self.dsync.left.retain(|id| !self.channels.iter().any(|c| &c.id == id));
        self.boot.channels();
        self.channels_changed();
        self.cats_watch_channels();
        if !self.cats.active() {
            self.cats_request(); // a retry after a failed first ask (an old server answers each time; that is one cheap request per refresh)
        }
        self.after_channels();
        // the first list after sign-in: back to where I was (or the default channel)
        if std::mem::take(&mut self.last.restore) && self.current.is_none() {
            let last = self.team_id().and_then(|t| self.last.channels.get(t)).cloned();
            if let Some(id) = pick_channel(last.as_deref(), &self.channels) {
                self.open_channel(id);
            }
        }
        // a channel opened before it was in the list (a link, a new message) could not be asked about then
        if let Some(id) = self.current.clone() {
            self.load_rights_for(&id);
        }
        self.resume_link(); // last: the restored channel must be open before a link moves on from it
    }

    pub(crate) fn on_posts(&mut self, p: Vec<Post>) {
        if self.in_past() {
            return; // the latest messages do not touch the ones shown
        }
        let copy = self.drop_copy();
        // shortcut: with collapsed threads a page has no replies, so one that races the fetch is counted twice until the next load
        // The server's reply_count already includes the replies it sent us; don't count them again when they echo live.
        self.list.counted.extend(p.iter().filter(|x| !x.root_id.is_empty()).map(|x| x.id.clone()));
        if !self.list.known {
            self.list.known = true;
            self.list.more = p.len() >= PAGE;
            self.dels.known = p.iter().map(|x| x.create_at).max().unwrap_or(0);
        }
        if !self.posts.is_empty() {
            latex::scrub(&self.ctx); // a refetch: a held message may be gone or changed
        }
        // After a long disconnect the newest page can start after everything we hold: the middle is missing and
        // "Load earlier" (which pages back from the oldest loaded post) could never fill it. Start over from the new page.
        if let Some(keep) = gap_survivors(&self.posts, &p) {
            self.posts = keep;
            self.list.more = p.len() >= PAGE;
            self.list.loading_older = None;
            self.list.cap = MAX_POSTS;
            self.list.heights.clear();
        }
        // posts deleted meanwhile (and the replies of such a root) must not come back from a fetch that started before the delete
        let mut p = p;
        apply_delete(&mut p, &self.dels.ids);
        // keep live posts that arrived while the list was loading, drop ones the page no longer has
        let held = reconcile(std::mem::take(&mut self.posts), &p);
        self.posts = merge_posts(p, held, self.list.cap, self.me.as_ref().map_or("", |m| m.id.as_str()));
        self.list.more |= self.posts.len() >= self.list.cap; // the merge may have trimmed the oldest
        if let Some(ch) = self.current.clone().filter(|_| copy) {
            // now the channel is seen, and read; the page after the answer to that places the "New messages" line
            if self.on_screen(&ch) {
                self.unread.remove(&ch);
            }
            self.auto_read(&ch);
            self.cmd(Cmd::Posts(ch));
        } else {
            self.unread_posts_in();
        }
        let me = self.my_id().to_string();
        let mine: Vec<String> = self.posts.iter().filter(|p| p.user_id == me && priority::is_burn(p)).map(|p| p.channel_id.clone()).take(1).collect();
        for channel in mine {
            self.want_burn_info(&channel);
        }
    }

    /// What was deleted while the live connection was down. Only this answer ends the gap: after a failed request the next reconnect asks
    /// from the same time again. (A channel opened since then has a page newer than the gap.)
    pub(crate) fn on_deleted(&mut self, drops: u32, list: Vec<(String, String)>) {
        if drops == self.dels.drops {
            self.dels.healed = drops; // an answer for an older drop has nothing to end
        }
        // shortcut: the root's count may have been read after this delete, so it is lowered only for a reply known here; for another
        // one it can stay too high until the root is loaded again (a held reply knows its root itself)
        let list = list.into_iter().map(|(id, root)| if self.list.counted.contains(&id) { (id, root) } else { (id, String::new()) }).collect();
        self.drop_posts(list);
    }

    pub(crate) fn on_older(&mut self, p: Vec<Post>) {
        self.list.loading_older = None;
        self.list.more = p.len() >= PAGE;
        self.list.counted.extend(p.iter().filter(|x| !x.root_id.is_empty()).map(|x| x.id.clone()));
        let hide = self.me.as_ref().filter(|_| self.settings.hide_join_leave).map(|m| m.username.as_str());
        let held = channel_posts(&self.posts, hide);
        let first = held.first().map(|p| p.id.as_str());
        self.list.anchor.keep(&held, first.and_then(|id| self.list.heights.get(id)));
        if let Some(id) = first {
            self.list.heights.remove(id); // it may have gained or lost a day divider or its grouping
        }
        self.list.cap = usize::MAX; // never trim away what the user asked for (bounded by how far they scroll back)
        let mut p = p;
        apply_delete(&mut p, &self.dels.ids);
        self.posts = merge_posts(p, std::mem::take(&mut self.posts), self.list.cap, self.me.as_ref().map_or("", |m| m.id.as_str()));
    }

    pub(crate) fn on_older_failed(&mut self, error: String) {
        self.list.loading_older = None;
        self.status = format!("Could not load earlier messages: {error}");
    }

    pub(crate) fn on_thread_posts(&mut self, root: String, cap: usize, fetch: crate::api::ThreadFetch) {
        // an answer for a smaller cap than the panel now asks for (a slow earlier request) must not replace a newer one
        if self.thread.as_ref().is_some_and(|t| t.root == root && t.cap == cap) {
            self.drop_thread_copy();
        }
        if let Some(th) = self.thread.as_mut().filter(|t| t.root == root && t.cap == cap) {
            th.error.clear();
            (th.cut, th.newest_missing) = (fetch.cut, fetch.newest_missing);
            if !th.posts.is_empty() {
                latex::scrub(&self.ctx); // as in `on_posts`
            }
            let mut p = fetch.posts;
            apply_delete(&mut p, &self.dels.ids);
            let held = reconcile(std::mem::take(&mut th.posts), &p);
            th.posts = merge_posts(p, held, usize::MAX, self.me.as_ref().map_or("", |m| m.id.as_str()));
            self.thread_loaded(&root);
            self.thread_arrived(&root, fetch.cut);
        }
    }

    pub(crate) fn on_thread_failed(&mut self, root: String, error: String) {
        if let Some(th) = self.thread.as_mut().filter(|t| t.root == root) {
            th.filling = None;
            th.error = format!("Could not load this thread: {error}");
        }
    }

    pub(crate) fn on_members(&mut self, ms: Vec<Member>, read: std::time::Instant) {
        // Rebuilt from the server, so reads on other devices are picked up; but where I read everything since this list was asked for, what is
        // known here is newer.
        self.team_state.read_there.retain(|_, (when, _)| *when > read);
        let last: HashMap<&str, i64> = self.channels.iter().map(|c| (c.id.as_str(), c.last_post_at)).collect();
        let newer: HashSet<String> = self.team_state.read_there.iter().filter(|(id, (_, at))| last.get(id.as_str()).is_none_or(|l| l <= at)).map(|(id, _)| id.clone()).collect();
        self.unread.retain(|id, _| newer.contains(id));
        self.fav.apply_members(&ms);
        self.notif_apply_members(&ms);
        self.load_favs(); // a retry after a failed first ask
        self.notify_missed(&ms, read);
        let held = self.unread_state.hold.then(|| self.current.clone()).flatten();
        let channels: HashMap<&str, &Channel> = self.channels.iter().map(|c| (c.id.as_str(), c)).collect();
        for m in ms {
            if newer.contains(&m.channel_id) || self.on_screen(&m.channel_id) && held.as_deref() != Some(&m.channel_id) {
                continue; // being read (under the Admin console, or while the list shows the past, the open channel counts like the others)
            }
            let chan = channels.get(m.channel_id.as_str());
            let total = chan.map_or(0, |c| c.total_msg_count);
            let is_dm = chan.is_some_and(|c| c.kind == "D" || c.kind == "G"); // the server counts every direct message as a mention
            let unread = total.saturating_sub(m.msg_count).max(0);
            if unread > 0 && favorites::counts_unread(self.fav.muted.contains(&m.channel_id), m.mention_count > 0 && !is_dm) {
                self.unread.insert(m.channel_id, (unread, m.mention_count));
            }
        }
    }

    pub(crate) fn on_dm_opened(&mut self, c: Channel) {
        self.close_card();
        if !self.channels.iter().any(|x| x.id == c.id) {
            self.channels.push(c.clone());
        }
        self.open_channel(c.id);
    }

    /// A post was changed (by anyone), or a burn-on-read post was opened.
    pub(crate) fn on_edited(&mut self, p: Post) {
        // confirmed: only by an event that carries the text we hold (a pin echo of the old text, while my edit is in flight, is not)
        if self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).find(|x| x.id == p.id).is_none_or(|x| x.message == p.message) {
            self.edit.backup.remove(&p.id);
        }
        // someone else changed the message that is open in the editor: say so, the user's text is kept
        let others_edit = self.edit.open.borrow().as_ref().is_some_and(|(id, ..)| *id == p.id) && self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).any(|x| x.id == p.id && x.edit_at != p.edit_at && x.message != p.message);
        if others_edit {
            self.status = "This message was changed by someone else while you were editing it; saving will replace their change.".into();
        }
        let locked = self.pin_busy(&p.id);
        let in_channel = apply_edit(&mut self.posts, &p, locked);
        let in_thread = self.thread.as_mut().is_some_and(|t| {
            if let Some(pages) = &mut t.filling {
                apply_edit(pages, &p, locked);
            }
            apply_edit(&mut t.posts, &p, locked)
        });
        if in_channel || in_thread {
            self.list.heights.remove(&p.id);
        }
        self.pins.live_edit(&p);
        self.copy_edited(&p);
        self.cmdst.edited(&p);
        latex::scrub(&self.ctx);
    }

    /// A post is gone (deleted, burned, or its time ran out): out of every list and cache. A burn-on-read message I had opened is announced.
    pub(crate) fn drop_post(&mut self, id: String, event_root: String) {
        self.drop_posts(vec![(id, event_root)]);
    }

    /// `drop_post` for many (id, root from the event), going through the lists once: a catch-up can name 1,000.
    fn drop_posts(&mut self, list: Vec<(String, String)>) {
        if list.is_empty() {
            return;
        }
        let ids: HashSet<String> = list.iter().map(|(id, _)| id.clone()).collect();
        self.copy_gone(&ids);
        let held = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).filter(|p| ids.contains(&p.id));
        let mut held: HashMap<String, Post> = held.map(|p| (p.id.clone(), p.clone())).collect();
        let mut fewer: HashMap<String, i64> = HashMap::new(); // replies gone, by root
        let mut files = Vec::new();
        let mut rows = self.fl.drop_rows_of(&ids);
        for (id, event_root) in list {
            let post = held.remove(&id);
            let known_root = post.as_ref().map_or(String::new(), |p| p.root_id.clone());
            let was_open = self.burn.burns.remove(&id).is_some() && post.is_some();
            // both copies: a page read after the deadline leaves the held one without its files (`seal_if_burn`)
            let gone: Vec<Post> = self.burn.opened.get_mut().remove(&id).into_iter().chain(post).collect();
            files.extend(gone.iter().flat_map(|p| &p.metadata.files).map(|f| f.id.clone()));
            if let Some(p) = gone.first().filter(|p| priority::is_burn(p)) {
                if self.burn.burned.len() > 5000 {
                    self.burn.burned.clear();
                }
                self.burn.burned.insert(id.clone());
                if was_open {
                    self.announce_flip = !self.announce_flip;
                    self.announce = (p.channel_id.clone(), format!("Message burned{}", if self.announce_flip { "\u{200b}" } else { "" }));
                }
                gone.iter().for_each(|p| self.scrub_burn(p));
            }
            // listed in the Files window, of a message not held here (it may have been burn-on-read, so its files go as if it was), or of an
            // unopened burn-on-read one, which is held without its files (`seal_if_burn`)
            if gone.first().is_none_or(priority::is_burn) {
                for (_, f) in rows.extract_if(.., |(p, _)| *p == id) {
                    self.forget_file(&f);
                    files.push(f);
                }
            }
            self.edit.stash.remove(&id);
            self.edit.backup.remove(&id);
            self.list.heights.remove(&id);
            self.prepared.borrow_mut().remove(&id);
            // a deleted reply lowers its root's reply count (the event carries the root even when the reply is not loaded)
            let root = if event_root.is_empty() { known_root } else { event_root };
            // Our own delete and its live echo both arrive: the second one must change nothing (not lower the reply count again).
            if self.dels.ids.insert(id.clone()) && !root.is_empty() {
                self.list.counted.remove(&id);
                *fewer.entry(root).or_default() += 1;
            }
        }
        // shortcut: the files of a plain message (not burn-on-read) deleted in a channel that is not open are not known here, so its video stays
        // until two others were loaded; note the posts of cached videos if that matters
        files.sort();
        files.dedup();
        if !files.is_empty() {
            self.cmd(Cmd::ForgetVideos(files));
        }
        if self.dels.ids.len() > 5000 {
            self.dels.ids.clone_from(&ids); // events cover every channel; the set only needs to outlive a refetch in flight
        }
        if !fewer.is_empty() {
            for p in &mut self.posts {
                p.reply_count = p.reply_count.saturating_sub(fewer.get(&p.id).copied().unwrap_or(0));
            }
        }
        self.cmdst.notes.retain(|n| !ids.contains(&n.id));
        apply_delete(&mut self.posts, &ids);
        if self.thread.as_ref().is_some_and(|t| ids.contains(&t.root)) {
            self.close_thread();
        } else if let Some(t) = self.thread.as_mut() {
            apply_delete(&mut t.posts, &ids);
            // a page asked for after a post that is gone now would not be recognised: read it from the start again
            if t.filling.as_mut().is_some_and(|pages| apply_delete(pages, &ids)) {
                self.fetch_thread();
            }
        }
        for id in &ids {
            self.forget_kept(&draftsync::BoxKey::Thread(id.clone())); // that thread cannot be opened any more
        }
        self.pins.live_delete(&ids);
        latex::scrub(&self.ctx);
        if self.edit.open.borrow().as_ref().is_some_and(|(e, ..)| ids.contains(e)) {
            *self.edit.open.borrow_mut() = None;
            self.status = "The message you were editing was deleted.".into();
        }
        if self.edit.confirm.as_ref().is_some_and(|(c, _)| ids.contains(c)) {
            self.edit.confirm = None;
        }
        if self.post_dlg.as_ref().is_some_and(|d| ids.contains(d.post())) {
            self.post_dlg = None;
        }
        if self.history.open.as_ref().is_some_and(|h| ids.contains(&h.post)) {
            self.history.open = None;
        }
        if self.burn.unburned.as_ref().is_some_and(|(_, u)| ids.contains(u)) {
            self.burn.unburned = None;
        }
    }

    /// Messages whose time ran out are dropped, and a repaint is asked for the next one.
    pub(crate) fn sweep_burns(&mut self, ctx: &egui::Context) {
        let gone: Vec<String> = self.burn.burns.iter().filter(|(_, d)| d.left_ms() <= 0).map(|(k, _)| k.clone()).collect();
        for id in gone {
            self.drop_post(id, String::new());
        }
        if let Some(next) = self.burn.burns.values().map(priority::Deadline::left_ms).min() {
            ctx.request_repaint_after(std::time::Duration::from_millis(next.unsigned_abs().min(1000)));
        }
    }

    /// Start the clock of a message I opened. False (and nothing shown) when too many are open: expired ones are cleared first.
    fn start_burn(&mut self, id: &str, left_ms: i64) -> bool {
        if self.burn.burns.len() >= 500 {
            self.sweep_burns(&self.ctx.clone());
        }
        if self.burn.burns.len() >= 500 {
            self.status = "Too many burn-on-read messages are open: wait for some to burn.".into();
            return false;
        }
        self.burn.burns.insert(id.to_string(), priority::Deadline::after_ms(left_ms));
        true
    }

    /// One request per post and kind at a time (a lost answer frees the button after 30 s).
    pub(crate) fn begin_act(&mut self, post: &str, what: &'static str) -> bool {
        let now = std::time::Instant::now();
        let key = (post.to_string(), what);
        if self.burn.act_busy.get(&key).is_some_and(|t| now.duration_since(*t) < std::time::Duration::from_secs(30)) {
            return false;
        }
        self.burn.act_busy.insert(key, now);
        true
    }

    /// Everything the screen keeps about a burn-on-read post that is gone: the Markdown and link caches, its pictures and previews, and
    /// the picture viewer and video player when they show one of its files.
    pub(crate) fn scrub_burn(&mut self, p: &Post) {
        *self.md.borrow_mut() = Default::default();
        // an open question about a link may quote this message (which one it came from is not known); an integration's page is not a message's
        if self.links.ask.as_ref().is_some_and(|(shown, _)| shown != linkguard::COMMAND_ASK) {
            self.links.ask = None;
        }
        if matches!(self.jump, Some(permalink::Jump::Elsewhere(_))) {
            self.jump = None;
        }
        let mut guard = self.links.guard.borrow_mut();
        if !guard.is_empty() {
            // the guard does not know whose links it holds: it goes, and the prepared messages with it, so that theirs are watched again
            guard.clear();
            self.prepared.borrow_mut().clear();
        }
        drop(guard);
        // coloured code blocks. shortcut: egui offers no way to empty its cache of laid-out text, which forgets what is not drawn in the next
        // frame (`latex::scrub` in `drop_posts` asks for one)
        self.ctx.memory_mut(|m| m.caches = Default::default());
        for f in &p.metadata.files {
            self.forget_file(&f.id);
        }
        for e in &p.metadata.embeds {
            let urls: Vec<&String> = match e {
                embeds::Embed::Card { url, image, .. } => url.iter().chain(image.iter().map(|i| &i.0)).collect(),
                embeds::Embed::Image { url, .. } => vec![url],
                embeds::Embed::Quote { .. } => vec![],
            };
            for u in urls {
                embeds::forget(u, &mut self.pics.files, &mut self.pics.preview_ok.borrow_mut());
            }
        }
        self.list.heights.remove(&p.id);
    }

    /// A file of a burned message: its row, pictures and windows go, and it is not asked for again.
    fn forget_file(&mut self, id: &str) {
        // shortcut: emptied whole past 5,000; an old Files window could then ask for one of them again: drop the oldest first if that matters
        if self.burn.gone_files.len() > 5000 {
            self.burn.gone_files.clear();
        }
        self.burn.gone_files.insert(id.to_string());
        self.fl.drop_row(id);
        self.pics.files.remove(id);
        self.pics.files_drawn.remove(id);
        self.pics.tiles.retain(|k, _| !matches!(k, Key::Tile(f) | Key::Thumb(f) if f == id));
        self.pics.video_len.remove(id);
        self.pics.seen_files.borrow_mut().retain(|x| x != id);
        self.pics.want_files.borrow_mut().retain(|(x, _)| x != id);
        if self.media.viewer.as_ref().is_some_and(|v| v.id == id) {
            self.media.viewer = None;
            self.fl.zoom = Default::default(); // the sharp copy too
            self.close_pdf(); // not at the next frame: a hidden window may not draw one for a long time
        }
        if self.media.player.as_ref().is_some_and(|pl| pl.file_id() == id) {
            self.media.player = None;
        }
    }

    /// Every received post passes here once: a burn-on-read post of someone else loses its text and files unless it is open here, and
    /// one that burned this session is not listed again (see `priority::seal_if_burn`).
    pub(crate) fn seal_event(&self, e: &mut Evt) {
        let me = self.my_id().to_string();
        let seal = |p: &mut Post| {
            self.note_burn_files(p);
            priority::seal_if_burn(p, &me, &self.burn.burns);
        };
        let list = |v: &mut Vec<Post>| {
            v.retain(|p| !self.burn.burned.contains(&p.id));
            v.iter_mut().for_each(seal);
        };
        match e {
            Evt::Posts(_, v) | Evt::Older(_, _, v) | Evt::Around { result: Ok((v, _)), .. } | Evt::Newer { result: Ok(v), .. } | Evt::ThreadPage { result: Ok(v), .. } => list(v),
            Evt::ThreadPosts(_, _, f) => list(&mut f.posts),
            Evt::PostedLive(p, _) => {
                p.names = if p.names.contains(&me) { vec![me.clone()] } else { vec![] };
                p.followers = if p.followers.contains(&me) { vec![me.clone()] } else { vec![] };
                seal(p);
            }
            Evt::Posted(p, _) | Evt::PostEdited(p) => seal(p),
            Evt::Resolved { result: Ok(p), .. } => seal(p),
            Evt::SearchResults { result: Ok((v, _)), .. } | Evt::PinnedList { result: Ok(v), .. } | Evt::SavedList { result: Ok(v), .. } => list(v),
            _ => {}
        }
    }

    /// Remember the files of a burn-on-read post before they are sealed away (see `BurnState::files`), and my own post, which I never open
    /// (`BurnState::opened`). shortcut: at most OWN_BURNS_MAX; one past that is cleaned up only if it burns while it is loaded.
    /// Nor is one that burns while the connection is down and its channel is not open: the reconnect asks for the deletions of the open channel only.
    pub(crate) fn note_burn_files(&self, p: &Post) {
        if priority::is_burn(p) {
            let mut set = self.burn.files.borrow_mut();
            let room = BURN_FILES_MAX.saturating_sub(set.len());
            set.extend(p.metadata.files.iter().map(|f| f.id.clone()).take(room));
            let mut opened = self.burn.opened.borrow_mut();
            // (a copy that names no files must not replace one that does)
            let fits = if opened.contains_key(&p.id) { !p.metadata.files.is_empty() } else { opened.len() < OWN_BURNS_MAX };
            if p.user_id == self.my_id() && fits && !self.burn.burned.contains(&p.id) {
                opened.insert(p.id.clone(), priority::burn_note(p));
            }
        }
    }

    /// Something new arrived in the open channel: mark it read, or, if I marked it unread, count it.
    fn read_open_channel(&mut self, channel: &str) {
        if self.unread_state.hold {
            let e = self.unread.entry(channel.to_string()).or_default();
            e.0 = e.0.saturating_add(1);
        } else {
            self.cmd(Cmd::Read(channel.to_string()));
        }
    }

    /// A reply arrived: show it in its open thread, and bump the chip on its root once.
    fn posted_reply(&mut self, p: &Post, mine: bool, threaded: bool) {
        if let Some(th) = self.thread.as_mut().filter(|t| t.root == p.root_id)
            && !th.posts.iter().any(|x| x.id == p.id)
        {
            let at = th.posts.partition_point(|x| x.create_at <= p.create_at);
            th.posts.insert(at, p.clone());
            self.panel.jump |= mine; // sending jumps to the bottom, even from further up
        }
        if threaded && !mine && self.thread.as_ref().is_some_and(|t| t.root == p.root_id) {
            self.thread_seen(&p.root_id);
        }
        apply_reply(&mut self.posts, &mut self.list.counted, p);
        if threaded && mine {
            // I am part of this thread now ("notify me of replies to threads I took part in")
            self.threads.joined(&p.root_id);
            if let Some(r) = self.posts.iter_mut().find(|r| r.id == p.root_id && !r.participants.contains(&p.user_id)) {
                r.participants.push(p.user_id.clone());
            }
        }
    }

    /// A new post arrived live (or as the echo of our own send). `channel_type` is only known for live posts.
    pub(crate) fn on_posted(&mut self, p: Post, channel_type: Option<String>) {
        let sent_here = self.delivered(&p) || channel_type.is_none();
        if p.user_id == self.my_id() && !p.is_system() {
            self.note_sent(&p);
        }
        if channel_type.is_some() && self.dels.drops == self.dels.healed && self.current.as_deref() == Some(&p.channel_id) {
            self.dels.known = self.dels.known.max(p.create_at);
        }
        if p.user_id == self.my_id() && priority::is_burn(&p) {
            self.want_burn_info(&p.channel_id.clone());
        }
        let scope = typing_scope(&p.channel_id, &p.root_id);
        if let Some(list) = self.who.typing.get_mut(&scope) {
            list.retain(|(u, _)| *u != p.user_id); // a message ends "is typing" (a reply: in its thread)
            if list.is_empty() {
                self.who.typing.remove(&scope);
            }
        }
        let Some(channel) = self.channels.iter().find(|c| c.id == p.channel_id).cloned() else {
            // Another team's channel, or a new DM/channel we have not loaded: reload the list soon (see ui()).
            // The server tells us a post's channel type even for channels we do not know, so a first DM still notifies.
            self.posted_away(&p, channel_type.as_deref().unwrap_or_default());
            // a direct message is in every team's list, so one still missing after a reload is worth asking for again
            let again = if matches!(channel_type.as_deref(), Some("D" | "G")) { drain_posts::UNKNOWN_RETRIES } else { 0 };
            self.chan.unknown.entry(p.channel_id).or_insert_with(|| {
                self.chan.refresh = true;
                again
            });
            return;
        };
        if p.is_system() {
            // a notice, not a message: shown in the open channel, never announced or notified
            // the server counts these as unread (join and leave notices it does not)
            if !p.is_join_leave() && self.on_screen(&p.channel_id) {
                self.read_open_channel(&p.channel_id);
            } else if !p.is_join_leave() && !self.window_focused && self.current.as_deref() == Some(&p.channel_id) {
                self.read_later();
            }
            if self.current.as_deref() == Some(&p.channel_id) && !self.in_past() && !self.posts.iter().any(|x| x.id == p.id) {
                let at = self.posts.partition_point(|x| x.create_at <= p.create_at);
                self.posts.insert(at, p);
                if self.posts.len() > self.list.cap {
                    self.posts.remove(0);
                }
            }
            return;
        }
        let total = i64::from(channel_type.is_some() && !(self.caps.crt && !p.root_id.is_empty()));
        if let Some(c) = self.channels.iter_mut().find(|c| c.id == p.channel_id) {
            c.last_post_at = c.last_post_at.max(p.create_at); // "recent" sorting follows live posts
            // so a reconnect counts only what arrived after this (with collapsed reply threads the server's total has no replies)
            c.total_msg_count += total;
        }
        let mine = p.user_id == self.my_id();
        let is_dm = channel.kind == "D" || channel.kind == "G";
        if is_dm {
            self.reopen_conversation(&p.channel_id); // a message shows a closed conversation again, as on the web (the write happens once)
        }
        let v = self.verdict(&p, &channel.kind); // the channel's settings, then mine (spec 043)
        self.maybe_notify(&p, &channel.kind, v);
        self.counted_live(&p.channel_id, total, i64::from(v.mention));
        // with collapsed reply threads a reply is no channel message: not listed there, not counted, not a reason to mark the channel read
        let threaded = self.caps.crt && !p.root_id.is_empty();
        if threaded && !mine && channel_type.is_some() && (self.chat_hidden() || !self.window_focused || self.thread.as_ref().is_none_or(|t| t.root != p.root_id)) {
            self.threads.counted_live(&p.root_id, v.mention); // (one in the open thread is read)
        }
        if !p.root_id.is_empty() {
            self.posted_reply(&p, mine, threaded);
        }
        if self.current.as_deref() == Some(&p.channel_id) {
            if !mine && !threaded {
                if !self.window_focused && !self.unread_state.hold && self.list.window.is_none() {
                    // "New messages" goes before the first one that came while I was away
                    if self.unread_state.line.is_none() || !self.unread_state.away_line {
                        self.unread_state.away_line = true;
                        self.unread_state.line = Some(unread::Line { boundary: p.create_at - 1, mine: false });
                    }
                    self.read_later();
                }
                if self.on_screen(&p.channel_id) {
                    self.read_open_channel(&p.channel_id);
                } else if v.unread {
                    // not seen (the window is not active, the Admin console covers it, or the list shows the past): counted like any other
                    // channel, and read on return
                    let e = self.unread.entry(p.channel_id.clone()).or_default();
                    e.0 = e.0.saturating_add(1);
                    e.1 += i64::from(v.mention);
                }
            }
            let hidden_in_thread = threaded || !p.root_id.is_empty() && self.posts.iter().any(|x| x.id == p.root_id);
            if !hidden_in_thread && !self.posts.iter().any(|x| x.id == p.id) {
                if !mine && self.shows_latest(&p.channel_id) {
                    let who = self.names.get(&p.user_id).map_or_else(|| "Someone".to_string(), |n| clean_to(n, 40));
                    self.announce_flip = !self.announce_flip;
                    // the zero-width mark makes two identical messages in a row different text, so both are read
                    self.announce = (p.channel_id.clone(), format!("{who}: {}{}", priority::alert_text(&p).map_or_else(|| clean_to(p.preview_text(), 200), String::from), if self.announce_flip { "\u{200b}" } else { "" }));
                }
                if let Some(w) = self.list.window.as_mut().filter(|w| !w.seeking) {
                    // it belongs after messages that are not loaded; one I sent here leads back to the latest (not one from my phone)
                    w.missed += usize::from(!mine);
                    if mine && sent_here {
                        self.show_latest();
                    }
                    return;
                }
                let at = self.posts.partition_point(|x| x.create_at <= p.create_at);
                self.posts.insert(at, p);
                self.unread_state.jump |= mine; // sending jumps to the bottom, even from further up (others' posts only stick when already there)
                if self.posts.len() > self.list.cap {
                    self.posts.remove(0);
                    self.list.more = true; // the channel's beginning is no longer loaded
                }
            }
        } else if !mine && !threaded && v.unread {
            let e = self.unread.entry(p.channel_id).or_default();
            e.0 = e.0.saturating_add(1);
            e.1 += i64::from(v.mention);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unlisted_direct_message_is_asked_for_a_few_times_and_another_teams_channel_once() {
        let mut app = demo::app(&egui::Context::default(), "main");
        let post = |channel: &str| -> Post { serde_json::from_value(serde_json::json!({"id": format!("p-{channel}"), "user_id": "someone", "channel_id": channel, "message": "hi"})).unwrap() };
        app.on_posted(post("new-dm"), Some("D".into()));
        app.on_posted(post("other-team"), Some("O".into()));
        let mut asks = 0;
        while std::mem::take(&mut app.chan.refresh) {
            asks += 1;
            app.on_channels(app.channels.to_vec());
        }
        assert_eq!(asks, 1 + UNKNOWN_RETRIES);
        app.on_posted(post("new-dm"), Some("D".into()));
        assert!(!app.chan.refresh, "not asked for again on every post");
    }

    #[test]
    fn a_reconnect_asks_what_was_deleted_and_a_stale_page_hides_nothing() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        for _ in 0..8 {
            ctx.run_ui(egui::RawInput::default(), |ui| app.main_ui(ui)).textures_delta.clear();
        }
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        let ch = app.channels.iter().find(|c| Some(&c.id) != app.current.as_ref()).unwrap().id.clone();
        app.open_channel(ch.clone());
        let post = |id: &str, at: i64| -> Post { serde_json::from_value(serde_json::json!({"id": id, "user_id": "someone", "channel_id": ch, "message": "hi", "create_at": at})).unwrap() };
        let asked = || sent.try_iter().filter_map(|c| match c { Cmd::Deleted { since, drops, .. } => Some((since, drops)), _ => None }).collect::<Vec<_>>();
        app.on_resync();
        assert!(asked().is_empty(), "nothing loaded yet: the page on its way is fresh");
        app.on_posts(vec![post("b", 20), post("c", 30)]);
        app.on_older(vec![post("a", 10)]);
        app.on_posted(post("d", 40), Some("O".into())); // heard live: every delete before it was too
        app.on_retry(1);
        app.on_posted(post("mine", 60), None); // sent while the live connection was down
        app.on_retry(0);
        app.on_posted(post("e", 70), Some("O".into())); // live again, but the refetch is still owed
        app.on_resync();
        assert_eq!(asked(), [(40, 1)]);
        app.on_posts(vec![post("b", 20), post("c", 30), post("d", 40)]); // an answer from before the last two
        let ids = |app: &App| app.posts.iter().map(|p| p.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&app), ["a", "b", "c", "d", "mine", "e"]);
        // that request failed: a later live post does not hide what is still unknown
        app.on_posted(post("f", 80), Some("O".into()));
        app.on_retry(1);
        app.on_resync();
        assert_eq!(asked(), [(40, 2)]);
        app.on_retry(1); // dropped again before the answer: the answer is not about this drop
        app.on_deleted(2, vec![("a".into(), String::new())]);
        assert_eq!(ids(&app), ["b", "c", "d", "mine", "e", "f"]);
        app.on_posted(post("g", 90), Some("O".into()));
        app.on_resync();
        assert_eq!(asked(), [(40, 3)]);
        app.on_deleted(3, vec![]);
        app.on_posted(post("h", 100), Some("O".into()));
        app.on_resync();
        assert_eq!(asked(), [(100, 3)]);
        app.on_deleted(3, vec![]);
        app.on_deleted(2, vec![]); // a late answer for an older drop does not reopen the gap
        assert_eq!(app.dels.healed, app.dels.drops);
    }

    #[test]
    fn a_reconnect_asks_what_was_deleted_in_a_channel_that_was_empty_when_opened() {
        let mut app = demo::app(&egui::Context::default(), "main");
        app.channels.extend(demo::channels());
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        let ch = app.channels.iter().find(|c| Some(&c.id) != app.current.as_ref()).unwrap().id.clone();
        app.open_channel(ch.clone());
        app.on_posts(vec![]);
        // it came while the app was offline, and was deleted the next time it was
        app.on_posts(vec![serde_json::from_value(serde_json::json!({"id": "a", "user_id": "someone", "channel_id": ch, "message": "hi", "create_at": 10})).unwrap()]);
        app.on_retry(1);
        app.on_resync();
        let since = sent.try_iter().find_map(|c| match c { Cmd::Deleted { since, .. } => Some(since), _ => None });
        assert_eq!(since, Some(1));
        app.on_posts(vec![]); // an empty page alone does not take it away
        assert_eq!(app.posts.len(), 1);
        app.on_deleted(1, vec![("a".into(), String::new())]);
        assert!(app.posts.is_empty());
    }

    #[test]
    fn a_reply_deleted_while_offline_lowers_the_count_only_when_it_was_known_here() {
        let mut app = demo::app(&egui::Context::default(), "main");
        let post = |id: &str, root: &str, replies: i64| -> Post { serde_json::from_value(serde_json::json!({"id": id, "user_id": "someone", "channel_id": "c", "message": "hi", "create_at": 1, "root_id": root, "reply_count": replies})).unwrap() };
        app.posts = vec![post("root", "", 3), post("held", "root", 0)];
        app.list.counted.insert("counted".into());
        let gone = |id: &str| (id.to_string(), "root".to_string());
        app.on_deleted(0, vec![gone("unknown")]);
        assert_eq!(app.posts[0].reply_count, 3, "the count was read without it");
        app.on_deleted(0, vec![gone("held"), gone("counted")]);
        assert_eq!((app.posts.len(), app.posts[0].reply_count), (1, 1));
    }

    #[test]
    fn many_deletes_at_once_do_what_one_by_one_did() {
        let mut app = demo::app(&egui::Context::default(), "main");
        let post = |id: &str, root: &str, replies: i64| -> Post { serde_json::from_value(serde_json::json!({"id": id, "user_id": "someone", "channel_id": "c", "message": "hi", "create_at": 1, "root_id": root, "reply_count": replies})).unwrap() };
        app.posts = vec![post("root", "", 5), post("r1", "root", 0), post("r2", "root", 0), post("other", "", 1), post("o1", "other", 0), post("kept", "", 0)];
        *app.edit.open.borrow_mut() = Some(("r2".into(), "text".into(), false));
        let gone = |id: &str, root: &str| (id.to_string(), root.to_string());
        app.list.counted.insert("r1".into()); // so that its second entry reaches the guard against counting twice
        // a reply twice, and a root whose loaded reply is not named
        app.on_deleted(0, vec![gone("r1", "root"), gone("r2", "root"), gone("r1", "root"), gone("other", "")]);
        assert_eq!(app.posts.iter().map(|p| (p.id.as_str(), p.reply_count)).collect::<Vec<_>>(), [("root", 3), ("kept", 0)]);
        assert!(app.edit.open.borrow().is_none() && ["r1", "r2", "other"].iter().all(|id| app.dels.ids.contains(*id)));
    }
}
