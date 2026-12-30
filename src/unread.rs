// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The "New messages" line, "Mark as unread" and jumping to the first unread message (spec 028). The pure rules are at the top, with
//! tests; the handlers are an `impl App` block (this module is a child of the crate root, so it can reach `App`'s private fields).

use super::*;

/// Where the "New messages" line goes: the index (in the list as shown) of the first message that is unread, i.e. newer than the time
/// I had last viewed the channel (`boundary`) and not mine (`mine` counts my own too: I marked that very message unread). Notices are
/// never unread. A boundary of 0 or less means "never viewed" and shows no line. Posts older than the loaded page are not seen: if
/// everything loaded is newer than the boundary the line sits before the first loaded message.
pub fn line_index(shown: &[&Post], me: &str, boundary: i64, mine: bool) -> Option<usize> {
    if boundary <= 0 {
        return None;
    }
    shown.iter().position(|p| p.create_at > boundary && !p.is_system() && (mine || p.user_id != me))
}

/// The line of the open channel: everything created after `boundary` is new.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub boundary: i64,
    /// My own messages count too (set by "Mark as unread", which may be on my own message).
    pub mine: bool,
}

/// What the open channel knows about its unread state. Reset whenever the channel changes.
#[derive(Default)]
pub struct UnreadState {
    pub line: Option<Line>,
    /// Opened, and the line is not settled yet: waiting for the read answer (the previous read mark) and for the first page of posts.
    wait: bool,
    prev: Option<i64>,
    posts_in: bool,
    settled: bool,
    /// The read for this open waits for an active window: so does the line.
    later: bool,
    /// The line was put there by a message of this absence (the window not active): later ones leave it.
    pub away_line: bool,
    /// The post the line was last drawn before (when it changes, cached row heights are dropped).
    pub line_id: Option<String>,
    /// Scroll to the line the next time it is drawn.
    pub scroll: bool,
    /// Frames spent scrolling to it (it is asked again each frame until it is at the top).
    pub seek: u8,
    /// Scroll to the newest message the next time the list is drawn ("Jump to latest").
    pub jump: bool,
    /// The channel was marked unread by me: nothing may mark it read again until I leave it.
    pub hold: bool,
    /// "Mark as unread" requests in flight (post ids): a second click waits for the first answer.
    pub busy: HashSet<String>,
}

impl UnreadState {
    /// A channel was opened (or the session or team changed: pass `false`).
    pub fn reset(&mut self, waiting: bool) {
        let busy = if waiting { std::mem::take(&mut self.busy) } else { HashSet::new() }; // a request in flight outlives the channel switch
        *self = UnreadState { wait: waiting, busy, ..Default::default() };
    }

    /// The answer to marking the channel read: where my read mark stood before. Only the one for the open itself counts (`wait`).
    pub fn viewed(&mut self, prev: Option<i64>) {
        if self.wait && self.prev.is_none() && (!self.posts_in || self.later) {
            self.prev = Some(prev.unwrap_or(0));
        }
    }

    /// Esc: the line and the "marked unread" hold are gone. Returns whether either was there.
    pub fn dismiss(&mut self) -> bool {
        let had = self.line.take().is_some() | std::mem::take(&mut self.hold);
        (self.wait, self.scroll, self.seek) = (false, false, 0);
        had
    }

    /// The first page of posts is in. The read answer is queued before the posts on the one worker thread, so if it is not here yet it
    /// failed: give up (a later read would only say "just now").
    pub fn posts_in(&mut self) {
        if self.wait {
            self.posts_in = true;
            self.wait = self.prev.is_some() || self.later;
        }
    }

    /// Show the line if the read answer and the posts are both in and something is unread; returns whether a line was set now.
    pub fn settle(&mut self, shown: &[&Post], me: &str) -> bool {
        if !self.posts_in || self.settled || self.later && self.prev.is_none() {
            return false;
        }
        self.settled = true;
        let prev = self.prev.unwrap_or(0);
        let show = line_index(shown, me, prev, false).is_some();
        if show {
            self.line = Some(Line { boundary: prev, mine: false });
            self.scroll = true;
        }
        show
    }
}

impl App {
    /// The channel was opened: forget the last one's line, and wait for the read answer and the posts.
    pub fn unread_opened(&mut self) {
        self.unread_state.reset(true);
    }

    /// The answer to marking the channel read (`Evt::Viewed`): where my read mark stood before.
    pub fn on_viewed(&mut self, channel: &str, prev: Option<i64>) {
        if self.current.as_deref() == Some(channel) {
            self.unread_state.viewed(prev);
            self.settle_line();
        }
    }

    /// Called when a page of the open channel's posts has been merged in.
    pub fn unread_posts_in(&mut self) {
        self.unread_state.posts_in();
        self.settle_line();
    }

    fn settle_line(&mut self) {
        let me = self.my_id().to_string();
        let shown = channel_posts(&self.posts, None);
        self.unread_state.settle(&shown, &me); // a moved line re-measures its two rows where it is drawn (main.rs)
    }

    /// Mark this message and all newer ones unread (the server decides which are newer). Shown when the answer comes.
    pub fn mark_unread(&mut self, id: String) {
        let me = self.my_id().to_string();
        let Some((channel, root)) = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).find(|p| p.id == id).map(|p| (p.channel_id.clone(), p.root_id.clone())) else { return };
        if self.caps.crt && !root.is_empty() {
            return self.thread_mark_unread(root, id);
        }
        if me.is_empty() || safe_id(&id).is_err() || safe_id(&channel).is_err() || !self.unread_state.busy.insert(id.clone()) {
            return;
        }
        self.cmd(Cmd::SetUnread { me, id, channel });
    }

    pub fn on_unread_result(&mut self, id: String, channel: String, result: Result<UnreadAt, String>) {
        if !self.unread_state.busy.remove(&id) {
            return; // not ours (a session that ended)
        }
        match result {
            Ok(at) => self.on_unread_at(&channel, at, true),
            Err(e) => self.status = format!("Could not mark the message unread: {}", clean_to(&e, 200)),
        }
    }

    /// My read mark of `channel` moved back: badge, and for the open channel the line and the hold. `explicit`: I did it here, on this very
    /// message (so my own message may be the first unread one).
    pub fn on_unread_at(&mut self, channel: &str, at: UnreadAt, explicit: bool) {
        if !self.channels.iter().any(|c| c.id == channel) {
            return; // another team, or a channel we do not know
        }
        let total = self.channels.iter().find(|c| c.id == channel).map_or(0, |c| c.total_msg_count);
        self.unread.insert(channel.to_string(), (total.saturating_sub(at.msg_count).max(1), at.mention_count.max(0)));
        if self.current.as_deref() == Some(channel) && at.last_viewed_at > 0 {
            let st = &mut self.unread_state;
            let mine = explicit || st.line.is_some_and(|l| l.boundary == at.last_viewed_at && l.mine); // the echo of my own click keeps it
            st.line = Some(Line { boundary: at.last_viewed_at, mine });
            st.wait = false; // a late answer to the open must not replace this
            st.hold = true;
            st.scroll = false;
        }
    }

    /// I read these channels, maybe on another device: their badges go, unless a message came since. The echo of what I read here changes nothing.
    pub fn on_read_there(&mut self, user: &str, times: Vec<(String, i64)>) {
        if !user.is_empty() && user != self.my_id() {
            return;
        }
        for (id, at) in times {
            if self.team_state.read_there.len() < FLAGS_MAX {
                self.team_state.read_there.insert(id.clone(), (std::time::Instant::now(), at));
            }
            match self.channels.iter().find(|c| c.id == id) {
                Some(c) if c.last_post_at <= at => {
                    self.unread.remove(&id);
                    self.unread_state.hold &= self.current.as_deref() != Some(&id);
                }
                Some(_) => {}
                None => self.team_state.unread_soon = true, // in another team: its count is asked for
            }
        }
    }

    /// Esc: the open channel is read, even one I marked unread (not while the list shows the past: what is new was not seen). Nothing is sent
    /// when there is nothing to clear.
    pub fn mark_current_read(&mut self) {
        let Some(channel) = self.current.clone().filter(|_| self.list.window.is_none()) else { return };
        if self.unread_state.dismiss() | self.unread.remove(&channel).is_some() {
            self.cmd(Cmd::Read(channel));
        }
    }

    /// Shift+Esc: ask before everything in this team is marked read.
    pub fn ask_read_all(&mut self) {
        let anything = !self.unread.is_empty() || self.threads.total_unread > 0 || self.unread_state.hold;
        self.rows.confirm_all = self.team_id().filter(|_| anything).map(String::from);
    }

    /// The answer was yes (`team`: where it was asked; after a team change nothing happens).
    pub fn read_all(&mut self, team: &str) {
        if self.team_id() != Some(team) {
            return;
        }
        self.mark_current_read();
        let ids = crate::rowmenu::read_batch(self.unread.keys().map(String::as_str));
        if !ids.is_empty() {
            let total = self.unread.len();
            self.mark_all_read(ids, total);
        }
        if self.threads.total_unread > 0 {
            self.read_all_threads();
        }
    }

    /// The channel's latest messages are drawn (not under the console or in the tray, and not while the list is a window on the past,
    /// see `around`).
    pub(crate) fn shows_latest(&self, channel: &str) -> bool {
        !self.chat_hidden() && self.list.window.is_none() && self.current.as_deref() == Some(channel)
    }

    /// And the window is active: what arrives there is seen, so it is read.
    pub(crate) fn on_screen(&self, channel: &str) -> bool {
        self.window_focused && self.shows_latest(channel)
    }

    /// The window is not active: what is open is read once it is (`read_after_show`).
    pub(crate) fn read_later(&mut self) {
        self.tray.back = Some(self.current.clone());
    }

    /// Mark the channel read (the open one), unless I marked it unread and have not left it, or its latest messages are not shown. While
    /// the window is not active it waits.
    pub fn auto_read(&mut self, channel: &str) {
        if self.chat_hidden() || (self.unread_state.hold || self.list.window.is_some()) && self.current.as_deref() == Some(channel) {
            return;
        }
        if !self.window_focused {
            self.unread_state.later = true;
            return self.read_later();
        }
        self.cmd(Cmd::Read(channel.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_channel_is_on_screen_only_while_open_and_not_covered() {
        let mut app = App::new(egui::Context::default(), Default::default(), None);
        assert!(!app.on_screen("") && !app.on_screen("c"), "nothing is open");
        app.current = Some("c".into());
        assert!(app.on_screen("c") && !app.on_screen("d"));
        app.tray.hidden = true;
        assert!(!app.on_screen("c"), "`chat_hidden` (the Admin console, too: see its tests)");
    }

    #[test]
    fn nothing_is_read_while_the_window_is_not_active() {
        let ctx = egui::Context::default();
        let mut app = crate::demo::app(&ctx, "main");
        crate::demo::frame(&mut app, vec![]);
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        let ch = app.current.clone().unwrap();
        app.unread.remove(&ch);
        app.unread_state.line = None;
        let reads = || sent.try_iter().filter(|c| matches!(c, Cmd::Read(_))).count();
        let arrives = |app: &mut App, id: &str, at: i64, kind: &str| {
            let p = serde_json::json!({"id": id, "user_id": "u", "channel_id": ch, "message": id, "create_at": at, "type": kind});
            app.on_posted(serde_json::from_value(p).unwrap(), Some("D".into()));
        };
        // as `logic` does it, with and without a pass
        let tick = |app: &mut App, focused: bool, minimized: bool| {
            let mut input = egui::RawInput { focused, ..Default::default() };
            input.viewports.entry(egui::ViewportId::ROOT).or_default().minimized = Some(minimized);
            let logic = |app: &mut App| {
                app.unseen_tick(&ctx);
                app.tray_tick(&ctx);
            };
            if minimized {
                let _ = ctx.run_logic(&input, |_| logic(app));
            } else {
                ctx.run_ui(input, |_| logic(app)).textures_delta.clear();
            }
        };
        for (n, minimized) in [false, true].into_iter().enumerate() {
            let at = 9_000_000_000_000 + n as i64 * 10;
            tick(&mut app, minimized, minimized); // not focused, or focused but minimised
            arrives(&mut app, &format!("a{n}"), at, "");
            arrives(&mut app, &format!("b{n}"), at + 1, "");
            arrives(&mut app, &format!("s{n}"), at + 2, "system_header_change");
            app.auto_read(&ch);
            app.read_shown();
            tick(&mut app, minimized, minimized);
            assert_eq!((reads(), app.unread.get(&ch).map(|u| u.0)), (0, Some(2)), "minimised: {minimized}");
            assert_eq!(app.unread_state.line.map(|l| l.boundary), Some(at - 1), "before the first of this absence");
            tick(&mut app, true, false);
            assert_eq!((reads(), app.unread.get(&ch)), (1, None));
            tick(&mut app, true, false);
            assert_eq!(reads(), 0, "once");
        }
        // a line from before is moved, also when something else began the waiting
        app.unread_state.line = Some(Line { boundary: 1, mine: false });
        tick(&mut app, false, false);
        arrives(&mut app, "s9", 9_000_000_000_050, "system_header_change");
        arrives(&mut app, "m1", 9_000_000_000_060, "");
        arrives(&mut app, "m2", 9_000_000_000_070, "");
        assert_eq!(app.unread_state.line.map(|l| l.boundary), Some(9_000_000_000_059));
        tick(&mut app, true, false);
        reads();
        // marked unread by hand: coming back does not read it
        tick(&mut app, false, false);
        app.unread_state.hold = true;
        arrives(&mut app, "c", 9_000_000_000_100, "");
        tick(&mut app, true, false);
        assert_eq!((reads(), app.unread.get(&ch).map(|u| u.0)), (0, Some(1)));
    }

    #[test]
    fn a_reply_in_the_open_thread_waits_for_an_active_window() {
        for crt in [true, false] {
            let mut app = crate::demo::app(&egui::Context::default(), "main");
            app.teams = crate::demo::teams();
            crate::demo::frame(&mut app, vec![]);
            let ch = app.current.clone().unwrap();
            app.caps.crt = crt;
            app.open_thread("root".into());
            let (tx, sent) = std::sync::mpsc::channel();
            app.tx = tx;
            app.window_focused = false;
            let p = serde_json::json!({"id": "r", "user_id": "u", "channel_id": ch, "root_id": "root", "message": "hi", "create_at": 9_000_000_000_000_i64});
            app.on_posted(serde_json::from_value(p).unwrap(), Some("O".into()));
            let reads = || {
                let all: Vec<Cmd> = sent.try_iter().collect();
                (all.iter().filter(|c| matches!(c, Cmd::Read(_))).count(), all.iter().filter(|c| matches!(c, Cmd::ThreadRead { .. })).count())
            };
            assert_eq!(reads(), (0, 0), "crt {crt}");
            app.open_thread("root".into()); // again, still away: opening reads nothing either
            assert_eq!(reads(), (0, 0), "crt {crt}");
            app.window_focused = true;
            app.now += 60.0; // past the pause between two reads of a thread
            app.tray_tick(&app.ctx.clone());
            assert_eq!(reads(), (1, usize::from(crt)), "crt {crt}");
        }
    }

    #[test]
    fn a_channel_opened_while_the_window_is_not_active_gets_its_line_when_it_is_read() {
        let posts = [post("a", "u", 10), post("b", "u", 30)];
        let mut st = UnreadState::default();
        st.reset(true);
        st.later = true;
        st.posts_in();
        assert!(!st.settle(&posts.iter().collect::<Vec<_>>(), "me"));
        st.viewed(Some(20));
        assert!(st.settle(&posts.iter().collect::<Vec<_>>(), "me"));
        assert_eq!(st.line.map(|l| l.boundary), Some(20));
    }

    #[test]
    fn what_i_read_on_another_device_is_read_here_unless_something_came_since() {
        let mut app = crate::demo::app(&egui::Context::default(), "main");
        crate::demo::frame(&mut app, vec![]);
        let ids = ["c1", "c2", "c3"].map(String::from);
        *app.channels = ids.iter().map(|id| serde_json::from_value(serde_json::json!({"id": id, "display_name": id, "name": id, "type": "O", "last_post_at": 100})).unwrap()).collect();
        *app.unread = ids.iter().map(|id| (id.clone(), (2, 1))).collect();
        app.current = Some(ids[0].clone());
        app.unread_state.hold = true; // marked unread here, then read there
        let me = app.my_id().to_string();
        assert!(!me.is_empty());
        app.on_read_there("someone-else", vec![(ids[0].clone(), 100)]);
        assert!(app.unread.contains_key(&ids[0]) && app.unread_state.hold, "not what I read");
        let asked = std::time::Instant::now().checked_sub(std::time::Duration::from_millis(1)).unwrap(); // (a coarse clock)
        app.on_read_there(&me, vec![(ids[0].clone(), 100), (ids[1].clone(), 99), ("elsewhere".into(), 5)]);
        assert!(!app.unread.contains_key(&ids[0]) && !app.unread_state.hold);
        assert!(app.unread.contains_key(&ids[1]), "a newer message is still unread");
        assert!(app.unread.contains_key(&ids[2]) && app.team_state.unread_soon);

        // a member list that was asked for before I read there says the old counts
        app.current = None;
        app.channels.iter_mut().for_each(|c| c.total_msg_count = 5);
        let list = || ids.iter().map(|id| serde_json::from_value(serde_json::json!({"channel_id": id, "msg_count": 1, "mention_count": 1})).unwrap()).collect::<Vec<_>>();
        app.on_members(list(), asked);
        assert!(!app.unread.contains_key(&ids[0]), "the badge came back");
        assert_eq!((app.unread.get(&ids[1]), app.unread.get(&ids[2])), (Some(&(4, 1)), Some(&(4, 1))));
        // a message since then is counted, and stays counted
        app.unread.insert(ids[0].clone(), (1, 0));
        app.on_members(list(), asked);
        assert_eq!(app.unread.get(&ids[0]), Some(&(1, 0)));
        // and a list asked for after it is believed again
        app.on_members(list(), std::time::Instant::now());
        assert!(app.unread.get(&ids[0]) == Some(&(4, 1)) && app.team_state.read_there.is_empty());
    }

    fn post(id: &str, user: &str, at: i64) -> Post {
        serde_json::from_value(serde_json::json!({"id": id, "user_id": user, "channel_id": "c", "message": id, "create_at": at})).unwrap()
    }
    fn index(posts: &[Post], boundary: i64, mine: bool) -> Option<usize> {
        line_index(&posts.iter().collect::<Vec<_>>(), "me", boundary, mine)
    }

    #[test]
    fn the_line_goes_before_the_first_message_of_someone_else_after_the_read_mark() {
        let posts = [post("a", "u", 10), post("b", "me", 20), post("c", "u", 30), post("d", "u", 40)];
        assert_eq!(index(&posts, 25, false), Some(2));
        assert_eq!(index(&posts, 30, false), Some(3)); // the mark is the time of the last message seen
        assert_eq!(index(&posts, 5, false), Some(0)); // all unread
    }

    #[test]
    fn no_unread_means_no_line() {
        let posts = [post("a", "u", 10), post("b", "u", 20)];
        assert_eq!(index(&posts, 20, false), None);
        assert_eq!(index(&posts, 999, false), None); // a mark ahead of every post (clock skew): nothing is unread
        assert_eq!(index(&[], 5, false), None);
        assert_eq!(index(&posts, 0, false), None); // never viewed
        assert_eq!(index(&posts, -3, false), None);
    }

    #[test]
    fn my_own_and_system_posts_are_not_unread() {
        let mut sys = post("s", "u", 30);
        sys.kind = "system_join_channel".into();
        let posts = [post("a", "me", 30), sys, post("c", "me", 40)];
        assert_eq!(index(&posts, 5, false), None);
        // but a message I marked unread myself is the start
        assert_eq!(index(&posts, 29, true), Some(0));
        assert_eq!(index(&posts, 30, true), Some(2)); // the system notice is still skipped
    }

    #[test]
    fn when_the_page_does_not_reach_the_mark_the_line_is_at_the_top() {
        let posts = [post("a", "u", 500), post("b", "u", 600)];
        assert_eq!(index(&posts, 100, false), Some(0)); // older unread messages may exist above: "Load earlier" is there
    }

    fn open(prev: Option<i64>, posts: &[Post]) -> UnreadState {
        let mut st = UnreadState::default();
        st.reset(true);
        st.viewed(prev);
        st.posts_in();
        st.settle(&posts.iter().collect::<Vec<_>>(), "me");
        st
    }

    #[test]
    fn the_line_settles_when_the_read_answer_and_the_posts_are_in() {
        let posts = [post("a", "u", 10), post("b", "u", 30)];
        let mut st = open(Some(20), &posts);
        assert_eq!(st.line, Some(Line { boundary: 20, mine: false }));
        assert!(st.scroll);
        // a later read answer (from a resync) does not move it
        st.viewed(Some(500));
        assert_eq!(st.line.map(|l| l.boundary), Some(20));
    }

    #[test]
    fn nothing_unread_at_open_never_shows_a_line_later() {
        let mut st = open(Some(10), &[post("a", "u", 10)]);
        assert!(st.line.is_none());
        st.viewed(Some(5));
        st.posts_in();
        assert!(!st.settle(&[&post("b", "u", 50)], "me"));
        assert!(st.line.is_none());
    }

    #[test]
    fn a_missing_or_late_read_answer_gives_no_line() {
        assert!(open(None, &[post("a", "u", 10)]).line.is_none());
        // posts first and no answer: give up, and a later answer (a resync) does not make a line from "just now"
        let mut st = UnreadState::default();
        st.reset(true);
        st.posts_in();
        st.viewed(Some(1));
        assert!(!st.settle(&[&post("a", "u", 10)], "me"));
        assert!(st.line.is_none());
    }
}
