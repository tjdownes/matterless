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
                            let (rect, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
                            let active = i == self.team;
                            let badge = if active { teams::Badge::None } else { teams::badge(self.team_unread.get(&t.id)) };
                            let icon = match self.team_icons.get(&t.id) {
                                Some((_, PicState::Ready(tex))) => Some(tex),
                                _ => None,
                            };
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
                            let label = teams::tip(&t.display_name, badge);
                            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label.clone()));
                            let resp = resp.on_hover_text(label);
                            if resp.clicked() {
                                fa.pick_team = Some(i);
                            }
                            if resp.secondary_clicked() {
                                fa.ask_role = Some(i);
                            }
                            let admin = self.team_admin.get(&t.id) == Some(&true);
                            resp.context_menu(|ui| {
                                if let Some(a) = teams::team_menu(ui, admin, false) {
                                    fa.team_menu_act = Some((i, a));
                                }
                            });
                            ui.add_space(4.0);
                        }
                        let (rect, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
                        ui.painter().rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.0, pal().border), StrokeKind::Inside);
                        ui.painter().text(rect.center(), Align2::CENTER_CENTER, "+", FontId::proportional(20.0), pal().muted);
                        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Create or join a team"));
                        let resp = resp.on_hover_text("Create or join a team");
                        egui::Popup::menu(&resp).id(egui::Id::NULL.with("rail_plus")).show(|ui| {
                            if let Some(a) = teams::plus_menu(ui) {
                                fa.team_menu_act = Some((self.team, a));
                            }
                        });
                    });
                });
        });
    }
}
