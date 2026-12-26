// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The thread panel of `App::main_ui`.

use super::*;

/// The thread panel, beside the open thread itself (`App::thread`).
#[derive(Default)]
pub struct Panel {
    /// Unsent thread replies by root id, kept when the panel is closed.
    pub drafts: drafts::DraftMap,
    /// Heights of the replies' rows, as `around::List::heights`.
    pub heights: rowcache::Heights,
    /// my own reply just landed in the open thread: scroll its list to the bottom once
    pub jump: bool,
    /// The thread closed last, (channel, root), so Cmd+. can reopen it.
    pub last: Option<(String, String)>,
    /// Give the reply box the keyboard the next time it is drawn (Shift+Up, Cmd+.).
    pub focus: bool,
}

impl App {
    /// Cmd+V with files on the clipboard (Finder) attaches them and swallows the file name that arrives as text; only when the focus is a
    /// message box or nowhere, and only on a paste event (the clipboard is not read otherwise).
    pub(crate) fn paste_files(&mut self, ui: &mut egui::Ui, any_modal: bool) {
        if !any_modal && self.current.is_some() && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_)))) {
            let focus = ui.memory(|m| m.focused());
            let in_thread = focus.is_some() && focus == self.boxes.ids[1];
            if focus.is_none() || in_thread || focus == self.boxes.ids[0] {
                let files = attach::clipboard_files();
                if !files.is_empty() {
                    ui.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Paste(_) | egui::Event::PasteImage(_))));
                    let dest = match (&self.thread, in_thread) {
                        (Some(th), true) => Dest::Thread(th.root.clone(), th.channel.clone()),
                        _ => Dest::Channel(self.current.clone().unwrap_or_default()),
                    };
                    let _ = self.attach_tx.send(attach::Done { dest, result: Ok(files), ours: false, picker: false });
                    ui.ctx().request_repaint();
                }
            }
        }
    }

    /// The thread panel on the right (nothing when no thread is open): header, reply box at the bottom, the replies.
    pub(crate) fn thread_panel(&mut self, ui: &mut egui::Ui, fa: &mut FrameActs) {
        let any_modal = fa.any_modal;
        fa.th_accept = self.comp.click.take_if(|c| c.0).map(|c| c.1);
        let follow_now = self.thread.as_ref().and_then(|t| self.threads.follow_label(&t.root));
        let new_replies = self.thread.as_ref().and_then(|t| self.threads.new_on_open(&t.root));
        let chan_label = self.thread.as_ref().and_then(|th| self.channels.iter().find(|c| c.id == th.channel)).map(|c| format!("# {}", self.label(c))).unwrap_or_default();
        let typing = self.typing_text(self.thread.as_ref().map(|t| typing_scope(&t.channel, &t.root)).as_deref());
        // worked out here: inside the panel the thread is borrowed
        let mass_on = self.thread.as_ref().is_some_and(|t| self.mass_applies(&t.channel, ""));
        let syncs = self.draft_sync_on();
        let mut note_did = Default::default();
        if let Some(th) = self.thread.as_mut() {
            egui::Panel::right("thread").exact_size(380.0).resizable(false).frame(egui::Frame::new().fill(pal().panel)).show(ui, |ui| {
                ui.multiply_opacity(motion::enter_with(ui.ctx(), egui::Id::NULL.with("m_thread"), motion::key(&th.root), motion::BASE, true));
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
                let title = new_replies.map_or_else(|| "Thread".to_string(), |n| format!("Thread · {n} new"));
                ui.painter().text(rect.left_center() + vec2(18.0, -9.0), Align2::LEFT_CENTER, title, FontId::proportional(15.0), pal().text);
                ui.painter().text(rect.left_center() + vec2(18.0, 9.0), Align2::LEFT_CENTER, &chan_label, FontId::proportional(12.0), pal().faint);
                ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, pal().border));
                // created left to right (Follow, then Close) so Tab follows the picture
                if let Some(following) = follow_now {
                    let (label, tip) = if following { ("Unfollow", "Stop following this thread") } else { ("Follow", "Follow this thread") };
                    let b = egui::Button::new(RichText::new(label).size(12.5).color(pal().muted)).fill(Color32::TRANSPARENT).stroke(Stroke::new(1.0, pal().border)).corner_radius(14);
                    if widgets::put_at(ui, egui::Rect::from_min_size(rect.right_top() + vec2(-134.0, 14.0), vec2(76.0, 28.0)), b).on_hover_text(tip).clicked() {
                        fa.toggle_follow = Some(th.root.clone());
                    }
                }
                let at = egui::Rect::from_min_size(rect.right_top() + vec2(-46.0, 14.0), vec2(28.0, 28.0));
                if icons::action(&mut ui.new_child(egui::UiBuilder::new().max_rect(at)), Icon::Close, "Close thread", "Close thread").clicked() { // new_child: the cursor stays below the header
                    fa.close_thread = true;
                }
                // The composer is a bottom panel of its own, so it keeps its place however many lines the reply grows to.
                egui::Panel::bottom("thread_compose").frame(egui::Frame::new().fill(pal().panel).inner_margin(Margin { left: 18, right: 18, top: 8, bottom: 14 })).show(ui, |ui| {
                    if !th.error.is_empty() {
                        ui.colored_label(pal().error, &th.error);
                    }
                    crate::ui_compose::typing_row(ui, &typing);
                    note_did = self.cmdst.draw(ui, &crate::view_of!(self, any_modal, false, None), |n| n.in_thread(Some(&th.root)));
                    draftsync::note_ui(ui, &self.dsync, &draftsync::BoxKey::Thread(th.root.clone()), syncs, &mut fa.draft_note);
                    let boxed = egui::Frame::new().fill(pal().ground).stroke(Stroke::new(1.0, pal().border)).corner_radius(10).inner_margin(Margin::same(12)).show(ui, |ui| {
                        let id = ui.make_persistent_id("thread_composer");
                        fa.th_id = Some(id);
                        self.boxes.ids[1] = Some(id);
                        if std::mem::take(&mut self.panel.focus) {
                            ui.memory_mut(|m| m.request_focus(id));
                        }
                        if !any_modal && ui.memory(|m| m.has_focus(id)) && let Some(c) = self.comp.open.as_mut().filter(|c| c.thread) {
                            let (take, esc) = comp_keys(ui, c);
                            if take {
                                fa.th_accept = Some(c.sel);
                            }
                            if esc {
                                self.comp.dismissed = Some(c.token.clone());
                                self.comp.open = None;
                            }
                        }
                        fa.thread_focus = ui.memory(|m| m.has_focus(id));
                        let locked = self.sched.holds(&th.channel, &th.root);
                        if !any_modal && !locked && fa.thread_focus {
                            self.recall.keys(ui, id, &typing_scope(&th.channel, &th.root), &mut th.draft);
                        }
                        let enter = !any_modal && fa.thread_focus && ui.input_mut(|i| settings::send_pressed(i, settings::send_mode(), &th.draft));
                        let keep_keys = self.comp.open.as_ref().is_some_and(|c| c.thread);
                        let env = composer::Env { known: &self.links.known, md: &self.md, guard: &self.links.guard, custom: &self.custom };
                        let mut core = composer::Core { id, draft: &mut th.draft, atts: &mut th.attachments, hint: "Reply…", preview: self.boxes.preview[1], format_on: self.settings.format_bar, keep_keys, modal: any_modal || self.attach.pickers > 0, focused: fa.thread_focus, compact: true, locked, env, schedule: self.caps.scheduled, send: None };
                        let shown = composer::show(ui, &mut core);
                        fa.retry.extend(shown.retry);
                        let bar = shown.bar;
                        if let Some(out) = shown.edit {
                            fa.th_focus = out.response.has_focus();
                            if out.response.changed() && !th.draft.trim().is_empty() {
                                fa.thread_typing = Some((th.channel.clone(), th.root.clone()));
                            }
                            let selecting = out.cursor_range.is_some_and(|c| c.primary.index != c.secondary.index);
                            if !any_modal && !selecting && !locked && fa.th_focus && !self.recall.holds(&typing_scope(&th.channel, &th.root), &th.draft) && !self.dsync.holds(&draftsync::BoxKey::Thread(th.root.clone()), &th.draft) {
                                fa.th_word = out.cursor_range.map(|c| usize::from(c.primary.index)).and_then(|c| complete::token_at(&th.draft, c).map(|t| (t, c)));
                            }
                        }
                        fa.toggle_format |= bar.toggle_format;
                        if bar.toggle_preview {
                            self.boxes.preview[1] = !self.boxes.preview[1];
                        }
                        if bar.attach {
                            fa.thread_pick = Some((th.root.clone(), th.channel.clone()));
                        }
                        if bar.schedule {
                            fa.schedule = Some((th.channel.clone(), th.root.clone()));
                        }
                        if bar.emoji {
                            fa.emoji_into = Some(true);
                        }
                        let confirmed = massmention::take_confirmed(&mut self.mass.open, &th.channel, &th.root);
                        if confirmed.is_some() {
                            self.mass.focus = Some(1); // the dialog had the focus
                            ui.ctx().request_repaint();
                        }
                        if (bar.send || enter || confirmed.is_some()) && (!th.draft.trim().is_empty() || !th.attachments.is_empty()) {
                            let why = outbox::refusal(&self.sched, &self.cmdst, &th.channel, &th.root, &th.draft, &th.attachments);
                            if why.is_some() {
                                fa.thread_note = why;
                            } else if !massmention::hold(&mut self.mass.open, mass_on && !massmention::quiet_command(&self.cmdst, &th.draft), confirmed.as_deref(), &th.channel, &th.root, &th.draft) {
                                self.boxes.preview[1] = false;
                                fa.reply = Some((th.channel.clone(), th.root.clone(), std::mem::take(&mut th.draft), std::mem::take(&mut th.attachments)));
                            }
                            ui.memory_mut(|m| m.request_focus(id));
                        }
                    }).response.rect;
                    if !any_modal && let Some(c) = self.comp.open.as_ref().filter(|c| c.thread) {
                        let (hit, rect) = comp_list(ui, c, boxed);
                        self.comp.rect = Some(rect);
                        if let Some(n) = hit {
                            self.comp.click = Some((true, n));
                            ui.ctx().request_repaint();
                        }
                    }
                });
                egui::ScrollArea::vertical().id_salt("thread_scroll").stick_to_bottom(true).auto_shrink(false).show(ui, |ui| {
                    egui::Frame::new().inner_margin(Margin::symmetric(18, 12)).show(ui, |ui| {
                        let view = crate::view_of!(self, any_modal, false, None); // the modal state as it was at the start of the frame
                        if th.newest_missing {
                            ui.label(RichText::new(format!("This thread is longer than {} replies; the newest ones could not be loaded.", THREAD_MAX_PAGES * THREAD_PAGE)).color(pal().muted));
                        } else if th.cut {
                            ui.vertical_centered(|ui| {
                                if ui.button("Load earlier replies").clicked() {
                                    th.cap += THREAD_CAP;
                                    fa.earlier_replies = true;
                                }
                            });
                        }
                        let mut prev: Option<&Post> = None;
                        // Same cull as the channel list: replies far outside the view are a gap of their measured height.
                        let (mut clip, th_heights) = (ui.clip_rect(), &mut self.panel.heights);
                        let width = ui.available_width();
                        let visible = || th.posts.iter().filter(|p| !p.is_system());
                        if th_heights.is_empty() {
                            clip = rowcache::bottom_window(clip, ui.cursor().top(), visible(), width); // a thread opens at its newest reply
                        }
                        let named = th.posts.len() < a11y::KEEP_ALL_ROWS && a11y::tree_on(ui.ctx());
                        let margin = if th_heights.begin(ui.available_width()) { rowcache::MARGIN_RESIZING } else { rowcache::MARGIN };
                        let scroll_to = self.jump.as_ref().and_then(|j| j.thread_scroll(self.now));
                        let mut scrolled = false;
                        for p in visible() {
                            let row_top = ui.cursor().top();
                            let wanted = scroll_to == Some(p.id.as_str()); // a jump needs its row drawn
                            if !wanted && let Some(h) = th_heights.gap(&p.id, row_top, clip, margin, || rowcache::raw(p, prev, width)) {
                                skip_row(ui, p, h, named, &view, &mut fa.ask);
                                prev = Some(p);
                                continue;
                            }
                            let grouped = rowcache::grouped(prev, p);
                            let row = ui.push_id(&p.id, |ui| draw_post(ui, p, grouped, &view, &mut fa.ask, false));
                            fa.actions.push(row.inner);
                            if wanted {
                                ui.scroll_to_rect(row.response.rect, Some(egui::Align::Center));
                                scrolled = true;
                            }
                            ui.add_space(self.settings.density.gap(grouped, 12.0));
                            th_heights.insert(&p.id, ui.cursor().top() - row_top);
                            prev = Some(p);
                        }
                        crate::outbox::rows(ui, self.send.unsent.iter().filter(|u| u.root == th.root), &mut fa.unsent);
                        a11y::reveal(ui);
                        if std::mem::take(&mut self.panel.jump) && !scrolled {
                            ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
                        }
                    });
                });
            });
        }
        self.note_did(note_did);
    }
}
