// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The messages around a linked one (bead mtl-07j). A message far back is not reached by paging: the server is asked for the page before it
//! and the page after it. When those do not touch what the list holds they replace it, and the list is a window on the past (`List::window`):
//! messages that arrive are not added to it but counted as unread (`App::on_screen`), "Load newer messages" extends it, and it ends, and
//! the channel is read, when nothing newer is left.

use super::*;

/// The list shows a part of the channel's past, not its latest messages.
#[derive(Default)]
pub struct Window {
    /// The newest post held when the page after it was asked for: the answer is matched to it.
    pub asked: Option<String>,
    /// Messages of others that arrived meanwhile.
    pub missed: usize,
    /// Pages asked for since the last click because the one before was short.
    auto: usize,
    /// The channel was opened for a message that is still being looked for: its latest messages are loading, and may be shown or replaced.
    /// Until that is known nothing counts as read (`settle_window`).
    pub seeking: bool,
}

/// Most pages one click on "Load newer messages" asks for.
const AUTO_MAX: usize = 20;

/// What the message list holds of the open channel, and how it is laid out.
#[derive(Default)]
pub struct List {
    /// Earlier history may exist (the last page was full).
    pub more: bool,
    /// The `before` post id of the page being fetched (the answer is matched to it, not to whatever is oldest by then).
    pub loading_older: Option<String>,
    /// The first page has been seen.
    pub known: bool,
    /// The list shows the messages around a linked one, not the latest (see `around`).
    pub window: Option<around::Window>,
    /// How many posts to keep in memory for the open channel; grows when the user loads earlier messages.
    pub cap: usize,
    /// Heights of message rows from the last frame, so rows far off screen are skipped instead of laid out.
    pub heights: rowcache::Heights,
    /// Keeps the first visible message in place when rows above it are re-measured.
    pub anchor: rowcache::Anchor,
    /// The channel list ended last frame at its bottom (a cold list then lays out its newest rows first).
    pub at_bottom: bool,
    /// The one post that just arrived at the bottom, for its fade-in (`motion::Fresh`).
    pub fresh: motion::Fresh,
    /// Ids of replies already counted in a root post's `reply_count`.
    pub counted: HashSet<String>,
}

impl App {
    /// Drop the held messages and what was measured of them: the list starts over.
    pub fn forget_history(&mut self) {
        self.posts.clear();
        self.offline.channel = None;
        self.list.heights.clear();
        self.list.anchor.reset();
        self.list.at_bottom = true;
        self.list.more = false;
        self.list.loading_older = None;
        self.list.known = false;
        self.list.cap = MAX_POSTS;
        self.list.window = None;
    }

    /// The list shows a part of the past for certain.
    pub fn in_past(&self) -> bool {
        self.list.window.as_ref().is_some_and(|w| !w.seeking)
    }

    /// Open a channel for a message in it.
    pub fn open_channel_for_message(&mut self, id: String) {
        self.open_channel_at(id, false);
        self.list.window = Some(Window { seeking: true, ..Default::default() });
    }

    /// The message was found among the latest, or is not looked for any more: the latest messages are what is shown, so they are read.
    pub fn settle_window(&mut self) {
        if self.list.window.is_none() || self.in_past() || self.seeking_any() {
            return;
        }
        self.list.window = None;
        if !self.chat_hidden() {
            self.read_shown();
        }
    }

    /// From a window back to the channel's latest messages.
    pub fn show_latest(&mut self) {
        let Some(channel) = self.current.clone().filter(|_| self.in_past()) else { return };
        self.forget_history();
        self.end_window(channel);
    }

    /// The latest messages are shown again: the channel is read, and they are asked for.
    fn end_window(&mut self, channel: String) {
        self.list.window = None;
        if !self.chat_hidden() {
            self.read_shown();
        }
        self.cmd(Cmd::Posts(channel));
    }

    /// The way back to the latest messages, with how many are waiting there.
    pub fn latest_label(&self) -> String {
        let unread = self.current.as_ref().and_then(|c| self.unread.get(c)).map_or(0, |u| u.0);
        match self.list.window.as_ref().map_or(0, |w| (w.missed as i64).max(unread)) {
            0 => "Jump to latest".into(),
            1 => "1 new message: Jump to latest".into(),
            n => format!("{n} new messages: Jump to latest"),
        }
    }

    /// The answer to `Cmd::Around`: `more` when there are messages before `page`.
    pub fn on_around(&mut self, channel: &str, post: &str, result: Result<(Vec<Post>, bool), String>) {
        if self.current.as_deref() != Some(channel) || !self.seeking(post) {
            return;
        }
        let (mut page, more) = match result {
            Ok(r) => r,
            Err(e) => return self.fail(&e),
        };
        apply_delete(&mut page, &self.dels.ids);
        if !page.iter().any(|p| p.id == post) {
            return self.fail("it is not in this channel's history (it may have been deleted)");
        }
        self.list.counted.extend(page.iter().filter(|p| !p.root_id.is_empty()).map(|p| p.id.clone()));
        let held: HashSet<&str> = self.posts.iter().map(|p| p.id.as_str()).collect();
        if page.iter().any(|p| held.contains(p.id.as_str())) {
            // one stretch with what is held
            if page.first().map(|p| p.create_at) < self.posts.first().map(|p| p.create_at) {
                (self.list.more, self.list.loading_older) = (more, None);
            }
            self.list.heights.clear(); // (day dividers and grouping change where the two meet)
        } else {
            self.forget_history();
            self.list.window = Some(Window::default());
            (self.list.more, self.list.known, self.list.at_bottom) = (more, true, false);
            self.unread_state.scroll = false;
        }
        self.add_page(page);
        self.reveal(post.to_string());
    }

    /// Put a page into the held messages. What the user asked for is never trimmed away. A message held already stays as it is: live events keep
    /// it right, and the page may have been read before my last edit or reaction (it comes from the pool). Two things it can have missed are
    /// taken from the page: a newer edit (missed while offline), and the count of a root whose new reply is on the page before its live event.
    fn add_page(&mut self, page: Vec<Post>) {
        self.list.cap = usize::MAX;
        let mut held = reconcile(std::mem::take(&mut self.posts), &page);
        let ids: HashSet<&str> = held.iter().map(|p| p.id.as_str()).collect();
        let grown: HashSet<&str> = page.iter().filter(|p| !p.root_id.is_empty() && !ids.contains(p.id.as_str())).map(|p| p.root_id.as_str()).collect();
        let fresh: HashMap<&str, &Post> = page.iter().map(|p| (p.id.as_str(), p)).collect();
        for h in &mut held {
            let Some(p) = fresh.get(h.id.as_str()) else { continue };
            if grown.contains(p.id.as_str()) {
                h.reply_count = h.reply_count.max(p.reply_count);
            }
            // (not over an edit of mine on its way, nor the text of a burn-on-read message I opened, which a page does not have)
            if p.edit_at > h.edit_at && !self.edit.backup.contains_key(&p.id) && !priority::is_burn(p) {
                apply_edit(std::slice::from_mut(h), p, true);
                self.list.heights.remove(&p.id);
            }
        }
        self.posts = merge_posts(held, page, usize::MAX, self.me.as_ref().map_or("", |m| m.id.as_str()));
    }

    pub fn load_newer(&mut self) {
        if let Some(w) = &mut self.list.window {
            w.auto = 0;
        }
        self.ask_newer();
    }

    fn ask_newer(&mut self) {
        let (Some(channel), Some(after)) = (self.current.clone(), self.posts.last().map(|p| p.id.clone())) else { return };
        let Some(w) = self.list.window.as_mut().filter(|w| w.asked.is_none() && !w.seeking) else { return };
        w.asked = Some(after.clone());
        self.cmd(Cmd::Newer { channel, after });
    }

    pub fn on_newer(&mut self, channel: &str, after: &str, result: Result<Vec<Post>, String>) {
        if self.current.as_deref() != Some(channel) {
            return;
        }
        let Some(w) = self.list.window.as_mut().filter(|w| w.asked.as_deref() == Some(after)) else { return };
        w.asked = None;
        w.auto += 1;
        let more = w.auto < AUTO_MAX;
        let mut page = match result {
            Ok(p) => p,
            Err(e) => {
                self.status = format!("Could not load newer messages: {e}");
                return;
            }
        };
        let short = page.len() < PAGE;
        apply_delete(&mut page, &self.dels.ids);
        self.list.counted.extend(page.iter().filter(|p| !p.root_id.is_empty()).map(|p| p.id.clone()));
        self.list.heights.remove(after);
        self.add_page(page);
        if self.posts.last().is_none_or(|p| p.id == after) {
            // Nothing newer: the channel's end, but for what arrives right now. Messages are added live again, and the latest page fills
            // what came between.
            self.end_window(channel.to_string());
        } else if short && more && self.posts.len() < HISTORY_MAX {
            self.ask_newer(); // probably the end, but an old server also shortens a page by the burn-on-read messages it hides
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permalink::Link;

    fn app() -> (App, String, std::sync::mpsc::Receiver<Cmd>) {
        let mut app = demo::app(&egui::Context::default(), "main");
        app.ctx.clone().run_ui(egui::RawInput::default(), |ui| app.main_ui(ui)).textures_delta.clear();
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        let ch = app.current.clone().unwrap();
        (app.posts, app.list.known, app.list.more) = (posts(&ch, 900..960), true, true);
        (app, ch, sent)
    }

    fn posts(channel: &str, ids: std::ops::Range<i64>) -> Vec<Post> {
        ids.map(|i| serde_json::from_value(serde_json::json!({"id": format!("p{i}"), "user_id": "someone", "channel_id": channel, "message": "hi", "create_at": i})).unwrap()).collect()
    }

    fn ids(app: &App) -> (String, String, usize) {
        (app.posts[0].id.clone(), app.posts.last().unwrap().id.clone(), app.posts.len())
    }

    /// Follow a link to `p{n}` up to the question for the messages around it.
    fn seek(app: &mut App, ch: &str, n: i64) -> String {
        let p = posts(ch, n..n + 1).remove(0);
        app.open_link(Link::Post(p.id.clone()));
        app.on_resolved(p.id.clone(), Ok(p.clone()));
        app.jump_tick();
        p.id
    }

    #[test]
    fn a_far_message_opens_a_window_that_grows_until_it_meets_the_latest() {
        let (mut app, ch, sent) = app();
        let id = seek(&mut app, &ch, 100);
        let asked: Vec<Cmd> = sent.try_iter().filter(|c| matches!(c, Cmd::Around { .. } | Cmd::Older { .. })).collect();
        assert!(matches!(&asked[..], [Cmd::Around { post, .. }] if *post == id), "one request, no paging");
        app.on_around(&ch, &id, Ok((posts(&ch, 40..160), true)));
        assert!(app.list.window.is_some() && app.list.more && ids(&app) == ("p40".into(), "p159".into(), 120));
        assert_eq!(app.jump.as_ref().and_then(|j| j.scroll(app.now)), Some(id.as_str()));

        // what arrives now, and a refetch of the latest page, would leave a hole
        app.on_posted(posts(&ch, 960..961).remove(0), Some("O".into()));
        app.on_posts(posts(&ch, 901..961));
        assert_eq!(app.posts.len(), 120);

        app.load_newer();
        app.load_newer(); // one at a time
        assert_eq!(sent.try_iter().filter(|c| matches!(c, Cmd::Newer { after, .. } if after == "p159")).count(), 1);
        app.on_newer(&ch, "p158", Ok(vec![])); // not the answer to it
        app.on_newer(&ch, "p159", Ok(posts(&ch, 160..160 + PAGE as i64)));
        assert!(app.list.window.is_some() && app.posts.len() == 120 + PAGE);
        app.load_newer();
        app.on_newer(&ch, "p219", Ok(posts(&ch, 220..250)));
        assert!(app.list.window.is_some() && sent.try_iter().any(|c| matches!(c, Cmd::Newer { after, .. } if after == "p249")), "a short page may not be the end");
        app.on_newer(&ch, "p249", Ok(vec![]));
        assert!(app.list.window.is_none());
        assert!(matches!(&sent.try_iter().collect::<Vec<_>>()[..], [Cmd::Read(_), Cmd::Posts(_)]), "read, and the latest page is asked for");
        // one arrives before that page: no hole
        app.on_posted(posts(&ch, 254..255).remove(0), Some("O".into()));
        app.on_posts(posts(&ch, 195..255));
        assert_eq!(ids(&app), ("p40".into(), "p254".into(), 215));
    }

    #[test]
    fn a_page_shortened_by_hidden_messages_leaves_no_hole() {
        let (mut app, ch, _sent) = app();
        let id = seek(&mut app, &ch, 100);
        app.on_around(&ch, &id, Ok((posts(&ch, 40..160), true)));
        app.load_newer();
        app.on_newer(&ch, "p159", Ok(posts(&ch, 160..200))); // not the end: 200..960 exist
        app.on_posted(posts(&ch, 960..961).remove(0), Some("O".into()));
        assert_eq!(ids(&app), ("p40".into(), "p199".into(), 160), "still a window");
        app.on_newer(&ch, "p199", Ok(posts(&ch, 200..260)));
        assert_eq!(ids(&app).1, "p259");
    }

    #[test]
    fn what_arrives_beside_a_window_is_unread_and_notified_until_the_latest_is_shown() {
        for how in ["button", "end"] {
            let (mut app, ch, sent) = app();
            (app.alerts, app.window_focused) = (true, true);
            app.unread.remove(&ch);
            let id = seek(&mut app, &ch, 100);
            app.on_around(&ch, &id, Ok((posts(&ch, 40..160), true)));
            let reads = || sent.try_iter().filter(|c| matches!(c, Cmd::Read(_))).count();
            reads();
            let mut p = posts(&ch, 960..961).remove(0);
            p.names = vec![app.my_id().into()];
            app.on_posted(p, Some("O".into()));
            let mut notice = posts(&ch, 961..962).remove(0);
            notice.kind = "system_header_change".into();
            app.on_posted(notice, Some("O".into()));
            app.auto_read(&ch); // a reconnect
            app.read_shown(); // back from the tray
            assert_eq!((reads(), app.unread.get(&ch).copied()), (0, Some((1, 1))));
            assert!(app.last_notified.contains_key(&ch));
            assert_eq!(app.latest_label(), "1 new message: Jump to latest");
            let mut other = posts(&ch, 962..963).remove(0);
            other.user_id = app.my_id().to_string();
            app.on_posted(other, Some("O".into()));
            assert!(app.list.window.is_some() && reads() == 0, "sent from another device");
            if how == "button" {
                app.show_latest();
            } else {
                app.load_newer();
                app.on_newer(&ch, "p159", Ok(vec![]));
            }
            assert_eq!((reads(), app.unread.get(&ch)), (1, None), "{how}");
            app.on_posted(posts(&ch, 963..964).remove(0), Some("O".into()));
            assert_eq!(reads(), 1, "on screen again");
        }
    }

    #[test]
    fn a_message_i_sent_leads_back_also_when_its_live_event_comes_first() {
        let (mut app, ch, _sent) = app();
        let id = seek(&mut app, &ch, 100);
        app.on_around(&ch, &id, Ok((posts(&ch, 40..160), true)));
        app.send.unsent.push(crate::outbox::Unsent { channel: ch.clone(), root: String::new(), msg: "hi".into(), files: vec![], opts: Default::default(), pending_id: "mine:1".into(), send_id: 1, error: None });
        let mut p = posts(&ch, 960..961).remove(0);
        (p.user_id, p.pending_post_id) = (app.my_id().to_string(), "mine:1".into());
        app.on_posted(p, Some("O".into()));
        assert!(app.list.window.is_none());
    }

    #[test]
    fn the_servers_counts_and_esc_leave_a_window_unread() {
        let (mut app, ch, sent) = app();
        let id = seek(&mut app, &ch, 100);
        app.on_around(&ch, &id, Ok((posts(&ch, 40..160), true)));
        sent.try_iter().count();
        app.channels.iter_mut().find(|c| c.id == ch).unwrap().total_msg_count = 10;
        app.on_members(vec![serde_json::from_value(serde_json::json!({"channel_id": ch, "msg_count": 7, "mention_count": 1})).unwrap()], std::time::Instant::now());
        assert_eq!(app.unread.get(&ch).map(|u| u.0), Some(3));
        app.mark_current_read(); // Esc
        assert!(app.unread.contains_key(&ch) && !sent.try_iter().any(|c| matches!(c, Cmd::Read(_))));
    }

    #[test]
    fn a_channel_opened_for_a_message_is_read_when_its_latest_are_shown() {
        for (n, wait) in [(100, true), (930, false), (1, false)] {
            let (mut app, _, sent) = app();
            let ch = app.channels.iter().find(|c| c.kind == "O" && Some(&c.id) != app.current.as_ref()).unwrap().id.clone();
            app.unread.insert(ch.clone(), (7, 0));
            app.posts.clear(); // (the same ids, in the other channel)
            let id = seek(&mut app, &ch, n);
            app.on_posted(posts(&ch, 959..960).remove(0), Some("O".into())); // while it is looked for: listed, not read
            app.on_posts(posts(&ch, 900..959));
            let reads = || sent.try_iter().filter(|c| matches!(c, Cmd::Read(_))).count();
            assert_eq!((reads(), app.unread.contains_key(&ch), app.posts.len()), (0, true, 60));
            app.jump_tick();
            match n {
                100 => app.on_around(&ch, &id, Ok((posts(&ch, 40..160), true))),
                1 => app.on_around(&ch, &id, Err("gone".into())),
                _ => {}
            }
            app.jump_tick();
            assert_eq!((app.in_past(), app.list.window.is_some(), reads(), app.unread.contains_key(&ch)), (wait, wait, usize::from(!wait), wait), "{n}");
            if wait {
                app.show_latest();
                assert_eq!((reads(), app.unread.contains_key(&ch)), (1, false));
            }
        }
    }

    #[test]
    fn one_click_asks_for_a_limited_number_of_short_pages() {
        let (mut app, ch, sent) = app();
        let id = seek(&mut app, &ch, 100);
        app.on_around(&ch, &id, Ok((posts(&ch, 40..160), true)));
        for _ in 0..2 {
            sent.try_iter().count();
            app.load_newer();
            let mut asked = 0;
            while let Some(after) = sent.try_iter().find_map(|c| if let Cmd::Newer { after, .. } = c { Some(after) } else { None }) {
                asked += 1;
                let next = after[1..].parse::<i64>().unwrap() + 1;
                app.on_newer(&ch, &after, Ok(posts(&ch, next..next + 1)));
            }
            assert_eq!((asked, app.in_past()), (AUTO_MAX, true));
        }
    }

    #[test]
    fn a_click_on_the_notification_leads_to_the_latest() {
        let (mut app, ch, _sent) = app();
        let id = seek(&mut app, &ch, 100);
        app.on_around(&ch, &id, Ok((posts(&ch, 40..160), true)));
        app.on_open_channel(app.my_id().to_string(), ch, String::new());
        assert!(app.list.window.is_none());
    }

    #[test]
    fn a_message_deleted_inside_a_window_goes_and_does_not_come_back() {
        let (mut app, ch, _sent) = app();
        let id = seek(&mut app, &ch, 100);
        app.on_around(&ch, &id, Ok((posts(&ch, 40..160), true)));
        app.load_newer();
        app.drop_post("p159".into(), String::new()); // the one the page was asked after
        app.drop_post("p160".into(), String::new()); // one in the page on its way
        app.on_newer(&ch, "p159", Ok(posts(&ch, 160..220)));
        assert!(app.list.window.is_some());
        assert_eq!(ids(&app), ("p40".into(), "p219".into(), 178));
    }

    #[test]
    fn a_window_that_touches_the_held_messages_joins_them() {
        let (mut app, ch, _sent) = app();
        let id = seek(&mut app, &ch, 870);
        app.posts[0].message = "edited while the page was on its way".into();
        app.on_around(&ch, &id, Ok((posts(&ch, 810..930), false)));
        assert!(app.posts[90].id == "p900" && app.posts[90].message.starts_with("edited"));
        assert!(app.list.window.is_none() && !app.list.more);
        assert_eq!(ids(&app), ("p810".into(), "p959".into(), 150));
    }

    #[test]
    fn my_own_message_and_the_button_lead_back_to_the_latest() {
        for own in [true, false] {
            let (mut app, ch, sent) = app();
            let id = seek(&mut app, &ch, 100);
            app.on_around(&ch, &id, Ok((posts(&ch, 40..160), true)));
            if own {
                let mut mine = posts(&ch, 960..961).remove(0);
                mine.user_id = app.my_id().to_string();
                app.on_posted(mine, None);
            } else {
                app.show_latest();
            }
            assert!(app.list.window.is_none() && !app.list.known && sent.try_iter().any(|c| matches!(c, Cmd::Posts(_))));
            app.on_posts(posts(&ch, 901..961));
            assert_eq!(ids(&app), ("p901".into(), "p960".into(), 60));
        }
    }

    #[test]
    fn a_message_that_is_gone_or_refused_leaves_the_list_as_it_was() {
        for (answer, says) in [(Ok((vec![], false)), "may have been deleted"), (Err("403".to_string()), "403")] {
            let (mut app, ch, _sent) = app();
            let id = seek(&mut app, &ch, 100);
            app.on_around(&ch, &id, answer);
            assert!(app.list.window.is_none() && app.jump.is_none() && app.posts.len() == 60 && app.status.contains(says), "{}", app.status);
            app.on_around(&ch, &id, Ok((posts(&ch, 40..160), true)));
            assert_eq!(app.posts.len(), 60, "nobody waits for it any more");
        }
    }

    #[test]
    fn the_window_says_how_to_go_on_and_does_not_stick_to_its_end() {
        let (mut app, ch, _sent) = app();
        let id = seek(&mut app, &ch, 100);
        app.on_around(&ch, &id, Ok((posts(&ch, 40..160), true)));
        app.now += 60.0; // the jump is over
        app.jump_tick();
        let ctx = app.ctx.clone();
        for _ in 0..4 {
            ctx.run_ui(egui::RawInput::default(), |ui| app.main_ui(ui)).textures_delta.clear();
        }
        assert!(app.list.window.is_some() && !app.list.at_bottom);
    }

    #[test]
    fn a_page_that_overlaps_brings_a_missed_edit_and_a_new_replys_count() {
        for mine in [false, true] {
            let (mut app, ch, _sent) = app();
            let id = seek(&mut app, &ch, 890);
            app.posts[59].reply_count = 1; // p959
            app.posts[5].reply_count = 1;
            app.posts[6].edit_at = 9;
            if mine {
                app.edit.backup.insert("p907".into(), Default::default());
            }
            let mut page = posts(&ch, 880..961);
            let at = |n: usize| n - 880;
            (page[at(905)].reply_count, page[at(959)].reply_count) = (4, 2); // the first without its replies (collapsed): live events count them
            (page[at(906)].message, page[at(906)].edit_at) = ("older".into(), 8);
            (page[at(907)].message, page[at(907)].edit_at) = ("edited".into(), 9);
            page[at(960)].root_id = "p959".into();
            app.posts[9].message = "opened".into();
            (page[at(909)].kind, page[at(909)].edit_at) = ("burn_on_read".into(), 9);
            let late = page[at(960)].clone();
            app.on_around(&ch, &id, Ok((page, true)));
            app.on_posted(late, Some("O".into()));
            let held = |n: &str| app.posts.iter().find(|p| p.id == n).unwrap();
            assert_eq!((held("p959").reply_count, held("p905").reply_count), (2, 1));
            assert_eq!(held("p909").message, "opened");
            assert_eq!((held("p906").message.as_str(), held("p907").message.as_str()), ("hi", if mine { "hi" } else { "edited" }));
        }
    }

    #[test]
    fn no_page_brings_back_the_replies_of_a_deleted_root() {
        for how in ["around", "newer", "older", "posts", "thread"] {
            let (mut app, ch, _sent) = app();
            app.drop_post("root".into(), String::new());
            let with_reply = |ids: std::ops::Range<i64>| {
                let mut page = posts(&ch, ids);
                page[1].root_id = "root".into();
                page
            };
            let reply = match how {
                "around" | "newer" => {
                    let id = seek(&mut app, &ch, 100);
                    app.on_around(&ch, &id, Ok((if how == "around" { with_reply(40..160) } else { posts(&ch, 40..160) }, true)));
                    app.load_newer();
                    app.on_newer(&ch, "p159", Ok(with_reply(160..220)));
                    if how == "around" { "p41" } else { "p161" }
                }
                "older" => {
                    app.on_older(with_reply(840..900));
                    "p841"
                }
                "posts" => {
                    app.on_posts(with_reply(901..961));
                    "p902"
                }
                _ => {
                    app.open_thread("p900".into());
                    let cap = app.thread.as_ref().unwrap().cap;
                    app.on_thread_posts("p900".into(), cap, crate::api::ThreadFetch { posts: with_reply(900..903), ..Default::default() });
                    assert_eq!(app.thread.as_ref().unwrap().posts.len(), 2);
                    continue;
                }
            };
            assert!(app.posts.len() > 60 - 1 && !app.posts.iter().any(|p| p.id == reply), "{how}");
        }
    }

    #[test]
    fn answers_nobody_waits_for_change_nothing() {
        let (mut app, ch, _sent) = app();
        let id = seek(&mut app, &ch, 100);
        app.on_around(&ch, "p500", Ok((posts(&ch, 480..520), true))); // of a jump before this one
        app.on_around("elsewhere", &id, Ok((posts("elsewhere", 40..160), true)));
        assert!(app.list.window.is_none() && ids(&app).2 == 60 && app.seeking(&id));
        // the message was deleted while the page was on its way
        app.dels.ids.insert("p101".into());
        app.on_around(&ch, &id, Ok((posts(&ch, 40..160), true)));
        assert!(ids(&app).2 == 119 && !app.posts.iter().any(|p| p.id == "p101"));
        app.on_newer(&ch, "p159", Ok(posts(&ch, 160..220))); // nothing was asked for
        app.load_newer();
        app.on_newer(&ch, "p100", Ok(posts(&ch, 160..220)));
        app.on_newer("elsewhere", "p159", Ok(posts("elsewhere", 160..220)));
        assert_eq!(ids(&app).2, 119);
        app.on_newer(&ch, "p159", Ok(posts(&ch, 160..220)));
        assert_eq!(ids(&app).2, 179);
    }
}
