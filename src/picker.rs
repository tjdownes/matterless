// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The reaction picker (spec 041): every emoji in scrollable categories with a tab bar, the ones I use most first, the server's custom
//! emoji at the end, and a search over all of them. The list is virtual: only the rows in view are built, so 1900 emoji cost no more than
//! a screenful (and a custom emoji's picture is only asked for when its row scrolls into view).

use super::*;

const COLS: usize = 9;
const CELL: f32 = 38.0;
const ROW_H: f32 = 38.0;
const RECENT_SHOWN: usize = COLS * 2;

/// One line of the scrolling list.
enum Row<'a> {
    Header(String),
    Standard(&'a [&'static emoji::Emoji]),
    Custom(Vec<&'a custom_emoji::Emoji>),
}

/// What a click picked.
enum Pick {
    Name(String),
}

impl App {
    /// The emoji picker. Choosing one toggles my reaction on the message; Enter picks the first search hit; Esc closes.
    pub fn show_picker(&mut self, ui: &mut egui::Ui) {
        let Some((post, mut query, mut needs_focus)) = self.picker.take() else { return };
        let mut chosen: Option<Pick> = None;
        if needs_focus && self.custom.retry() {
            self.cmd(Cmd::CustomEmoji); // the list failed earlier: try again now that someone looks at it
        }
        let screen = ui.ctx().content_rect().size();
        let now = ui.input(|i| i.time);
        let custom = &self.custom;
        let recent: Vec<&'static emoji::Emoji> = self.recent.iter().filter_map(|(n, _)| emoji::lookup(n)).take(RECENT_SHOWN).collect();
        let resp = egui::Modal::new(ui.make_persistent_id("emoji_picker"))
            .frame(egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border)).corner_radius(12).inner_margin(Margin::same(14)))
            .show(ui.ctx(), |ui| {
                let width = COLS as f32 * CELL + 16.0;
                ui.set_width(width);
                ui.label(RichText::new(if post.is_empty() || post.starts_with('\u{1}') { "Choose an emoji" } else { "Add a reaction" }).strong().size(15.0));
                let r = ui.add(egui::TextEdit::singleline(&mut query).hint_text("Search emoji by name").desired_width(width));
                if std::mem::take(&mut needs_focus) {
                    r.request_focus();
                }
                let q = query.trim().trim_matches(':').to_lowercase();
                let searching = !q.is_empty();

                // what the list shows (kept here so the rows can borrow from it)
                let hits = if searching { emoji::search(&q, 300) } else { Vec::new() };
                let found = if searching { custom.search(&q, 100) } else { Vec::new() };
                let all = if searching { Vec::new() } else { custom.first(usize::MAX) };
                // the lines of the list, and where each category starts
                let mut rows: Vec<Row> = Vec::new();
                let mut tabs: Vec<(&str, usize)> = Vec::new(); // (icon, first row)
                let mut first_hit: Option<Pick> = None;
                if searching {
                    first_hit = hits.first().map(|e| Pick::Name(e.send.clone()));
                    if !hits.is_empty() {
                        rows.push(Row::Header("Results".into()));
                        rows.extend(hits.chunks(COLS).map(Row::Standard));
                    }
                    if first_hit.is_none() {
                        first_hit = found.first().map(|e| Pick::Name(e.name.clone()));
                    }
                    if !found.is_empty() {
                        rows.push(Row::Header("Custom".into()));
                        rows.extend(found.chunks(COLS).map(|c| Row::Custom(c.to_vec())));
                    }
                } else {
                    if !recent.is_empty() {
                        tabs.push(("🕘", rows.len()));
                        rows.push(Row::Header("Frequently used".into()));
                        rows.extend(recent.chunks(COLS).map(Row::Standard));
                    }
                    for (g, (title, icon)) in emoji::GROUPS.iter().enumerate() {
                        tabs.push((icon, rows.len()));
                        rows.push(Row::Header((*title).into()));
                        rows.extend(emoji::in_group(g).chunks(COLS).map(Row::Standard));
                    }
                    if !all.is_empty() || custom.error().is_some() || custom.loading() {
                        tabs.push(("★", rows.len()));
                        rows.push(Row::Header(if custom.loading() && all.is_empty() { "Custom (loading…)".into() } else { "Custom".to_string() }));
                        rows.extend(all.chunks(COLS).map(|c| Row::Custom(c.to_vec())));
                    }
                }

                // category tabs: a click scrolls the list to that category
                let mut jump: Option<usize> = None;
                if !searching {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for (icon, at) in &tabs {
                            if ui.add(egui::Button::new(RichText::new(*icon).size(17.0)).frame(false).min_size(vec2(width / tabs.len().max(1) as f32, 28.0))).clicked() {
                                jump = Some(*at);
                            }
                        }
                    });
                }
                ui.add_space(4.0);

                let height = (screen.y * 0.55).clamp(200.0, 430.0);
                let mut area = egui::ScrollArea::vertical().max_height(height).auto_shrink([false, false]);
                // a different query is a different list: start it at the top (browsing and searching share one scroll position)
                let qid = ui.make_persistent_id("picker-last-query");
                let changed = ui.data_mut(|d| d.get_temp::<String>(qid).as_deref() != Some(q.as_str()));
                if changed {
                    ui.data_mut(|d| d.insert_temp(qid, q.clone()));
                    area = area.vertical_scroll_offset(0.0);
                }
                if let Some(at) = jump {
                    area = area.vertical_scroll_offset(at as f32 * ROW_H);
                }
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                if rows.is_empty() {
                    ui.add_space(8.0);
                    if let Some(e) = custom.error() {
                        ui.label(RichText::new(format!("Custom emoji could not be loaded: {}", clean_name(e))).size(12.0).color(pal().faint));
                    } else {
                        ui.label(RichText::new("No emoji match").color(pal().muted));
                    }
                }
                area.show_rows(ui, ROW_H, rows.len(), |ui, range| {
                    for row in &rows[range] {
                        match row {
                            Row::Header(t) => {
                                let (rect, _) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::hover());
                                ui.painter().text(rect.left_center() + vec2(4.0, 6.0), Align2::LEFT_CENTER, t, FontId::proportional(12.0), pal().muted);
                            }
                            Row::Standard(list) => {
                                ui.horizontal(|ui| {
                                    for e in *list {
                                        if cell(ui, |p, c| { p.text(c, Align2::CENTER_CENTER, e.glyph.as_str(), FontId::proportional(23.0), pal().text); }, &format!(":{}:", e.send)) {
                                            chosen = Some(Pick::Name(e.send.clone()));
                                        }
                                    }
                                });
                            }
                            Row::Custom(list) => {
                                ui.horizontal(|ui| {
                                    for e in list {
                                        let tex = custom.texture_at(&e.name, now, true); // asks for the picture the first time this row is in view
                                        let hit = cell(
                                            ui,
                                            |p, c| match tex {
                                                Some(t) => {
                                                    let (w, h) = media::fit_size(t.resolution()[0] as i64, t.resolution()[1] as i64, 26.0, 26.0);
                                                    p.image(t.id(), egui::Rect::from_center_size(c, vec2(w, h)), egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                                                }
                                                None => {
                                                    p.text(c, Align2::CENTER_CENTER, "…", FontId::proportional(14.0), pal().faint); // loading, or no picture (an animated GIF)
                                                }
                                            },
                                            &match custom.id(&e.name).and_then(|id| embeds::why(&format!("emoji:{id}"))) {
                                                Some(why) => format!(":{}: could not be loaded: {why}", e.name),
                                                None => format!(":{}:", e.name),
                                            },
                                        );
                                        if hit {
                                            chosen = Some(Pick::Name(e.name.clone()));
                                        }
                                    }
                                });
                            }
                        }
                    }
                });
                // Enter in the search box picks the best hit
                // (a single-line text box gives up focus when Enter is pressed: that is the moment to look for it)
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    if searching && chosen.is_none() {
                        chosen = first_hit;
                    }
                    if chosen.is_none() {
                        r.request_focus(); // nothing to pick: keep typing
                    }
                }
                if !searching {
                    ui.add_space(4.0);
                    ui.label(RichText::new("Scroll, use the tabs above, or type to search").size(11.0).color(pal().faint));
                }
            });
        match chosen {
            Some(Pick::Name(name)) if post == EMOJI_CHANNEL || post == EMOJI_THREAD => self.emoji_into_box(ui.ctx(), post == EMOJI_THREAD, &name),
            Some(Pick::Name(name)) if post.is_empty() => self.cstat_emoji_picked(name), // an empty post id: the custom status window asked
            Some(Pick::Name(name)) if valid_emoji_name(&name) => self.toggle_reaction(post, name),
            Some(Pick::Name(_)) => self.status = "That emoji cannot be used as a reaction.".into(),
            None if resp.should_close() => {}
            None => self.picker = Some((post, query, needs_focus)),
        }
        if self.custom.has_wants() {
            ui.ctx().request_repaint(); // the pictures are asked for after this frame; make sure there is one
        }
    }
}

/// One square cell of the grid: drawn by `draw` at its centre, highlighted under the pointer, tooltip `tip`. True when clicked.
fn cell(ui: &mut egui::Ui, draw: impl FnOnce(&egui::Painter, egui::Pos2), tip: &str) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(CELL, ROW_H), Sense::click());
    if r.hovered() {
        ui.painter().rect_filled(rect.shrink(2.0), CornerRadius::same(6), pal().raised);
    }
    draw(ui.painter(), rect.center());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    r.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}
