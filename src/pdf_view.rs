// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The PDF panel of the file viewer: pages, zoom, search, selecting and copying text. It asks for one thing at a time (`next_job`) and never
//! enlarges a drawn page: at another zoom, or scrolled past what is drawn, that part is drawn anew at its real size. Until it is there, the
//! old one stands in for it.

use crate::api::CancelOnDrop;
use crate::icons::Icon;
use crate::pdf::{Answer, Ask, NO_HELPER, helper};
use crate::pdf_proto::{FULL_MAX, part};
use crate::pdf_text::{Span, Text};
use crate::post_view::clean_to;
use crate::settings::pal;
use crate::video_proto::MAX_SIDE;
use eframe::egui::{self, Align, Color32, CursorIcon, Event, Key, Modifiers, Rect, Sense, TextureHandle, Vec2, emath::GuiRounding, pos2, vec2};
use std::collections::{HashMap, VecDeque};

/// Pages beyond this are not offered.
const PAGES_MAX: usize = 5000;
/// Drawn pages and their text kept, for paging back and forth.
const CACHE_BYTES: usize = 64 << 20;
/// Text kept for the search; the pages after that are not searched.
const TEXT_BYTES: usize = 32 << 20;
/// Search results.
const HITS_MAX: usize = 1000;
/// In percent; 100: a point of the page is a point on the screen.
const ZOOMS: [f32; 12] = [25.0, 50.0, 75.0, 100.0, 125.0, 150.0, 200.0, 300.0, 400.0, 600.0, 800.0, 1200.0];
/// The size taken for a page until the helper has told it: A4, in hundredths of a point.
const A4: (u32, u32) = (59_500, 84_200);

/// Nothing in the scroll area is lower or narrower, in points: egui panics when a scroll bar that is pressed gets shorter than its handle.
const LEAST: f32 = 24.0;

/// Zoom out, the percentage and zoom in, with the keys `-` and `+` (not while a text box has them): the zoom asked for, if any.
/// `most`: the largest that can be shown. No `percent`: nothing to zoom yet, the buttons keep their places.
pub(crate) fn zoom_buttons(ui: &mut egui::Ui, percent: Option<f32>, most: f32) -> Option<f32> {
    let free = !ui.ctx().text_edit_focused();
    let key = |ui: &egui::Ui, k| free && ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
    let less = percent.and_then(|p| ZOOMS.iter().rev().find(|z| **z < p * 0.99));
    let more = percent.and_then(|p| ZOOMS.iter().find(|z| **z > p * 1.01 && **z <= most));
    let mut to = None;
    if crate::icons::step(ui, Icon::ZoomOut, "Zoom out", "Zoom out (-)", less.is_some()).clicked() | key(ui, Key::Minus) {
        to = less;
    }
    ui.add_sized([44.0, 20.0], egui::Label::new(crate::kit::muted(&percent.map_or(String::new(), |p| format!("{p:.0}%"))))); // (a fixed width: the buttons stay put)
    if crate::icons::step(ui, Icon::ZoomIn, "Zoom in", "Zoom in (+)", more.is_some()).clicked() | key(ui, Key::Plus) | key(ui, Key::Equals) {
        to = more;
    }
    to.copied()
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Zoom {
    #[default]
    Width,
    Page,
    Percent(f32),
}

struct Shown {
    page: usize,
    /// See `pdf_proto::part`.
    side: u32,
    at: [u32; 4],
    texture: TextureHandle,
    text: Text,
}

/// A PDF in the viewer.
#[derive(Default)]
pub struct View {
    pub id: String,
    /// The user pressed Preview.
    pub wanted: bool,
    page: usize,
    /// 0 until a page was drawn.
    pub pages: usize,
    /// The size of each page that was drawn, as first told, so that a helper that changes its mind cannot keep us asking.
    sizes: HashMap<usize, (u32, u32)>,
    /// Of the page drawn last: most often the next one has the same.
    size: Option<(u32, u32)>,
    zoom: Zoom,
    /// The zoom as last shown, in percent, and the longer side of the page in pixels at one percent (0 until then).
    at: (f32, f32),
    /// The longer side of the page as it was last shown, in pixels, and how far it was scrolled.
    was: (usize, u32, Vec2),
    /// What is missing on the screen.
    wish: Option<Ask>,
    /// What the helper is working on.
    waiting: Option<Ask>,
    /// The page that could not be drawn, and why.
    pub failed: Option<(usize, String)>,
    shown: VecDeque<Shown>,
    /// Selected words on a page, in the order they were chosen.
    selected: Option<(usize, Span)>,
    find: Find,
    pub closed: CancelOnDrop,
    /// The demo's file, for which no worker is asked.
    #[cfg(any(test, feature = "demo"))]
    pub demo: Option<std::sync::Arc<Vec<u8>>>,
}

#[derive(Default)]
struct Find {
    typed: String,
    /// `Text::query` of it.
    query: String,
    /// The text of each page from the first, read when something is looked for.
    texts: Vec<Text>,
    /// All there is was read, or why not (empty: it was).
    over: Option<String>,
    hits: Vec<(usize, Span)>,
    /// The one shown; whether to go to its page, and then to its place there.
    at: Option<usize>,
    go: bool,
    scroll: bool,
}

impl Find {
    /// Look at the pages from `from` on.
    fn look(&mut self, from: usize) {
        if self.query.is_empty() {
            return;
        }
        for (page, t) in self.texts.iter().enumerate().skip(from) {
            let room = HITS_MAX - self.hits.len();
            self.hits.extend(t.find(&self.query).take(room).map(|h| (page, h)));
        }
    }

    /// Choose the first result on or after `page`, or, once all is read, the very first.
    fn choose(&mut self, page: usize) {
        if self.at.is_none() {
            let done = self.over.is_some() || self.hits.len() == HITS_MAX;
            self.at = self.hits.iter().position(|h| h.0 >= page).or((done && !self.hits.is_empty()).then_some(0));
            self.go = self.at.is_some();
        }
    }

    fn step(&mut self, back: bool) {
        let n = self.hits.len();
        if let Some(at) = self.at.as_mut() {
            *at = (*at + if back { n - 1 } else { 1 }) % n;
            self.go = true;
        }
    }

    fn status(&self, pages: usize) -> String {
        let (n, read) = (self.hits.len(), self.texts.len());
        let part = match &self.over {
            Some(why) if !why.is_empty() => format!(" (only {read} of {pages} pages could be searched: {why})"),
            _ => String::new(),
        };
        match self.at {
            Some(at) => format!("{} of {n}{}{part}", at + 1, if n == HITS_MAX || self.over.is_none() { "+" } else { "" }),
            None if self.over.is_none() => format!("Searching… ({read} of {pages} pages)"),
            None if self.texts.iter().all(Text::is_empty) => format!("There is no text in this PDF to search{part}"),
            None => format!("Not found{part}"),
        }
    }
}

impl View {
    pub fn new(id: &str) -> View {
        View { id: id.into(), ..Default::default() }
    }

    /// Screenshot scenes: a file that is here already. `closer`: zoomed in, with a search and a selection.
    #[cfg(any(test, feature = "demo"))]
    pub fn demo(id: &str, file: Vec<u8>, closer: bool) -> View {
        let mut v = View { wanted: true, demo: Some(std::sync::Arc::new(file)), ..View::new(id) };
        if closer {
            v.zoom = Zoom::Percent(300.0);
            v.find.typed = "the old".into();
            v.find.query = Text::query(&v.find.typed);
            v.selected = Some((0, (8, 12)));
        }
        v
    }

    /// What to ask the helper for now, if anything: one thing at a time, and none before Preview was pressed. What is on the screen first.
    pub fn next_job(&mut self) -> Option<Ask> {
        if !self.wanted || self.waiting.is_some() {
            return None;
        }
        let text = !self.find.query.is_empty() && self.find.over.is_none() && self.find.hits.len() < HITS_MAX && self.pages > 0;
        self.waiting = self.wish.take().or(text.then_some(Ask::Text(self.find.texts.len())));
        self.waiting
    }

    pub fn on_answer(&mut self, ctx: &egui::Context, ask: Ask, result: Result<Answer, String>) {
        if self.waiting != Some(ask) {
            return;
        }
        self.waiting = None;
        match (ask, result) {
            (Ask::Draw { page, side, at }, Ok(Answer::Page { pages, size, image, words })) => {
                self.pages = pages.max(page + 1).min(PAGES_MAX);
                let size = *self.sizes.entry(page).or_insert(size);
                self.size = Some(size);
                match part(size, side, at) {
                    Some((_, at)) if image.resolution() == [at[2] as usize, at[3] as usize] => {
                        let texture = ctx.load_texture("pdf-page", image, egui::TextureOptions::LINEAR);
                        self.shown.push_back(Shown { page, side, at, texture, text: Text::new(words) });
                    }
                    _ => self.failed = Some((page, "the helper sent another picture than it was asked for".into())),
                }
                while self.shown.len() > 1 && self.shown.iter().map(|s| s.texture.byte_size() + s.text.bytes()).sum::<usize>() > CACHE_BYTES {
                    self.shown.pop_front();
                }
            }
            (Ask::Draw { page, .. }, Err(e)) => self.failed = Some((page, clean_to(&e, 200))),
            (Ask::Text(from), Ok(Answer::Text { pages: texts, cut })) if !texts.is_empty() => {
                let f = &mut self.find;
                f.texts.extend(texts.into_iter().take(self.pages - from.min(self.pages)));
                if f.texts.len() >= self.pages {
                    f.over = Some(String::new());
                } else if f.texts.iter().map(Text::bytes).sum::<usize>() > TEXT_BYTES {
                    f.over = Some("it is too much text".into());
                } else {
                    f.over = cut;
                }
                f.look(from);
                f.choose(self.page);
            }
            (_, result) => {
                self.find.over = Some(clean_to(&result.err().unwrap_or("the helper sent something else".into()), 200));
                self.find.choose(self.page);
            }
        }
    }

    /// `burn`: a burn-on-read file is view only, so nothing can be copied from it.
    pub fn ui(&mut self, ui: &mut egui::Ui, height: f32, burn: bool) {
        let muted = |ui: &mut egui::Ui, t: &str| drop(ui.label(crate::kit::muted(t)));
        if !self.wanted {
            if helper().is_none() {
                return muted(ui, NO_HELPER);
            }
            muted(ui, "Preview downloads the file and draws its pages here. That happens in a separate program without access to the contents of your files or the network, and nothing in the PDF is run.");
            ui.add_space(8.0);
            self.wanted = crate::kit::primary(ui, "Preview", true);
            return;
        }
        self.wish = None;
        if self.pages > 0 {
            self.keys(ui, burn);
            self.bar(ui, burn);
        }
        // what is shown, in pixels: never more than one part of the page can hold
        let ppp = ui.ctx().pixels_per_point();
        let most = MAX_SIDE as f32 / ppp - 10.0;
        let room = vec2((ui.available_width() - ui.spacing().scroll.allocated_width()).clamp(LEAST, most), height.min(ui.available_height()).clamp(LEAST, most));
        let size = *self.sizes.get(&self.page).or(self.size.as_ref()).unwrap_or(&A4);
        let points = vec2(size.0 as f32, size.1 as f32) / 100.0;
        let fit = room.x / points.x;
        let k = match self.zoom {
            Zoom::Width => fit,
            Zoom::Page => fit.min(room.y / points.y),
            Zoom::Percent(p) => p / 100.0,
        };
        let side = (points.max_elem() * k * ppp).round().clamp(1.0, FULL_MAX as f32) as u32;
        self.at = (side as f32 / ppp / points.max_elem() * 100.0, points.max_elem() * ppp / 100.0);
        if let Some((_, why)) = self.failed.as_ref().filter(|(n, _)| *n == self.page) {
            muted(ui, &format!("{} cannot be shown here: {why}.", if self.pages == 0 { "This PDF" } else { "This page" }));
            if ui.button("Try again").clicked() {
                self.failed = None;
            }
        } else if self.pages == 0 {
            self.wish = Some(Ask::Draw { page: self.page, side, at: (0, 0) });
            muted(ui, "Loading PDF…");
        } else if let Some((full, _)) = part(size, side, (0, 0)) {
            self.page_ui(ui, room, side, full, burn);
        } else {
            muted(ui, "This page is too narrow to be shown at this size.");
        }
    }

    fn turn(&mut self, page: usize) {
        self.page = page.min(self.pages.saturating_sub(1));
    }

    fn set_zoom(&mut self, z: Zoom) {
        self.zoom = z;
        self.failed = None; // another size may do
    }

    fn select_all(&mut self) {
        let page = self.page;
        self.selected = self.shown.iter().find(|s| s.page == page && !s.text.is_empty()).map(|s| (page, (0, s.text.len() - 1)));
    }

    fn copy(&self, ctx: &egui::Context) {
        if let Some((page, span)) = self.selected
            && let Some(s) = self.shown.iter().find(|s| s.page == page)
        {
            ctx.copy_text(s.text.copy(span).into());
        }
    }

    fn keys(&mut self, ui: &mut egui::Ui, burn: bool) {
        if ui.ctx().text_edit_focused() {
            return;
        }
        let key = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if key(Key::ArrowLeft) | key(Key::PageUp) {
            self.turn(self.page.saturating_sub(1));
        }
        if key(Key::ArrowRight) | key(Key::PageDown) {
            self.turn(self.page + 1);
        }
        if key(Key::Home) {
            self.turn(0);
        }
        if key(Key::End) {
            self.turn(self.pages);
        }
        if !burn && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A)) {
            self.select_all();
        }
        if !burn && self.selected.is_some() && ui.input(|i| i.events.contains(&Event::Copy)) {
            self.copy(ui.ctx());
        }
    }

    /// The zoom buttons for the viewer's toolbar, with their keys; out of reach until there is a page.
    pub(crate) fn zoom_bar(&mut self, ui: &mut egui::Ui) {
        let (percent, pixels) = self.at;
        let ready = self.pages > 0 && percent.is_finite() && percent > 0.0;
        if let Some(to) = zoom_buttons(ui, ready.then_some(percent), FULL_MAX as f32 / pixels) {
            self.set_zoom(Zoom::Percent(to));
        }
        let free = ready && !ui.ctx().text_edit_focused();
        for (z, icon, name, k, tip) in [(Zoom::Width, Icon::FitWidth, "Fit width", Key::Num0, "Fit width (0)"), (Zoom::Page, Icon::FitPage, "Fit page", Key::Num9, "Fit page (9)")] {
            if crate::icons::button(ui, icon, name, tip, ready && self.zoom == z, ready).clicked() || free && ui.input_mut(|i| i.consume_key(Modifiers::NONE, k)) {
                self.set_zoom(z);
            }
        }
    }

    /// The page buttons and the search box above the page.
    fn bar(&mut self, ui: &mut egui::Ui, burn: bool) {
        if self.pages > 1 {
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(self.page > 0, egui::Button::new("Previous page")).on_hover_text("Left arrow").clicked() {
                    self.turn(self.page.saturating_sub(1));
                }
                if ui.add_enabled(self.page + 1 < self.pages, egui::Button::new("Next page")).on_hover_text("Right arrow").clicked() {
                    self.turn(self.page + 1);
                }
                ui.label(crate::kit::muted(&format!("Page {} of {}{}", self.page + 1, self.pages, if self.pages == PAGES_MAX { " (later pages are not shown)" } else { "" })));
            });
        }
        ui.horizontal(|ui| {
            let id = ui.make_persistent_id("pdf_find");
            if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
                ui.memory_mut(|m| m.request_focus(id));
            }
            let r = ui.scope(|ui| {
                ui.set_max_width(260.0);
                crate::kit::search_field(ui, id, &mut self.find.typed, "Find in this PDF", 200)
            }).inner;
            let query = Text::query(&self.find.typed);
            if r.changed() && query != self.find.query {
                let f = &mut self.find;
                (f.query, f.at) = (query, None);
                f.hits.clear();
                f.look(0);
                f.choose(self.page);
            } else if crate::kit::entered_keep(ui, &r) {
                self.find.step(ui.input(|i| i.modifiers.shift));
            }
            if !self.find.query.is_empty() {
                let some = self.find.at.is_some();
                if ui.add_enabled(some, egui::Button::new("Previous")).on_hover_text("Shift+Enter").clicked() {
                    self.find.step(true);
                }
                if ui.add_enabled(some, egui::Button::new("Next")).on_hover_text("Enter").clicked() {
                    self.find.step(false);
                }
                let r = ui.add(egui::Label::new(crate::kit::muted(&self.find.status(self.pages))).truncate());
                crate::a11y::live(&r, ui.ctx(), egui::accesskit::Live::Polite);
            }
            if !burn && self.selected.is_some() && ui.button("Copy selected text").clicked() {
                self.copy(ui.ctx());
            }
        });
        if std::mem::take(&mut self.find.go)
            && let Some((page, _)) = self.find.at.and_then(|i| self.find.hits.get(i))
        {
            self.turn(*page);
            self.find.scroll = true;
        }
        if self.selected.is_some_and(|(page, _)| page != self.page) {
            self.selected = None;
        }
    }

    /// The page, `full` pixels wide and high, in a scroll area of `room` points.
    fn page_ui(&mut self, ui: &mut egui::Ui, room: Vec2, side: u32, full: [u32; 2], burn: bool) {
        let ppp = ui.ctx().pixels_per_point();
        let size = vec2(full[0] as f32, full[1] as f32) / ppp;
        let mut area = egui::ScrollArea::both().id_salt((&self.id, self.page)).max_width(room.x).max_height(room.y).min_scrolled_height(room.y).auto_shrink([false, true]);
        ui.spacing_mut().scroll.kinetic.rubber_band = false; // it would pull a zoomed page back into the bounds it had before
        if self.was.0 == self.page && self.was.1 != side && self.was.1 > 0 {
            let middle = (self.was.2 + room / 2.0) * (side as f32 / self.was.1 as f32); // stays where it is
            area = area.scroll_offset((middle - room / 2.0).min(size - room).max(Vec2::ZERO));
        }
        let out = area.show(ui, |ui| {
            let (all, r) = ui.allocate_exact_size(size.max(vec2(room.x, LEAST)), Sense::click_and_drag());
            let page = Rect::from_min_size(pos2(all.center().x - size.x / 2.0, all.top()).round_to_pixels(ppp), size);
            let paint = ui.painter();
            paint.rect_filled(page, 0.0, Color32::WHITE);
            // the pixels of the page that are on the screen
            let seen = (ui.clip_rect().intersect(page).translate(-page.min.to_vec2()) * ppp).round();
            let holds = |s: &Shown| s.side == side && s.at[0] as f32 <= seen.min.x && s.at[1] as f32 <= seen.min.y && (s.at[0] + s.at[2]) as f32 >= seen.max.x && (s.at[1] + s.at[3]) as f32 >= seen.max.y;
            let here = || self.shown.iter().filter(|s| s.page == self.page);
            let whole = here().find(|s| holds(s));
            for s in here().filter(|s| whole.is_none_or(|w| std::ptr::eq(w, *s))) {
                let k = side as f32 / s.side as f32 / ppp;
                let [x, y, w, h] = s.at.map(|v| v as f32 * k);
                let to = Rect::from_min_size(page.min + vec2(x, y), vec2(w, h));
                paint.image(s.texture.id(), to, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
            if whole.is_none() && seen.is_positive() {
                let from = |middle: f32| (middle - MAX_SIDE as f32 / 2.0).max(0.0) as u32;
                let at = (from(seen.center().x), from(seen.center().y));
                // (never the same again, whatever the reason that it is not enough)
                if !here().any(|s| s.side == side && part((full[0], full[1]), side, at).is_some_and(|p| p.1 == s.at)) {
                    self.wish = Some(Ask::Draw { page: self.page, side, at });
                }
            }
            let text = here().next().map(|s| &s.text);
            // a screen reader gets the words as well
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, format!("Page {}. {}", self.page + 1, text.map_or(String::new(), |t| t.all().chars().take(4000).collect()))));
            crate::kit::focus_ring(ui, &r);
            // results, then the selection
            let mark = |t: &Text, (a, b): Span, strength: f32| {
                for w in a.min(b)..=a.max(b).min(t.len() - 1) {
                    paint.rect_filled(t.place(w, page).expand(1.0), 2.0, pal().accent.gamma_multiply(strength));
                }
            };
            let Some(text) = text.filter(|t| !t.is_empty()) else { return };
            for (i, (_, span)) in self.find.hits.iter().enumerate().filter(|(_, h)| h.0 == self.page) {
                mark(text, *span, if self.find.at == Some(i) { 0.55 } else { 0.25 });
                if self.find.at == Some(i) && span.0 < text.len() && std::mem::take(&mut self.find.scroll) {
                    ui.scroll_to_rect(text.place(span.0, page), Some(Align::Center));
                }
            }
            let step = if ui.ctx().text_edit_focused() { 0.0 } else { ui.input_mut(|i| f32::from(i8::from(i.consume_key(Modifiers::NONE, Key::ArrowUp)) - i8::from(i.consume_key(Modifiers::NONE, Key::ArrowDown)))) };
            if step != 0.0 {
                ui.scroll_with_delta(vec2(0.0, step * 60.0));
            }
            if burn {
                return;
            }
            let word = |pos| text.nearest(pos, page);
            if r.hover_pos().is_some_and(|p| word(p).is_some_and(|w| text.place(w, page).contains(p))) {
                ui.ctx().set_cursor_icon(CursorIcon::Text);
            }
            if let Some(w) = r.interact_pointer_pos().and_then(word) {
                if r.double_clicked() {
                    self.selected = Some((self.page, (w, w)));
                } else if r.clicked() {
                    self.selected = None;
                } else if r.drag_started() {
                    let from = ui.input(|i| i.pointer.press_origin()).and_then(word).unwrap_or(w);
                    self.selected = Some((self.page, (from, w)));
                } else if r.dragged()
                    && let Some((_, (_, to))) = &mut self.selected
                {
                    *to = w;
                }
            }
            if let Some((_, span)) = self.selected {
                mark(text, span, 0.4);
            }
        });
        self.was = (self.page, side, out.state.clamped_offset());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf_proto::{Gap, Word};
    use egui::ColorImage;

    const VIEW: Rect = Rect { min: pos2(0.0, 0.0), max: pos2(900.0, 700.0) };

    fn frame(ctx: &egui::Context, v: &mut View, events: Vec<Event>) -> egui::FullOutput {
        frame_of(ctx, v, events, false)
    }

    fn frame_of(ctx: &egui::Context, v: &mut View, events: Vec<Event>, burn: bool) -> egui::FullOutput {
        let input = egui::RawInput { screen_rect: Some(VIEW), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            ui.horizontal(|ui| v.zoom_bar(ui));
            v.ui(ui, 500.0, burn);
        });
        out.textures_delta.clear();
        out
    }

    fn key(key: Key) -> Vec<Event> {
        vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]
    }

    fn words(text: &str) -> Vec<Word> {
        // a row, each a tenth of the page wide
        text.split_whitespace().enumerate().map(|(i, w)| Word { gap: Gap::Space, at: [i as u16 * 6000, 1000, i as u16 * 6000 + 5000, 2000], text: w.into() }).collect()
    }

    fn read(pages: Vec<Vec<Word>>) -> Answer {
        Answer::Text { pages: pages.into_iter().map(Text::new).collect(), cut: None }
    }

    /// What an honest helper sends for a page of `size`.
    fn page(ask: Ask, pages: usize, size: (u32, u32), text: &str) -> Result<Answer, String> {
        let Ask::Draw { side, at, .. } = ask else { panic!("no page: {ask:?}") };
        let (_, [_, _, w, h]) = part(size, side, at).unwrap();
        Ok(Answer::Page { pages, size, image: ColorImage::filled([w as usize, h as usize], Color32::WHITE), words: words(text) })
    }

    /// Answer what it asks for until it asks no more; all of it.
    fn serve(ctx: &egui::Context, v: &mut View, pages: usize, size: (u32, u32)) -> Vec<Ask> {
        let mut asked = vec![];
        for _ in 0..200 {
            frame(ctx, v, vec![]);
            let Some(ask) = v.next_job() else { return asked };
            asked.push(ask);
            let text = |p: usize| format!("page {p} has Words");
            let a = match ask {
                Ask::Draw { page: p, .. } => page(ask, pages, size, &text(p)),
                Ask::Text(from) => Ok(read((from..pages.min(from + 2)).map(|p| words(&text(p))).collect())),
            };
            v.on_answer(ctx, ask, a);
        }
        panic!("it never stops asking: {:?}", &asked[190..]);
    }

    fn open() -> (egui::Context, View) {
        (egui::Context::default(), View { wanted: true, ..View::new("a") })
    }

    #[test]
    fn nothing_is_asked_for_before_preview_is_pressed_and_then_one_thing_at_a_time() {
        let (ctx, mut v) = open();
        v.wanted = false;
        frame(&ctx, &mut v, vec![]);
        assert_eq!(v.next_job(), None);
        v.wanted = true;
        frame(&ctx, &mut v, vec![]);
        let first = v.next_job().unwrap();
        frame(&ctx, &mut v, vec![]);
        assert_eq!(v.next_job(), None);
        v.on_answer(&ctx, Ask::Text(0), Ok(read(vec![]))); // never asked for
        assert!(v.pages == 0 && v.find.over.is_none());
        v.on_answer(&ctx, first, page(first, 9, A4, ""));
        frame(&ctx, &mut v, vec![]);
        assert_eq!((v.pages, v.next_job()), (9, None)); // an A4 page, as was guessed
        v.turn(3);
        frame(&ctx, &mut v, vec![]);
        let third = v.next_job().unwrap();
        assert!(matches!(third, Ask::Draw { page: 3, .. }));
        v.on_answer(&ctx, third, Err("it took too long to read\u{202E}".into()));
        frame(&ctx, &mut v, vec![]);
        assert_eq!((v.next_job(), v.failed.as_ref().map(|f| f.1.as_str())), (None, Some("it took too long to read"))); // not asked again and again
        v.turn(0);
        frame(&ctx, &mut v, vec![]);
        assert_eq!(v.next_job(), None); // still kept
        v.turn(3);
        v.set_zoom(Zoom::Page); // may help, like Try again
        frame(&ctx, &mut v, vec![]);
        assert!(v.next_job().is_some());
    }

    #[test]
    fn every_zoom_is_drawn_anew_at_its_real_size_and_within_the_limits() {
        for ppp in [1.0, 2.0, 3.0] {
            for size in [A4, (84_200, 59_500), (100, 100), (1_440_000, 1_440_000), (100, 100_000), (1_000_000_000, 900_000_000)] {
                let (ctx, mut v) = open();
                ctx.set_pixels_per_point(ppp);
                let mut zooms = vec![Zoom::Width, Zoom::Page];
                zooms.extend(ZOOMS.map(Zoom::Percent));
                for z in zooms {
                    v.set_zoom(z);
                    let asked = serve(&ctx, &mut v, 1, size);
                    assert!(asked.len() <= 3, "{asked:?}");
                    let Some((full, _)) = part(size, v.was.1, (0, 0)) else { continue };
                    let s = v.shown.back().unwrap();
                    assert!(v.was.1 <= FULL_MAX && s.at[2] <= MAX_SIDE && s.at[3] <= MAX_SIDE, "{full:?}");
                    assert!(v.shown.iter().any(|s| s.side == v.was.1), "drawn for this size");
                }
            }
        }
    }

    #[test]
    fn scrolling_past_what_is_drawn_asks_for_more_and_zooming_stays_in_place() {
        let (ctx, mut v) = open();
        v.zoom = Zoom::Percent(400.0);
        assert_eq!(serve(&ctx, &mut v, 1, A4).len(), 1);
        v.was.1 += 1; // (as after a change of zoom: the offset is set)
        v.was.2 = vec2(900.0, 2500.0);
        let asked = serve(&ctx, &mut v, 1, A4);
        assert!(matches!(asked[..], [Ask::Draw { at: (x, y), .. }] if x > 100 && y > 1500), "{asked:?}");
        let before = v.was.2;
        v.set_zoom(Zoom::Percent(800.0));
        serve(&ctx, &mut v, 1, A4);
        let middle = |at: Vec2| at.y + 250.0;
        assert!((middle(v.was.2) / middle(before) - 2.0).abs() < 0.02, "{before:?} {:?}", v.was.2);
    }

    #[test]
    fn a_helper_that_lies_is_not_asked_forever() {
        // another size each time: the first one counts
        let (ctx, mut v) = open();
        for n in 1..9 {
            frame(&ctx, &mut v, vec![]);
            let Some(ask) = v.next_job() else { break };
            v.on_answer(&ctx, ask, page(ask, 1, (n * 1000, 5000), ""));
            assert!(n < 5);
        }
        assert!(v.failed.as_ref().is_some_and(|f| f.1.contains("another picture")));
        // sizes that cannot be
        for size in [(0, 0), (0, 9), (1, u32::MAX)] {
            let (ctx, mut v) = open();
            frame(&ctx, &mut v, vec![]);
            let ask = v.next_job().unwrap();
            v.on_answer(&ctx, ask, Ok(Answer::Page { pages: 0, size, image: ColorImage::filled([2, 2], Color32::WHITE), words: vec![] }));
            frame(&ctx, &mut v, vec![]);
            assert!(v.failed.is_some() && v.next_job().is_none());
        }
        // no pages of text
        let (ctx, mut v) = open();
        serve(&ctx, &mut v, 3, A4);
        v.find.query = "x".into();
        assert_eq!(v.next_job(), Some(Ask::Text(0)));
        v.on_answer(&ctx, Ask::Text(0), Ok(read(vec![])));
        assert!(v.find.over.is_some() && v.next_job().is_none());
    }

    #[test]
    fn kept_pages_and_the_page_count_are_bounded() {
        let (ctx, mut v) = open();
        ctx.set_pixels_per_point(4.0);
        v.zoom = Zoom::Percent(1200.0);
        for page in 0..8 {
            v.turn(page);
            serve(&ctx, &mut v, usize::MAX, A4); // 16 MiB each
        }
        assert_eq!(v.pages, PAGES_MAX);
        assert!(v.shown.iter().map(|s| s.texture.byte_size()).sum::<usize>() <= CACHE_BYTES && v.shown.len() == 3); // (a little text comes with each)
        assert_eq!(v.shown.back().unwrap().page, 7);
    }

    fn look_for(ctx: &egui::Context, v: &mut View, text: &str) {
        let f = egui::Modifiers::COMMAND;
        frame(ctx, v, vec![Event::Key { key: Key::F, physical_key: None, pressed: true, repeat: false, modifiers: f }]);
        v.find.typed.clear();
        frame(ctx, v, vec![Event::Text(text.into())]);
    }

    #[test]
    fn a_search_reads_the_pages_and_goes_from_result_to_result() {
        let (ctx, mut v) = open();
        serve(&ctx, &mut v, 5, A4);
        v.turn(2);
        serve(&ctx, &mut v, 5, A4);
        look_for(&ctx, &mut v, "HAS  words");
        assert_eq!(v.find.query, "has words");
        assert!(v.find.status(5).starts_with("Searching"));
        let asked: Vec<_> = serve(&ctx, &mut v, 5, A4).into_iter().filter(|a| matches!(a, Ask::Text(_))).collect();
        assert_eq!(asked, [Ask::Text(0), Ask::Text(2), Ask::Text(4)]);
        assert_eq!((v.page, v.find.status(5).as_str()), (2, "3 of 5")); // the first from here on
        frame(&ctx, &mut v, key(Key::ArrowRight)); // belongs to the text box
        assert_eq!(v.page, 2);
        frame(&ctx, &mut v, key(Key::Enter));
        assert_eq!(v.page, 3);
        v.find.step(false);
        v.find.step(false);
        frame(&ctx, &mut v, vec![]);
        assert_eq!((v.page, v.find.status(5).as_str()), (0, "1 of 5")); // round and round
        look_for(&ctx, &mut v, "page 4");
        frame(&ctx, &mut v, vec![]);
        assert_eq!((v.page, v.find.status(5).as_str()), (4, "1 of 1"));
        look_for(&ctx, &mut v, "nowhere");
        assert_eq!(v.find.status(5), "Not found");
        v.find.over = Some("it broke".into());
        assert!(v.find.status(9).contains("only 5 of 9 pages could be searched: it broke"));
    }

    #[test]
    fn a_result_is_brought_to_the_middle() {
        let (ctx, mut v) = open();
        v.zoom = Zoom::Percent(300.0);
        serve(&ctx, &mut v, 1, A4);
        look_for(&ctx, &mut v, "low");
        let ask = v.next_job().unwrap();
        let low = Word { gap: Gap::Space, at: [30_000, 40_000, 31_000, 41_000], text: "low".into() };
        v.shown[0].text = Text::new(vec![low.clone()]);
        v.on_answer(&ctx, ask, Ok(read(vec![vec![low]])));
        for _ in 0..200 {
            frame(&ctx, &mut v, vec![]);
        }
        let middle = v.was.2 + vec2(450.0, 250.0);
        let word = vec2(1785.0 * 30_500.0 / 65535.0, 2526.0 * 40_500.0 / 65535.0);
        assert!((middle - word).length() < 5.0, "{middle:?} {word:?}");
    }

    #[test]
    fn results_and_the_text_kept_are_bounded() {
        let (ctx, mut v) = open();
        serve(&ctx, &mut v, 3, A4);
        look_for(&ctx, &mut v, "a");
        let ask = v.next_job().unwrap();
        let many = || vec![Word { gap: Gap::Space, at: [0; 4], text: "a".repeat(100) }; 20_000];
        v.on_answer(&ctx, ask, Ok(read(vec![many()])));
        assert_eq!((v.find.hits.len(), v.find.status(3).as_str(), v.next_job()), (HITS_MAX, "1 of 1000+", None));
        let (ctx, mut v) = open();
        serve(&ctx, &mut v, 5000, A4);
        look_for(&ctx, &mut v, "b");
        for asked in 0..99 {
            let Some(ask) = v.next_job() else {
                assert!(asked < 12 && v.find.status(5000).contains("too much text"));
                return;
            };
            v.on_answer(&ctx, ask, Ok(read(vec![many()])));
        }
        panic!("it reads on and on");
    }

    #[test]
    fn words_are_selected_and_copied_but_not_from_a_burning_file() {
        let (ctx, mut v) = open();
        serve(&ctx, &mut v, 2, A4);
        let copied = |out: egui::FullOutput| out.platform_output.commands.iter().find_map(|c| if let egui::OutputCommand::CopyText(t) = c { Some(t.clone()) } else { None });
        let all = |ctx: &egui::Context, v: &mut View, burn| {
            frame_of(ctx, v, vec![Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND }], burn);
            copied(frame_of(ctx, v, vec![Event::Copy], burn))
        };
        assert_eq!(all(&ctx, &mut v, true), None);
        assert_eq!(all(&ctx, &mut v, false).as_deref(), Some("page 0 has Words"));
        // with the pointer, from the second word to the third
        let drag = |v: &mut View, burn| {
            v.selected = None;
            let out = frame_of(&ctx, v, vec![], burn);
            let node = out.platform_output.accesskit_update.unwrap().nodes.into_iter().find(|(_, n)| n.label().is_some_and(|l| l == "Page 1. page 0 has Words")).unwrap().1;
            let b = node.bounds().unwrap();
            let at = |x: f64| pos2((b.x0 + (b.x1 - b.x0) * x) as f32, (b.y0 + (b.y1 - b.y0) * 0.022) as f32);
            let button = |x, pressed| Event::PointerButton { pos: at(x), button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            for e in [Event::PointerMoved(at(0.12)), button(0.12, true), Event::PointerMoved(at(0.2)), Event::PointerMoved(at(0.21)), button(0.21, false)] {
                frame_of(&ctx, v, vec![e], burn);
            }
            v.selected
        };
        ctx.enable_accesskit();
        assert_eq!(drag(&mut v, true), None);
        assert_eq!(drag(&mut v, false), Some((0, (1, 2))));
        assert_eq!(copied(frame(&ctx, &mut v, vec![Event::Copy])).as_deref(), Some("0 has"));
        frame(&ctx, &mut v, key(Key::PageDown));
        assert_eq!((v.page, v.selected), (1, None));
    }

    #[test]
    fn a_selection_that_is_there_is_not_copied_from_a_burning_file() {
        let (ctx, mut v) = open();
        ctx.enable_accesskit();
        serve(&ctx, &mut v, 1, A4);
        v.selected = Some((0, (0, 1)));
        for burn in [true, false] {
            let out = frame_of(&ctx, &mut v, vec![Event::Copy], burn);
            let button = out.platform_output.accesskit_update.unwrap().nodes.iter().any(|(_, n)| n.label() == Some("Copy selected text"));
            assert_eq!((out.platform_output.commands.is_empty(), button), (burn, !burn));
        }
    }

    /// The size of a page is a guess until it is drawn, so the scroll bar under the pointer can lose its page.
    #[test]
    fn a_page_that_turns_out_tiny_under_a_pressed_scroll_bar_does_no_harm() {
        for x in (840..900).step_by(2) {
            for y in [100.0, 300.0, 540.0] {
                let (ctx, mut v) = open();
                v.zoom = Zoom::Percent(300.0);
                serve(&ctx, &mut v, 2, A4);
                v.turn(1);
                let at = pos2(x as f32, y);
                for _ in 0..3 {
                    frame(&ctx, &mut v, vec![Event::PointerMoved(at)]);
                }
                let ask = v.next_job().unwrap();
                v.on_answer(&ctx, ask, page(ask, 2, (100, 100), ""));
                let press = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
                frame(&ctx, &mut v, vec![press(true)]);
                frame(&ctx, &mut v, vec![press(false)]);
            }
        }
    }

    #[test]
    fn a_search_that_broke_off_keeps_the_pages_it_read() {
        let (ctx, mut v) = open();
        serve(&ctx, &mut v, 5, A4);
        look_for(&ctx, &mut v, "words");
        let ask = v.next_job().unwrap();
        v.on_answer(&ctx, ask, Ok(Answer::Text { pages: vec![Text::new(words("some words")), Text::default()], cut: Some("why".into()) }));
        assert_eq!((v.find.status(5).as_str(), v.next_job()), ("1 of 1 (only 2 of 5 pages could be searched: why)", None));
    }

    #[test]
    fn every_state_draws_and_the_keys_turn_pages_and_zoom() {
        let (ctx, mut v) = open();
        v.wanted = false;
        frame(&ctx, &mut v, vec![]);
        assert!(!v.wanted);
        v.wanted = true;
        frame(&ctx, &mut v, vec![]); // loading
        serve(&ctx, &mut v, 3, A4);
        for (k, page) in [(Key::ArrowRight, 1), (Key::PageDown, 2), (Key::PageDown, 2), (Key::PageUp, 1), (Key::ArrowLeft, 0), (Key::ArrowLeft, 0), (Key::End, 2), (Key::Home, 0)] {
            frame(&ctx, &mut v, key(k));
            assert_eq!(v.page, page, "{k:?}");
        }
        v.on_answer(&ctx, Ask::Draw { page: 0, side: 1, at: (0, 0) }, Err("no".into())); // (nobody waits)
        assert!(v.failed.is_none());
        v.failed = Some((0, "no".into()));
        frame(&ctx, &mut v, vec![]);
        let mut zoom = |k| {
            frame(&ctx, &mut v, key(k));
            frame(&ctx, &mut v, vec![]);
            (v.was.1, v.failed.is_some())
        };
        let (fit, _) = zoom(Key::Num0);
        let closer = zoom(Key::Plus);
        assert!(closer.0 > fit && !closer.1);
        assert!(zoom(Key::Equals).0 > closer.0 && zoom(Key::Minus).0 == closer.0);
        assert!(zoom(Key::Num9).0 <= 500);
        for _ in 0..20 {
            zoom(Key::Plus);
        }
        assert_eq!(zoom(Key::Plus).0, 842 * 12);
    }

    /// The fullest page the helper may send: hovering, everything selected; and a letter typed in the search with the most text kept.
    #[test]
    #[ignore = "measurement, run by hand (see docs/audits/README.md)"]
    fn perf_pdf_text() {
        use crate::pdf_proto::WORDS_MAX;
        let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1e3;
        for n in [600, WORDS_MAX] {
            let (ctx, mut v) = open();
            frame(&ctx, &mut v, vec![]);
            let ask = v.next_job().unwrap();
            let Ok(Answer::Page { pages, size, image, .. }) = page(ask, 1, A4, "") else { panic!() };
            let words = (0..n).map(|i| Word { gap: Gap::Space, at: [(i % 100) as u16 * 650, (i / 100) as u16 * 300, (i % 100) as u16 * 650 + 600, (i / 100) as u16 * 300 + 250], text: format!("word{i}") }).collect();
            v.on_answer(&ctx, ask, Ok(Answer::Page { pages, size, image, words }));
            let run = |v: &mut View, k: f32| {
                let t = std::time::Instant::now();
                let out = frame(&ctx, v, vec![Event::PointerMoved(pos2(300.0 + k, 300.0))]);
                ctx.tessellate(out.shapes, out.pixels_per_point);
                ms(t)
            };
            let mid = |v: &mut View| {
                let mut t: Vec<f64> = (0..21).map(|k| run(v, k as f32)).collect();
                t.sort_by(f64::total_cmp);
                (t[10], t[20])
            };
            let hover = mid(&mut v);
            v.select_all();
            println!("PDF page of {n} words: hovering {hover:.2?} ms, all selected {:.2?} ms (median, worst)", mid(&mut v));
        }
        let (ctx, mut v) = open();
        v.pages = PAGES_MAX;
        (v.find.query, v.waiting) = ("zebra".into(), Some(Ask::Text(0)));
        let mut answers = vec![];
        while v.find.over.is_none() {
            let from = v.find.texts.len();
            v.waiting = Some(Ask::Text(from));
            let pages: Vec<Vec<Word>> = (0..210).map(|p| (0..1000).map(|i| Word { gap: Gap::Space, at: [0; 4], text: format!("word{}", p * i) }).collect()).collect(); // about RUN_BYTES
            let answer = read(pages); // (made on the helper's thread, not counted)
            let t = std::time::Instant::now();
            v.on_answer(&ctx, Ask::Text(from), Ok(answer));
            answers.push(ms(t));
        }
        let t = std::time::Instant::now();
        v.find.look(0);
        println!("PDF search in {} pages ({} MB): each answer of the helper {:.1} ms at most, one look at all of it {:.1} ms", v.find.texts.len(), v.find.texts.iter().map(Text::bytes).sum::<usize>() >> 20, answers.into_iter().fold(0.0, f64::max), ms(t));
    }
}
