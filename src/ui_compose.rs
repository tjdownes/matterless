// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The message box panel of `App::main_ui`.

use super::*;

/// A row that is always there (empty when nobody types), so the list above does not jump when someone starts or stops.
pub(crate) fn typing_row(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(if text.is_empty() { " " } else { text }).size(12.0).color(pal().faint)).truncate());
    if !text.is_empty() {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(1)); // so the line goes away by itself
    }
}

impl App {
    /// "x is typing…" for a `typing_scope` ("" when nobody is).
    pub(crate) fn typing_text(&self, scope: Option<&str>) -> String {
        let who: Vec<String> = scope.and_then(|s| self.typing.get(s)).map_or_else(Vec::new, |list| list.iter().filter(|(_, t)| self.now - t < TYPING_SHOWN).map(|(u, _)| self.names.get(u).map_or_else(|| "Someone".to_string(), |n| clean_name(n))).collect());
        typing_line(&who.iter().map(String::as_str).collect::<Vec<_>>())
    }

    /// Tell the others I am typing, at most every 4 seconds per box.
    pub(crate) fn say_typing(&mut self, channel: String, root: String) {
        let scope = typing_scope(&channel, &root);
        if self.typing_sent.0 != scope || self.now - self.typing_sent.1 > 4.0 {
            self.typing_sent = (scope, self.now);
            self.cmd(Cmd::Typing(channel, root));
        }
    }

    /// Does `msg` in this channel go through the @all confirmation? Not in a direct message, a channel known to be small, or a command.
    pub(crate) fn mass_applies(&self, channel: &str, msg: &str) -> bool {
        !massmention::quiet_command(&self.cmdst, msg) && self.mass_channel(channel)
    }

    /// Is a channel-wide mention asked about in this channel?
    pub(crate) fn mass_channel(&self, channel: &str) -> bool {
        self.caps.confirm_mentions && !self.known_small(channel) && !self.channels.iter().any(|c| c.id == channel && c.kind == "D")
    }

    /// Files dropped on the window, then the message box at the bottom with its typing line and suggestions. Returns whether Send was asked for.
    pub(crate) fn compose_panel(&mut self, ui: &mut egui::Ui, fa: &mut FrameActs) -> bool {
        let any_modal = fa.any_modal;
        // Files dropped on the window join the next message of this channel.
        let dropped: Vec<_> = ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        for path in dropped {
            if any_modal || self.current.is_none() {
                continue;
            }
            let ch = self.current.clone().unwrap_or_default();
            let room = attach::MAX_PENDING_ALL.saturating_sub(self.all_atts().map(|a| a.size).sum());
            if let Err(e) = attach::add(&mut self.attachments, &path, &ch, room) {
                self.status = e;
            }
        }
        let mut send = false;

        let mut edit_last: Option<(String, String)> = None;
        egui::Panel::bottom("compose").frame(egui::Frame::new().fill(pal().ground).inner_margin(Margin { left: 24, right: 24, top: 0, bottom: 20 })).show(ui, |ui| {
            if !self.status.is_empty() {
                ui.colored_label(crate::forward::status_color(&self.status, &self.ok_status), &self.status);
            }
            if let Some((_, id)) = self.unburned.clone().filter(|(c, _)| self.current.as_deref() == Some(c.as_str())) {
                ui.horizontal(|ui| {
                    ui.colored_label(pal().error, "The server did not apply burn-on-read: your last message is a normal message.");
                    if kit::danger(ui, "Delete message", true) {
                        self.confirm_post = Some((id, None));
                    }
                    if kit::secondary(ui, "Dismiss", true) {
                        self.unburned = None;
                    }
                });
            }
            // a row that is always there (empty when nobody types), so the message list does not jump when someone starts or stops
            typing_row(ui, &self.typing_text(self.current.as_deref()));
            self.notice_ui(ui);
            self.file_note_ui(ui);
            if self.current.as_deref().is_some_and(|c| self.burn_draft_elsewhere(c)) {
                ui.label(RichText::new("A burn-on-read draft for this channel waits on another of your devices. What you type here is not shared with that device.").color(pal().muted).size(12.0));
            }
            let mut accept: Option<usize> = self.comp_click.take_if(|c| !c.0).map(|c| c.1);
            let composer = egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border)).corner_radius(10).inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.add_enabled_ui(self.current.is_some(), |ui| {
                    let hint = format!("Message {}", fa.title.as_deref().unwrap_or(""));
                    // Enter sends, Shift+Enter is a newline.
                    let id = ui.make_persistent_id("composer");
                    self.box_ids[0] = Some(id);
                    let focused = ui.memory(|m| m.has_focus(id));
                    fa.composer_focus = focused;
                    // While suggestions are open, the arrows, Tab and Enter belong to them and Esc closes them.
                    if !any_modal && focused && let Some(c) = self.comp.as_mut().filter(|c| !c.thread) {
                        let (take, esc) = comp_keys(ui, c);
                        if take {
                            accept = Some(c.sel);
                        }
                        if esc {
                            self.comp_dismissed = Some(c.token.clone());
                            self.comp = None;
                        }
                    }
                    if let Some(n) = accept.take() {
                        self.comp_accept(ui.ctx(), id, n, false);
                    }
                    // Shift+Up in an empty box opens the thread of the newest message (before the Up below: egui matches that with Shift too)
                    if !any_modal && focused && self.comp.is_none() && self.draft.is_empty() && self.attachments.is_empty() && ui.input_mut(|i| i.modifiers.shift && !i.modifiers.alt && i.consume_key(egui::Modifiers::SHIFT, egui::Key::ArrowUp))
                        && let Some(p) = channel_posts(&self.posts, None).into_iter().rev().find(|p| !p.is_system() && !priority::is_burn(p))
                    {
                        let root = if p.root_id.is_empty() { &p.id } else { &p.root_id };
                        if safe_id(root).is_ok() {
                            if self.thread.as_ref().is_none_or(|t| t.root != *root) {
                                fa.open_thread = Some(root.clone());
                            }
                            self.focus_reply = true;
                            ui.ctx().request_repaint();
                        }
                    }
                    if !any_modal && focused && self.comp.is_none() && self.draft.is_empty() && self.attachments.is_empty() && self.editing.borrow().is_none() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)) {
                        // my newest message among the ones the list really shows (not join notices, not replies hidden under a loaded root)
                        let me = self.my_id();
                        if let Some(p) = channel_posts(&self.posts, None).into_iter().rev().find(|p| !p.is_system() && !me.is_empty() && p.user_id == me && !p.id.is_empty() && !priority::is_burn(p)) {
                            if p.message.is_empty() {
                                self.status = "Your last message has no text to edit.".into();
                            } else {
                                edit_last = Some((p.id.clone(), p.message.clone()));
                            }
                        }
                    }
                    let locked = self.current.as_deref().is_some_and(|ch| self.sched.holds(ch, ""));
                    if !any_modal && !locked && focused && let Some(ch) = &self.current {
                        self.recall.keys(ui, id, &typing_scope(ch, ""), &mut self.draft);
                    }
                    let enter = !any_modal && focused && ui.input_mut(|i| settings::send_pressed(i, self.settings.send_mode, &self.draft));
                    let keep_keys = self.comp.as_ref().is_some_and(|c| !c.thread);
                    let env = composer::Env { known: &self.known, md: &self.md, guard: &self.guard };
                    if let Some(ch) = &self.current {
                        self.send.switch_box(ch);
                    }
                    let mut core = composer::Core { id, draft: &mut self.draft, atts: &mut self.attachments, hint: &hint, preview: self.preview[0], format_on: self.settings.format_bar, keep_keys, modal: any_modal || self.pickers > 0, focused, compact: false, locked, env, schedule: self.caps.scheduled, send: (self.caps.priority_or_burn() || self.send.opts.is_set()).then_some((&self.caps, &mut self.send.opts)) };
                    let shown = composer::show(ui, &mut core);
                    fa.retry.extend(shown.retry);
                    let bar = shown.bar;
                    let mut r_focus = false;
                    if let Some(out) = shown.edit {
                        let r = out.response;
                        r_focus = r.has_focus();
                        // tell the others I am typing (at most every 4 seconds, never for an empty box)
                        if r.changed() && !self.draft.trim().is_empty() && let Some(ch) = self.current.clone() {
                            self.say_typing(ch, String::new());
                        }
                        // Work out the suggestions for the word at the cursor (a new list only when the word changed).
                        let cursor: Option<usize> = out.cursor_range.map(|c| c.primary.index.into());
                        let selecting = out.cursor_range.is_some_and(|c| c.primary.index != c.secondary.index);
                        let recalled = self.current.as_ref().is_some_and(|ch| self.recall.holds(&typing_scope(ch, ""), &self.draft));
                        let token = if !any_modal && !locked && !selecting && !recalled && r.has_focus() { cursor.and_then(|c| complete::token_at(&self.draft, c).map(|t| (t, c))) } else { None };
                        if r.has_focus() || self.comp.as_ref().is_some_and(|c| !c.thread) {
                            self.comp_refresh(ui.ctx(), token, false);
                        }
                    }
                    fa.toggle_format |= bar.toggle_format;
                    if bar.toggle_preview {
                        self.preview[0] = !self.preview[0];
                    }
                    if bar.attach && let Some(ch) = self.current.clone() {
                        self.pickers += 1;
                        attach::pick(ui.ctx(), &self.attach_tx, Dest::Channel(ch), self.attach_gen);
                    }
                    if bar.emoji {
                        fa.emoji_into = Some(false);
                    }
                    if bar.schedule && let Some(ch) = self.current.clone() {
                        fa.schedule = Some((ch, String::new()));
                    }
                    if bar.send || enter {
                        send = true;
                        if r_focus || enter {
                            ui.memory_mut(|m| m.request_focus(id));
                        }
                    }
                });
            }).response.rect;
            if !any_modal && let Some(c) = self.comp.as_ref().filter(|c| !c.thread) {
                let (hit, rect) = comp_list(ui, c, composer);
                self.comp_rect = Some(rect);
                if let Some(n) = hit {
                    self.comp_click = Some((false, n));
                    ui.ctx().request_repaint();
                }
            }
        });
        if let Some((id, text)) = edit_last {
            self.begin_edit(id, text);
        }
        send
    }

    /// What the boxes asked for: a pasted picture, the formatting bar, the emoji picker, upload retries, and the send itself.
    pub(crate) fn after_compose(&mut self, ui: &mut egui::Ui, fa: &mut FrameActs, send: bool) {
        let any_modal = fa.any_modal;
        // A picture pasted with Cmd+V (egui hands one over only when the clipboard has no text) joins the box that has the cursor.
        let pasted = ui.input(|i| i.events.iter().find_map(|e| if let egui::Event::PasteImage(img) = e { Some(img.clone()) } else { None }));
        if let Some(img) = pasted && !any_modal && self.current.is_some() && (fa.thread_focus || fa.composer_focus || ui.memory(|m| m.focused()).is_none()) {
            let (dest, full) = match (&self.thread, fa.thread_focus) {
                (Some(th), true) => (Dest::Thread(th.root.clone(), th.channel.clone()), th.attachments.len() >= MAX_ATTACH),
                _ => (Dest::Channel(self.current.clone().unwrap_or_default()), self.attachments.len() >= MAX_ATTACH),
            };
            if full {
                self.status = format!("At most {MAX_ATTACH} files go with one message.");
            } else {
                attach::paste(ui.ctx(), &self.attach_tx, dest, self.attach_gen, img);
            }
        }
        if fa.toggle_format {
            self.settings.format_bar = !self.settings.format_bar;
            self.preview = [false; 2]; // the preview is part of the formatting bar
            self.save_settings();
        }
        if let Some(thread) = fa.emoji_into {
            self.picker = Some((PickFor::Box { thread }, String::new(), true));
        }
        for uid in std::mem::take(&mut fa.retry) {
            self.retry_upload(uid);
        }
        let gate = attach::gate(&self.attachments);
        let confirmed = self.current.as_ref().and_then(|ch| massmention::take_confirmed(&mut self.mass, ch, ""));
        let send = send || confirmed.is_some();
        if confirmed.is_some() {
            self.mass_focus = Some(0); // the dialog had the focus
            ui.ctx().request_repaint();
        }
        if send && self.current.as_deref().is_some_and(|ch| self.sched.holds(ch, "")) {
            self.status = crate::scheduled::BUSY.into(); // or it would be sent now and again later
        } else if send && !self.attachments.is_empty() && gate != attach::Gate::Ready {
            self.status = if gate == attach::Gate::Uploading { attach::STILL } else { attach::FAILED_FILE }.into();
        } else if send && !self.attachments.is_empty() && self.cmdst.is_command(&self.draft) {
            self.status = "A command cannot carry files. Remove the attachments first.".into();
        } else if send && self.send.opts.is_set() && self.cmdst.is_command(&self.draft) {
            // the server would run it and post its text as an ordinary, permanent message
            self.status = "A command cannot use priority or burn-on-read. Turn them off to run it.".into();
        } else if send && let Some(why) = self.send.opts.missing(&self.caps) {
            self.status = why.into(); // nothing is sent, the text and the chips stay
        } else if send && (!self.draft.trim().is_empty() || !self.attachments.is_empty())
            && let Some(ch) = self.current.clone() {
                let on = self.mass_applies(&ch, &self.draft);
                if massmention::hold(&mut self.mass, on, confirmed.as_deref(), &ch, "", &self.draft) {
                    return; // asked first: the text stays in the box
                }
                let msg = std::mem::take(&mut self.draft);
                self.forget_undo(0);
                let files = std::mem::take(&mut self.attachments);
                self.status.clear();
                self.preview[0] = false;
                if !self.send.opts.burn {
                    self.recall.push(&typing_scope(&ch, ""), &msg); // never a burn-on-read text
                }
                if files.is_empty() && self.try_command(&ch, "", &msg) {
                    // sent as a command, not as a post
                } else {
                    let opts = std::mem::take(&mut self.send.opts);
                    self.post_message(ch, String::new(), msg, files, opts);
                }
            }
    }
}
