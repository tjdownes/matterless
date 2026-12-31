// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The saved copy of recent messages (spec 079) in the app: when the open channel is written, when a copy is shown and what takes its place,
//! and a start without a connection. The files are `offline`'s.

use super::*;
use offline::{Change, Entry, Name, Open, Place, Saved};
use offline_key::State as Key;
use servers_live::Gone;

/// Seconds between two writes of the open channel.
const EVERY: f64 = 5.0;
/// Seconds until the account is asked for again.
const ASK_AGAIN: f64 = 30.0;
/// Changes that wait for the disk before they go in line with the rest.
const WAITING: usize = 5000;
/// Lists of the server that wait for the key: more than a keychain's question can last for.
const LISTS: usize = 100;

/// Which channels still have a copy, by a list of the server.
type Keep = Box<dyn Fn(&Entry) -> bool + Send>;

/// The messages on screen that come from a copy.
#[derive(Debug)]
pub struct Shown {
    pub at: i64,
    pub ids: HashSet<String>,
}

#[derive(Default)]
pub struct State {
    /// Whose copies are kept on this server (`Config::offline_user`); empty: nobody's.
    pub user: String,
    /// The session started without the server's word: the account is still to be read.
    pub unverified: bool,
    /// When it was last asked for.
    pub asked: Option<f64>,
    /// What of the list and of the thread is a copy.
    pub channel: Option<Shown>,
    pub thread: Option<Shown>,
    /// The open channel is not as it was written.
    pub dirty: bool,
    pub saved_at: Option<f64>,
    /// Channels and teams lost on servers that are not on screen, still to be taken out of their files: by server.
    pub away: HashMap<String, Vec<Gone>>,
    /// Deleted and edited messages, by id, still to be taken out of the files.
    pub changes: HashMap<String, Change>,
    /// Whose names come from a copy: they are looked up again.
    pub names: Vec<String>,
    /// When the server last answered for this account (seconds).
    pub confirmed: i64,
    /// Channels I was removed from, or that were archived, until a list from the server has them again: `App::channels` still does.
    pub lost: HashSet<String>,
    /// Some of them are still to be taken off the disk.
    pub left: bool,
    /// They were too many to remember: no channel is written or shown until there is a list.
    pub flooded: bool,
    /// Lists that are still to be applied to the files.
    pub owed: Vec<Keep>,
    /// Messages deleted lately: a file that is read before the change has reached it still has them.
    pub gone: HashSet<String>,
}

impl State {
    fn lost(&self, channel: &str) -> bool {
        self.flooded || self.lost.contains(channel)
    }

    /// Something is still to be taken out of the files.
    fn waits(&self) -> bool {
        self.left || !self.changes.is_empty() || !self.owed.is_empty()
    }

    fn full(&self) -> bool {
        self.changes.len() >= WAITING || self.owed.len() >= LISTS
    }

    fn forget_waiting(&mut self) {
        (self.left, self.dirty) = (false, false);
        self.changes.clear();
        self.owed.clear();
    }

    pub fn holds(&self, post: &str) -> bool {
        [&self.channel, &self.thread].into_iter().flatten().any(|s| s.ids.contains(post))
    }
}

impl App {
    /// Where this account's copies are, if they are kept at all.
    fn copies(&self) -> Option<Place> {
        self.place(&self.server, self.my_id())
    }

    fn place(&self, server: &str, user: &str) -> Option<Place> {
        if self.keeps_copies() && offline_key::state() == Key::Ready { Place::new(&offline::root()?, server, user) } else { None }
    }

    fn keeps_copies(&self) -> bool {
        self.settings.offline_copy && self.login.stay
    }

    /// Who the settings are to name: me, also while another running app has the copies (they are mine too, and the next start keeps them).
    fn copy_owner(&self) -> String {
        let kept = self.keeps_copies() && (offline::root().is_some() || offline::folder().is_some_and(|f| offline::elsewhere(&f)));
        if kept { self.my_id().to_string() } else { String::new() }
    }

    fn disconnected(&self) -> bool {
        self.offline.unverified || self.ws_fails > 0
    }

    /// Does this event change what is written of the open channel? (Deletions have their own way: `copy_gone`.) And is it an answer that
    /// only a session gets that is still good?
    pub(crate) fn note_for_copy(&mut self, e: &Evt) {
        if !self.offline.unverified && (matches!(e, Evt::Teams(_) | Evt::Channels(..) | Evt::Posts(..) | Evt::Older(..)) || matches!(e, Evt::Statuses(v) if !v.is_empty())) {
            self.account_confirmed();
        }
        let here = |c: &str| self.current.as_deref() == Some(c);
        self.offline.dirty |= match e {
            Evt::Posts(c, _) | Evt::Older(c, ..) => here(c),
            Evt::Posted(p, _) | Evt::PostedLive(p, _) | Evt::PostEdited(p) => here(&p.channel_id),
            Evt::ThreadPosts(..) | Evt::ThreadPage { .. } | Evt::EditFailed { .. } => true,
            _ => false,
        };
    }

    /// (Written at most once an hour: `offline::MAX_AGE` is days.)
    pub(crate) fn account_confirmed(&mut self) {
        let now = store::unix_now();
        let last = std::mem::replace(&mut self.offline.confirmed, now);
        if (now - last).abs() >= 3600 && let Some(place) = self.copies() {
            offline::push(&place, move |p| p.confirm(now));
            self.write_copies();
        }
    }

    /// Still no connection: a copy that has become too old is deleted, also while it is shown.
    pub(crate) fn expire_copy(&mut self) {
        if self.copies().is_some_and(|p| p.index().is_none()) {
            self.hide_copies();
        }
    }

    /// Off the screen, with nothing to take their place.
    fn hide_copies(&mut self) {
        self.drop_copy();
        self.drop_thread_copy();
        if self.thread.as_ref().is_some_and(|t| t.posts.iter().any(|p| p.saved_copy)) {
            self.close_thread(); // (its first message was taken from the channel's copy)
        }
    }

    /// These messages are gone, in whatever channel.
    pub(crate) fn copy_gone(&mut self, ids: &HashSet<String>) {
        if self.settings.offline_copy {
            if self.offline.gone.len() >= WAITING {
                self.offline.gone.clear(); // (they have long reached the files)
            }
            self.offline.gone.extend(ids.iter().cloned());
            self.offline.changes.extend(ids.iter().map(|id| (id.clone(), (String::new(), None))));
        }
    }

    pub(crate) fn copy_edited(&mut self, p: &Post) {
        if Saved::of(p).is_none() {
            self.copy_gone(&HashSet::from([p.id.clone()])); // it burns now, or is something else that may not be there
        } else if self.settings.offline_copy && p.edit_at > 0 && self.offline.changes.get(&p.id).is_none_or(|c| c.1.is_some()) {
            self.offline.changes.insert(p.id.clone(), (p.channel_id.clone(), Some((p.message.clone(), p.edit_at))));
        }
    }

    /// I was removed from this channel, or it was archived; it may be in a team that is not open.
    /// Only noted, whatever the number of events: the tick makes one job of all.
    pub(crate) fn lose_copy(&mut self, id: String) {
        if self.offline.flooded {
            return;
        }
        self.offline.lost.insert(id);
        self.offline.left = true;
        if self.offline.lost.len() >= WAITING {
            self.offline.lost.clear();
            self.offline.flooded = true;
            self.chan.owed = true; // the list that ends it
            if self.keeps_copies() && offline::root().is_some() {
                self.forfeit_copies();
            }
        }
    }

    /// The same on a server that is not on screen, told by its own connection (`servers_live`). `user`: whom the event names.
    pub(crate) fn lose_away_copy(&mut self, server: String, user: Option<String>, gone: Gone) {
        let mine = |p: &store::Profile| p.server == server && !p.offline_user.is_empty() && user.as_ref().is_none_or(|u| *u == p.offline_user);
        if self.settings.offline_copy && self.servers.others.iter().any(mine) {
            self.offline.away.entry(server).or_default().push(gone);
        }
    }

    /// One job for each server, whatever the number of events of the frame. Without the key that server's copies cannot be changed: all go.
    fn drop_away_copies(&mut self) {
        for (server, gone) in std::mem::take(&mut self.offline.away) {
            let Some(user) = self.servers.others.iter().find(|p| p.server == server).map(|p| p.offline_user.clone()) else { continue };
            let Some(folder) = offline::root() else { continue }; // none are kept, or another running app has them
            if offline_key::state() != Key::Ready {
                self.wipe_copies(&server);
            } else if let Some(place) = Place::new(&folder, &server, &user) {
                offline::push(&place, move |p| {
                    p.retain(|c| !gone.iter().any(|g| match g {
                        Gone::Channel(id) => c.id == *id,
                        Gone::Team(id) => c.team == *id,
                    }))
                });
                self.write_copies();
            }
        }
    }

    /// What is to be taken out of this account's files cannot be: all of them go, for which no key is needed.
    fn forfeit_copies(&mut self) {
        self.offline.forget_waiting();
        let server = self.server.clone();
        if !server.is_empty() && offline::folder().is_some_and(|f| offline::wipe(&f, Some(&server)).is_err()) && !self.offline.user.is_empty() {
            self.wipe_copies(&server); // (says why, and has the next start try again: once, then nobody is named)
        }
    }

    /// Of my channels only those that `keep` says still have a copy.
    fn keep_copies(&mut self, keep: impl Fn(&Entry) -> bool + Send + 'static) {
        if self.keeps_copies() {
            self.offline.owed.push(Box::new(keep));
        }
    }

    /// After the server's list of the open team's channels.
    pub(crate) fn keep_listed_copies(&mut self) {
        let (Some(team), ids) = (self.team_id().map(String::from), self.channels.iter().map(|c| c.id.clone()).collect::<HashSet<_>>()) else { return };
        self.offline.lost.retain(|id| !ids.contains(id));
        self.offline.flooded = false;
        self.keep_copies(move |c| !c.team.is_empty() && c.team != team || ids.contains(&c.id));
    }

    /// After the server's list of my channels in all teams. (With one team there is none, and `keep_listed_copies` sees them all.)
    pub(crate) fn keep_known_copies(&mut self, all: &HashMap<String, notifprefs::Away>) {
        let (open, known) = (self.team_id().unwrap_or_default().to_string(), all.keys().cloned().collect::<HashSet<_>>());
        self.keep_copies(move |c| c.team.is_empty() || c.team == open || known.contains(&c.id));
    }

    /// After the server's list of my teams.
    pub(crate) fn keep_team_copies(&mut self) {
        let teams: HashSet<String> = self.teams.iter().map(|t| t.id.clone()).collect();
        self.keep_copies(move |c| c.team.is_empty() || teams.contains(&c.team));
    }

    fn write_copies(&self) {
        worker::compute(self.ctx.clone(), offline::run);
    }

    /// After the events of a frame.
    pub(crate) fn offline_tick(&mut self) {
        if self.offline.unverified && self.ws_fails == 0 {
            if self.offline.asked.is_none_or(|t| self.now - t >= ASK_AGAIN) {
                self.offline.asked = Some(self.now);
                self.cmd(Cmd::Account);
            }
            self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(ASK_AGAIN));
        }
        if !self.offline.away.is_empty() {
            self.drop_away_copies();
        }
        if !self.offline.dirty && !self.offline.waits() {
            return;
        }
        if !self.keeps_copies() || offline::root().is_none() {
            return self.offline.forget_waiting(); // none are kept, or another running app has them
        }
        match offline_key::state() {
            Key::Ready => {}
            Key::Pending if !self.offline.full() => return, // (the frame after the keychain's answer goes on from here)
            _ if self.offline.waits() => return self.forfeit_copies(),
            _ => return self.offline.dirty = false, // (refused: nothing is written in this run)
        }
        if self.offline.full() || offline::idle() {
            self.push_changes();
        }
        if self.offline.saved_at.is_none_or(|t| self.now - t >= EVERY) {
            self.save_copy();
        }
        self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(EVERY));
    }

    fn push_changes(&mut self) {
        let (left, owed, changes) = (std::mem::take(&mut self.offline.left), std::mem::take(&mut self.offline.owed), std::mem::take(&mut self.offline.changes));
        let Some(place) = self.copies() else { return };
        if left || !owed.is_empty() {
            let lost = self.offline.lost.clone();
            offline::push(&place, move |p| p.retain(|c| !lost.contains(&c.id) && owed.iter().all(|keep| keep(c))));
            self.write_copies();
        }
        if !changes.is_empty() {
            offline::push(&place, move |p| p.change(changes));
            self.write_copies();
        }
    }

    /// Hand the open channel over to be written, if it changed and all of it came from the server.
    pub(crate) fn save_copy(&mut self) {
        if self.offline.unverified {
            return; // the server has not said yet whose session this is; it is written once it has
        }
        if !std::mem::take(&mut self.offline.dirty) || !self.list.known || self.list.window.is_some() || self.offline.channel.is_some() {
            return;
        }
        let (Some(place), Some(c)) = (self.copies(), self.current.as_ref().and_then(|id| self.channels.iter().find(|c| c.id == *id && !self.offline.lost(id)))) else { return };
        self.offline.saved_at = Some(self.now);
        let posts = offline::newest(&self.posts, offline::POSTS);
        // (a thread that is still loading has its first message only; without its newest replies it would look finished)
        let thread = self.thread.as_ref().filter(|t| t.channel == c.id && t.posts.len() > 1 && !t.newest_missing && self.offline.thread.is_none()).map(|t| {
            let first = t.posts.iter().find(|p| p.id == t.root).and_then(Saved::of);
            let replies: Vec<Post> = t.posts.iter().rev().filter(|p| p.id != t.root).take(offline::REPLIES).cloned().collect();
            (t.root.clone(), first.into_iter().chain(replies.iter().rev().filter_map(Saved::of)).collect::<Vec<_>>())
        });
        let authors = posts.iter().chain(thread.iter().flat_map(|t| &t.1)).map(|s| &s.user);
        let names = authors.filter_map(|u| Some((u.clone(), Name::new(self.names.get(u)?)))).collect();
        // (its own team: the selected one is another already when I lost this one)
        let team = if matches!(c.kind.as_str(), "D" | "G") { String::new() } else if c.team_id.is_empty() { self.team_id().unwrap_or_default().to_string() } else { c.team_id.clone() };
        let entry = Entry { id: c.id.clone(), team, kind: c.kind.clone(), name: Name::new(&c.name).0, title: Name::new(&self.label(c)).0 };
        let whole = !self.list.more && self.posts.len() <= offline::POSTS;
        let open = Open { entry, at: store::unix_now() * 1000, names, posts, whole, replies: !self.caps.crt, thread, username: self.me.as_ref().map_or(String::new(), |m| Name::new(&m.username).0), confirmed: self.offline.confirmed, teams: self.teams.clone() };
        self.push_changes(); // first: an older list may not know this channel yet
        offline::push(&place, move |p| p.save(open));
        self.write_copies();
    }

    /// Before the app ends or goes to another server: what waits is started now. Without a key it cannot be: the files would keep what is gone.
    pub(crate) fn finish_copies(&mut self) {
        if self.offline.waits() && offline_key::state() != Key::Ready && self.keeps_copies() && offline::root().is_some() {
            return self.forfeit_copies();
        }
        self.push_changes();
        self.save_copy();
        // Off the window's thread: it can read every file. A thread of its own, as the pool may be busy or full. At quit `on_exit` waits.
        if std::thread::Builder::new().spawn(offline::run).is_err() {
            offline::run(); // no thread to be had: late is better than not at all
        }
    }

    /// Without a connection, and nothing loaded yet: show the open channel's copy. Whether there is one.
    pub(crate) fn show_copy(&mut self) -> bool {
        if !self.disconnected() || self.list.known || self.list.window.is_some() || !self.posts.is_empty() {
            return false;
        }
        let Some(channel) = self.current.clone().filter(|c| !self.offline.lost(c)) else { return false };
        let Some(page) = self.copies().and_then(|p| p.page(&channel)) else { return false };
        self.posts = page.posts.iter().filter(|s| self.still_there(s)).filter_map(|s| s.post(&channel)).collect();
        self.posts.sort_by_key(|p| p.create_at);
        self.take_names(page.names);
        self.offline.channel = (!self.posts.is_empty()).then(|| Shown { at: page.at, ids: self.posts.iter().map(|p| p.id.clone()).collect() });
        self.offline.channel.is_some()
    }

    fn still_there(&self, s: &Saved) -> bool {
        !self.offline.gone.contains(&s.id) && !self.offline.gone.contains(&s.root)
    }

    /// The same for the thread that was just opened.
    pub(crate) fn show_thread_copy(&mut self) {
        let Some((root, channel)) = self.thread.as_ref().filter(|_| self.disconnected()).map(|t| (t.root.clone(), t.channel.clone())).filter(|t| !self.offline.gone.contains(&t.0) && !self.offline.lost(&t.1)) else { return };
        let Some(page) = self.copies().and_then(|p| p.page(&channel)) else { return };
        let Some((_, saved)) = page.threads.into_iter().find(|t| t.0 == root) else { return };
        let Some(t) = self.thread.as_mut() else { return };
        let mut posts: Vec<Post> = saved.iter().filter(|s| !self.offline.gone.contains(&s.id)).filter_map(|s| s.post(&channel)).filter(|p| !t.posts.iter().any(|h| h.id == p.id)).collect();
        let ids = posts.iter().map(|p| p.id.clone()).collect();
        t.posts.append(&mut posts);
        t.posts.sort_by_key(|p| (p.id != root, p.create_at));
        self.offline.thread = Some(Shown { at: page.at, ids });
        self.take_names(page.names);
    }

    fn take_names(&mut self, names: HashMap<String, Name>) {
        for (id, name) in names {
            if let std::collections::hash_map::Entry::Vacant(e) = self.names.entry(id) {
                self.offline.names.push(e.key().clone());
                e.insert(name.0);
            }
        }
    }

    /// The server's messages are here: the copy goes as a whole. Whether there was one.
    pub(crate) fn drop_copy(&mut self) -> bool {
        let Some(copy) = self.offline.channel.take() else { return false };
        let hide = self.me.as_ref().filter(|_| self.settings.hide_join_leave).map(|m| m.username.as_str());
        let held = channel_posts(&self.posts, hide);
        self.list.anchor.keep(&held, |id| self.list.heights.get(id), &[]);
        self.posts.retain(|p| !copy.ids.contains(&p.id));
        copy.ids.iter().for_each(|id| self.list.heights.remove(id)); // (measured again: the real ones have pictures and reactions)
        self.prepared.borrow_mut().clear();
        self.lookups.pending.append(&mut self.offline.names);
        true
    }

    pub(crate) fn drop_thread_copy(&mut self) {
        if let (Some(copy), Some(t)) = (self.offline.thread.take(), self.thread.as_mut()) {
            t.posts.retain(|p| !copy.ids.contains(&p.id));
            self.panel.heights.clear();
            self.prepared.borrow_mut().clear();
            self.lookups.pending.append(&mut self.offline.names);
        }
    }

    /// The line at the top while a copy is shown.
    pub(crate) fn copy_line(&self) -> Option<String> {
        let at = [&self.offline.channel, &self.offline.thread].into_iter().flatten().map(|s| s.at).min()?;
        let time = when(at).map_or_else(|| "an unknown time".into(), |t| settings::format_date_time(&t, self.settings.is_12h(&self.lang), t.year() != dates::now().year()));
        Some(format!("Offline: saved copy from {time}"))
    }

    /// Whether a start without a connection would have something to show.
    pub(crate) fn has_copies(&self) -> bool {
        self.copies_of(&self.login.url).is_some_and(|p| p.index().is_some())
    }

    fn copies_of(&self, server: &str) -> Option<Place> {
        self.place(server, &self.offline.user)
    }

    /// The server could not be reached, and the session started without its word: show what is saved.
    pub(crate) fn on_offline(&mut self, url: String, error: String) {
        let ix = self.copies_of(&url).and_then(|p| p.index());
        let Some((me, teams)) = ix.and_then(|ix| Some((ix.me()?, ix.teams()))).filter(|(_, t)| !t.is_empty()) else {
            self.cmd(Cmd::Abandon);
            return self.on_resume_failed(url, error, false, self.token_login, true);
        };
        self.login.busy = false;
        self.server = url;
        self.on_me(me);
        (self.logged_in, self.offline.unverified, self.ws_fails) = (true, true, 1);
        self.teams = teams;
        self.boot.teams(true);
        if self.demo.is_none() {
            self.servers.watch(&self.events);
        }
        self.restore_drafts(); // before the first channel opens, as in `on_session`
        self.select_team(pick_team(&self.last.team, &self.teams));
        self.status = format!("Could not reach {}: {error}", boot_host(&self.server));
    }

    /// A team was opened before the account is known: its channels that have a copy.
    pub(crate) fn list_copies(&mut self) {
        let Some(ix) = self.copies().and_then(|p| p.index()).filter(|_| self.offline.unverified) else { return };
        let team = self.team_id().unwrap_or_default().to_string();
        let me = self.my_id().to_string();
        let list: Vec<Channel> = ix.channels.iter().filter(|c| c.team.is_empty() || c.team == team).filter_map(Entry::channel).collect();
        let names = list.iter().filter(|c| c.kind == "D").filter_map(|c| Some((dm_other(&c.name, &me)?.to_string(), Name(c.display_name.clone())))).collect();
        self.take_names(names);
        let last = list.last().map(|c| c.id.clone());
        self.on_channels(list);
        if let Some(id) = last.filter(|_| self.current.is_none()) {
            self.open_channel(id);
        }
    }

    /// The account of a session that started without the server's word is here: go on like after a dropped connection.
    pub(crate) fn account_known(&mut self, teams: Vec<Team>) {
        (self.offline.unverified, self.offline.asked) = (false, None);
        self.lookups.pending.append(&mut self.offline.names);
        self.set_teams(teams);
        self.account_confirmed();
        self.on_resync();
        self.missed.here.waiting = None; // the copy has no counts: what waited before the start is unread, not "missed"
    }

    /// Signed in: nobody else's copies stay on this server.
    pub(crate) fn claim_copies(&mut self, server: &str) {
        let Some(folder) = offline::folder() else { return };
        self.offline.user = self.copy_owner();
        if offline::elsewhere(&folder) {
            return; // another running app has them, or the one before a restart is still ending
        }
        let on = !self.offline.user.is_empty();
        if let Err(e) = offline::claim(&folder, server, on.then_some(self.offline.user.as_str())) {
            self.add_status(e);
        }
    }

    /// Copies are to be kept and there is no key yet: the keychain is asked, on a thread. The status line hears of a failure.
    pub(crate) fn ask_copy_key(&mut self) {
        if self.keeps_copies() && offline_key::state() != Key::Ready {
            offline_key::want(true);
            if let Some(root) = offline::root() {
                offline::may_have_key(&root);
            }
            self.change_store(false, offline_key::settle);
        }
    }

    /// Signed out of `server`, or it was removed, or there is no sign-in for it. The settings then name nobody whose copies are kept there, so
    /// what cannot be deleted now is deleted at the next start (`tidy`).
    pub(crate) fn wipe_copies(&mut self, server: &str) {
        let Some(folder) = offline::folder().filter(|_| !server.is_empty()) else { return };
        let saved = self.name_nobody(server, Config::load).map_or(Ok(()), |cfg| cfg.save());
        for e in [offline::wipe(&folder, Some(server)), saved].into_iter().filter_map(Result::err) {
            self.add_status(e);
        }
    }

    /// The settings to write, if they named somebody. `load`: the file, when nobody is signed in.
    fn name_nobody(&mut self, server: &str, load: impl FnOnce() -> Config) -> Option<Config> {
        let mut named = false;
        if server == self.server || server == self.login.url {
            named |= !std::mem::take(&mut self.offline.user).is_empty(); // (signed in, `config_now` is made from it)
        }
        for p in self.servers.others.iter_mut().filter(|p| p.server == server) {
            named |= !std::mem::take(&mut p.offline_user).is_empty();
        }
        let mut cfg = self.config_now(load);
        if cfg.server == server {
            named |= !std::mem::take(&mut cfg.offline_user).is_empty();
        }
        named.then_some(cfg)
    }

    /// The switch in Settings was (perhaps) used.
    pub(crate) fn offline_switched(&mut self, before: &Settings) {
        if before.offline_copy == self.settings.offline_copy {
            return;
        }
        self.offline.changes.clear();
        self.offline.dirty = self.settings.offline_copy; // the open channel is the first to be saved
        self.offline.user = self.copy_owner();
        if self.settings.offline_copy {
            match offline::trouble() {
                Some(e) => self.status = e,
                None => self.ask_copy_key(),
            }
        }
        if !self.settings.offline_copy {
            offline_key::want(false);
            self.change_store(false, offline_key::settle);
            self.hide_copies();
            self.servers.others.iter_mut().for_each(|p| p.offline_user.clear());
            if let Some(Err(e)) = offline::folder().map(|f| offline::wipe(&f, None)) {
                self.status = e;
            }
        }
    }
}

/// At the start, off the window's thread: delete copies that should not be there any more. `settle` is `offline_key::settle`.
pub(crate) fn tidy(cfg: &Config, settle: impl FnOnce() -> Result<(), String> + Send + 'static) {
    let Some(folder) = offline::folder() else { return };
    let on = |stay: bool, server: &str, user: &str| (cfg.settings.offline_copy && stay).then(|| (server.to_string(), user.to_string())); // (`Place` refuses empty ones)
    let keep: Vec<_> = cfg.others.iter().filter_map(|p| on(p.stay_signed_in, &p.server, &p.offline_user)).chain(on(cfg.stay_signed_in, &cfg.server, &cfg.offline_user)).collect();
    if !keep.is_empty() {
        offline_key::want(true);
    }
    let (off, keychain) = (!cfg.settings.offline_copy, offline::allowed().is_some());
    thread::spawn(move || {
        if off {
            offline::tidy(&folder, &[]);
            if keychain {
                offline::end_use(&folder, settle, offline_key::wanted); // (in a run without one a key would only seem to be deleted)
            }
        } else {
            // without the key nobody can read them, so none stays
            if keychain && !keep.is_empty() {
                offline::may_have_key(&folder);
            }
            let readable = !keep.is_empty() && settle().is_ok();
            offline::tidy(&folder, if readable { &keep } else { &[] });
        }
    });
}

#[cfg(test)]
mod tests;
