// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The parts dialogs are made of (docs/design/design-system.md): buttons, labelled fields, switch rows, segmented control, search field,
//! tabs, list rows, section headers, empty states and banners. Colours come from `pal()` only.

use crate::icons::{self, Icon};
use crate::settings::pal;
use eframe::egui::{self, Color32, FontId, Margin, Response, RichText, Sense, Stroke, vec2};

/// The spacing scale.
pub mod sp {
    pub const S1: f32 = 4.0;
    pub const S2: f32 = 8.0;
    pub const S3: f32 = 12.0;
    pub const S4: f32 = 16.0;
}

pub const TITLE: f32 = 18.0;
pub const SECTION: f32 = 14.0;
pub const CAPTION: f32 = 12.0;
pub const CONTROL_H: f32 = 32.0;
const RADIUS: u8 = 6;

/// Body-size secondary text (the explanation in a dialog).
pub fn muted(text: &str) -> RichText {
    RichText::new(text).color(pal().muted)
}

pub fn caption(text: &str) -> RichText {
    RichText::new(text).size(CAPTION).color(pal().muted)
}

/// A full-width 1 pt line (header and footer edges).
pub fn rule(ui: &mut egui::Ui, width: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(width, 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, pal().border);
}

fn action(ui: &mut egui::Ui, label: &str, enabled: bool, fill: Color32, text: Color32, stroke: Stroke) -> bool {
    let b = egui::Button::new(RichText::new(label).color(text).strong()).fill(fill).stroke(stroke).corner_radius(RADIUS).min_size(vec2(72.0, CONTROL_H));
    ui.add_enabled(enabled, b).clicked()
}

/// The main action of a dialog (one per dialog, the rightmost).
pub fn primary(ui: &mut egui::Ui, label: &str, enabled: bool) -> bool {
    action(ui, label, enabled, pal().accent, pal().on_accent, Stroke::NONE)
}

/// Cancel and other non-committing actions.
pub fn secondary(ui: &mut egui::Ui, label: &str, enabled: bool) -> bool {
    action(ui, label, enabled, pal().raised, pal().text, Stroke::new(1.0, pal().border))
}

/// The main action when it destroys or sends something away (delete, leave, archive).
pub fn danger(ui: &mut egui::Ui, label: &str, enabled: bool) -> bool {
    action(ui, label, enabled, pal().badge_bg, pal().on_badge, Stroke::NONE)
}

/// A text box with its label above, an optional helper line and an error line (which replaces the helper and outlines the box).
pub struct Field<'a> {
    label: &'a str,
    text: &'a mut String,
    hint: &'a str,
    help: &'a str,
    error: &'a str,
    max: usize,
    rows: usize,
    enabled: bool,
}

impl<'a> Field<'a> {
    pub fn new(label: &'a str, text: &'a mut String) -> Self {
        Self { label, text, hint: "", help: "", error: "", max: usize::MAX, rows: 1, enabled: true }
    }
    pub fn hint(mut self, s: &'a str) -> Self {
        self.hint = s;
        self
    }
    pub fn help(mut self, s: &'a str) -> Self {
        self.help = s;
        self
    }
    pub fn error(mut self, s: &'a str) -> Self {
        self.error = s;
        self
    }
    pub fn max(mut self, n: usize) -> Self {
        self.max = n;
        self
    }
    pub fn rows(mut self, n: usize) -> Self {
        self.rows = n;
        self
    }
    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    pub fn show(self, ui: &mut egui::Ui) -> Response {
        let p = pal();
        let bad = !self.error.is_empty();
        let gap = std::mem::replace(&mut ui.spacing_mut().item_spacing.y, sp::S1);
        if !self.label.is_empty() {
            ui.label(caption(self.label));
        }
        let r = ui
            .scope(|ui| {
                let v = ui.visuals_mut();
                v.extreme_bg_color = p.ground;
                v.widgets.inactive.bg_stroke = Stroke::new(1.0, if bad { p.error } else { p.border_strong });
                v.widgets.hovered.bg_stroke = Stroke::new(1.0, if bad { p.error } else { p.muted });
                v.selection.stroke = Stroke::new(1.5, if bad { p.error } else { p.accent });
                let edit = if self.rows > 1 { egui::TextEdit::multiline(self.text).desired_rows(self.rows) } else { egui::TextEdit::singleline(self.text) };
                ui.add_enabled(self.enabled, edit.char_limit(self.max).hint_text(self.hint).desired_width(f32::INFINITY).margin(Margin::symmetric(sp::S3 as i8, 7)))
            })
            .inner;
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, self.enabled, if self.label.is_empty() { self.hint } else { self.label }));
        if bad {
            ui.label(RichText::new(self.error).size(CAPTION).color(p.error));
        } else if !self.help.is_empty() {
            ui.label(caption(self.help));
        }
        ui.spacing_mut().item_spacing.y = gap;
        r
    }
}

/// A search box: magnifier at the left, a clear button at the right while there is text.
pub fn search_field(ui: &mut egui::Ui, id: egui::Id, text: &mut String, hint: &str, max: usize) -> Response {
    let p = pal();
    let r = ui
        .scope(|ui| {
            let v = ui.visuals_mut();
            v.extreme_bg_color = p.ground;
            v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border_strong);
            v.selection.stroke = Stroke::new(1.5, p.accent);
            ui.add(egui::TextEdit::singleline(text).id(id).char_limit(max).hint_text(hint).desired_width(f32::INFINITY).margin(Margin { left: 34, right: 30, top: 7, bottom: 7 }))
        })
        .inner;
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SearchInput, true, hint));
    let mid = r.rect.center().y;
    icons::paint(ui.painter(), egui::Rect::from_center_size(egui::pos2(r.rect.left() + 18.0, mid), vec2(16.0, 16.0)), Icon::Search, p.muted);
    if !text.is_empty() {
        let at = egui::Rect::from_center_size(egui::pos2(r.rect.right() - 16.0, mid), vec2(24.0, 24.0));
        let c = ui.interact(at, r.id.with("clear"), Sense::click());
        c.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Clear search"));
        icons::paint(ui.painter(), at.shrink(4.0), Icon::Close, if c.hovered() { p.text } else { p.muted });
        if c.clicked() {
            text.clear();
            r.request_focus();
            let mut r = r;
            r.mark_changed();
            return r;
        }
    }
    r
}

/// A row with a label, an optional description and an on/off switch at the right; the whole row toggles.
pub fn switch_row(ui: &mut egui::Ui, label: &str, desc: &str, on: &mut bool) -> Response {
    let p = pal();
    let w = ui.available_width();
    let text_w = w - 36.0 - sp::S2;
    let title = ui.painter().layout(label.into(), FontId::proportional(14.0), p.text, text_w);
    let sub = (!desc.is_empty()).then(|| ui.painter().layout(desc.into(), FontId::proportional(CAPTION), p.muted, text_w));
    let h = (title.size().y + sub.as_ref().map_or(0.0, |s| s.size().y + 2.0) + 2.0 * sp::S2).max(36.0);
    let (rect, mut r) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, true, *on, label));
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    let t = crate::motion::fade(ui.ctx(), r.id.with("sw"), *on, crate::motion::BASE);
    if ui.is_rect_visible(rect) {
        let g = ui.painter();
        if r.hovered() {
            g.rect_filled(rect.expand2(vec2(sp::S2, 0.0)), RADIUS, p.strong.gamma_multiply(0.07));
        }
        let top = rect.top() + (h - title.size().y - sub.as_ref().map_or(0.0, |s| s.size().y + 2.0)) / 2.0;
        let sub_y = top + title.size().y + 2.0;
        g.galley(egui::pos2(rect.left(), top), title, p.text);
        if let Some(s) = sub {
            g.galley(egui::pos2(rect.left(), sub_y), s, p.muted);
        }
        let track = egui::Rect::from_center_size(egui::pos2(rect.right() - 18.0, rect.center().y), vec2(36.0, 20.0));
        let off = p.border_strong;
        let fill = Color32::from_rgb(crate::motion::lerp(off.r() as f32, p.accent.r() as f32, t) as u8, crate::motion::lerp(off.g() as f32, p.accent.g() as f32, t) as u8, crate::motion::lerp(off.b() as f32, p.accent.b() as f32, t) as u8);
        g.rect_filled(track, 10, fill);
        g.circle_filled(egui::pos2(crate::motion::lerp(track.left() + 10.0, track.right() - 10.0, t), track.center().y), 7.0, if *on { p.on_accent } else { p.panel });
        if r.has_focus() {
            g.rect_stroke(rect.shrink(1.0), RADIUS, Stroke::new(2.0, p.accent), egui::StrokeKind::Inside);
        }
    }
    r
}

/// 2 to 4 exclusive options in one raised capsule. Returns whether the value changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let p = pal();
    let mut changed = false;
    egui::Frame::new().fill(p.raised).corner_radius(8).inner_margin(2).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (v, label) in options {
                let on = *value == *v;
                let b = egui::Button::new(RichText::new(*label).color(if on { p.text } else { p.muted })).fill(if on { p.accent.gamma_multiply(0.22) } else { Color32::TRANSPARENT }).stroke(Stroke::NONE).corner_radius(RADIUS).min_size(vec2(0.0, 28.0));
                let r = ui.add(b);
                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, *label));
                if r.clicked() && !on {
                    *value = *v;
                    changed = true;
                }
            }
        });
    });
    changed
}

/// Underline tabs along the top of a dialog body. Returns whether the tab changed.
pub fn tabs<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let p = pal();
    let mut changed = false;
    let width = ui.available_width();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = sp::S1;
        for (v, label) in options {
            let on = *value == *v;
            let g = ui.painter().layout_no_wrap((*label).into(), FontId::proportional(14.0), if on { p.text } else { p.muted });
            let (rect, r) = ui.allocate_exact_size(vec2(g.size().x + 2.0 * sp::S3, 36.0), Sense::click());
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, *label));
            let col = if on || r.hovered() { p.text } else { p.muted };
            ui.painter().galley(egui::pos2(rect.left() + sp::S3, rect.center().y - g.size().y / 2.0), g, col);
            if on {
                ui.painter().rect_filled(egui::Rect::from_min_size(egui::pos2(rect.left() + sp::S1, rect.bottom() - 2.0), vec2(rect.width() - 2.0 * sp::S1, 2.0)), 1, p.accent);
            }
            if r.has_focus() {
                ui.painter().rect_stroke(rect.shrink(1.0), RADIUS, Stroke::new(2.0, p.accent), egui::StrokeKind::Inside);
            }
            if r.clicked() && !on {
                *value = *v;
                changed = true;
            }
        }
    });
    rule(ui, width);
    changed
}

/// One clickable list row (`label`: its screen-reader name), `height` high (44 for two lines, 36 for one): hover and selected fills, content laid out left to right
/// and centred, `add` draws it. The row's own response is the click target; buttons inside it take their own clicks.
pub fn list_row(ui: &mut egui::Ui, label: &str, height: f32, selected: bool, add: impl FnOnce(&mut egui::Ui)) -> Response {
    let p = pal();
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, label));
    if ui.is_rect_visible(rect) {
        let fill = if selected { p.accent.gamma_multiply(0.18) } else if ui.rect_contains_pointer(rect) { p.strong.gamma_multiply(0.07) } else { Color32::TRANSPARENT };
        ui.painter().rect_filled(rect, RADIUS, fill);
        if r.has_focus() {
            ui.painter().rect_stroke(rect.shrink(1.0), RADIUS, Stroke::new(2.0, p.accent), egui::StrokeKind::Inside);
        }
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(sp::S3, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
        add(&mut child);
    }
    r
}

/// A small heading between blocks of a dialog body.
pub fn section_header(ui: &mut egui::Ui, text: &str) {
    ui.add_space(sp::S3 - sp::S2);
    ui.label(RichText::new(text).size(SECTION).strong().color(pal().text));
}

/// Centred icon and message for a list with nothing in it (the caller may add a button under it).
pub fn empty_state(ui: &mut egui::Ui, icon: Icon, message: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(sp::S4 + sp::S2);
        let (r, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
        icons::paint(ui.painter(), r, icon, pal().muted);
        ui.label(RichText::new(message).color(pal().muted));
        ui.add_space(sp::S2);
    });
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tone {
    Info,
    Warn,
    Error,
    Success,
}

/// A full-width message with a tinted background.
pub fn banner(ui: &mut egui::Ui, tone: Tone, text: &str) {
    let p = pal();
    let c = match tone {
        Tone::Info => p.accent,
        Tone::Warn => p.warn_text,
        Tone::Error => p.error,
        Tone::Success => p.online,
    };
    egui::Frame::new().fill(c.gamma_multiply(0.14)).stroke(Stroke::new(1.0, c.gamma_multiply(0.5))).corner_radius(RADIUS).inner_margin(Margin::symmetric(sp::S3 as i8, sp::S2 as i8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add(egui::Label::new(RichText::new(text).color(p.body)).wrap());
    });
}
