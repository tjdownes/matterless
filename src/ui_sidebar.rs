// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The sidebar panel of `App::main_ui`, in parts.

use super::*;

impl App {
    /// The sidebar panel: header, icon row, the channel lists and the account footer.
    pub(crate) fn sidebar(&mut self, ui: &mut egui::Ui, fa: &mut FrameActs) {
        let blocked_hint = notify::show_blocked_hint(self.alerts, notify::delivery_failed());
        let blocked_extra = if blocked_hint { 42.0 } else { 0.0 }; // room for the up to three-line hint under the Alerts switch
        settings::sidebar_colors(ui, |ui| {
            egui::Panel::left("sidebar").exact_size(260.0).resizable(false).frame(egui::Frame::new().fill(pal().panel)).show(ui, |ui| {
                self.sidebar_head(ui, fa);
                self.sidebar_scroll(ui, fa, blocked_extra);
                self.sidebar_foot(ui, fa, blocked_extra, blocked_hint);
            });
        });
    }

    /// Team name, the "+" menu, About and the row of Jump, Threads, Browse and Saved.
    pub(crate) fn sidebar_head(&mut self, ui: &mut egui::Ui, fa: &mut FrameActs) {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), SIDEBAR_HEAD), Sense::hover());
            self.team_name_menu(ui, rect);
            // the "+" sits between the team name (cut with "…" to what is left) and About
            let plus = egui::Rect::from_min_size(rect.right_top() + vec2(-94.0, 14.0), vec2(28.0, 28.0));
            let pr = ui.interact(plus, ui.make_persistent_id("side-plus"), Sense::click());
            pr.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Create or browse"));
            #[cfg(test)]
            icons::SEEN.with(|s| s.borrow_mut().push(("Create or browse".into(), plus)));
            let hot = pr.hovered() || pr.has_focus() || egui::Popup::is_id_open(ui.ctx(), pr.id.with("menu"));
            if hot {
                ui.painter().rect_filled(plus, 6, pal().strong.gamma_multiply(0.10));
            }
            if pr.has_focus() {
                ui.painter().rect_stroke(plus.shrink(1.0), 6, Stroke::new(2.0, pal().accent), egui::StrokeKind::Inside);
            }
            ui.painter().text(plus.center(), Align2::CENTER_CENTER, "+", FontId::proportional(20.0), if hot { pal().text } else { pal().muted });
            let pr = pr.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Create or browse channels, direct messages");
            if self.demo_opens("plusmenu") {
                egui::Popup::open_id(ui.ctx(), pr.id.with("menu")); // (a screenshot scene)
            }
            let mut head_acts = SideActs::default();
            if self.menus_blocked() {
                egui::Popup::close_id(ui.ctx(), pr.id.with("menu"));
            } else {
                egui::Popup::menu(&pr).id(pr.id.with("menu")).show(|ui| self.plus_menu(ui, true, &mut head_acts));
            }
            if head_acts.plus.is_some() {
                fa.plus_act = head_acts.plus;
            }
            let about_btn = egui::Button::new(RichText::new("About").size(12.0).color(pal().faint)).frame(false);
            if widgets::put_at(ui, egui::Rect::from_min_size(rect.right_top() + vec2(-62.0, 15.0), vec2(52.0, 26.0)), about_btn).on_hover_text("Version, licence and notices").clicked() {
                self.about = true;
            }
            ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, pal().border));

            let open = [self.unread_only, self.switcher.is_some(), self.threads.open, self.chans.is_some(), self.pins.saved.is_some()];
            match icons::top_row(ui, self.threads.badge(), open, self.settings.top_labels).0 {
                Some(icons::Top::Unread) => self.unread_only = !self.unread_only,
                Some(icons::Top::Jump) => self.switcher = Some(Switcher::default()),
                Some(icons::Top::Threads) => fa.open_threads = true,
                Some(icons::Top::Browse) => fa.open_chans = true,
                Some(icons::Top::Saved) => fa.open_saved = true,
                None => {}
            }
    }

    /// The lists (or the server categories), which take all the room above the footer.
    pub(crate) fn sidebar_scroll(&mut self, ui: &mut egui::Ui, fa: &mut FrameActs, blocked_extra: f32) {
            let [favs, unreads, chans, dms] = if self.cats.active() { Default::default() } else { self.sidebar_lists() };

            let mut fold_toggled = None;
            // the list takes all the room that is left above the footer, so the footer sits at the bottom whatever the list length
            egui::ScrollArea::vertical().max_height((ui.available_height() - SIDEBAR_FOOT - blocked_extra).max(40.0)).auto_shrink([false, false]).show(ui, |ui| {
                ui.add_space(2.0);
                self.sidebar_entries(ui, fa);
                let mut acts = SideActs::default();
                if self.cats.active() {
                    self.cats_sidebar(ui, &mut acts);
                } else {
                    if self.unread_only && !self.channels.is_empty() && !self.teams.is_empty() && [&favs, &unreads, &chans, &dms].iter().all(|l| l.is_empty()) {
                        ui.add_space(10.0);
                        ui.label(RichText::new("  No unread channels").size(12.0).color(pal().muted));
                    }
                    let groups = [("Favorites", &favs, settings::FOLD_FAVORITES), ("Unreads", &unreads, 0), ("Channels", &chans, settings::FOLD_CHANNELS), ("Direct messages", &dms, settings::FOLD_DIRECT)];
                    for (title, list, bit) in groups {
                        if list.is_empty() && (title == "Unreads" || title == "Favorites" || self.unread_only) {
                            continue;
                        }
                        let mut open_t = 1.0;
                        if bit == 0 {
                            section(ui, title); // every channel here is unread, so there is nothing to fold
                        } else {
                            let folded = self.settings.fold_mask & bit != 0;
                            let mentions: i64 = list.iter().filter_map(|(_, c)| self.unread.get(&c.id)).map(|u| u.1).sum();
                            let (r, t, plus, more) = categories::cat_header_plus(ui, title, folded, mentions, (title == "Direct messages").then_some(categories::DM_PLUS), !self.menus_blocked(), false);
                            acts.open_dm |= plus;
                            open_t = t;
                            if (self.demo_opens("catmenu") && title == "Direct messages") || (self.demo_opens("catmenu2") && title == "Channels") {
                                egui::Popup::open_id(ui.ctx(), sidebar::menu_id(r.id)); // (a screenshot scene)
                            }
                            let mut menu = |ui: &mut egui::Ui| self.section_menu(ui, title, bit, list, &mut acts);
                            if let Some(b) = more {
                                egui::Popup::menu(&b).id(sidebar::menu_id(r.id)).show(&mut menu);
                            }
                            if !self.menus_blocked() {
                                rowmenu::key_opens(ui, &r);
                                r.context_menu(&mut menu);
                            }
                            if r.on_hover_text("Click, or press Enter or Space, to fold or unfold").clicked() {
                                fold_toggled = Some(bit);
                            }
                        }
                        let current = self.current.as_deref();
                        categories::fold_list(ui, egui::Id::NULL.with(("fold", bit)), open_t, list, |(_, c)| bit == 0 || self.unread.contains_key(&c.id) || current == Some(&c.id), |(_, c)| &c.id, |ui, (l, c)| self.chan_row(ui, l, c, None, &mut acts));
                        if bit == settings::FOLD_CHANNELS && open_t > 0.0 && !self.unread_only {
                            self.add_channels_row(ui, &mut acts);
                        }
                    }

                }
                fa.pick_channel = acts.pick.or(fa.pick_channel.take());
                fa.toggle_fav = acts.toggle_fav.or(fa.toggle_fav.take());
                fa.toggle_muted = acts.toggle_muted.or(fa.toggle_muted.take());
                fa.open_notif = acts.open_notif.or(fa.open_notif.take());
                fa.cat_act = acts.cat;
                fa.row_act = acts.row;
                fa.sec_act = acts.sec;
                fa.open_dm |= acts.open_dm;
                fa.plus_act = acts.plus.or(fa.plus_act);
            });
            if let Some(bit) = fold_toggled {
                self.settings.fold_mask ^= bit;
                self.save_settings();
            }
    }

    /// The footer: the account menu, the alerts, settings and sign-out buttons and the blocked-notifications hint.
    pub(crate) fn sidebar_foot(&mut self, ui: &mut egui::Ui, fa: &mut FrameActs, blocked_extra: f32, blocked_hint: bool) {
            let (foot, _) = ui.allocate_exact_size(vec2(ui.available_width(), SIDEBAR_FOOT + blocked_extra), Sense::hover());
            ui.painter().hline(foot.x_range(), foot.top(), Stroke::new(1.0, pal().border));
            let name = self.me.as_ref().map_or("", |m| m.username.as_str());
            let a = egui::Rect::from_min_size(foot.left_top() + vec2(14.0, 10.0), vec2(28.0, 28.0));
            let mut new_status: Option<&str> = None;
            let mut open_profile = false;
            let mut open_admin = false;
            let (mut new_dnd, mut open_custom, mut clear_custom) = (None, false, false);
            let my_custom = self.my_custom().map(custom_status::line).unwrap_or_default();
            let has_custom = self.my_custom().is_some();
            let dnd_end = self.dnd_label().unwrap_or_default();
            if !self.avatars.contains_key(self.my_id()) {
                self.want_avatars.borrow_mut().push(self.my_id().to_string());
            }
            // the picture, its presence dot and the name are one button that opens the account menu
            let row = egui::Rect::from_min_max(foot.left_top() + vec2(8.0, 4.0), egui::pos2(foot.right() - 8.0, foot.top() + 44.0));
            let mine = self.presence.get(self.my_id()).copied().unwrap_or(Presence::Online);
            let (fill, label) = match mine {
                Presence::Online => (pal().online, "Online"),
                Presence::Away => (pal().away, "Away"),
                Presence::Dnd => (pal().busy, "Do not disturb"),
                Presence::Offline => (pal().faint, "Offline"),
            };
            let r = ui.interact(row, ui.make_persistent_id("my-account"), Sense::click());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Account menu, {name}, status {label}")));
            let r = r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(if !has_custom { "Account menu".to_string() } else { format!("{my_custom}\nAccount menu") });
            if r.hovered() || r.has_focus() {
                ui.painter().rect_filled(row, CornerRadius::same(8), pal().raised);
            }
            if r.has_focus() {
                ui.painter().rect_stroke(row, CornerRadius::same(8), Stroke::new(2.0, pal().accent), egui::StrokeKind::Inside);
            }
            avatar_at(ui, a, self.my_id(), name, avatar_texture(&self.avatars, self.my_id()));
            let dot = a.right_bottom() - vec2(3.0, 3.0);
            ui.painter().circle_filled(dot, 6.0, if r.hovered() { pal().raised } else { pal().panel });
            if mine == Presence::Offline {
                ui.painter().circle_stroke(dot, 4.0, Stroke::new(1.5, fill));
            } else {
                ui.painter().circle_filled(dot, 4.5, fill);
            }
            if self.me.is_some() {
              egui::Popup::menu(&r).show(|ui| {
                for (text, value) in [("Online", "online"), ("Away", "away"), ("Offline", "offline")] {
                    if ui.button(text).clicked() {
                        new_status = Some(value);
                    }
                }
                ui.menu_button(if dnd_end.is_empty() { "Do not disturb".to_string() } else { format!("Do not disturb until {dnd_end}") }, |ui| {
                    for d in custom_status::DndFor::ALL {
                        if ui.button(d.label()).clicked() {
                            new_dnd = Some(d);
                            ui.close();
                        }
                    }
                });
                ui.separator();
                if ui.button(if !has_custom { "Set a custom status…".to_string() } else { format!("{my_custom}  (change)") }).clicked() {
                    open_custom = true;
                    ui.close();
                }
                if has_custom && ui.button("Clear custom status").clicked() {
                    clear_custom = true;
                    ui.close();
                }
                ui.separator();
                if ui.button("Your profile…").clicked() {
                    open_profile = true;
                    ui.close();
                }
                if self.admin_entry() && ui.button("Admin console…").clicked() {
                    open_admin = true;
                    ui.close();
                }
              });
            }
            let my_emoji = self.my_custom().map_or("", |c| custom_status::glyph(&c.emoji));
            let room = row.right() - 8.0 - (foot.left() + 52.0) - if my_emoji.is_empty() { 0.0 } else { 22.0 };
            let mut job = egui::text::LayoutJob::simple_singleline(name.to_string(), FontId::proportional(13.0), pal().text);
            job.wrap = egui::text::TextWrapping { max_width: room, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
            let galley = ui.painter().layout_job(job);
            let name_rect = egui::Align2::LEFT_CENTER.anchor_size(foot.left_top() + vec2(52.0, 24.0), galley.size());
            ui.painter().galley(name_rect.min, galley, pal().text);
            if !my_emoji.is_empty() {
                ui.painter().text(name_rect.right_center() + vec2(5.0, 0.0), Align2::LEFT_CENTER, my_emoji, FontId::proportional(13.0), pal().text);
            }
            if let Some(end) = self.my_custom().and_then(|c| c.expires) {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs((end - chrono::Utc::now().timestamp()).clamp(1, 60) as u64)); // so it disappears when it ends
            }
            if open_profile {
                self.open_my_profile();
            }
            if open_admin {
                self.open_admin();
            }
            if open_custom {
                self.open_cstat_dialog();
            }
            if clear_custom {
                self.clear_custom();
            }
            if let Some(d) = new_dnd {
                self.set_dnd(d);
            }
            if let Some(s) = new_status {
                self.dnd_cleared();
                self.my_status_set = Some(std::time::Instant::now());
                self.presence.insert(self.my_id().to_string(), Presence::parse(s)); // shown at once; the server's answer or a refresh corrects it
                let me = self.my_id().to_string();
                self.cmd(Cmd::SetStatus(me, s.to_string()));
            }
            // second row: small icon buttons, right-aligned: desktop alerts, settings, sign out
            let row2 = egui::Rect::from_min_size(foot.left_top() + vec2(0.0, 50.0), vec2(foot.width(), 30.0));
            ui.painter().hline(egui::Rangef::new(foot.left() + 14.0, foot.right() - 14.0), foot.top() + 47.0, Stroke::new(1.0, pal().border));
            {
                // left to right in the order they are drawn, so Tab follows the picture; the group is pushed to the right edge
                let group = egui::Rect::from_min_size(egui::pos2(row2.right() - 10.0 - 88.0, row2.top() + 1.0), vec2(88.0, 28.0));
                let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(group).layout(egui::Layout::left_to_right(egui::Align::Center)));
                ui.spacing_mut().item_spacing.x = 2.0;
                let tip = if self.alerts { "Desktop alerts are on. Click to turn them off" } else { "Desktop alerts are off. Click to turn them on" };
                let tip = format!("{tip}. Which messages notify you is set in Settings > Notifications and per channel; unread badges are not affected.");
                if icons::toggle(ui, if self.alerts { Icon::Bell } else { Icon::BellOff }, "Desktop alerts", &tip, self.alerts, egui::Role::CheckBox).clicked() {
                    fa.toggle_alerts = true;
                }
                if icons::action(ui, Icon::Gear, "Settings", &format!("Settings ({}+,)", icons::MOD)).clicked() {
                    self.settings_open = Some(settings::Tab::default());
                }
                if icons::action(ui, Icon::SignOut, "Sign out", "Sign out").clicked() {
                    fa.sign_out = true;
                }
            }
            if blocked_hint {
                let text = if cfg!(target_os = "macos") { "macOS may be blocking notifications: check System Settings > Notifications." } else { "Notifications may be blocked: check your system settings." };
                let g = ui.painter().layout(text.to_string(), FontId::proportional(10.5), pal().muted, foot.width() - 28.0);
                ui.painter().galley(egui::pos2(foot.left() + 14.0, row2.bottom() + 1.0), g, pal().muted);
            }
    }
}
