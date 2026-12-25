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
const TONE_NAMES: [&str; 6] = ["No", "Light", "Medium light", "Medium", "Medium dark", "Dark"];

/// One line of the scrolling list.
enum Row<'a> {
    Header(String),
    /// Emoji and the skin tone to show them in (recently used ones keep the tone they were used with).
    Standard(&'a [&'static emoji::Emoji], u8),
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
        let tone = self.settings.skin_tone;
        let mut new_tone = None;
        let mut manage = false;
        if needs_focus && self.custom.retry() {
            self.cmd(Cmd::CustomEmoji); // the list failed earlier: try again now that someone looks at it
        }
        let screen = ui.ctx().content_rect().size();
        let now = ui.input(|i| i.time);
        let custom = &self.custom;
        let recent: Vec<&'static emoji::Emoji> = self.recent.iter().filter_map(|(n, _)| emoji::lookup(n).filter(|e| emoji::offered(e))).take(RECENT_SHOWN).collect();
        let width = COLS as f32 * CELL + 16.0;
        let title = if matches!(post, PickFor::Reaction(_)) { "Add a reaction" } else { "Choose an emoji" };
        let resp = crate::dialog::Dialog::new("emoji_picker", title).width(width).height((screen.y * 0.55).clamp(200.0, 430.0) + 190.0).show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| {
                let r = crate::kit::search_field(ui, ui.make_persistent_id("picker-q"), &mut query, "Search emoji by name", 64);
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
                    first_hit = hits.first().map(|e| Pick::Name(emoji::toned(e, tone).send.clone()));
                    if !hits.is_empty() {
                        rows.push(Row::Header("Results".into()));
                        rows.extend(hits.chunks(COLS).map(|c| Row::Standard(c, tone)));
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
                        rows.extend(recent.chunks(COLS).map(|c| Row::Standard(c, 0)));
                    }
                    for (g, (title, icon)) in emoji::GROUPS.iter().enumerate() {
                        tabs.push((icon, rows.len()));
                        rows.push(Row::Header((*title).into()));
                        rows.extend(emoji::in_group(g).chunks(COLS).map(|c| Row::Standard(c, tone)));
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

                let height = (ui.available_height() - 34.0).max(60.0); // what the dialog leaves (it is as high as the window allows)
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
                            Row::Standard(list, tone) => {
                                ui.horizontal(|ui| {
                                    for e in *list {
                                        let e = emoji::toned(e, *tone);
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
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(crate::kit::caption("Skin tone"));
                    ui.add_space(8.0);
                    let hand = emoji::lookup("hand");
                    for (t, label) in (0u8..).zip(TONE_NAMES) {
                        let glyph = hand.map_or("✋", |h| emoji::toned(h, t).glyph.as_str());
                        let r = ui.add(egui::Button::new(RichText::new(glyph).size(17.0)).selected(t == tone).frame_when_inactive(t == tone));
                        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, t == tone, format!("{label} skin tone")));
                        if r.on_hover_text(format!("{label} skin tone")).clicked() {
                            new_tone = Some(t);
                        }
                    }
                    if matches!(post, PickFor::Status | PickFor::Bookmark) {
                        return; // never a second window over the dialog that asked
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        manage = ui.add(egui::Button::new(RichText::new("Custom emoji…").size(12.0).color(pal().accent)).frame(false)).clicked();
                    });
                });
            });
        });
        if let Some(t) = new_tone {
            let old = self.settings;
            self.settings.skin_tone = t;
            self.write_prefs(serverprefs::diff(&old, &self.settings));
            self.save_settings();
        }
        if manage {
            return self.open_emoji_manage(); // the picker closes
        }
        match chosen {
            Some(Pick::Name(name)) => match post {
                PickFor::Box { thread } => self.emoji_into_box(ui.ctx(), thread, &name),
                PickFor::Status => self.cstat_emoji_picked(name),
                PickFor::Bookmark => self.bookmark_emoji_picked(name),
                PickFor::Reaction(post) if valid_emoji_name(&name) => self.toggle_reaction(post, name),
                PickFor::Reaction(_) => self.status = "That emoji cannot be used as a reaction.".into(),
            },
            None if resp.close => {}
            None => self.picker = Some((post, query, needs_focus || new_tone.is_some())), // a tone click took the focus: back to the search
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

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &egui::Context, a: &mut App, events: Vec<egui::Event>) -> Option<egui::accesskit::TreeUpdate> {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 800.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| a.show_picker(ui));
        out.textures_delta.clear();
        out.platform_output.accesskit_update
    }

    #[test]
    fn a_chosen_skin_tone_is_saved_and_used_by_the_next_pick() {
        store::set_demo(); // no config file is written
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut a = App::new(ctx.clone(), Default::default(), None);
        a.me = serde_json::from_value(serde_json::json!({"id": "u1", "username": "tj"})).ok();
        a.box_ids[0] = Some(egui::Id::NULL.with("box"));
        a.picker = Some((PickFor::Box { thread: false }, String::new(), true));
        frame(&ctx, &mut a, vec![]);
        let tree = frame(&ctx, &mut a, vec![]).expect("accesskit is on");
        let b = tree.nodes.iter().find(|(_, n)| n.label() == Some("Medium skin tone")).and_then(|(_, n)| n.bounds()).expect("the tone button");
        let pos = egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
        let click = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(&ctx, &mut a, vec![egui::Event::PointerMoved(pos), click(true)]);
        frame(&ctx, &mut a, vec![click(false)]);
        assert_eq!(a.settings.skin_tone, 3);
        assert!(serverprefs::inflight(&a.sp).contains("emoji"), "sent to the server");
        assert!(a.picker.is_some(), "choosing a tone does not close the picker");

        // search and Enter: the hit goes into the box in that tone
        a.picker = Some((PickFor::Box { thread: false }, "+1".into(), true));
        frame(&ctx, &mut a, vec![]);
        frame(&ctx, &mut a, vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        assert!(a.picker.is_none());
        assert_eq!(a.draft, ":+1_medium_skin_tone: ");
    }
}
