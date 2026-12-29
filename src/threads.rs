// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Collapsed reply threads (spec 035): the list of threads I follow, follow / unfollow, unread counts. The pure rules are at the top, with
//! tests; the window and handlers are `impl App` blocks (this module is a child of the crate root, so it can reach `App`'s private fields).

use super::*;
use serde_json::Value;

/// Most thread rows kept in memory (8 pages of `THREADS_PER_PAGE`).
const ROWS_MAX: usize = 200;
/// A refresh is asked for at most this often (seconds), however many live events arrive.
const REFRESH_EVERY: f64 = 3.0;
/// Read marks for the open thread are sent at most this often (seconds).
const READ_EVERY: f64 = 2.0;
/// Most follow states remembered.
const FOLLOW_MAX: usize = 1000;

/// One followed thread, prepared once when the answer arrives (all text is already cleaned).
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub channel: String,
    pub author: String,
    pub text: String,
    pub replies: i64,
    pub last_reply_at: i64,
    pub unread: i64,
    pub mentions: i64,
}

/// One answer of `GET .../threads`.
#[derive(Debug, Default, PartialEq)]
pub struct Page {
    pub rows: Vec<Row>,
    pub total_unread: i64,
    pub total_mentions: i64,
    /// How many threads the server listed (before unusable ones were dropped): a full page means there may be more.
    pub listed: usize,
}

fn num(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0).max(0)
}

/// Read the server's answer leniently: a missing or odd field is 0 or empty, a thread without a usable id or channel is skipped, a deleted
/// root post is skipped. Text is one clean line (`pins::one_line`).
pub fn parse(v: &Value) -> Page {
    let list = v["threads"].as_array().map(Vec::as_slice).unwrap_or_default();
    let rows = list
        .iter()
        .filter_map(|t| {
            let post = &t["post"];
            let id = t["id"].as_str().or_else(|| post["id"].as_str()).filter(|i| safe_id(i).is_ok())?;
            let channel = post["channel_id"].as_str().filter(|c| safe_id(c).is_ok())?;
            if num(&post["delete_at"]) > 0 {
                return None;
            }
            let cards = crate::cards::parse(&post["props"]["attachments"]);
            let text = if post["type"] == "burn_on_read" { "Burn-on-read message".to_string() } else { pins::one_line(post["message"].as_str().filter(|m| !m.trim().is_empty()).or_else(|| crate::cards::summary(&cards)).unwrap_or("")) };
            Some(Row {
                id: id.to_string(),
                channel: channel.to_string(),
                author: post["user_id"].as_str().filter(|u| safe_id(u).is_ok()).unwrap_or("").to_string(),
                text: if text.is_empty() { "(no text)".into() } else { text },
                replies: num(&t["reply_count"]),
                last_reply_at: num(&t["last_reply_at"]),
                unread: num(&t["unread_replies"]),
                mentions: num(&t["unread_mentions"]),
            })
        })
        .collect();
    Page { rows, total_unread: num(&v["total_unread_threads"]), total_mentions: num(&v["total_unread_mentions"]), listed: list.len() }
}

fn sort_cap(rows: &mut Vec<Row>) {
    rows.sort_by_key(|r| std::cmp::Reverse(r.last_reply_at));
    rows.truncate(ROWS_MAX);
}

/// Add a page of older threads: a thread already listed is replaced by the newer copy; newest activity first; at most `ROWS_MAX`.
pub fn merge_more(rows: &mut Vec<Row>, more: Vec<Row>) {
    rows.retain(|r| !more.iter().any(|m| m.id == r.id));
    rows.extend(more);
    sort_cap(rows);
}

/// The first page again: it replaces the top of the list; when it was full, the older rows already loaded stay below it.
pub fn refresh(old: Vec<Row>, page: Vec<Row>, full: bool) -> Vec<Row> {
    let mut rows = page;
    if full && let Some(oldest) = rows.iter().map(|r| r.last_reply_at).min() {
        let fresh: HashSet<String> = rows.iter().map(|r| r.id.clone()).collect();
        rows.extend(old.into_iter().filter(|r| r.last_reply_at < oldest && !fresh.contains(&r.id)));
    }
    sort_cap(&mut rows);
    rows
}

/// Whether collapsed reply threads are on for me, as the server decides it (`IsCRTEnabledForUser`): `server` is `CollapsedThreads` of the
/// client config, `mine` my `display_settings/collapsed_reply_threads` preference.
pub fn crt_on(server: &str, mine: Option<&str>) -> bool {
    match server {
        "always_on" => true,
        "default_on" | "default_off" => mine.map_or(server == "default_on", |v| v == "on"),
        _ => false,
    }
}

/// A server with collapsed reply threads off answers the list with one of these (400 / 403 / 404 / 501): a feature that is absent, not an error to show.
pub fn unsupported(error: &str) -> bool {
    matches!(crate::api::status(error), Some(400 | 403 | 404 | 501))
}

/// Up / Down in the Threads window: the row to highlight next. It stops at the ends; with nothing (or a row that left) highlighted, the first.
pub fn step_row(rows: &[Row], sel: Option<&str>, down: bool) -> Option<String> {
    let at = sel.and_then(|s| rows.iter().position(|r| r.id == s));
    let to = at.map_or(0, |i| if down { (i + 1).min(rows.len() - 1) } else { i.saturating_sub(1) });
    rows.get(to).map(|r| r.id.clone())
}

/// What a thread request was for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Follow(bool),
    Read,
    ReadAll,
    Unread,
}

/// The followed threads as they were when the connection dropped, for the "While you were offline" summary.
pub struct Snapshot {
    /// The last list request made before; only a later answer is compared.
    seq: u64,
    /// The newest reply known (server time): a thread not listed then counts only if it has a newer one.
    newest: i64,
    /// Thread: unread replies, unread mentions.
    rows: HashMap<String, (i64, i64)>,
}

impl Snapshot {
    pub(crate) fn of(seq: u64, rows: &[Row]) -> Snapshot {
        Snapshot { seq, newest: rows.iter().map(|r| r.last_reply_at).max().unwrap_or(0), rows: rows.iter().map(|r| (r.id.clone(), (r.unread, r.mentions))).collect() }
    }

    /// A live reply: it is not news any more.
    fn told(&mut self, root: &str, mention: bool) {
        let e = self.rows.entry(root.to_string()).or_default();
        *e = (e.0 + 1, e.1 + i64::from(mention));
    }

    /// What `r` had then; `None`: it cannot have changed since.
    pub(crate) fn before(&self, r: &Row) -> Option<(i64, i64)> {
        self.rows.get(&r.id).copied().or_else(|| (r.last_reply_at > self.newest).then_some((0, 0)))
    }
}

/// Everything about collapsed reply threads that lives for one team of one session.
#[derive(Default)]
pub struct ThreadsState {
    pub(crate) open: bool,
    rows: Vec<Row>,
    /// The row highlighted from the keyboard (by id: a refresh moves rows).
    sel: Option<String>,
    pub(crate) total_unread: i64,
    total_mentions: i64,
    /// The last read mark sent: thread, its time (ms), when (app seconds).
    last_read: Option<(String, i64, f64)>,
    /// A read mark held back by `READ_EVERY`: team, thread, time (ms). The team, because it may go out after a switch.
    due_read: Option<(String, String, i64)>,
    /// The first answer came (rows may still be empty).
    loaded: bool,
    /// The server does not use collapsed reply threads.
    disabled: bool,
    /// The server's reason the last list request failed.
    error: Option<String>,
    more: bool,
    /// The number of the last list request; an answer with another number is dropped.
    seq: u64,
    busy: bool,
    /// Live events came in: read the first page again (at most every `REFRESH_EVERY` seconds).
    stale: bool,
    last_fetch: f64,
    /// Whether I follow a thread, when known (from the list, a probe or my own click); at most `FOLLOW_MAX` entries.
    follow: HashMap<String, bool>,
    probing: HashSet<String>,
    /// Follow requests in flight (a second click waits for the first answer).
    following: HashSet<String>,
    read_all: bool,
    /// The window lists only the threads with unread replies (the Unreads tab).
    unread_only: bool,
    /// The thread I marked unread: nothing marks it read again until I open it anew.
    hold: Option<String>,
    pub(crate) missed: Option<Snapshot>,
    /// The list as it was when the connection dropped, with the live replies since.
    at_drop: Option<Snapshot>,
    /// Live replies that `rows` may not have yet: the last list request made before each, its thread, and whether it names me. At most `FOLLOW_MAX`.
    live: Vec<(u64, String, bool)>,
    /// The thread last opened and how many replies were unread then (opening reads them).
    fresh: Option<(String, i64)>,
}

impl ThreadsState {
    /// Forget everything but the request counter: it keeps counting, so an answer for an old team or session can never match.
    pub fn reset(&mut self) {
        *self = ThreadsState { seq: self.seq, ..Default::default() };
    }

    /// The connection dropped: remember the list, to sum up what is missed (the first of several drops counts, as in `App::note_drop`).
    pub(crate) fn note_drop(&mut self, crt: bool) {
        // (a list that failed to load says nothing about what was unread)
        if crt && self.at_drop.is_none() && self.loaded && (self.error.is_none() || !self.rows.is_empty()) && !self.disabled {
            self.at_drop = Some(self.known());
        }
    }

    /// A reconnect: the next list asked for is compared with what was known at the first drop that no list was compared with yet.
    pub(crate) fn back(&mut self) {
        let at_drop = self.at_drop.take();
        self.missed = self.missed.take().or(at_drop).map(|m| Snapshot { seq: self.seq, ..m });
    }

    fn known(&self) -> Snapshot {
        let mut s = Snapshot::of(self.seq, &self.rows);
        self.live.iter().for_each(|(_, root, mention)| s.told(root, *mention));
        s
    }

    /// A live reply was counted here, so it is not one that was missed.
    pub(crate) fn counted_live(&mut self, root: &str, mention: bool) {
        self.missed.iter_mut().chain(&mut self.at_drop).for_each(|s| s.told(root, mention));
        if self.live.len() < FOLLOW_MAX {
            self.live.push((self.seq, root.to_string(), mention));
        }
    }

    /// The unread count for the sidebar (nothing when the feature is absent).
    pub fn badge(&self) -> i64 {
        if self.disabled { 0 } else { self.total_unread }
    }

    /// Unread thread mentions, and whether any thread is unread: replies are in no channel count.
    pub fn waiting(&self) -> (i64, bool) {
        if self.disabled { (0, false) } else { (self.total_mentions, self.total_unread > 0) }
    }

    /// I wrote in this thread, so I follow it.
    pub fn joined(&mut self, root: &str) {
        if self.follow.len() < FOLLOW_MAX || self.follow.contains_key(root) {
            self.follow.insert(root.to_string(), true);
        }
    }

    /// The Follow / Unfollow button of the open thread: `Some(following)` when it is known and the feature is there.
    pub fn follow_label(&self, root: &str) -> Option<bool> {
        if self.disabled { None } else { self.follow.get(root).copied() }
    }

    /// The replies that were new when this thread was opened.
    /// shortcut: known only for threads on the loaded list; an older one shows no count.
    pub fn new_on_open(&self, root: &str) -> Option<i64> {
        self.fresh.as_ref().filter(|(r, _)| r == root).map(|f| f.1)
    }

    fn mark_row_read(&mut self, id: &str) -> bool {
        let Some(r) = self.rows.iter_mut().find(|r| r.id == id && r.unread > 0) else { return false };
        self.total_mentions = (self.total_mentions - r.mentions).max(0);
        r.unread = 0;
        r.mentions = 0;
        self.total_unread = (self.total_unread - 1).max(0);
        true
    }
}

impl App {
    pub fn threads_modal(&self) -> bool {
        self.threads.open
    }

    /// Ask for the first page (or, with `before`, the next older one). An older request still in flight is dropped when it answers.
    pub fn fetch_threads(&mut self, before: String) {
        let Some(team) = self.team_id().map(str::to_string) else { return };
        let t = &mut self.threads;
        t.seq += 1;
        t.busy = true;
        t.stale = false;
        t.last_fetch = self.now;
        let (seq, unread) = (t.seq, t.unread_only);
        self.cmd(Cmd::ThreadsList { team, seq, before, unread });
    }

    /// A new team (or the first one after sign-in): forget the old state and read the first page for the badge.
    pub fn threads_switch(&mut self) {
        if let Some((team, id, at)) = self.threads.due_read.take() {
            self.cmd(Cmd::ThreadRead { team, id, at });
        }
        self.threads.reset();
        self.fetch_threads(String::new());
    }

    /// Once per frame: read the list again after live events, not more than every few seconds.
    pub fn threads_tick(&mut self) {
        self.crt_apply();
        if let Some((_, root, at)) = self.threads.due_read.clone() {
            if self.threads.last_read.as_ref().is_none_or(|(_, _, sent)| self.now - sent >= READ_EVERY) {
                self.send_read(root, at);
            } else {
                self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(READ_EVERY));
            }
        }
        let t = &self.threads;
        if !self.logged_in || !t.stale || t.disabled {
            return;
        }
        if t.busy || self.now - t.last_fetch < REFRESH_EVERY {
            self.ctx.request_repaint_after(std::time::Duration::from_millis(1000));
        } else {
            self.fetch_threads(String::new());
        }
    }

    /// I switched "collapsed reply threads" (here or elsewhere) where the server leaves it to me. Applied by `crt_apply`.
    pub(crate) fn crt_changed(&mut self, on: bool) {
        self.crt_owed = (self.caps.crt != on).then_some(on);
        self.crt_apply();
    }

    /// Read the open team again with the other kind of counts and posts, once no window or message editor with typed text would be
    /// closed by it.
    fn crt_apply(&mut self) {
        if self.crt_owed.is_none() || self.any_modal() || self.edit.open.borrow().is_some() {
            return; // asked again every frame
        }
        let Some(on) = self.crt_owed.take() else { return };
        self.caps.crt = on;
        self.cmd(Cmd::SetCrt(on));
        self.ask_away(); // its counts are of the other kind
        if !self.teams.is_empty() {
            self.select_team(self.team);
        }
    }

    /// A live event says some thread changed (new reply, read elsewhere, follow changed): read the list again soon.
    pub fn threads_stale(&mut self) {
        self.threads.stale = true;
    }

    /// Screenshot scenes: the list as if the server had answered the request just made.
    #[cfg(any(test, feature = "demo"))]
    pub(crate) fn demo_threads(&mut self, page: Page) {
        let (team, seq) = (self.team_id().unwrap_or_default().to_string(), self.threads.seq);
        self.on_threads_list(team, seq, String::new(), Ok(page));
    }

    pub fn open_threads(&mut self) {
        self.threads.open = true;
        self.threads.sel = None;
        self.fetch_threads(String::new());
    }

    pub fn on_threads_list(&mut self, team: String, seq: u64, before: String, result: Result<Page, String>) {
        if self.team_id() != Some(team.as_str()) || self.threads.seq != seq {
            return; // another team, or an older request than the last one
        }
        // the first list asked for after the reconnect settles it: if the server refuses that there is no summary, not a late one; without
        // an answer (the connection is gone again) the next list does
        let answered = result.as_ref().map_or_else(|e| crate::api::status(e).is_some(), |_| true);
        let mut told = false;
        if before.is_empty()
            && let Some(m) = self.threads.missed.take_if(|m| seq > m.seq && answered)
            && let Ok(page) = &result
        {
            self.notify_missed_threads(&m, &page.rows);
            told = true;
        }
        let t = &mut self.threads;
        t.busy = false;
        t.loaded = true;
        match result {
            Ok(page) => {
                t.disabled = false;
                t.error = None;
                t.more = page.listed >= api::THREADS_PER_PAGE;
                (t.total_unread, t.total_mentions) = (page.total_unread, page.total_mentions);
                for r in &page.rows {
                    if !t.following.contains(&r.id) && (t.follow.len() < FOLLOW_MAX || t.follow.contains_key(&r.id)) {
                        t.follow.insert(r.id.clone(), true);
                    }
                }
                let authors: Vec<String> = page.rows.iter().map(|r| r.author.clone()).filter(|a| !a.is_empty()).collect();
                if before.is_empty() {
                    let mut old = std::mem::take(&mut t.rows);
                    // the Unreads tab keeps no row read since (one read elsewhere, below the first page, stays until the tab is reopened)
                    old.retain(|r| !t.unread_only || r.unread > 0);
                    t.rows = refresh(old, page.rows, t.more);
                    t.live.retain(|l| l.0 >= seq); // the others were here before this list was asked for
                    if told && t.at_drop.is_some() {
                        t.at_drop = Some(t.known()); // dropped again meanwhile: the next summary goes on from this list
                    }
                } else {
                    merge_more(&mut t.rows, page.rows);
                }
                t.more &= t.rows.len() < ROWS_MAX;
                for id in authors {
                    self.lookup(&id);
                }
            }
            Err(e) if before.is_empty() && t.rows.is_empty() && unsupported(&e) => {
                t.disabled = true;
                t.error = None;
            }
            Err(e) => t.error = Some(clean_to(&e, 200)),
        }
    }

    /// Called whenever the thread panel opens: the thread is now read (if it had unread replies), and whether I follow it is looked up if not known.
    pub fn thread_opened(&mut self, root: &str) {
        let Some(team) = self.team_id().map(str::to_string) else { return };
        if self.threads.disabled || safe_id(root).is_err() {
            return;
        }
        self.threads.hold = None;
        self.threads.fresh = self.threads.rows.iter().find(|r| r.id == root && r.unread > 0).map(|r| (r.id.clone(), r.unread));
        // with collapsed threads the channel view no longer reads threads, and one may not be in the loaded rows
        if !self.window_focused {
            self.read_later();
        } else if self.threads.mark_row_read(root) || self.caps.crt {
            if let Some((_, other, at)) = self.threads.due_read.take().filter(|d| d.1 != root) {
                self.send_read(other, at); // the thread I just left
            }
            self.send_read(root.to_string(), self.read_at(root));
        }
        let t = &mut self.threads;
        if !t.follow.contains_key(root) && t.probing.len() < 20 && t.probing.insert(root.to_string()) {
            self.cmd(Cmd::ThreadInfo { team, id: root.to_string() });
        }
    }

    /// The read mark of a thread: now, or just after the newest reply known here if the server's clock is ahead of mine (at the reply's own time
    /// the server still counts its mention: tried on 12.2.1).
    fn read_at(&self, root: &str) -> i64 {
        let held = self.thread.iter().filter(|t| t.root == root).flat_map(|t| t.posts.iter().map(|p| p.create_at));
        let listed = self.threads.rows.iter().filter(|r| r.id == root).map(|r| r.last_reply_at); // (one that is not open)
        let newest = held.chain(listed).max().unwrap_or(0);
        jiff::Timestamp::now().as_millisecond().max(newest.saturating_add(1))
    }

    fn send_read(&mut self, root: String, at: i64) {
        let Some(team) = self.team_id().map(str::to_string) else { return };
        let t = &mut self.threads;
        t.due_read = t.due_read.take().filter(|d| d.1 != root);
        t.last_read = Some((root.clone(), at, self.now));
        self.cmd(Cmd::ThreadRead { team, id: root, at });
    }

    /// Collapsed threads: a reply landed in the open thread, so it is read (unless I marked the thread unread). Not sent more than every
    /// `READ_EVERY` seconds; a held one goes out from `threads_tick`.
    pub fn thread_seen(&mut self, root: &str) {
        if self.chat_hidden() || self.threads.hold.as_deref() == Some(root) || self.threads.disabled || safe_id(root).is_err() {
            return;
        }
        if !self.window_focused {
            return self.read_later();
        }
        self.threads.mark_row_read(root);
        let at = self.read_at(root);
        if self.threads.last_read.as_ref().is_some_and(|(r, _, sent)| r == root && self.now - sent < READ_EVERY) {
            let Some(team) = self.team_id().map(str::to_string) else { return };
            self.threads.due_read = Some((team, root.to_string(), at));
            self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(READ_EVERY));
        } else {
            self.send_read(root.to_string(), at);
        }
    }

    /// The open thread was (re)loaded: replies missed while the connection was down are read with it.
    pub fn thread_loaded(&mut self, root: &str) {
        let newest = self.thread.iter().filter(|t| t.root == root).flat_map(|t| t.posts.iter().map(|p| p.create_at)).max();
        if self.caps.crt && self.threads.last_read.as_ref().is_none_or(|(r, at, _)| r != root || newest.is_some_and(|n| n > *at)) {
            self.thread_seen(root);
        }
    }

    /// Collapsed threads: "Mark as unread" on a reply is about its thread, not the channel.
    pub fn thread_mark_unread(&mut self, root: String, post: String) {
        let Some(team) = self.team_id().map(str::to_string) else { return };
        if safe_id(&root).is_ok() && safe_id(&post).is_ok() {
            self.threads.hold = Some(root.clone());
            self.threads.due_read = self.threads.due_read.take().filter(|d| d.1 != root);
            self.cmd(Cmd::ThreadUnread { team, id: root, post });
        }
    }

    pub fn on_thread_info(&mut self, team: String, id: String, following: Option<bool>) {
        if self.team_id() != Some(team.as_str()) {
            return;
        }
        let t = &mut self.threads;
        t.probing.remove(&id);
        if let Some(f) = following
            && t.follow.len() < FOLLOW_MAX
        {
            t.follow.entry(id).or_insert(f); // my own click, if there was one, is the last word
        }
    }

    /// Follow the thread, or unfollow it. Shown at once, undone if the server refuses.
    pub fn toggle_follow(&mut self, id: String) {
        let Some(team) = self.team_id().map(str::to_string) else { return };
        let t = &mut self.threads;
        let Some(now) = t.follow_label(&id) else { return };
        if t.following.contains(&id) || safe_id(&id).is_err() {
            return;
        }
        t.following.insert(id.clone());
        t.follow.insert(id.clone(), !now);
        if now {
            t.mark_row_read(&id); // it leaves the unread count along with the list
            t.rows.retain(|r| r.id != id);
        }
        self.cmd(Cmd::ThreadFollow { team, id, on: !now });
    }

    pub fn read_all_threads(&mut self) {
        let Some(team) = self.team_id().map(str::to_string) else { return };
        let t = &mut self.threads;
        if t.read_all {
            return;
        }
        t.read_all = true;
        (t.total_unread, t.total_mentions) = (0, 0);
        for r in &mut t.rows {
            r.unread = 0;
            r.mentions = 0;
        }
        self.cmd(Cmd::ThreadsReadAll(team));
    }

    pub fn on_thread_done(&mut self, team: String, act: Act, id: String, error: Option<String>) {
        if self.team_id() != Some(team.as_str()) {
            return;
        }
        let t = &mut self.threads;
        match act {
            Act::Follow(_) => {
                t.following.remove(&id);
            }
            Act::ReadAll => t.read_all = false,
            Act::Read | Act::Unread => {}
        }
        let what = match act {
            Act::Follow(true) => "follow the thread",
            Act::Follow(false) => "unfollow the thread",
            Act::Read => "mark the thread read",
            Act::ReadAll => "mark the threads read",
            Act::Unread => "mark the message unread",
        };
        match error {
            // a thread I neither follow nor took part in has no read state to move
            Some(e) if act == Act::Read && crate::api::status(&e) == Some(404) => {}
            Some(e) => {
                if act == Act::Unread && t.hold.as_ref() == Some(&id) {
                    t.hold = None; // nothing was marked
                }
                if let Act::Follow(on) = act {
                    t.follow.insert(id, !on);
                }
                t.stale = true; // the server's list is the truth
                self.status = format!("Could not {what}: {}", clean_to(&e, 200));
            }
            None if matches!(act, Act::Follow(true) | Act::Unread) => t.stale = true, // the thread joins the list / gets its mark
            None => {}
        }
    }

    /// Open a row: its channel, then the thread panel.
    fn open_followed(&mut self, root: String, channel: String) {
        if !self.channels.iter().any(|c| c.id == channel) {
            self.status = "That thread is in a channel that is not in your list for this team (one you have not joined).".into();
            return;
        }
        self.threads.open = false;
        if self.current.as_deref() != Some(channel.as_str()) {
            self.open_channel(channel);
        }
        self.open_thread(root);
        self.panel.jump = true; // to the newest reply, wherever the panel was scrolled before
    }

    fn show_threads_tab(&mut self, unread_only: bool) {
        let t = &mut self.threads;
        (t.unread_only, t.sel, t.more, t.loaded, t.error) = (unread_only, None, false, false, None);
        t.rows.clear();
        self.fetch_threads(String::new());
    }

    /// The Threads window: a click on a row opens the thread, Esc closes.
    pub fn threads_ui(&mut self, ui: &mut egui::Ui) {
        if !self.threads.open {
            return;
        }
        let (mut open, mut unfollow, mut more, mut refresh_now, mut read_all) = (None::<(String, String)>, None::<String>, false, false, false);
        let mut read_one = None::<String>;
        let mut sel = self.threads.sel.clone();
        let t = &self.threads;
        let mut tab = t.unread_only;
        let title = if t.badge() > 0 { format!("Threads ({} unread)", t.badge()) } else { "Threads".to_string() };
        let resp = crate::dialog::Dialog::new("threads-list", &title).size(crate::dialog::Size::Large).actions().show(ui, |ui, dlg| {
            let first = dlg.first_frame;
            dlg.body(ui, |ui, area| {
                // Up / Down and Enter, only while nothing has the keyboard (Tab onto a button keeps them) and no window is on top
                let free = ui.memory(|m| m.focused().is_none() && m.top_modal_layer() == Some(ui.layer_id()));
                let mut moved = false;
                if free && !t.disabled {
                    let none = egui::Modifiers::NONE;
                    let (down, up, enter) = ui.input_mut(|i| {
                        let plain = i.modifiers.is_none();
                        (plain && i.consume_key(none, egui::Key::ArrowDown), plain && i.consume_key(none, egui::Key::ArrowUp), plain && i.consume_key(none, egui::Key::Enter))
                    });
                    if down != up {
                        sel = step_row(&t.rows, sel.as_deref(), down);
                        moved = true;
                    } else if enter && let Some(r) = t.rows.iter().find(|r| Some(&r.id) == sel.as_ref()) {
                        open = Some((r.id.clone(), r.channel.clone()));
                    }
                }
                if t.disabled {
                    crate::kit::empty_state(ui, crate::icons::Icon::Threads, "Your server does not use collapsed reply threads");
                    return;
                }
                if crate::kit::tabs(ui, &mut tab, &[(false, "All"), (true, "Unreads")]) {
                    return; // the rows belong to the other tab: nothing to show until the new list is asked for
                }
                if let (Some(e), true) = (&t.error, t.rows.is_empty()) {
                    crate::kit::banner(ui, crate::kit::Tone::Error, &format!("Could not load the threads: {e}"));
                } else if !t.loaded {
                    ui.label(crate::kit::muted("Loading…"));
                } else if t.rows.is_empty() {
                    let none = if t.unread_only { "No unread threads" } else { "You follow no threads. Open a thread and click Follow, or reply in one." };
                    crate::kit::empty_state(ui, crate::icons::Icon::Threads, none);
                } else {
                    crate::kit::scroll_top(egui::ScrollArea::vertical().max_height(crate::kit::list_height(ui, if t.error.is_some() { crate::kit::BANNER_H } else { 0.0 }).min(area.y)).auto_shrink([false, true]), first).show(ui, |ui| {
                        // one pass over the channel list for all rows, not a search per row. (Every row is drawn: skipping the ones out of
                        // view broke Tab and hid them from screen readers; `ROWS_MAX` bounds the cost.)
                        let wanted: HashSet<&str> = t.rows.iter().map(|r| r.channel.as_str()).collect();
                        let chans: HashMap<&str, _> = self.channels.iter().filter(|c| wanted.contains(c.id.as_str())).map(|c| (c.id.as_str(), c)).collect();
                        for r in &t.rows {
                            let who = self.names.get(&r.author).map_or_else(|| "…".to_string(), |n| clean_name(n));
                            let chan = chans.get(r.channel.as_str()).map_or_else(|| "another channel".to_string(), |c| clean_name(&self.label(c)));
                            let time = when(r.last_reply_at).map(|d| crate::settings::format_date_time(&d, self.settings.is_12h(&self.lang), false)).unwrap_or_default();
                            let replies = if r.replies == 1 { "1 reply".to_string() } else { format!("{} replies", r.replies) };
                            let mark = if r.unread > 0 { "● " } else { "" };
                            let draft = self.panel.drafts.get(&r.id).is_some_and(|t| !t.trim().is_empty()); // an unsent reply waits in it
                            let on = sel.as_ref() == Some(&r.id);
                            let hit = crate::kit::list_row(ui, &clean_to(&r.text, 80), 56.0, on, true, |ui, row| {
                                row.actions(ui, |ui| {
                                    if crate::kit::secondary_tip(ui, "Unfollow", true, "Stop following this thread") {
                                        unfollow = Some(r.id.clone());
                                    }
                                    // an archived channel's thread cannot be opened, so this is the way to clear its badge
                                    let gone = r.unread > 0 && !chans.contains_key(r.channel.as_str());
                                    if gone && crate::kit::secondary_tip(ui, "Mark read", true, "Its channel is not in your list, so it cannot be opened") {
                                        read_one = Some(r.id.clone());
                                    }
                                });
                                row.text(ui, |ui| {
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 2.0;
                                        let head = format!("{mark}{who}  ·  {chan}  ·  {replies}  ·  {time}{}", if draft { "  ·  Draft" } else { "" });
                                        ui.add(egui::Label::new(RichText::new(head).size(crate::kit::CAPTION).color(if r.unread > 0 { pal().accent } else { pal().muted })).truncate());
                                        ui.add(egui::Label::new(RichText::new(&r.text).color(pal().text)).truncate());
                                    });
                                });
                            });
                            if on && moved {
                                hit.scroll_to_me(None);
                            }
                            let said = || format!("{}{who}, {chan}, {replies}, {time}{}: {}", if r.unread > 0 { "unread, " } else { "" }, if draft { ", draft reply" } else { "" }, clean_to(&r.text, 160));
                            if on {
                                crate::a11y::announce(ui, &said()); // keyboard focus never moves, so the highlight is read out
                            }
                            hit.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, said()));
                            if hit.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && unfollow.is_none() && read_one.is_none() {
                                open = Some((r.id.clone(), r.channel.clone()));
                            }
                        }
                        if t.more && crate::kit::secondary(ui, "Load more", !t.busy) {
                            more = true;
                        }
                        crate::a11y::reveal(ui);
                    });
                    if let Some(e) = &t.error {
                        crate::kit::banner(ui, crate::kit::Tone::Warn, &format!("Could not refresh: {e}"));
                    }
                }
            });
            dlg.footer(ui, |ui| {
                if !t.disabled && crate::kit::secondary(ui, "Refresh", !t.busy) {
                    refresh_now = true;
                }
                if !t.disabled && crate::kit::secondary(ui, "Mark all read", t.badge() > 0 && !t.read_all) {
                    read_all = true;
                }
            });
        });
        self.threads.sel = sel;
        if tab != self.threads.unread_only {
            self.show_threads_tab(tab);
        }
        if resp.close {
            self.threads.open = false;
        }
        if refresh_now {
            self.fetch_threads(String::new());
        }
        if more && let Some(last) = self.threads.rows.last().map(|r| r.id.clone()) {
            self.fetch_threads(last);
        }
        if read_all {
            self.read_all_threads();
        }
        if let Some(id) = read_one.filter(|id| safe_id(id).is_ok()) {
            self.threads.mark_row_read(&id);
            let at = self.read_at(&id);
            self.send_read(id, at);
        }
        if let Some(id) = unfollow {
            self.toggle_follow(id);
        }
        if let Some((root, channel)) = open {
            self.open_followed(root, channel);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(id: &str, at: i64) -> Row {
        Row { id: id.into(), channel: "c".into(), author: "u".into(), text: "t".into(), replies: 1, last_reply_at: at, unread: 0, mentions: 0 }
    }

    #[test]
    fn a_page_is_read_leniently() {
        let v = json!({"total": 3, "total_unread_threads": 2, "total_unread_mentions": 1, "threads": [
            {"id": "t1", "reply_count": 4, "last_reply_at": 900, "unread_replies": 2, "unread_mentions": 1,
             "post": {"id": "t1", "channel_id": "c1", "user_id": "u1", "message": "  hello\n\n**world**\u{202E} "}},
            {"id": "t2", "post": {"id": "t2", "channel_id": "c1", "message": ""}},
            {"id": "../x", "post": {"channel_id": "c1"}},
            {"id": "t3", "post": {"id": "t3", "channel_id": "bad id"}},
            {"id": "t4", "reply_count": "many", "last_reply_at": -5, "post": {"id": "t4", "channel_id": "c2", "user_id": 7, "message": "gone", "delete_at": 12}},
            {"post": {"id": "t5", "channel_id": "c2", "message": "id only in the post"}},
            "junk", null
        ]});
        let p = parse(&v);
        assert_eq!((p.total_unread, p.listed), (2, 8));
        let ids: Vec<_> = p.rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["t1", "t2", "t5"]);
        assert_eq!((p.rows[0].text.as_str(), p.rows[0].replies, p.rows[0].unread, p.rows[0].mentions, p.rows[0].author.as_str()), ("hello **world**", 4, 2, 1, "u1"));
        assert_eq!((p.rows[1].text.as_str(), p.rows[1].replies, p.rows[1].author.as_str()), ("(no text)", 0, ""));
        for odd in [json!({}), json!({"threads": null}), json!({"threads": "x"}), json!([]), json!(null)] {
            assert_eq!(parse(&odd), Page::default());
        }
    }

    #[test]
    fn long_text_is_one_capped_line() {
        let v = json!({"threads": [{"id": "t", "post": {"id": "t", "channel_id": "c", "message": "word ".repeat(500)}}]});
        let t = &parse(&v).rows[0].text;
        assert!(t.chars().count() <= 161 && t.ends_with('…') && !t.contains('\n'));
    }

    #[test]
    fn pages_merge_newest_first_without_duplicates_and_within_the_cap() {
        let mut rows = vec![row("a", 50), row("b", 40)];
        merge_more(&mut rows, vec![row("b", 45), row("c", 10)]);
        assert_eq!(rows.iter().map(|r| (r.id.as_str(), r.last_reply_at)).collect::<Vec<_>>(), [("a", 50), ("b", 45), ("c", 10)]);
        let mut many: Vec<Row> = vec![];
        merge_more(&mut many, (0..ROWS_MAX as i64 + 30).map(|i| row(&format!("r{i}"), i)).collect());
        assert_eq!(many.len(), ROWS_MAX);
        assert_eq!(many[0].last_reply_at, ROWS_MAX as i64 + 29); // the oldest are dropped
    }

    #[test]
    fn a_refresh_keeps_older_loaded_rows_only_below_a_full_page() {
        let old = vec![row("a", 50), row("b", 40), row("c", 30), row("d", 20)];
        // page not full: it is the whole list (c and d were unfollowed)
        assert_eq!(refresh(old.clone(), vec![row("a", 60), row("b", 40)], false).len(), 2);
        // page full: rows older than its oldest stay
        let got = refresh(old.clone(), vec![row("a", 60), row("b", 40)], true);
        assert_eq!(got.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["a", "b", "c", "d"]);
        // a thread that moved up into the page is not listed twice
        let moved = refresh(vec![row("a", 30)], vec![row("a", 70), row("b", 40)], true);
        assert_eq!(moved.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        // an empty page keeps nothing
        assert!(refresh(old, vec![], true).is_empty());
    }

    #[test]
    fn an_absent_feature_is_told_from_a_real_failure() {
        for e in ["400 Bad Request: collapsed threads are disabled", "404 Not Found: x", "501 Not Implemented: x", "403 Forbidden: x"] {
            assert!(unsupported(e), "{e}");
        }
        for e in ["500 Internal Server Error: x", "401 Unauthorized: x", "timeout", "", "502 Bad Gateway"] {
            assert!(!unsupported(e), "{e}");
        }
    }

    #[test]
    fn arrows_step_through_the_rows_and_stop_at_the_ends() {
        let rows = [row("a", 3), row("b", 2), row("c", 1)];
        let go = |sel: Option<&str>, down| step_row(&rows, sel, down);
        assert_eq!(go(None, true).as_deref(), Some("a"));
        assert_eq!(go(None, false).as_deref(), Some("a"));
        assert_eq!(go(Some("a"), true).as_deref(), Some("b"));
        assert_eq!(go(Some("c"), true).as_deref(), Some("c"));
        assert_eq!(go(Some("a"), false).as_deref(), Some("a"));
        assert_eq!(go(Some("gone"), true).as_deref(), Some("a"));
        assert_eq!(step_row(&[], None, true), None);
    }

    #[test]
    fn tab_reaches_every_row_of_a_long_list() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        let frame = |app: &mut App, events: Vec<egui::Event>| ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| app.main_ui(ui)).textures_delta.clear();
        for _ in 0..8 {
            frame(&mut app, vec![]);
        }
        app.open_threads();
        let chan = app.current.clone().unwrap();
        let rows: Vec<Row> = (0..40).map(|i| Row { channel: chan.clone(), ..row(&format!("r{i:02}"), 100 - i) }).collect();
        app.demo_threads(Page { rows, total_unread: 0, total_mentions: 0, listed: 40 });
        for _ in 0..3 {
            frame(&mut app, vec![]);
        }
        let (mut lines, mut buttons) = (HashSet::new(), HashSet::new());
        for _ in 0..100 {
            for pressed in [true, false] {
                frame(&mut app, vec![egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers: Default::default() }]);
            }
            for _ in 0..20 {
                frame(&mut app, vec![]); // the list scrolls to the focused row
            }
            if let Some(r) = ctx.memory(|m| m.focused()).and_then(|f| ctx.read_response(f)) {
                if r.rect.height() == 56.0 { lines.insert(r.id); } else { buttons.insert(r.id); }
            }
        }
        // exactly one id per row, however far it was scrolled; the buttons include the tabs and the footer
        assert!(lines.len() == 40 && buttons.len() >= 40, "{} rows, {} buttons", lines.len(), buttons.len());
    }

    #[test]
    fn the_threads_window_takes_up_down_and_enter() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        let frame = |app: &mut App, events: Vec<egui::Event>| ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| app.main_ui(ui)).textures_delta.clear();
        let press = |app: &mut App, key| {
            for pressed in [true, false] {
                frame(app, vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() }]);
            }
            frame(app, vec![]);
        };
        for _ in 0..8 {
            frame(&mut app, vec![]);
        }
        app.open_threads();
        let chan = app.current.clone().unwrap();
        let rows = vec![Row { channel: chan.clone(), ..row("aaa", 2) }, Row { channel: chan, ..row("bbb", 1) }];
        app.demo_threads(Page { rows, total_unread: 0, total_mentions: 0, listed: 2 });
        for _ in 0..3 {
            frame(&mut app, vec![]);
        }
        press(&mut app, egui::Key::ArrowDown);
        press(&mut app, egui::Key::ArrowDown);
        assert_eq!(app.threads.sel.as_deref(), Some("bbb"));
        press(&mut app, egui::Key::Enter);
        assert!(!app.threads.open);
        assert_eq!(app.thread.as_ref().map(|t| t.root.as_str()), Some("bbb"));
    }

    #[test]
    fn collapsed_threads_follow_the_server_setting_and_my_choice() {
        assert!(crt_on("always_on", Some("off")) && crt_on("default_on", None) && crt_on("default_off", Some("on")));
        for (server, mine) in [("disabled", Some("on")), ("", Some("on")), ("default_off", None), ("default_on", Some("off")), ("default_on", Some("junk"))] {
            assert!(!crt_on(server, mine), "{server} {mine:?}");
        }
    }

    #[test]
    fn with_collapsed_threads_a_live_reply_stays_out_of_the_channel_and_its_counts() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        for _ in 0..8 {
            ctx.run_ui(Default::default(), |ui| app.main_ui(ui)).textures_delta.clear();
        }
        app.caps.crt = true;
        let open = app.current.clone().unwrap();
        let other = app.channels.iter().find(|c| c.id != open && c.kind == "O").unwrap().id.clone();
        let reply = |id: &str, channel: &str| -> Post { serde_json::from_value(json!({"id": id, "user_id": "someone", "channel_id": channel, "root_id": "gone", "message": "hi @channel", "create_at": i64::MAX / 2})).unwrap() };
        let (held, before) = (app.posts.len(), app.unread.get(&other).copied());
        app.on_posted(reply("r1", &open), None);
        app.on_posted(reply("r2", &other), None);
        assert_eq!((app.posts.len(), app.unread.get(&other).copied()), (held, before));
        app.caps.crt = false;
        app.on_posted(reply("r3", &open), None);
        assert_eq!(app.posts.len(), held + 1, "without them an orphan reply is still shown");
    }

    #[test]
    fn the_unreads_tab_starts_over_and_keeps_its_choice_until_the_team_changes() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        for _ in 0..8 {
            ctx.run_ui(Default::default(), |ui| app.main_ui(ui)).textures_delta.clear();
        }
        app.threads.rows = vec![row("aaa", 2)];
        let seq = app.threads.seq;
        app.show_threads_tab(true);
        assert!(app.threads.unread_only && app.threads.rows.is_empty() && !app.threads.loaded && app.threads.seq > seq);
        app.threads.reset();
        assert!(!app.threads.unread_only);
    }

    #[test]
    fn collapsed_threads_count_in_the_badge_notify_and_are_read_at_a_measured_pace() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        for _ in 0..8 {
            ctx.run_ui(Default::default(), |ui| app.main_ui(ui)).textures_delta.clear();
        }
        app.caps.crt = true;
        app.demo_threads(Page { total_unread: 1, total_mentions: 3, ..Default::default() });
        assert_eq!(app.threads.waiting(), (3, true));

        // a reply notifies when the server lists me as a follower of its thread
        let reply: Post = serde_json::from_value(json!({"id": "r", "user_id": "other", "channel_id": app.current, "root_id": "old", "message": "hi"})).unwrap();
        assert!(!app.verdict(&reply, "O").desktop);
        assert!(app.verdict(&Post { followers: vec!["me".into()], ..reply }, "O").desktop);
        app.threads.rows = vec![Row { unread: 4, ..row("unr", 1) }];
        app.thread_opened("unr");
        assert_eq!((app.threads.new_on_open("unr"), app.threads.new_on_open("old")), (Some(4), None));

        // the first reply in the open thread is read at once, the next ones wait their turn, and a tick sends the held one
        app.now = 100.0;
        app.thread_seen("old");
        app.thread_seen("old");
        assert!(app.threads.due_read.is_some());
        app.now += READ_EVERY;
        app.threads_tick();
        assert!(app.threads.due_read.is_none() && app.threads.last_read.as_ref().is_some_and(|r| r.2 == app.now));

        // a reply from a server ahead of my clock moves the mark past it
        app.open_thread("old".into());
        let late = jiff::Timestamp::now().as_millisecond() + 3_600_000;
        app.thread.as_mut().unwrap().posts = vec![serde_json::from_value(json!({"id": "x", "user_id": "o", "channel_id": "c", "message": "m", "create_at": late})).unwrap()];
        assert_eq!(app.read_at("old"), late + 1);
        // also from the list, for a thread that is not open (an archived channel's), whatever the server says
        app.threads.rows.extend([row("shut", late + 5), row("odd", i64::MAX)]);
        assert_eq!((app.read_at("shut"), app.read_at("odd")), (late + 6, i64::MAX));

        // a refused "mark unread" lifts the hold
        app.thread_mark_unread("old".into(), "x".into());
        assert_eq!(app.threads.hold.as_deref(), Some("old"));
        let team = app.team_id().unwrap().to_string();
        app.on_thread_done(team, Act::Unread, "old".into(), Some("500 boom".into()));
        assert!(app.threads.hold.is_none());

        // the Unreads tab drops what has been read since, older pages included
        app.threads.unread_only = true;
        app.threads.rows = vec![row("stale", 1)];
        app.demo_threads(Page { rows: vec![Row { unread: 1, ..row("new", 9) }], listed: api::THREADS_PER_PAGE, ..Default::default() });
        assert_eq!(app.threads.rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["new"]);

        // a clicked notification of a reply opens its thread
        let (me, channel) = (app.my_id().to_string(), app.current.clone().unwrap());
        app.close_thread();
        app.on_open_channel(me, channel, "old".into());
        assert_eq!(app.thread.as_ref().map(|t| t.root.as_str()), Some("old"));

        // a click does not switch channels while a file picker (or another window with input) is up
        let here = app.current.clone().unwrap();
        let other = app.channels.iter().find(|c| c.id != here).unwrap().id.clone();
        app.attach.pickers = 1;
        app.on_open_channel(app.my_id().to_string(), other, String::new());
        assert_eq!(app.current, Some(here));
    }

    #[test]
    fn a_held_read_mark_goes_out_on_a_team_switch() {
        let mut app = demo::app(&egui::Context::default(), "main");
        app.me = Some(demo::me());
        app.teams = demo::teams();
        app.team = 0;
        let old = app.team_id().unwrap().to_string();
        app.now = 100.0;
        app.thread_seen("aaa");
        app.thread_seen("aaa"); // held: one was just sent
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        app.team = 1;
        app.threads_switch();
        assert!(rx.try_iter().any(|c| matches!(c, Cmd::ThreadRead { team, id, .. } if team == old && id == "aaa")));
        assert!(app.threads.due_read.is_none());
    }

    #[test]
    fn after_a_reconnect_only_threads_that_can_have_changed_are_compared() {
        let then = Snapshot::of(1, &[Row { unread: 2, mentions: 1, ..row("a", 10) }]);
        assert_eq!(then.before(&row("a", 30)), Some((2, 1)));
        assert_eq!(then.before(&row("new", 20)), Some((0, 0)));
        assert_eq!(then.before(&row("older", 5)), None, "a thread from below the first page is not news");
        let mut then = then;
        then.told("a", true);
        assert_eq!(then.before(&row("a", 30)), Some((3, 2)), "a reply notified live is not counted again");
    }

    #[test]
    fn a_changed_preference_rereads_the_team_only_where_the_server_allows_a_choice() {
        let mut app = demo::app(&egui::Context::default(), "main");
        app.teams = demo::teams();
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        let pref = |v: &str| vec![json!({"category": "display_settings", "name": "collapsed_reply_threads", "value": v})];
        app.on_prefs_live(pref("on"), false);
        assert!(!app.caps.crt, "fixed by the server");
        app.caps.crt_default = Some(false);
        app.on_prefs_live(pref("on"), false);
        let sent: Vec<Cmd> = rx.try_iter().collect();
        assert!(app.caps.crt && matches!(sent.first(), Some(Cmd::SetCrt(true))) && sent.iter().any(|c| matches!(c, Cmd::Channels(_))));
        app.on_prefs_live(pref("on"), false);
        assert_eq!(rx.try_iter().count(), 0, "unchanged");
        app.find.open = Some(PostSearch::default());
        app.on_prefs_live(pref("on"), true);
        assert!(app.caps.crt && rx.try_iter().count() == 0, "a window with typed text stays");
        app.find.open = None;
        app.threads_tick();
        assert!(!app.caps.crt, "removed: the server's default");
    }

    #[test]
    fn the_offline_snapshot_needs_a_good_list_and_one_try() {
        let mut app = demo::app(&egui::Context::default(), "main");
        app.teams = demo::teams();
        app.caps.crt = true;
        let team = app.team_id().unwrap().to_string();
        let answer = |app: &mut App, r| app.on_threads_list(team.clone(), app.threads.seq, String::new(), r);
        app.fetch_threads(String::new());
        answer(&mut app, Err("500 x".into()));
        app.note_drop();
        app.threads.back();
        assert!(app.threads.missed.is_none(), "a failed load is not a list");
        app.fetch_threads(String::new());
        answer(&mut app, Ok(Page::default()));
        app.note_drop();
        app.threads.back();
        assert!(app.threads.missed.is_some());
        app.fetch_threads(String::new());
        answer(&mut app, Err("connection refused".into()));
        assert!(app.threads.missed.is_some(), "gone again: the next list tells it");
        app.fetch_threads(String::new());
        answer(&mut app, Err("500 x".into()));
        assert!(app.threads.missed.is_none(), "no late summary");
    }

    /// A connection that keeps dropping: replies missed in followed threads are told once, whichever list brings them.
    #[test]
    fn replies_missed_over_several_drops_are_told_once() {
        let start = || {
            let mut app = demo::app(&egui::Context::default(), "main");
            app.drain();
            (app.teams, app.team, app.me, app.caps.crt, app.now) = (demo::teams(), 0, Some(demo::me()), true, 100.0);
            *app.channels = demo::channels();
            app.notif = Default::default();
            app.notif.prefs = notify::Prefs::of(&serde_json::from_value(json!({"id": "me", "username": "tj", "notify_props": {"desktop": "mention", "desktop_threads": "all"}})).unwrap());
            list(&mut app, 1);
            app
        };
        // the answer to a request made now: `n` unread replies
        fn list(app: &mut App, n: i64) {
            app.fetch_threads(String::new());
            answer(app, Ok(n));
        }
        fn answer(app: &mut App, n: Result<i64, &str>) {
            let channel = app.channels.iter().find(|c| c.kind == "O").unwrap().id.clone();
            let page = n.map(|n| Page { rows: vec![Row { channel, unread: n, ..row("root", 10 + n) }], ..Default::default() }).map_err(String::from);
            app.on_threads_list(app.team_id().unwrap().to_string(), app.threads.seq, String::new(), page);
        }
        fn summed(app: &App) -> i64 {
            app.missed_replies("root")
        }
        // back for a moment: the list is read again before the resync
        let mut app = start();
        app.on_retry(1);
        app.on_retry(0);
        list(&mut app, 4);
        assert_eq!(summed(&app), 0);
        app.on_retry(1);
        app.on_retry(0);
        app.on_resync();
        list(&mut app, 6);
        assert_eq!(summed(&app), 5);
        list(&mut app, 8);
        assert_eq!(summed(&app), 5, "settled");

        // dropped again before the list was here: it is told, and the next summary goes on from it, also with a reply told live after it was asked for
        let mut app = start();
        app.on_retry(1);
        app.on_resync();
        app.fetch_threads(String::new());
        app.on_retry(1);
        answer(&mut app, Ok(3));
        assert_eq!(summed(&app), 2);
        app.fetch_threads(String::new());
        app.threads.counted_live("root", false);
        app.on_resync();
        answer(&mut app, Ok(3)); // asked for before the reconnect
        list(&mut app, 6);
        assert_eq!(summed(&app), 4, "2, and 2 of the 3 since: one was live");

        // the first list never came
        let mut app = start();
        app.on_retry(1);
        app.on_resync();
        app.fetch_threads(String::new());
        app.on_retry(1);
        answer(&mut app, Err("connection reset"));
        app.on_resync();
        list(&mut app, 5);
        assert_eq!(summed(&app), 4);

        // a live reply just before the drop is not in the list yet
        let mut app = start();
        app.threads.counted_live("root", false);
        app.on_retry(1);
        app.on_resync();
        list(&mut app, 2);
        assert_eq!(summed(&app), 0);
        assert!(app.threads.live.is_empty() && app.threads.at_drop.is_none());
    }

    #[test]
    fn reading_a_row_lowers_the_count_once() {
        let mut t = ThreadsState { total_unread: 2, rows: vec![Row { unread: 3, mentions: 1, ..row("a", 1) }, row("b", 0)], ..Default::default() };
        assert!(t.mark_row_read("a"));
        assert!(!t.mark_row_read("a") && !t.mark_row_read("b") && !t.mark_row_read("zzz"));
        assert_eq!((t.total_unread, t.rows[0].unread, t.rows[0].mentions), (1, 0, 0));
        t.follow.insert("a".into(), true);
        assert_eq!(t.follow_label("a"), Some(true));
        t.disabled = true;
        assert_eq!((t.badge(), t.follow_label("a")), (0, None));
    }
}
