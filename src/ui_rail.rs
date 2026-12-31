// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The team rail at the far left.

use super::*;

impl App {
    /// The team rail: a square per team, with its unread badge and context menu, and the "+" to create or join one.
    pub(crate) fn rail(&mut self, ui: &mut egui::Ui, fa: &mut FrameActs) {
        settings::sidebar_colors(ui, |ui| {
            egui::Panel::left("rail")
                .exact_size(64.0)
                .resizable(false)
                .frame(egui::Frame::new().fill(pal().rail).inner_margin(Margin::symmetric(12, 14)))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
                        ui.add_space(6.0); // room for the first badge, which sticks out above its square
                        for (i, t) in self.teams.iter().enumerate() {
                            let (rect, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click_and_drag());
                            let active = i == self.team;
                            let badge = if active { teams::Badge::None } else { teams::badge(self.team_state.unread.get(&t.id)) };
                            let icon = match self.pics.team_icons.get(&t.id) {
                                Some((_, PicState::Ready(tex))) => Some(tex),
                                _ => None,
                            };
                            tether::mark(ui, "team", &t.id, rect);
                            ui.painter().rect_filled(rect, CornerRadius::same(10), if active { pal().raised } else { pal().panel });
                            let hovered = resp.hovered();
                            match icon {
                                Some(tex) => egui::Image::new((tex.id(), rect.size())).corner_radius(10).paint_at(ui, rect),
                                None => {
                                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, initials(&t.display_name), FontId::proportional(14.0), pal().text);
                                }
                            }
                            let p = ui.painter();
                            // the active team has a 2 px accent ring (with a picture the bar at the left is easy to miss); hover darkens the border
                            let ring = if active { Stroke::new(2.0, pal().accent) } else if hovered { Stroke::new(1.5, pal().muted) } else { Stroke::new(1.0, pal().border) };
                            p.rect_stroke(rect, CornerRadius::same(10), ring, StrokeKind::Inside);
                            if active {
                                p.rect_filled(egui::Rect::from_min_size(rect.left_top() + vec2(-10.0, 10.0), vec2(4.0, 20.0)), CornerRadius::same(2), pal().accent);
                            }
                            match badge {
                                teams::Badge::None => {}
                                teams::Badge::Dot => {
                                    p.circle_filled(rect.right_top() + vec2(-3.0, 3.0), 5.0, pal().text);
                                    p.circle_stroke(rect.right_top() + vec2(-3.0, 3.0), 5.0, Stroke::new(1.0, pal().rail));
                                }
                                teams::Badge::Mentions(n) => {
                                    let at = rect.right_top() + vec2(-4.0, 4.0);
                                    p.circle_filled(at, 8.0, pal().badge_bg);
                                    p.text(at, Align2::CENTER_CENTER, teams::badge_text(n), FontId::proportional(if n > 9 { 8.5 } else { 10.0 }), pal().on_badge);
                                }
                            }
                            kit::focus_ring(ui, &resp);
                            let label = teams::tip(&t.display_name, badge);
                            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{label}, drag to reorder, or use the menu")));
                            // drag to reorder: a line shows where it lands; Escape cancels (egui drops the payload)
                            if !self.any_modal() {
                                resp.dnd_set_drag_payload(teams::DraggedTeam(t.id.clone()));
                                if let Some(d) = egui::DragAndDrop::payload::<teams::DraggedTeam>(ui.ctx())
                                    && let Some(at) = ui.ctx().pointer_interact_pos().filter(|at| rect.expand(2.0).contains(*at))
                                {
                                    let after = at.y >= rect.center().y;
                                    let y = if after { rect.bottom() + 2.0 } else { rect.top() - 2.0 };
                                    ui.painter().hline(rect.x_range(), y, Stroke::new(2.0, pal().accent));
                                    if ui.input(|i| i.pointer.any_released()) {
                                        fa.move_team = Some((d.0.clone(), i + usize::from(after)));
                                    }
                                }
                            }
                            let resp = resp.on_hover_text(label);
                            if resp.clicked() {
                                fa.pick_team = Some(i);
                            }
                            if resp.secondary_clicked() {
                                fa.ask_role = Some(i);
                            }
                            let admin = self.team_state.admin.get(&t.id) == Some(&true);
                            let mut menu = |ui: &mut egui::Ui| {
                                for (text, slot, on) in [("Move up", i.wrapping_sub(1), i > 0), ("Move down", i + 2, i + 1 < self.teams.len())] {
                                    if ui.add_enabled(on, egui::Button::new(text)).clicked() {
                                        fa.move_team = Some((t.id.clone(), slot));
                                        ui.close();
                                    }
                                }
                                if let Some(a) = teams::team_menu(ui, admin, false) {
                                    fa.team_menu_act = Some((i, a));
                                }
                            };
                            resp.context_menu(&mut menu);
                            // the keyboard's copy of the same menu (a click must not open it)
                            if rowmenu::key_opens(ui, &resp) {
                                fa.ask_role = Some(i);
                            }
                            egui::Popup::menu(&resp).id(sidebar::menu_id(resp.id)).open_memory(None).show(&mut menu);
                            ui.add_space(4.0);
                        }
                        let (rect, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
                        ui.painter().rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.0, pal().border), StrokeKind::Inside);
                        ui.painter().text(rect.center(), Align2::CENTER_CENTER, "+", FontId::proportional(20.0), pal().muted);
                        kit::focus_ring(ui, &resp);
                        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Create or join a team"));
                        let resp = resp.on_hover_text("Create or join a team");
                        egui::Popup::menu(&resp).id(egui::Id::NULL.with("rail_plus")).show(|ui| {
                            if let Some(a) = teams::plus_menu(ui) {
                                fa.team_menu_act = Some((self.team, a));
                            }
                        });
                        self.server_button(ui);
                        a11y::reveal(ui);
                    });
                });
        });
        self.server_dialog(ui);
    }
}
