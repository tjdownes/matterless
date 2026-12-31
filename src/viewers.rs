// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Windows over the chat that are a few lines around something else: the question before a message is deleted or overwritten, the video
//! player (`player`) and the YouTube player (`youtube`, `webplayer`), in its window or in place.

use super::*;

/// What plays or is shown larger: the picture viewer, the video player and the YouTube one.
#[derive(Default)]
pub struct State {
    /// The picture shown larger, if any.
    pub viewer: Option<FileInfo>,
    /// The video player over the window, if open (one video at a time), and the volume it keeps between videos.
    pub player: Option<player::Player>,
    pub prefs: player::VideoPrefs,
    /// The YouTube player window, if open, and its native web view (spec 039; the view exists only while the window is drawn).
    pub yt: Option<youtube::Open>,
    pub web: webplayer::WebPlayer,
    /// The video playing in place in the message list (spec 042), and where its card was drawn this frame.
    pub inline: Option<youtube::Inline>,
    pub placed: Option<youtube::Placed>,
}

impl App {
    /// The question before a message is deleted or burned, or before my edit is saved over someone else's message.
    pub(crate) fn show_post_confirm(&mut self, ui: &mut egui::Ui) {
        let Some((id, save)) = self.edit.confirm.clone() else { return };
        let me = self.my_id().to_string();
        let post = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).find(|p| p.id == id);
        // someone else's, open here: only my copy burns. Asked of the timers, not of the list: a message that left the list must not become a deletion
        let opened = self.burn.burns.contains_key(&id);
        let burn = opened || post.is_some_and(priority::is_burn);
        let mine = post.is_some_and(|p| p.user_id == me);
        let author = post.filter(|_| !mine).map(|p| self.names.get(&p.user_id).map_or_else(|| "someone else".to_string(), |n| clean_to(n, 40)));
        let preview = match &save {
            Some(text) => Some(notify::preview(text, 80)),
            None => post.map(|p| if burn { String::from("Burn-on-read message") } else { notify::preview(p.preview_text(), 80) }),
        };
        // the server deletes a thread with its first message
        let replies = post.filter(|p| save.is_none() && p.root_id.is_empty()).map_or(0, |p| p.reply_count);
        let title = match (&save, burn) {
            (Some(_), _) => "Change someone else's message?",
            (None, _) if opened => "Burn this message now?",
            (None, true) => "Delete for everyone?",
            (None, false) => "Delete this message?",
        };
        let mut d = dialog::Dialog::new("confirm_delete", title).target(tether::key(post_view::post_kind(self.edit.confirm_in_thread), &id));
        if save.is_some() {
            d = d.no_default(); // asked by the Enter that saved the edit: a second one must not answer
        }
        let label = if save.is_some() { "Save" } else if opened { "Burn now" } else { "Delete" };
        let answer = kit::confirm(ui, d, label, save.is_none(), |ui| {
            if let Some(who) = &author {
                ui.label(kit::muted(&format!("Written by {who}.")));
            }
            if let Some(text) = &preview {
                ui.label(RichText::new(format!("“{text}”")).color(pal().body));
            }
            ui.label(kit::muted(match (&save, burn) {
                (Some(_), _) => "Everyone will see your text in place of theirs, marked as edited.",
                (None, _) if opened => "It is removed for you at once, before its time runs out, and cannot be undone.",
                (None, true) => "It is removed for every reader, whether they opened it or not, and cannot be undone.",
                (None, false) => "It is removed for everyone and cannot be undone.",
            }));
            if replies > 0 {
                ui.label(kit::muted(&if replies == 1 { "Its reply is deleted too.".to_string() } else { format!("Its {replies} replies are deleted too.") }));
            }
            true
        });
        if answer == Some(true) {
            if let Some(text) = save {
                self.finish_edit(id, text);
            } else if !burn {
                self.cmd(Cmd::DeletePost(id));
            } else if (mine || opened) && self.begin_act(&id, "burn") {
                self.cmd(Cmd::Burn(id)); // the author's burn deletes it for everyone, a reader's only for them
            }
        }
        if answer.is_some() {
            self.edit.confirm = None;
        }
    }

    /// The video player, a window over everything: Esc or a click outside closes it (and stops the helper and the sound).
    pub(crate) fn show_player(&mut self, ui: &mut egui::Ui) {
        let Some(p) = self.media.player.as_mut() else { return };
        if p.show(ui, &mut self.media.prefs) {
            self.media.player = None;
        }
    }

    /// Clicks on YouTube cards: play in place in the list, open the player window ("Larger", or a card outside the main list), stop.
    /// Never both at once, never over another window; the single web view is destroyed whenever the video no longer has a place.
    pub(crate) fn show_youtube(&mut self, ui: &mut egui::Ui) {
        let click = youtube::take_click(ui.ctx());
        let other = self.other_windows();
        if !self.logged_in {
            self.close_youtube();
            return;
        }
        if other && self.media.yt.is_some() {
            self.close_youtube(); // never a native view above another window
            return;
        }
        if self.media.player.is_some() {
            self.close_youtube(); // the attachment player has sound too: never two at once
        }
        // the message is gone or no longer has the link (deleted, edited, another channel): the video stops
        if let Some(i) = &self.media.inline
            && !self.posts.iter().any(|p| p.id == i.post && youtube::find(&p.message, &p.metadata.embeds).iter().any(|v| v.id == i.video.id))
        {
            self.close_youtube();
        }
        let give_up_keyboard = |ui: &egui::Ui| {
            ui.ctx().memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id); // the message box must not take keys meant for the player
                }
            });
        };
        match click {
            Some(youtube::Click::Inline { post, video, title }) if !other && self.media.yt.is_none() => {
                give_up_keyboard(ui);
                self.media.web.close(); // one web view only: a video already playing in place is replaced
                self.media.inline = Some(youtube::Inline::new(post, video, title));
            }
            Some(youtube::Click::Modal { video, title }) if !other && self.media.yt.is_none() => {
                give_up_keyboard(ui);
                self.media.inline = None;
                self.media.web.close();
                self.media.yt = Some(youtube::Open::new(video, title));
            }
            Some(youtube::Click::Stop) => self.close_youtube(),
            Some(youtube::Click::Larger) if !other => {
                if let Some(i) = self.media.inline.as_mut()
                    && i.larger.is_none()
                {
                    i.larger = Some((self.media.web.ask_time(), std::time::Instant::now())); // the page's current time, then the player window starts there
                }
            }
            _ => {}
        }
        // "Larger": wait (briefly) for the time, then hand the video over to the player window
        let mut hand_over = None;
        if let Some(i) = &self.media.inline
            && let Some((rx, asked)) = &i.larger
        {
            let time = match rx.try_recv() {
                Ok(t) => Some(t),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(None),
                Err(std::sync::mpsc::TryRecvError::Empty) if asked.elapsed() > youtube::TIME_WAIT => Some(None),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                    None
                }
            };
            if let Some(t) = time {
                let mut video = i.video.clone();
                video.start = t.filter(|&t| t > 0).unwrap_or(video.start); // not readable, or not started: the card's own start
                hand_over = Some((video, i.title.clone()));
            }
        }
        if let Some((video, title)) = hand_over {
            if other {
                if let Some(i) = self.media.inline.as_mut() {
                    i.larger = None; // a window opened meanwhile: the video stays where it is
                }
            } else {
                self.media.inline = None;
                self.media.web.close();
                self.media.yt = Some(youtube::Open::new(video, title));
            }
        }
        if let Some(y) = self.media.yt.as_mut()
            && y.show(ui.ctx())
        {
            self.close_youtube();
        }
    }

    /// Close the player window and the in-place player and destroy the web view (stops the video and the sound).
    pub(crate) fn close_youtube(&mut self) {
        self.media.yt = None;
        self.media.inline = None;
        self.media.web.close();
    }

    /// After the frame is drawn: put the web view over the player's picture (window or in place), hide it, or destroy it.
    pub(crate) fn youtube_sync(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let zoom = ctx.zoom_factor();
        let placed = self.media.placed.take();
        if self.media.yt.is_some() || self.media.inline.is_none() {
            let placed = self.media.yt.as_mut().and_then(|y| y.rect.take());
            let want = self.media.yt.as_ref().zip(placed).and_then(|(y, r)| youtube::bounds((r.min.x, r.min.y), (r.width(), r.height()), zoom).map(|b| (&y.video, b)));
            if let Err(why) = self.media.web.sync(frame, want.map_or(webplayer::Place::Gone, |(v, b)| webplayer::Place::Show(v, b)))
                && let Some(y) = self.media.yt.as_mut()
            {
                y.error = Some(clean_to(&why, 120));
            }
            return;
        }
        let other = self.other_windows();
        let Some(i) = self.media.inline.as_mut() else { return };
        if i.error.is_some() {
            self.media.web.close();
            return;
        }
        if ctx.input(|inp| inp.pointer.any_pressed()) {
            self.media.web.give_back_keyboard(); // a click that reached egui was not meant for the video: the composer gets its keys
        }
        // the picture's place this frame (None: its row was not drawn, so the web view is hidden, not destroyed)
        let bounds = placed.as_ref().and_then(|p| youtube::bounds((p.rect.min.x, p.rect.min.y), (p.rect.width(), p.rect.height()), zoom));
        let show = match (&placed, bounds) {
            (Some(p), Some(_)) => !other && youtube::shown(p.rect, p.clip, i.last, &p.avoid) && !youtube::covered(ctx, p.rect),
            _ => false,
        };
        if placed.as_ref().is_some_and(|p| !youtube::same(i.last, p.rect)) {
            ctx.request_repaint(); // the picture moved: look again next frame, to show the view once it holds still
        }
        i.last = placed.as_ref().map(|p| p.rect);
        let place = match bounds {
            Some(b) if show => webplayer::Place::Show(&i.video, b),
            _ => webplayer::Place::Hide(&i.video),
        };
        if let Err(why) = self.media.web.sync(frame, place) {
            i.error = Some(clean_to(&why, 120));
        }
    }
}
