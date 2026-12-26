// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! What `App::main_ui` applies after drawing its panels.

use super::*;

impl App {
    /// What the rows of the lists asked for: open a thread or a picture, edit, delete, react, pin, save, and so on.
    pub(crate) fn apply_post_actions(&mut self, fa: &mut FrameActs) {
        for a in std::mem::take(&mut fa.actions) {
            if let Some(c) = a.card {
                self.card_click(c);
            }
            if a.thread.is_some() {
                fa.open_thread = a.thread;
            }
            if a.image.is_some() {
                fa.view_image = a.image;
            }
            if a.video.is_some() {
                fa.play_video = a.video;
            }
            if let Some((id, name, open)) = a.file {
                self.file_action(&id, &name, open);
            }
            if let Some((id, name)) = a.save_as {
                self.save_as(&id, &name);
            }
            if let Some(id) = a.link {
                self.copy_public_link(&id);
            }
            if let Some((id, text)) = a.edit_start {
                self.begin_edit(id, text);
            }
            if a.edit_cancel {
                *self.editing.borrow_mut() = None;
            }
            if let Some((id, text)) = a.edit_save {
                let me = self.my_id().to_string();
                let theirs = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).any(|p| p.id == id && p.user_id != me && !text.trim().is_empty() && p.message != text);
                if theirs {
                    self.confirm_post = Some((id, Some(text))); // the editor stays open until the answer
                } else {
                    self.finish_edit(id, text);
                }
            }
            if let Some(id) = a.delete {
                self.confirm_post = Some((id, None));
            }
            if let Some(id) = a.history {
                self.open_history(id);
            }
            if let Some((post, emoji)) = a.react {
                self.toggle_reaction(post, emoji);
            }
            if let Some(post) = a.pick_reaction {
                self.picker = Some((PickFor::Reaction(post), String::new(), true));
            }
            if let Some((post, add)) = a.ack && self.begin_act(&post, "ack") {
                let me = self.my_id().to_string();
                self.cmd(Cmd::Ack { me, post, add });
            }
            if let Some(post) = a.reveal && self.begin_act(&post, "reveal") {
                self.cmd(Cmd::Reveal(post));
            }
            if let Some(post) = a.burn && self.begin_act(&post, "burn") {
                self.cmd(Cmd::Burn(post));
            }
            if let Some(post) = a.pin {
                self.toggle_pin(post);
            }
            if let Some(post) = a.save {
                self.toggle_save(post);
            }
            if let Some(post) = a.unread {
                self.mark_unread(post);
            }
            if let Some(id) = a.forward {
                self.open_forward(id);
            }
            if let Some((id, at)) = a.remind {
                self.remind(id, at);
            }
            if let Some(id) = a.profile {
                self.open_profile(id);
            }
        }
    }

    /// Older messages, the thread and its reply box, the send of a reply, name lookups and the presence of my direct-message partners.
    pub(crate) fn apply_requests(&mut self, ui: &mut egui::Ui, fa: &mut FrameActs) {
        if fa.load_older
            && self.loading_older.is_none()
            && let (Some(channel), Some(before)) = (self.current.clone(), oldest_id(&self.posts).map(String::from))
        {
            self.loading_older = Some(before.clone());
            self.post_cap = usize::MAX; // live posts must not trim the oldest one while we wait: the answer is matched to it
            self.cmd(Cmd::Older { channel, before });
        }
        if fa.load_newer {
            self.load_newer();
        }
        if fa.to_latest {
            self.show_latest();
        }
        if let Some(root) = fa.open_thread.take() {
            self.open_thread(root);
        }
        if fa.close_thread {
            self.close_thread();
        }
        if let Some(root) = fa.toggle_follow.take() {
            self.toggle_follow(root);
        }
        if let Some(id) = fa.th_id.take() {
            if let Some(n) = fa.th_accept.take() {
                self.comp_accept(ui.ctx(), id, n, true);
            } else if fa.th_focus || self.comp.as_ref().is_some_and(|c| c.thread) {
                self.comp_refresh(ui.ctx(), fa.th_word.take(), true);
            }
        }
        if let Some(n) = fa.thread_note.take() {
            self.status = n.into();
        }
        if let Some((root, channel)) = fa.thread_pick.take() {
            self.pickers += 1;
            attach::pick(ui.ctx(), &self.attach_tx, Dest::Thread(root, channel), self.attach_gen);
        }
        if std::mem::take(&mut fa.earlier_replies) {
            self.fetch_thread();
            ui.ctx().request_repaint();
        }
        if let Some((channel, root)) = fa.thread_typing.take() {
            self.say_typing(channel, root);
        }
        match fa.draft_note.take() {
            Some((key, true)) => self.restore_mine(&key),
            Some((key, false)) => self.dismiss_mine(&key),
            None => {}
        }
        if let Some((channel, root, msg, files)) = fa.reply.take() {
            self.draft_sent(&channel, &root, &msg);
            self.status.clear();
            self.forget_undo(1);
            self.recall.push(&typing_scope(&channel, &root), &msg);
            if files.is_empty() && self.try_command(&channel, &root, &msg) {
                // sent as a command, not as a post
            } else {
                self.post_message(channel, root, msg, files, Default::default());
            }
        }
        if let Some(act) = fa.unsent.take() {
            self.apply_unsent(act);
            ui.ctx().request_repaint();
        }
        for id in std::mem::take(&mut fa.ask) {
            self.lookup(&id);
        }
        self.lookup_dm_names();
        // presence of my direct-message partners: ask now and then (live changes arrive as events after the first answer)
        if self.now - self.presence_asked > 60.0 && !self.channels.is_empty() {
            self.presence_asked = self.now;
            let me = self.my_id().to_string();
            let ids: Vec<String> = std::iter::once(me.as_str()).chain(self.channels.iter().filter(|c| c.kind == "D").filter_map(|c| dm_other(&c.name, &me))).map(String::from).take(500).collect(); // me and 499 partners
            if !ids.is_empty() {
                self.cmd(Cmd::Statuses(ids));
            }
        }
    }

    /// Pictures asked for by what was drawn this frame (avatars, team icons, files, custom emoji), their eviction, and the viewer or player a click opened.
    pub(crate) fn media_requests(&mut self, ui: &mut egui::Ui, fa: &mut FrameActs) {
        let (shown, played) = self.pins_ui(ui); // before the picture requests below, so what it draws is asked for in this frame
        fa.view_image = fa.view_image.take().or(shown);
        fa.play_video = fa.play_video.take().or(played);
        self.flush_lookups();
        // Ask once for each picture that is not known yet.
        // at most NEW_AVATARS a frame: the rest are asked again by the next frame (their rows still lack the picture)
        for id in std::mem::take(&mut *self.want_avatars.borrow_mut()).into_iter().take(NEW_AVATARS) {
            if let std::collections::hash_map::Entry::Vacant(e) = self.avatars.entry(id.clone()) {
                e.insert(PicState::Loading);
                self.cmd(Cmd::Media(Key::Avatar(id)));
            }
        }
        self.evict_avatars();
        self.ask_team_icons();
        for (id, want) in std::mem::take(&mut *self.want_files.borrow_mut()) {
            if self.burn.gone_files.contains(&id) {
                continue; // whatever still lists it: its message burned
            }
            if let std::collections::hash_map::Entry::Vacant(e) = self.files.entry(id.clone()) {
                e.insert(PicState::Loading);
                self.file_last_drawn.insert(id.clone(), self.frame);
                self.cmd(Cmd::Media(match want {
                    Want::Video => Key::Video(id),
                    Want::Gif if !self.still_only.contains(&id) => Key::Gif(id),
                    Want::Gif | Want::Picture => Key::Picture(id),
                }));
            }
        }
        for id in std::mem::take(&mut *self.seen_files.borrow_mut()) {
            self.file_last_drawn.insert(id, self.frame);
        }
        self.evict_pictures();
        if self.custom.reread_due(self.now) {
            self.cmd(Cmd::CustomEmoji);
        }
        for id in self.custom.tick(self.frame) {
            self.cmd(Cmd::Media(Key::Emoji(id)));
        }
        if let Some(f) = fa.view_image.take() {
            ui.ctx().memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id); // the arrow keys belong to the viewer, not the message box
                }
            });
            self.viewer = Some(f);
            ui.ctx().request_repaint(); // the viewer asks for what it shows when it is drawn
        }
        if let Some(f) = fa.play_video.take() {
            self.play_media(ui.ctx(), &f);
        }
    }

    /// Open the player on a video or a sound file.
    pub(crate) fn play_media(&mut self, ctx: &egui::Context, f: &FileInfo) {
        self.viewer = None;
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id); // the message box must not take the space bar meant for the player
            }
        });
        let p = player::Player::new(f);
        self.cmd(Cmd::PlayVideo { id: f.id.clone(), size: f.size.max(0) as u64, burn: self.is_burn_file(&f.id), closed: p.closed() });
        self.player = Some(p);
    }

    /// What the panels asked for, applied in the order of `main_ui`. False after a sign-out: nothing else is drawn this frame.
    pub(crate) fn apply_acts(&mut self, ui: &mut egui::Ui, fa: &mut FrameActs) -> bool {
        if let Some(p) = fa.plus_act.take() {
            self.plus_apply(p);
        }
        if fa.open_dm {
            self.open_dm();
        }
        if fa.open_chans {
            self.open_chans();
        }
        if fa.open_details {
            self.open_details();
        }
        if let Some(id) = fa.open_profile.take() {
            self.open_profile(id);
        }
        if fa.open_files {
            self.open_files();
        }
        if fa.open_pinned {
            self.open_pinned();
        }
        if fa.open_saved {
            self.open_saved();
        }
        if fa.open_threads {
            self.open_threads();
        }
        if let (Some(archive), Some((id, name, private))) = (fa.ask_leave.take(), fa.leavable.take()) {
            self.ask_leave(id, name, private, archive);
        }
        if let Some(id) = fa.toggle_fav.take() {
            self.toggle_favorite(id);
        }
        if let Some(id) = fa.toggle_muted.take() {
            self.toggle_mute(id);
        }
        if let Some(id) = fa.open_notif.take() {
            self.open_notif_dialog(id);
        }
        if let Some(a) = fa.cat_act.take() {
            self.cats_apply(a);
        }
        if let Some(a) = fa.row_act.take() {
            self.row_apply(ui.ctx(), a);
        }
        if let Some(a) = fa.sec_act.take() {
            self.sec_apply(a);
        }
        self.drain_reads(ui.ctx());
        self.read_confirm_ui(ui);
        if fa.toggle_alerts {
            self.alerts = !self.alerts;
            if self.alerts {
                notify::clear_failed();
            }
            if let Err(e) = self.config(&self.server).save() {
                self.status = e;
            }
        }
        if fa.sign_out {
            self.sign_out();
            return false;
        }
        if let Some(i) = fa.pick_team.take() {
            self.select_team(i);
        }
        if let Some(i) = fa.ask_role.take() {
            self.team_role_ask(i);
        }
        if let Some((id, slot)) = fa.move_team.take() {
            self.move_team(&id, slot);
        }
        if let Some((i, a)) = fa.team_menu_act.take() {
            self.team_act(i, a);
        }
        self.apply_entries(fa);
        if let Some(id) = fa.pick_channel.take() {
            self.open_channel(id);
        }
        true
    }
}
