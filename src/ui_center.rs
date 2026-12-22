// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The channel header and the message list of `App::main_ui`.

use super::*;

impl App {
    /// The bar above the message list: title, purpose and the icon buttons (the ones that do not fit go into the "..." menu).
    pub(crate) fn channel_header(&mut self, ui: &mut egui::Ui, fa: &mut FrameActs) {
        let cur = self.current.as_ref().and_then(|id| self.channels.iter().find(|c| &c.id == id));
        let title = cur.map(|c| format!("{} {}", if c.kind == "D" { "@" } else { "#" }, self.label(c)));
        let purpose = cur.map(details::top_text).unwrap_or_default();
        // public and private channels can be left or archived (never direct or group messages)
        let leavable = cur.filter(|c| c.kind == "O" || c.kind == "P").map(|c| (c.id.clone(), clean_name(&self.label(c)), c.kind == "P"));

        egui::Panel::top("chead")
            .exact_size(56.0)
            .frame(egui::Frame::new().fill(pal().ground).inner_margin(Margin::symmetric(24, 0)))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    // The title is never overlapped (it is cut with an ellipsis only when it alone fills the bar); the icons take what is left
                    // beside a minimum of room for the purpose, and the ones that do not fit go into the "..." menu, the leftmost first.
                    let full = ui.available_width();
                    let shown_title = title.as_deref().unwrap_or("matterless");
                    let title_w = ui.painter().layout_no_wrap(shown_title.to_string(), FontId::proportional(16.0), pal().text).size().x.ceil() + 2.0;
                    let title_w = title_w.min((full - 44.0).max(24.0));
                    ui.allocate_ui_with_layout(vec2(title_w, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let r = ui.add(egui::Label::new(RichText::new(shown_title).size(16.0).strong()).truncate().sense(Sense::hover())).on_hover_text(shown_title);
                        #[cfg(test)]
                        icons::SEEN.with(|s| s.borrow_mut().push(("title".into(), r.rect)));
                        let _ = r;
                    });
                    ui.add_space(8.0);
                    let room = ui.available_width() - if purpose.is_empty() { 0.0 } else { HEADER_PURPOSE_MIN };
                    let slots = ((room + 2.0) / (HEADER_BTN + 2.0)).floor().max(0.0) as usize;
                    let (fav, muted) = self.current.as_deref().map_or((false, false), |id| (self.fav.favs.contains(id), self.fav.muted.contains(id)));
                    // left to right; the code says what a click does. The names are the same in every state (the state is in `on`).
                    struct Item {
                        icon: Icon,
                        name: &'static str,
                        menu: &'static str,
                        tip: &'static str,
                        on: bool,
                        toggle: bool,
                        code: u8,
                    }
                    let it = |icon, name, menu, tip, on, toggle, code| Item { icon, name, menu, tip, on, toggle, code };
                    let prim: Vec<Item> = if cur.is_some() {
                        vec![
                            it(Icon::BellDot, "Notifications", "Notifications…", "Desktop notifications and unread marks for this channel", false, false, 2),
                            it(Icon::BellOff, "Mute", if muted { "Unmute" } else { "Mute" }, if muted { "Muted: only mentions mark it unread and nothing notifies. Click to unmute" } else { "Muted channels only show unread marks for mentions and send no desktop notifications" }, muted, true, 1),
                            it(if fav { Icon::StarFill } else { Icon::Star }, "Favorite", if fav { "Unfavorite" } else { "Favorite" }, if fav { "A favorite: listed at the top of the sidebar. Click to remove" } else { "Favorites are listed at the top of the sidebar" }, fav, true, 0),
                            it(Icon::Pin, "Pinned messages", "Pinned messages", "Pinned messages in this channel", false, false, 5),
                            it(Icon::File, "Files", "Files", "Files shared in this channel", false, false, 6),
                            it(Icon::Info, "Details", "Channel details", "Header, purpose and members of this channel", false, false, 7),
                        ]
                    } else {
                        vec![]
                    };
                    let extra: Vec<(&str, u8)> = if leavable.is_some() { vec![("Leave channel", 3), ("Archive channel", 4)] } else { vec![] };
                    let shown_n = if slots >= prim.len() + usize::from(!extra.is_empty()) { prim.len() } else { prim.len().min(slots.saturating_sub(1)) };
                    let hidden = &prim[..prim.len() - shown_n];
                    let has_menu = !hidden.is_empty() || !extra.is_empty();
                    let n_btn = (shown_n + usize::from(has_menu)) as f32;
                    let group_w = (n_btn * (HEADER_BTN + 2.0) - 2.0).max(0.0);
                    let mut picked = None;
                    // The purpose first (it takes what the icons leave), then the icons left to right, so that Tab follows the picture.
                    let purpose_w = (ui.available_width() - group_w - 8.0).max(0.0);
                    ui.allocate_ui_with_layout(vec2(purpose_w, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_min_width(purpose_w); // else the box shrinks to its text and the icons would not sit at the right edge
                        ui.add(egui::Label::new(RichText::new(&purpose).size(13.0).color(pal().faint)).truncate().sense(Sense::hover())).on_hover_text(&purpose);
                    });
                    // the icons sit in a group of their own at the bar's right edge (exact, whatever the spacing before them)
                    let bar = ui.max_rect();
                    let group = egui::Rect::from_min_size(egui::pos2(bar.right() - group_w, bar.center().y - HEADER_BTN / 2.0), vec2(group_w, HEADER_BTN));
                    let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(group).layout(egui::Layout::left_to_right(egui::Align::Center)));
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for item in &prim[prim.len() - shown_n..] {
                        let tip = format!("{}: {}", item.name, item.tip);
                        let r = if item.toggle { icons::toggle(ui, item.icon, item.name, &tip, item.on, egui::Role::Button) } else { icons::action(ui, item.icon, item.name, &tip) };
                        if r.clicked() {
                            picked = Some(item.code);
                        }
                    }
                    if has_menu {
                        let id = ui.make_persistent_id("chead_more");
                        let r = icons::toggle(ui, Icon::More, "More actions", "More actions", egui::Popup::is_id_open(ui.ctx(), id.with("p")), egui::Role::Button);
                        egui::Popup::menu(&r).id(id.with("p")).show(|ui| {
                            for item in hidden {
                                if ui.button(item.menu).on_hover_text(item.tip).clicked() {
                                    picked = Some(item.code);
                                }
                            }
                            if !hidden.is_empty() && !extra.is_empty() {
                                ui.separator();
                            }
                            for (label, code) in &extra {
                                if ui.button(*label).clicked() {
                                    picked = Some(*code);
                                }
                            }
                        });
                    }
                    let id = self.current.clone().unwrap_or_default();
                    match picked {
                        Some(0) => fa.toggle_fav = Some(id),
                        Some(1) => fa.toggle_muted = Some(id),
                        Some(2) => fa.open_notif = Some(id),
                        Some(3) => fa.ask_leave = Some(false),
                        Some(4) => fa.ask_leave = Some(true),
                        Some(5) => fa.open_pinned = true,
                        Some(6) => fa.open_files = true,
                        Some(7) => fa.open_details = true,
                        _ => {}
                    }
                });
            });
        fa.title = title;
        fa.leavable = leavable;
    }

    /// The message list: the unread line, the rows near the view, scroll anchoring and the "Jump to latest" button.
    pub(crate) fn center_panel(&mut self, ui: &mut egui::Ui, fa: &mut FrameActs) {
        let slot = self.inline.as_ref().map(youtube::Slot::new);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(pal().ground).inner_margin(Margin::symmetric(24, 12))).show(ui, |ui| {
            if self.current.is_none() {
                ui.centered_and_justified(|ui| ui.label(RichText::new("Pick a channel to start").size(18.0).color(pal().muted)));
                return;
            }
            let view = crate::view_of!(self, self.any_modal(), true, slot.as_ref()); // live: a picker may have opened since the frame began
            let me_line = self.my_id().to_string();
            let line = self.unread_state.line;
            let my_name = self.me.as_ref().map_or("", |m| m.username.as_str()).to_string();
            let shown = channel_posts(&self.posts, self.settings.hide_join_leave.then_some(my_name.as_str()));
            self.row_heights.filter(self.settings.hide_join_leave);
            let now = chrono::Local::now();
            // "Today" and "Yesterday" change at midnight, also in a window nobody touches
            if !shown.is_empty() {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(u64::from(86_401u32.saturating_sub(chrono::Timelike::num_seconds_from_midnight(&now)))));
            }
            let line_at = line.and_then(|l| unread::line_index(&shown, &me_line, l.boundary, l.mine));
            let line_id = line_at.map(|n| shown[n].id.clone());
            if line_id != self.unread_state.line_id {
                // the line is part of its row's height: only the two rows it leaves and joins are measured again
                for old in [self.unread_state.line_id.take(), line_id.clone()].into_iter().flatten() {
                    self.row_heights.remove(&old);
                }
                self.unread_state.line_id = line_id;
            }
            // Switching channel fades the list in (opacity only: no layout moves, so the unread jump and stick-to-bottom are untouched).
            ui.multiply_opacity(motion::enter(ui.ctx(), egui::Id::NULL.with("m_chan"), motion::key(&(&self.current, !self.posts.is_empty())), motion::SWITCH));
            let mut area = egui::ScrollArea::vertical().id_salt("channel_scroll").stick_to_bottom(true).auto_shrink(false);
            if line_at.is_none() && !shown.is_empty() {
                self.unread_state.scroll = false; // no line to seek (it went away): the in-frame correction must not stay off
            }
            if self.unread_state.scroll && line_at.is_some() {
                ui.multiply_opacity(0.0); // the list is not shown while it searches for the unread line (a few frames): it would jump about
            }
            if let Some(y) = self.anchor.fix.take() {
                area = area.vertical_scroll_offset(y); // rows above the first visible one were re-measured last frame: put it back
            }
            let (mut shift, mut jumped, mut comp) = (0.0f32, false, 0.0f32);
            let mut line_at_y: Option<(f32, f32)> = None; // (where the unread line was drawn, where the content starts), to scroll there
            let scroll = area.show(ui, |ui| {
                let origin = ui.cursor().top();
                if self.more_history {
                    ui.vertical_centered(|ui| {
                        if self.loading_older.is_some() {
                            ui.label(RichText::new("Loading…").color(pal().faint));
                        } else if self.posts.len() >= HISTORY_MAX {
                            ui.label(RichText::new("Older messages are loaded. Open the channel again to start from the latest.").color(pal().faint));
                        } else if ui.button("Load earlier messages").clicked() {
                            fa.load_older = true;
                        }
                    });
                }
                let mut prev: Option<&Post> = None;
                // Laying out formatted text is not free: rows well outside the visible area are replaced by a gap of their last known height.
                let mut clip = ui.clip_rect();
                let width = ui.available_width();
                // A cold list that sticks to the bottom (a channel just opened) starts from its newest rows, with the rest estimated.
                let cold = self.row_heights.is_empty() && self.list_at_bottom && !shown.is_empty(); // an empty or loading channel has nothing to lay out
                if cold {
                    clip = rowcache::bottom_window(clip, ui.cursor().top(), shown.iter().copied(), width);
                    ui.ctx().request_repaint(); // this frame was laid out before the scroll area went to the bottom: the next one follows at once
                }
                // A width change keeps the old heights as estimates: only rows near the view are measured again (see `rowcache`).
                let keep_all = shown.len() < a11y::KEEP_ALL_ROWS && a11y::tree_on(ui.ctx());
                let margin = if self.row_heights.begin(ui.available_width(), keep_all) { rowcache::MARGIN_RESIZING } else { rowcache::MARGIN };
                let content_top = ui.cursor().top();
                #[cfg(test)]
                ui.ctx().data_mut(|d| d.remove::<Vec<(String, f32)>>(egui::Id::NULL.with("t_rows"))); // one pass's rows only
                let mut first_visible: Option<(String, f32)> = None;
                let scroll_to = self.jump.as_ref().and_then(|j| j.scroll(self.now));
                let ids = (shown.last().map(|p| p.id.as_str()), shown.len().checked_sub(2).map(|i| shown[i].id.as_str()));
                self.fresh.see(self.current.as_deref().unwrap_or(""), ids.0, ids.1, ui.input(|i| i.time));
                // Rows above the view that were estimated and are now measured change the height of everything below them. The change is taken out
                // of the space in front of the next row that starts above the view (the overlap or hole it makes is out of sight), so nothing on screen
                // moves this frame, and the scroll offset follows next frame.
                let wanted_jump = scroll_to.is_some() || self.unread_state.scroll;
                let steady = !cold && !self.list_at_bottom && !wanted_jump;
                let mut drift = 0.0f32;
                for (n, p) in shown.iter().copied().enumerate() {
                    let mut row_top = ui.cursor().top();
                    let old = self.row_heights.height(&p.id, || rowcache::raw(p, prev, width));
                    let pending = drift - comp;
                    if steady && pending != 0.0 {
                        // a hole (negative) may reach only up to the top of the view; an overlap (positive) needs the row to start above it
                        let room = clip.top() - row_top;
                        let amount = if pending > 0.0 { if room >= 0.0 { pending } else { 0.0 } } else { pending.max(-room.max(0.0)) };
                        if amount != 0.0 {
                            ui.add_space(-amount);
                            (comp, row_top) = (comp + amount, ui.cursor().top());
                        }
                    }
                    if let Some(d) = self.anchor.shift(&p.id, row_top - content_top + comp) {
                        shift = d;
                    }
                    let wanted = scroll_to == Some(p.id.as_str()) || (line_at == Some(n) && self.unread_state.scroll); // a jump needs its row drawn
                    if !wanted && self.row_heights.culled(old, row_top, clip, margin) {
                        let h = old;
                        ui.allocate_space(vec2(1.0, (h - ui.spacing().item_spacing.y).max(0.0))); // allocate_space adds item spacing itself
                        prev = Some(p);
                        continue;
                    }
                    let (t, pt) = (when(p.create_at), prev.and_then(|q| when(q.create_at)));
                    let new_day = t.map(|d| d.date_naive()) != pt.map(|d| d.date_naive());
                    if prev.is_none() || new_day {
                        ui.add_space(8.0);
                        day_divider(ui, &t.map(|d| settings::day_label(d.date_naive(), now.date_naive())).unwrap_or_default());
                        ui.add_space(8.0);
                    }
                    if line_at == Some(n) {
                        if self.unread_state.scroll {
                            // the channel opened with unread messages: start at the first one. Asked again each frame until the line is at the top
                            // (see below): rows above it are measured on the way and move it.
                            (jumped, line_at_y) = (true, Some((ui.cursor().top(), origin)));
                            ui.scroll_to_cursor_animation(Some(egui::Align::TOP), egui::style::ScrollAnimation::none());
                        }
                        #[cfg(test)]
                        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::NULL.with("t_line"), ui.cursor().top())); // the unread-line test reads it
                        new_messages_line(ui);
                        ui.add_space(4.0);
                    }
                    let grouped = !new_day && line_at != Some(n) && rowcache::grouped(prev, p);
                    // a stable id per post, so widget state (code-block scrolling, copy buttons) does not shift when rows are culled
                    let (open, fade) = (ui.opacity(), self.fresh.alpha(ui.ctx(), &p.id, ui.input(|i| i.time)));
                    ui.set_opacity(open * fade);
                    if p.is_system() {
                        draw_notice(ui, p, &view);
                    } else {
                        fa.actions.push(ui.push_id(&p.id, |ui| draw_post(ui, p, grouped, &view, &mut fa.ask, true)).inner);
                    }
                    ui.set_opacity(open);
                    ui.add_space(self.settings.density.gap(grouped, 14.0));
                    let h = ui.cursor().top() - row_top;
                    #[cfg(test)]
                    ui.ctx().data_mut(|d| d.get_temp_mut_or_default::<Vec<(String, f32)>>(egui::Id::NULL.with("t_rows")).push((p.id.clone(), row_top))); // the scroll-jolt test reads it
                    self.row_heights.insert(p.id.clone(), h);
                    if steady && ui.cursor().top() <= clip.top() {
                        drift += h - old; // entirely above the view
                    }
                    if first_visible.is_none() && row_top + h > clip.top() {
                        first_visible = Some((p.id.clone(), row_top - content_top + comp));
                    }
                    if scroll_to == Some(p.id.as_str()) {
                        jumped = true;
                        ui.scroll_to_rect(egui::Rect::from_x_y_ranges(ui.min_rect().x_range(), row_top..=ui.cursor().top()), Some(egui::Align::Center));
                    }
                    prev = Some(p);
                }
                if std::mem::take(&mut self.unread_state.jump) {
                    jumped = true;
                    ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
                }
                match first_visible {
                    Some((id, y)) if !jumped => self.anchor.set(&id, y),
                    _ => self.anchor.reset(), // a jump moves the view on purpose: no correction against the old place
                }
            });
            #[cfg(test)]
            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::NULL.with("t_list"), (scroll.inner_rect, scroll.state.unclamped_offset().y, scroll.content_size.y))); // the bounce test reads it
            // with a "New messages" line, a way back down once the list is not at the bottom
            let at_bottom = scroll.state.unclamped_offset().y + scroll.inner_rect.height() >= scroll.content_size.y - 8.0;
            self.list_at_bottom = at_bottom;
            if let Some((y, origin)) = line_at_y {
                // done when the line was drawn at the top (egui leaves it 4 points below), is too near the end of the list to get there, or after
                // 30 tries
                self.unread_state.seek += 1;
                if (-1.0..=6.0).contains(&(y - scroll.inner_rect.top())) || (y - origin) + scroll.inner_rect.height() >= scroll.content_size.y || self.unread_state.seek > 30 {
                    self.unread_state.scroll = false;
                } else {
                    ui.ctx().request_repaint();
                }
            }
            if shift == 0.0 {
                shift = comp; // no anchor row to compare (just after a jump): the measured rows above are the whole change
            }
            if shift.abs() > 0.5 && !at_bottom && !jumped {
                self.anchor.fix = Some((scroll.state.unclamped_offset().y + shift).max(0.0));
                ui.ctx().request_repaint();
            }
            if line_at.is_some() && !at_bottom {
                let size = vec2(120.0, 28.0);
                let rect = egui::Rect::from_min_size(egui::pos2(scroll.inner_rect.center().x - size.x / 2.0, scroll.inner_rect.bottom() - size.y - 10.0), size);
                let btn = egui::Button::new(RichText::new("Jump to latest").color(pal().on_accent).strong().size(12.5)).fill(pal().accent).corner_radius(14);
                if ui.put(rect, btn).clicked() {
                    self.unread_state.jump = true;
                    ui.ctx().request_repaint();
                }
            }
        });
        self.placed = slot.and_then(youtube::Slot::take); // where the playing card was drawn (None: its row was not drawn)
    }
}
