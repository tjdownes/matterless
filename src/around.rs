// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The messages around a linked one (bead mtl-07j). A message far back is not reached by paging: the server is asked for the page before it
//! and the page after it. When those do not touch what the list holds they replace it, and the list is a window on the past (`App::window`):
//! messages that arrive are not added to it, "Load newer messages" extends it, and it ends where the channel's latest page begins.

use super::*;

/// The list shows a part of the channel's past, not its latest messages.
#[derive(Default)]
pub struct Window {
    /// The newest post held when the page after it was asked for: the answer is matched to it.
    pub asked: Option<String>,
}

impl App {
    /// Drop the held messages and what was measured of them: the list starts over.
    pub fn forget_history(&mut self) {
        self.posts.clear();
        self.row_heights.clear();
        self.anchor.reset();
        self.list_at_bottom = true;
        self.more_history = false;
        self.loading_older = None;
        self.history_known = false;
        self.post_cap = MAX_POSTS;
        self.window = None;
    }

    /// From a window back to the channel's latest messages.
    pub fn show_latest(&mut self) {
        let Some(channel) = self.current.clone().filter(|_| self.window.is_some()) else { return };
        self.forget_history();
        self.cmd(Cmd::Posts(channel));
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
        page.retain(|p| !self.deleted.contains(&p.id));
        if !page.iter().any(|p| p.id == post) {
            return self.fail("it is not in this channel's history (it may have been deleted)");
        }
        self.counted_replies.extend(page.iter().filter(|p| !p.root_id.is_empty()).map(|p| p.id.clone()));
        let held: HashSet<&str> = self.posts.iter().map(|p| p.id.as_str()).collect();
        if page.iter().any(|p| held.contains(p.id.as_str())) {
            // one stretch with what is held
            if page.first().map(|p| p.create_at) < self.posts.first().map(|p| p.create_at) {
                (self.more_history, self.loading_older) = (more, None);
            }
            self.row_heights.clear(); // (day dividers and grouping change where the two meet)
        } else {
            self.forget_history();
            self.window = Some(Window::default());
            (self.more_history, self.history_known, self.list_at_bottom) = (more, true, false);
            self.unread_state.scroll = false;
        }
        self.add_page(page);
        self.reveal(post.to_string());
    }

    /// Put a page into the held messages. What the user asked for is never trimmed away.
    fn add_page(&mut self, page: Vec<Post>) {
        self.post_cap = usize::MAX;
        let held = reconcile(std::mem::take(&mut self.posts), &page);
        self.posts = merge_posts(page, held, usize::MAX, self.me.as_ref().map_or("", |m| m.id.as_str()));
    }

    pub fn load_newer(&mut self) {
        let (Some(channel), Some(after)) = (self.current.clone(), self.posts.last().map(|p| p.id.clone())) else { return };
        let Some(w) = self.window.as_mut().filter(|w| w.asked.is_none()) else { return };
        w.asked = Some(after.clone());
        self.cmd(Cmd::Newer { channel, after });
    }

    pub fn on_newer(&mut self, channel: &str, after: &str, result: Result<Vec<Post>, String>) {
        if self.current.as_deref() != Some(channel) {
            return;
        }
        let Some(w) = self.window.as_mut().filter(|w| w.asked.as_deref() == Some(after)) else { return };
        w.asked = None;
        let mut page = match result {
            Ok(p) => p,
            Err(e) => {
                self.status = format!("Could not load newer messages: {e}");
                return;
            }
        };
        let last = page.len() < PAGE;
        page.retain(|p| !self.deleted.contains(&p.id));
        self.counted_replies.extend(page.iter().filter(|p| !p.root_id.is_empty()).map(|p| p.id.clone()));
        self.row_heights.remove(after);
        self.add_page(page);
        if last {
            // The channel's end, but for what arrives right now: messages are added live again, and the latest page fills what came between.
            // shortcut: an old server can shorten a page by burn-on-read messages it hides; that page then does not touch the end, and
            // `on_posts` starts over from the latest.
            self.window = None;
            self.cmd(Cmd::Posts(channel.to_string()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permalink::Link;

    fn app() -> (App, String, std::sync::mpsc::Receiver<Cmd>) {
        let mut app = App::new(egui::Context::default(), Default::default(), Some(demo::Run::for_scene("main")));
        app.ctx.clone().run_ui(egui::RawInput::default(), |ui| app.main_ui(ui)).textures_delta.clear();
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        let ch = app.current.clone().unwrap();
        (app.posts, app.history_known, app.more_history) = (posts(&ch, 900..960), true, true);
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
        assert!(app.window.is_some() && app.more_history && ids(&app) == ("p40".into(), "p159".into(), 120));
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
        assert!(app.window.is_some() && app.posts.len() == 120 + PAGE);
        app.load_newer();
        let last = app.posts.last().unwrap().id.clone();
        app.on_newer(&ch, &last, Ok(posts(&ch, 220..250)));
        assert!(app.window.is_none() && sent.try_iter().any(|c| matches!(c, Cmd::Posts(_))), "a short page is the end: the latest page is read");
        app.on_posts(posts(&ch, 195..255));
        assert_eq!(ids(&app), ("p40".into(), "p254".into(), 215));
    }

    #[test]
    fn a_window_that_touches_the_held_messages_joins_them() {
        let (mut app, ch, _sent) = app();
        let id = seek(&mut app, &ch, 870);
        app.on_around(&ch, &id, Ok((posts(&ch, 810..930), false)));
        assert!(app.window.is_none() && !app.more_history);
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
            assert!(app.window.is_none() && !app.history_known && sent.try_iter().any(|c| matches!(c, Cmd::Posts(_))));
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
            assert!(app.window.is_none() && app.jump.is_none() && app.posts.len() == 60 && app.status.contains(says), "{}", app.status);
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
        assert!(app.window.is_some() && !app.list_at_bottom);
    }
}
