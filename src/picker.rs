// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The reaction picker (spec 041): every emoji in scrollable categories with a tab bar, the ones I use most first, the server's custom
//! emoji at the end, and a search over all of them. The list is virtual: only the rows in view are built, so 1900 emoji cost no more than
//! a screenful (and a custom emoji's picture is only asked for when its row scrolls into view).

use super::*;

const COLS: usize = 9;
const CELL: f32 = 38.0;
const ROW_H: f32 = 38.0;
/// The dialog's height besides the list: title, search box, tabs, skin tones and the space between them.
const CHROME_H: f32 = 202.0;
/// The skin tones and the space above them.
const FOOT_H: f32 = 34.0;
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
        let (mut new_tone, mut manage) = (None, false);
        if needs_focus && self.custom.retry() {
            self.cmd(Cmd::CustomEmoji); // the list failed earlier: try again now that someone looks at it
        }
        let screen = ui.ctx().content_rect().size();
        let now = ui.input(|i| i.time);
        let custom = &self.custom;
        let recent: Vec<&'static emoji::Emoji> = self.recent.list.iter().filter_map(|(n, _)| emoji::lookup(n).filter(|e| emoji::offered(e))).take(RECENT_SHOWN).collect();
        let width = COLS as f32 * CELL + 16.0;
        let title = if matches!(post, PickFor::Reaction(_)) { "Add a reaction" } else { "Choose an emoji" };
        // whole rows only: at rest no emoji is cut at the bottom
        let list_h = |room: f32| (room / ROW_H).floor().max(1.0) * ROW_H;
        let resp = crate::dialog::Dialog::new("emoji_picker", title).width(width).height(list_h((screen.y * 0.55).clamp(200.0, 430.0)) + CHROME_H).show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| {
                #[cfg(test)]
                icons::SEEN.with(|s| s.borrow_mut().push(("picker body".into(), ui.max_rect())));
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
                let (rows, tabs, first_hit) = if searching {
                    let (rows, first) = found_rows(&hits, &found, tone);
                    (rows, Vec::new(), first)
                } else {
                    let (rows, tabs) = all_rows(&recent, &all, custom, tone);
                    (rows, tabs, None)
                };

                let jump = if searching { None } else { tab_bar(ui, &tabs, width) };
                ui.add_space(4.0);

                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                if rows.is_empty() {
                    ui.add_space(8.0);
                    if let Some(e) = custom.error() {
                        ui.label(RichText::new(format!("Custom emoji could not be loaded: {}", clean_name(e))).size(12.0).color(pal().faint));
                    } else {
                        ui.label(RichText::new("No emoji match").color(pal().muted));
                    }
                }
                let room = ui.available_height() - FOOT_H; // what the dialog leaves (it is as high as the window allows)
                let height = list_h(room);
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
                #[cfg_attr(not(test), allow(unused_variables))]
                let list = area.show_rows(ui, ROW_H, rows.len(), |ui, range| {
                    for row in &rows[range] {
                        if let Some(p) = draw_row(ui, row, custom, width, now) {
                            chosen = Some(p);
                        }
                    }
                });
                #[cfg(test)]
                icons::SEEN.with(|s| s.borrow_mut().push(("picker list".into(), list.inner_rect)));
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
                ui.add_space(4.0 + (room - height).max(0.0)); // the tones stay at the bottom
                (new_tone, manage) = foot(ui, tone, !matches!(post, PickFor::Status | PickFor::Bookmark));
            });
        });
        if let Some(t) = new_tone {
            let old = self.settings.clone();
            self.settings.skin_tone = t;
            self.write_prefs(serverprefs::diff(&old, &self.settings));
            self.save_settings();
        }
        if manage {
            return self.open_emoji_manage(); // the picker closes
        }
        match chosen {
            Some(Pick::Name(name)) => self.use_emoji(ui.ctx(), post, name),
            None if resp.close => {}
            None => self.picker = Some((post, query, needs_focus || new_tone.is_some())), // a tone click took the focus: back to the search
        }
        if self.custom.has_wants() {
            ui.ctx().request_repaint(); // the pictures are asked for after this frame; make sure there is one
        }
    }

    /// Put the chosen emoji where the picker was opened for.
    fn use_emoji(&mut self, ctx: &egui::Context, post: PickFor, name: String) {
        match post {
            PickFor::Box { thread } => self.emoji_into_box(ctx, thread, &name),
            PickFor::Status => self.cstat_emoji_picked(name),
            PickFor::Bookmark => self.bookmark_emoji_picked(name),
            PickFor::Reaction(post) if valid_emoji_name(&name) => self.toggle_reaction(post, name),
            PickFor::Reaction(_) => self.status = "That emoji cannot be used as a reaction.".into(),
        }
    }
}

/// The lines of a search's answer, and what Enter picks.
fn found_rows<'a>(hits: &'a [&'static emoji::Emoji], found: &[&'a custom_emoji::Emoji], tone: u8) -> (Vec<Row<'a>>, Option<Pick>) {
    let mut rows: Vec<Row> = Vec::new();
    let mut first_hit = hits.first().map(|e| Pick::Name(emoji::toned(e, tone).send.clone()));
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
    (rows, first_hit)
}

/// The lines of the whole list, and where each category starts: (icon, name, first row).
fn all_rows<'a>(recent: &'a [&'static emoji::Emoji], all: &[&'a custom_emoji::Emoji], custom: &custom_emoji::State, tone: u8) -> (Vec<Row<'a>>, Vec<(&'static str, &'static str, usize)>) {
    let (mut rows, mut tabs) = (Vec::new(), Vec::new());
    if !recent.is_empty() {
        tabs.push(("🕘", "Frequently used", rows.len()));
        rows.push(Row::Header("Frequently used".into()));
        rows.extend(recent.chunks(COLS).map(|c| Row::Standard(c, 0)));
    }
    for (g, (title, icon)) in emoji::GROUPS.iter().enumerate() {
        tabs.push((icon, title, rows.len()));
        rows.push(Row::Header((*title).into()));
        rows.extend(emoji::in_group(g).chunks(COLS).map(|c| Row::Standard(c, tone)));
    }
    if !all.is_empty() || custom.error().is_some() || custom.loading() {
        tabs.push(("★", "Custom", rows.len()));
        rows.push(Row::Header(if custom.loading() && all.is_empty() { "Custom (loading…)".into() } else { "Custom".to_string() }));
        rows.extend(all.chunks(COLS).map(|c| Row::Custom(c.to_vec())));
    }
    (rows, tabs)
}

/// Category tabs: a click scrolls the list to that category (the row it starts at is returned).
fn tab_bar(ui: &mut egui::Ui, tabs: &[(&str, &str, usize)], width: f32) -> Option<usize> {
    let mut jump: Option<usize> = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (icon, name, at) in tabs {
            let r = ui.add(egui::Button::new(RichText::new(*icon).size(17.0)).frame(false).min_size(vec2(width / tabs.len().max(1) as f32, 28.0))).on_hover_text(*name);
            crate::a11y::name(&r, name);
            crate::kit::focus_ring(ui, &r);
            if r.clicked() {
                jump = Some(*at);
            }
        }
    });
    jump
}

/// One line of the list; returns the emoji that was clicked.
fn draw_row(ui: &mut egui::Ui, row: &Row, custom: &custom_emoji::State, width: f32, now: f64) -> Option<Pick> {
    let mut picked = None;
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
                        picked = Some(Pick::Name(e.send.clone()));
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
                        picked = Some(Pick::Name(e.name.clone()));
                    }
                }
            });
        }
    }
    picked
}

/// The skin tones, and "Custom emoji…" (`may_manage`); returns the tone that was chosen and whether the custom emoji window was asked for.
fn foot(ui: &mut egui::Ui, tone: u8, may_manage: bool) -> (Option<u8>, bool) {
    let (mut new_tone, mut manage) = (None, false);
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
        if !may_manage {
            return; // never a second window over the dialog that asked
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            manage = ui.add(egui::Button::new(RichText::new("Custom emoji…").size(12.0).color(pal().accent)).frame(false)).clicked();
        });
    });
    (new_tone, manage)
}

/// One square cell of the grid: drawn by `draw` at its centre, highlighted under the pointer, tooltip `tip`. True when clicked.
fn cell(ui: &mut egui::Ui, draw: impl FnOnce(&egui::Painter, egui::Pos2), tip: &str) -> bool {
    // (egui also draws the row below the view: Tab goes from the last row in view to the skin tones, not into it or through 1,900 emoji)
    let hidden = ui.cursor().top() + 1.0 > ui.clip_rect().bottom();
    let (rect, r) = ui.allocate_exact_size(vec2(CELL, ROW_H), if hidden { Sense::hover() } else { Sense::click() });
    if r.hovered() {
        ui.painter().rect_filled(rect.shrink(2.0), CornerRadius::same(6), pal().raised);
    }
    draw(ui.painter(), rect.center());
    crate::kit::focus_ring(ui, &r);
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
    fn the_list_shows_whole_rows_and_the_skin_tones_stay_inside() {
        store::set_demo(); // no config file is written
        for (h, q) in [(360.0, ""), (500.0, ""), (613.0, ""), (800.0, ""), (1000.0, ""), (500.0, "smile"), (800.0, "zzzz"), (613.0, "zzzz")] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let mut a = App::new(ctx.clone(), Default::default(), None);
            a.picker = Some((PickFor::Box { thread: false }, q.into(), true));
            let mut tree = None;
            for _ in 0..4 {
                icons::SEEN.with(|s| s.borrow_mut().clear());
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, h))), ..Default::default() };
                let mut out = ctx.run_ui(input, |ui| a.show_picker(ui));
                out.textures_delta.clear();
                tree = out.platform_output.accesskit_update;
            }
            let get = |name: &str| icons::SEEN.with(|s| s.borrow().iter().rev().find(|(n, _)| n == name).map(|(_, r)| *r)).unwrap();
            let (list, body) = (get("picker list"), get("picker body"));
            assert!((list.height() / ROW_H).fract() < 0.01, "{h} {q}: {} is not whole rows", list.height());
            let tones = tree.unwrap().nodes.iter().find(|(_, n)| n.label() == Some("Medium skin tone")).and_then(|(_, n)| n.bounds()).expect("the tone button");
            assert!(tones.y0 as f32 >= list.bottom() && tones.y1 as f32 <= body.bottom() + 0.5, "{h} {q}: tones {tones:?} under {list:?} in {body:?}");
        }
    }

    #[test]
    fn a_chosen_skin_tone_is_saved_and_used_by_the_next_pick() {
        store::set_demo(); // no config file is written
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut a = App::new(ctx.clone(), Default::default(), None);
        a.me = serde_json::from_value(serde_json::json!({"id": "u1", "username": "tj"})).ok();
        a.boxes.ids[0] = Some(egui::Id::NULL.with("box"));
        a.picker = Some((PickFor::Box { thread: false }, String::new(), true));
        frame(&ctx, &mut a, vec![]);
        let tree = frame(&ctx, &mut a, vec![]).expect("accesskit is on");
        let b = tree.nodes.iter().find(|(_, n)| n.label() == Some("Medium skin tone")).and_then(|(_, n)| n.bounds()).expect("the tone button");
        let pos = egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
        let click = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(&ctx, &mut a, vec![egui::Event::PointerMoved(pos), click(true)]);
        frame(&ctx, &mut a, vec![click(false)]);
        assert_eq!(a.settings.skin_tone, 3);
        assert!(serverprefs::inflight(&a.sp).contains("emoji_skintone"), "sent to the server");
        assert!(a.picker.is_some(), "choosing a tone does not close the picker");

        // search and Enter: the hit goes into the box in that tone
        a.picker = Some((PickFor::Box { thread: false }, "+1".into(), true));
        frame(&ctx, &mut a, vec![]);
        frame(&ctx, &mut a, vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        assert!(a.picker.is_none());
        assert_eq!(a.draft, ":+1_medium_skin_tone: ");
    }
}
