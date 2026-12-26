// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Optimistic send: a message is shown as pending at once and keeps its text and files here until the server has it. A failed one offers
//! Retry (same `pending_post_id`; `Client::send` first looks whether an earlier try arrived) and Delete. Pending rows are never part of `App::posts`.

use super::*;

/// A message the server has not confirmed yet.
pub struct Unsent {
    pub channel: String,
    pub root: String,
    pub msg: String,
    pub files: Vec<Att>,
    pub opts: priority::SendOpts,
    pub pending_id: String,
    /// The number of the newest try.
    pub send_id: u64,
    /// `None` while on its way.
    pub error: Option<String>,
}

/// What a click on a failed row asked for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    Retry(u64),
    Delete(u64),
}

/// The rows below the messages: the text as typed (not as Markdown), the files' names, and the state.
pub fn rows<'a>(ui: &mut egui::Ui, list: impl Iterator<Item = &'a Unsent>, act: &mut Option<Act>) {
    for u in list {
        ui.push_id(&u.pending_id, |ui| {
            let reply = if u.root.is_empty() { "" } else { ", reply in a thread" };
            let state = if u.error.is_some() { "Not sent" } else { "Sending…" };
            ui.label(RichText::new(format!("You: {state}{reply}")).size(11.5).color(if u.error.is_some() { pal().error } else { pal().faint }));
            if u.opts.prio.is_set() {
                ui.label(RichText::new(u.opts.prio.chip_text()).size(11.0).color(u.opts.prio.level.color()));
            }
            if u.opts.burn {
                ui.label(RichText::new("BURN ON READ").size(11.0).color(pal().error));
            }
            if !u.msg.is_empty() {
                ui.add(egui::Label::new(RichText::new(&u.msg).color(pal().muted)).wrap());
            }
            for f in &u.files {
                ui.add(egui::Label::new(RichText::new(&f.name).size(12.0).color(pal().faint)).truncate());
            }
            if let Some(e) = &u.error {
                ui.add(egui::Label::new(RichText::new(format!("{e}. If the message shows above, it did arrive: use Delete.")).size(11.5).color(pal().error)).wrap());
                ui.horizontal(|ui| {
                    if kit::secondary(ui, "Retry", true) {
                        *act = Some(Act::Retry(u.send_id));
                    }
                    if kit::danger(ui, "Delete", true) {
                        *act = Some(Act::Delete(u.send_id));
                    }
                });
            }
            ui.add_space(10.0);
        });
    }
}

/// Why what is in a box cannot be sent now.
pub(crate) fn refusal(sched: &crate::scheduled::State, cmds: &crate::commands::State, channel: &str, root: &str, text: &str, files: &[Att]) -> Option<&'static str> {
    if sched.holds(channel, root) {
        return Some(crate::scheduled::BUSY); // or it would be sent now and again later
    }
    match attach::gate(files) {
        _ if files.is_empty() => None,
        attach::Gate::Uploading => Some(attach::STILL),
        attach::Gate::Failed => Some(attach::FAILED_FILE),
        attach::Gate::Ready => cmds.is_command(text).then_some("A command cannot carry files. Remove the attachments first."),
    }
}

impl App {
    /// Send what was in the channel's box, or (with a `root`) in the reply box: as a command if it is one, else as a post.
    pub(crate) fn send_post(&mut self, channel: String, root: String, msg: String, files: Vec<Att>, opts: priority::SendOpts) {
        self.draft_sent(&channel, &root, &msg);
        self.status.clear();
        self.forget_undo(usize::from(!root.is_empty()));
        if !opts.burn {
            self.recall.push(&typing_scope(&channel, &root), &msg); // never a burn-on-read text
        }
        if !files.is_empty() || !self.try_command(&channel, &root, &msg) {
            self.post_message(channel, root, msg, files, opts);
        }
    }

    /// Show the message as pending and hand it to the worker.
    pub(crate) fn post_message(&mut self, channel: String, root: String, msg: String, files: Vec<Att>, opts: priority::SendOpts) {
        let pending_id = format!("{}:{}:{}", self.my_id(), jiff::Timestamp::now().as_millisecond(), self.send.next_id);
        if opts.burn {
            self.dsync.burned_here.insert(pending_id.clone());
        }
        self.send.unsent.push(Unsent { channel, root, msg, files, opts, pending_id, send_id: 0, error: None });
        self.dispatch(self.send.unsent.len() - 1);
        // the sender sees the pending row, also from further up
        let u = &self.send.unsent[self.send.unsent.len() - 1];
        if u.root.is_empty() {
            self.unread_state.jump |= self.current.as_ref() == Some(&u.channel);
        } else {
            self.panel.jump |= self.thread.as_ref().is_some_and(|t| t.root == u.root);
        }
        self.ctx.request_repaint();
    }

    /// A message of this channel failed to send: its sidebar row is marked like one with a draft.
    pub(crate) fn has_failed(&self, channel: &str) -> bool {
        self.send.unsent.iter().any(|u| u.channel == channel && u.error.is_some())
    }

    fn dispatch(&mut self, i: usize) {
        self.send.next_id += 1;
        let send_id = self.send.next_id;
        let u = &mut self.send.unsent[i];
        (u.send_id, u.error) = (send_id, None);
        if u.opts.is_set() {
            self.send.in_flight.insert(send_id, u.opts.clone());
        }
        let cmd = Cmd::Send { channel: u.channel.clone(), root: u.root.clone(), msg: u.msg.clone(), files: u.files.clone(), opts: u.opts.clone(), pending_id: u.pending_id.clone(), send_id };
        self.cmd(cmd);
    }

    /// The app is closing or the session is ending: what is still on its way counts as unsent, so its text is saved with the drafts.
    pub(crate) fn give_up_pending(&mut self) {
        for u in &mut self.send.unsent {
            u.error.get_or_insert_default();
        }
    }

    pub(crate) fn apply_unsent(&mut self, act: Act) {
        let (Act::Retry(id) | Act::Delete(id)) = act;
        // only a failed one: a second click that lands after a Retry does nothing
        let Some(i) = self.send.unsent.iter().position(|u| u.send_id == id && u.error.is_some()) else { return };
        match act {
            Act::Retry(_) => self.dispatch(i),
            Act::Delete(_) => drop(self.send.unsent.remove(i)),
        }
    }

    /// The server has this post (the answer to the send, or the live event, whichever is first): its pending row goes (`true`: there was one).
    pub(crate) fn delivered(&mut self, p: &Post) -> bool {
        if p.pending_post_id.is_empty() || p.user_id != self.my_id() {
            return false;
        }
        let Some(i) = self.send.unsent.iter().position(|u| u.pending_id == p.pending_post_id) else { return false };
        let u = self.send.unsent.remove(i);
        // A missing burn-on-read is certain, and a failed send gets no answer any more. A missing priority waits for the answer: the
        // server reads it for the event from a database copy that can be behind.
        if u.error.is_some() || (u.opts.burn && !priority::is_burn(p)) {
            self.send.in_flight.remove(&u.send_id);
            self.warn_unapplied(&u.opts, p);
        } else if let Some(warn) = priority::unapplied(&u.opts, p) {
            self.send.echo_warn.insert(u.send_id, warn);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut app = demo::app(&egui::Context::default(), "main");
        app.me = Some(demo::me());
        *app.channels = demo::channels();
        (app.logged_in, app.login.stay, app.server) = (true, true, "https://x.test".into());
        app.current = Some("c-engineering".into());
        app
    }

    fn echo(app: &App, id: &str) -> Post {
        serde_json::from_value(serde_json::json!({"id": id, "user_id": app.my_id(), "channel_id": "c-engineering", "message": "hi", "pending_post_id": app.send.unsent[0].pending_id})).unwrap()
    }

    fn fail(app: &mut App, send_id: u64) {
        app.events.send(Evt::SendFailed { channel: "c-engineering".into(), root: String::new(), msg: "hi".into(), error: "timeout".into(), send_id });
        app.drain();
    }

    #[test]
    fn both_boxes_send_the_same_way() {
        let (tx, rx) = std::sync::mpsc::channel();
        for root in ["", "root1"] {
            let mut app = app();
            (app.tx, app.teams) = (tx.clone(), demo::teams());
            let file = |up| Att { up, ..attach::on_server("f1", "a.txt", 1, "c-engineering") };
            let why = |app: &App, text: &str, files: &[Att]| refusal(&app.sched, &app.cmdst, "c-engineering", root, text, files);
            assert_eq!((why(&app, "hi", &[]), why(&app, "/away", &[])), (None, None));
            assert_eq!(why(&app, "hi", &[file(attach::Up::Done("f1".into()))]), None);
            assert!(why(&app, "/away", &[file(attach::Up::Done("f1".into()))]).unwrap().contains("cannot carry files"));
            assert_eq!(why(&app, "hi", &[file(attach::Up::Failed("no".into()))]), Some(attach::FAILED_FILE));
            app.sched.busy = Some(("c-engineering".into(), root.into()));
            assert_eq!(why(&app, "hi", &[]), Some(crate::scheduled::BUSY));
            for (text, posts) in [("hi", 1), ("/away", 0)] {
                rx.try_iter().for_each(drop);
                app.send.unsent.clear();
                app.send_post("c-engineering".into(), root.into(), text.into(), vec![], Default::default());
                let commands = rx.try_iter().filter(|c| matches!(c, Cmd::Command { root: r, .. } if r == root)).count();
                assert_eq!((app.send.unsent.len(), commands), (posts, 1 - posts), "{text}");
                assert_eq!(app.recall.newest(&typing_scope("c-engineering", root)), Some(text));
            }
            app.send_post("c-engineering".into(), root.into(), "secret".into(), vec![], priority::SendOpts { burn: true, ..Default::default() });
            assert_eq!(app.recall.newest(&typing_scope("c-engineering", root)), Some("/away"));
        }
    }

    #[test]
    fn a_failed_send_keeps_its_text_and_settings_and_retries_under_the_same_pending_id() {
        let mut app = app();
        let urgent = priority::SendOpts { channel: "c-engineering".into(), prio: priority::Prio { level: priority::Level::Urgent, ..Default::default() }, ..Default::default() };
        app.post_message("c-engineering".into(), String::new(), "hi".into(), vec![], urgent.clone());
        let (first, pending) = (app.send.unsent[0].send_id, app.send.unsent[0].pending_id.clone());
        app.apply_unsent(Act::Delete(first));
        assert_eq!(app.send.unsent.len(), 1, "a send still on its way cannot be deleted");
        app.draft = "next".into();
        fail(&mut app, first);
        assert_eq!((app.draft.as_str(), app.send.unsent[0].error.as_deref()), ("next", Some("timeout")));
        app.sync_drafts();
        assert_eq!(app.drafts.store.items[0].text, "hi\nnext", "a failed text survives a restart");
        app.apply_unsent(Act::Retry(first));
        let u = &app.send.unsent[0];
        assert!(u.error.is_none() && u.send_id != first && u.pending_id == pending && u.opts == urgent);
        fail(&mut app, first); // a stale answer
        assert!(app.send.unsent[0].error.is_none());
        let id = app.send.unsent[0].send_id;
        fail(&mut app, id);
        app.apply_unsent(Act::Delete(id));
        app.sync_drafts();
        assert!(app.send.unsent.is_empty() && app.drafts.store.items[0].text == "next");
        // closing with a send still on its way keeps its text too
        app.post_message("c-engineering".into(), String::new(), "late".into(), vec![], Default::default());
        app.give_up_pending();
        app.sync_drafts();
        assert_eq!(app.drafts.store.items[0].text, "late\nnext");
    }

    #[test]
    fn the_live_echo_or_the_answer_removes_the_pending_row_once_and_a_late_failure_is_ignored() {
        let mut app = app();
        app.post_message("c-engineering".into(), String::new(), "hi".into(), vec![], Default::default());
        let (p, id) = (echo(&app, "p1"), app.send.unsent[0].send_id);
        app.events.send(Evt::PostedLive(p.clone(), "O".into()));
        app.drain();
        assert!(app.send.unsent.is_empty());
        fail(&mut app, id);
        assert!(app.send.unsent.is_empty() && app.draft.is_empty(), "the request timed out but the message arrived");
        app.events.send(Evt::Posted(p, id));
        app.drain();
        assert_eq!(app.posts.iter().filter(|x| x.id == "p1").count(), 1);
        // an answer without a pending id still removes its row
        app.post_message("c-engineering".into(), String::new(), "hi".into(), vec![], Default::default());
        let id = app.send.unsent[0].send_id;
        let mut p = echo(&app, "p2");
        p.pending_post_id.clear();
        app.events.send(Evt::Posted(p, id));
        app.drain();
        assert!(app.send.unsent.is_empty());
    }

    #[test]
    fn a_lost_burn_or_priority_is_told_whichever_of_echo_and_answer_comes_first() {
        let mut app = app();
        let urgent = priority::SendOpts { channel: "c-engineering".into(), prio: priority::Prio { level: priority::Level::Urgent, ..Default::default() }, ..Default::default() };
        let burn = priority::SendOpts { channel: "c-engineering".into(), burn: true, ..Default::default() };
        // `first`: "echo" before the failure, or "fail" before the echo
        let mut run = |opts: &priority::SendOpts, first: &str| {
            app.status.clear();
            app.burn.unburned = None;
            app.post_message("c-engineering".into(), String::new(), "hi".into(), vec![], opts.clone());
            let (p, id) = (echo(&app, first), app.send.unsent[0].send_id);
            if first == "fail" {
                fail(&mut app, id);
            }
            app.events.send(Evt::PostedLive(p, "O".into()));
            app.drain();
            let early = std::mem::take(&mut app.status);
            fail(&mut app, id);
            assert!(app.send.unsent.is_empty() && app.send.in_flight.is_empty() && app.send.echo_warn.is_empty());
            (early, app.status.clone(), app.burn.unburned.is_some())
        };
        assert!(matches!(run(&urgent, "echo"), (e, l, false) if e.is_empty() && l.contains("urgent")));
        assert!(matches!(run(&urgent, "fail"), (e, l, false) if e.contains("urgent") && l.is_empty()));
        assert!(matches!(run(&burn, "echo"), (e, l, true) if e.contains("burn-on-read") && l.is_empty()));
        assert!(matches!(run(&Default::default(), "echo"), (e, l, false) if e.is_empty() && l.is_empty()));
        // the answer has the priority the event lacked: nothing to say
        app.post_message("c-engineering".into(), String::new(), "hi".into(), vec![], urgent);
        let (mut p, id) = (echo(&app, "p9"), app.send.unsent[0].send_id);
        app.events.send(Evt::PostedLive(p.clone(), "O".into()));
        p.metadata.priority = Some(priority::Prio { level: priority::Level::Urgent, ..Default::default() });
        app.events.send(Evt::Posted(p, id));
        app.drain();
        assert!(app.status.is_empty() && app.send.echo_warn.is_empty(), "{}", app.status);
    }

    #[test]
    fn burn_text_stays_off_disk_a_failure_marks_the_row_and_leaving_drops_it() {
        let mut app = app();
        let burn = priority::SendOpts { channel: "c-design".into(), burn: true, ..Default::default() };
        app.post_message("c-design".into(), String::new(), "secret".into(), vec![], burn);
        assert!(!app.unread_state.jump, "another channel: the view stays");
        app.post_message("c-engineering".into(), String::new(), "hi".into(), vec![], Default::default());
        assert!(app.unread_state.jump && !app.has_failed("c-design"));
        app.give_up_pending(); // closing: both count as failed
        app.sync_drafts();
        assert_eq!(app.drafts.store.items.iter().map(|d| d.text.as_str()).collect::<Vec<_>>(), ["hi"]);
        let id = app.send.unsent[0].send_id;
        app.events.send(Evt::SendFailed { channel: "c-design".into(), root: String::new(), msg: "secret".into(), error: "no".into(), send_id: id });
        app.drain();
        app.sync_drafts();
        assert!(!format!("{:?}", app.drafts.store.items.iter().map(|d| &d.text).collect::<Vec<_>>()).contains("secret"));
        assert!(app.has_failed("c-design"));
        app.forget_channel("c-design");
        assert!(!app.has_failed("c-design") && app.send.unsent.len() == 1);
    }
}
