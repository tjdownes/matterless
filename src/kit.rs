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

pub const TITLE: f32 = 20.0;
pub const SECTION: f32 = 14.0;
pub const CAPTION: f32 = 12.0;
pub const CONTROL_H: f32 = 32.0;
const RADIUS: u8 = 6;
/// Buttons and segmented choices: fully round ends (the painter caps a radius at half the height).
const PILL: u8 = 255;
/// The inside of a text box: 32 high with a line of body text.
pub const BOX_MARGIN: Margin = Margin::symmetric(sp::S3 as i8, 7);

/// The look of a text box (the dialogs' own, and `TextEdit`s that cannot be a `Field`): everything `add` draws; `bad` outlines it in the error colour.
pub fn boxed<R>(ui: &mut egui::Ui, bad: bool, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let p = pal();
    restyled(ui, |v| {
        v.extreme_bg_color = p.ground;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, if bad { p.error } else { p.border_strong });
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, if bad { p.error } else { p.muted });
        v.selection.stroke = Stroke::new(1.5, if bad { p.error } else { p.accent });
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
            w.corner_radius = RADIUS.into();
        }
    }, add)
}

/// `add` with changed visuals. Not a child `Ui`: that would change how a wrapped row places what is in it.
fn restyled<R>(ui: &mut egui::Ui, set: impl FnOnce(&mut egui::Visuals), add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let was = ui.visuals().clone();
    set(ui.visuals_mut());
    let r = add(ui);
    *ui.visuals_mut() = was;
    r
}

/// The list of a `dropdown`.
fn popup_style(style: &mut egui::Style) {
    egui::containers::menu::menu_style(style);
    let p = pal();
    style.visuals.window_stroke = Stroke::new(1.0, p.border_strong);
    style.visuals.menu_corner_radius = 12.into();
    style.spacing.button_padding = vec2(sp::S2, sp::S1);
    style.spacing.interact_size.y = 28.0;
}

/// A dropdown drawn like the other controls, its list too: `add` finishes the `ComboBox` it is given.
pub fn dropdown<R>(ui: &mut egui::Ui, salt: impl std::hash::Hash + std::fmt::Debug, add: impl FnOnce(&mut egui::Ui, egui::ComboBox) -> R) -> R {
    let p = pal();
    let combo = egui::ComboBox::from_id_salt(salt).popup_style(popup_style.into());
    let was = std::mem::replace(&mut ui.spacing_mut().interact_size.y, CONTROL_H);
    let r = restyled(ui, |v| {
        for (w, edge) in [(&mut v.widgets.inactive, p.border_strong), (&mut v.widgets.hovered, p.muted), (&mut v.widgets.active, p.accent), (&mut v.widgets.open, p.accent)] {
            (w.weak_bg_fill, w.bg_stroke, w.corner_radius) = (p.ground, Stroke::new(1.0, edge), RADIUS.into());
        }
    }, |ui| add(ui, combo));
    ui.spacing_mut().interact_size.y = was;
    r
}

/// Scrolls so that `r` is in view and clear of the fade egui paints at a scroll edge with more behind it.
fn into_view(ui: &egui::Ui, r: &Response) {
    ui.scroll_to_rect(r.rect.expand2(vec2(0.0, ui.spacing().scroll.fade.size)), None);
}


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

/// What the footer being drawn knows about its buttons (`dialog::Parts::footer` sets it up and reads it back).
#[derive(Clone, Default)]
pub struct Foot {
    pub primary: Option<egui::Id>,
    /// Its enabled buttons in draw order: from the right to the left.
    pub ids: Vec<egui::Id>,
    /// Enter was pressed in a one-line `Field` this frame: the primary button counts as clicked.
    pub submit: bool,
}

pub fn foot_id() -> egui::Id {
    egui::Id::NULL.with("dialog-foot")
}

fn submitted_id() -> egui::Id {
    egui::Id::NULL.with("dialog-submit")
}

/// Was a one-line text box just left with Enter? A held key is not a second decision: repeats do not count.
fn entered(ui: &egui::Ui, r: &Response) -> bool {
    let enter = |e: &egui::Event| matches!(e, egui::Event::Key { key: egui::Key::Enter, pressed: true, repeat: false, .. });
    r.lost_focus() && ui.input(|i| i.events.iter().any(enter))
}

/// Call after drawing a one-line text box: Enter in it presses the dialog's primary button.
fn submits(ui: &egui::Ui, r: &Response) {
    if entered(ui, r) {
        let pass = ui.ctx().cumulative_pass_nr();
        ui.ctx().data_mut(|d| d.insert_temp(submitted_id(), pass));
    }
}

/// Was Enter pressed in a one-line box in this frame? The first footer to ask takes it, so it cannot answer a second dialog too.
pub fn take_submitted(ctx: &egui::Context) -> bool {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.remove_temp::<u64>(submitted_id())) == Some(pass)
}

fn row_id() -> egui::Id {
    egui::Id::NULL.with("row-name")
}

/// "label, row" inside `in_row`, else the label.
fn named(ui: &egui::Ui, label: &str) -> String {
    ui.ctx().data(|d| d.get_temp::<String>(row_id())).map_or_else(|| label.to_string(), |row| format!("{label}, {row}"))
}

/// Buttons (and segmented choices) drawn by `add` are named "label, row" for screen readers: ten "Remove" buttons in a list are otherwise all alike.
pub fn in_row(ui: &mut egui::Ui, row: &str, add: impl FnOnce(&mut egui::Ui)) {
    let on = crate::a11y::tree_on(ui.ctx());
    if on {
        ui.ctx().data_mut(|d| d.insert_temp(row_id(), crate::text::flat(row, 80)));
    }
    add(ui);
    if on {
        ui.ctx().data_mut(|d| d.remove::<String>(row_id()));
    }
}

/// A button's own stroke (none, or the border) also replaces egui's focus outline, so the focus is drawn: a ring just outside.
pub fn focus_ring(ui: &egui::Ui, r: &Response) {
    if r.has_focus() {
        ui.painter().rect_stroke(r.rect.expand(2.0), RADIUS + 2, Stroke::new(2.0, pal().accent), egui::StrokeKind::Outside);
    }
}

/// The same inside the edge, for a row that fills its panel (a ring around it would be cut off).
pub fn focus_ring_in(ui: &egui::Ui, r: &Response) {
    if r.has_focus() {
        ui.painter().rect_stroke(r.rect, RADIUS, Stroke::new(2.0, pal().accent), egui::StrokeKind::Inside);
    }
}

fn action(ui: &mut egui::Ui, label: &str, enabled: bool, fill: Color32, text: Color32, tip: &str) -> Response {
    let b = egui::Button::new(RichText::new(label).color(text).strong()).fill(fill).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(72.0, CONTROL_H));
    let r = ui.add_enabled(enabled, b);
    if r.gained_focus() {
        into_view(ui, &r); // Tab into a button inside a scroll area brings it into view
    }
    if r.has_focus() {
        ui.painter().rect_stroke(r.rect.expand(2.0), PILL, Stroke::new(2.0, pal().accent), egui::StrokeKind::Outside);
    }
    if enabled {
        ui.ctx().data_mut(|d| {
            if let Some(f) = d.get_temp_mut_or_default::<Option<Foot>>(foot_id()) {
                f.ids.push(r.id);
            }
        });
    }
    let name = named(ui, label);
    ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(name));
    #[cfg(test)]
    crate::icons::SEEN.with(|s| {
        s.borrow_mut().push((format!("button {label}"), r.rect));
        if r.has_focus() {
            s.borrow_mut().push((format!("focused button {label}"), r.rect));
        }
    });
    if tip.is_empty() { r } else { r.on_hover_text(tip) }
}

/// The main action of a dialog (one per dialog, the rightmost).
pub fn primary(ui: &mut egui::Ui, label: &str, enabled: bool) -> bool {
    let r = action(ui, label, enabled, pal().accent, pal().on_accent, "");
    let mut enter = false;
    if enabled {
        ui.ctx().data_mut(|d| {
            if let Some(f) = d.get_temp_mut_or_default::<Option<Foot>>(foot_id()) {
                enter = f.submit && f.primary.is_none();
                f.primary.get_or_insert(r.id);
            }
        });
    }
    r.clicked() || enter
}

/// Cancel and other non-committing actions.
pub fn secondary(ui: &mut egui::Ui, label: &str, enabled: bool) -> bool {
    secondary_tip(ui, label, enabled, "")
}

/// `secondary` with a tooltip.
pub fn secondary_tip(ui: &mut egui::Ui, label: &str, enabled: bool, tip: &str) -> bool {
    action(ui, label, enabled, pal().raised, pal().text, tip).clicked()
}

/// The main action when it destroys or sends something away (delete, leave, archive).
pub fn danger(ui: &mut egui::Ui, label: &str, enabled: bool) -> bool {
    action(ui, label, enabled, pal().badge_bg, pal().on_badge, "").clicked()
}

/// A question with one action and Cancel, drawn in the dialog `d`: `Some(true)` for the action, `Some(false)` for Cancel, the x, Esc or a
/// click outside, None while it is open. `body` draws the text and says whether the action may be pressed now.
pub fn confirm(host: &egui::Ui, d: crate::dialog::Dialog, label: &str, destroys: bool, body: impl FnOnce(&mut egui::Ui) -> bool) -> Option<bool> {
    let (mut ready, mut go, mut cancel) = (false, false, false);
    let d = if destroys { d.destroys() } else { d };
    let out = d.actions().show(host, |ui, dlg| {
        dlg.body(ui, |ui, _| ready = body(ui));
        dlg.footer(ui, |ui| {
            go = if destroys { danger(ui, label, ready) } else { primary(ui, label, ready) };
            cancel = secondary(ui, "Cancel", true);
        });
    });
    if go { Some(true) } else { (cancel || out.close).then_some(false) }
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
    password: bool,
}

impl<'a> Field<'a> {
    pub fn new(label: &'a str, text: &'a mut String) -> Self {
        Self { label, text, hint: "", help: "", error: "", max: usize::MAX, rows: 1, enabled: true, password: false }
    }
    /// Dots instead of the text (one line only).
    pub fn password(mut self) -> Self {
        self.password = true;
        self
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
        let label = (!self.label.is_empty()).then(|| ui.label(caption(self.label)));
        let label_id = label.as_ref().map(|l| l.id);
        #[cfg(test)]
        if let Some(l) = &label {
            crate::icons::SEEN.with(|s| s.borrow_mut().push((format!("label {}", self.label), l.rect)));
        }
        let r = boxed(ui, bad, |ui| {
            let edit = if self.rows > 1 { egui::TextEdit::multiline(self.text).desired_rows(self.rows) } else { egui::TextEdit::singleline(self.text) };
            ui.add_enabled(self.enabled, edit.password(self.password).char_limit(self.max).hint_text(self.hint).desired_width(f32::INFINITY).margin(BOX_MARGIN))
        });
        if r.gained_focus() {
            into_view(ui, &r);
        }
        if self.rows == 1 {
            submits(ui, &r);
        }
        if self.password {
            forget_undo(ui.ctx(), r.id);
        }
        #[cfg(test)]
        crate::icons::SEEN.with(|s| s.borrow_mut().push((format!("field {}", self.label), r.rect)));
        let r = if let Some(id) = label_id { r.labelled_by(id) } else { r }; // the caption names the box; the box keeps reporting its own text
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
    let r = boxed(ui, false, |ui| ui.add(egui::TextEdit::singleline(text).id(id).char_limit(max).hint_text(hint).desired_width(f32::INFINITY).margin(Margin { left: 34, right: 30, ..BOX_MARGIN })));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SearchInput, true, hint));
    #[cfg(test)]
    icons::SEEN.with(|s| s.borrow_mut().push((format!("field {hint}"), r.rect)));
    let mid = r.rect.center().y;
    icons::paint(ui.painter(), egui::Rect::from_center_size(egui::pos2(r.rect.left() + 18.0, mid), vec2(16.0, 16.0)), Icon::Search, p.muted);
    if !text.is_empty() {
        let at = egui::Rect::from_center_size(egui::pos2(r.rect.right() - 16.0, mid), vec2(24.0, 24.0));
        let c = ui.interact(at, r.id.with("clear"), Sense::click());
        c.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Clear search"));
        focus_ring(ui, &c);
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
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, ui.is_enabled(), *on, label));
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    let t = crate::motion::fade(ui.ctx(), r.id.with("sw"), *on, crate::motion::BASE);
    if ui.is_rect_visible(rect) {
        let g = ui.painter();
        if r.hovered() {
            g.rect_filled(rect.expand2(vec2(sp::S2, 0.0)), RADIUS, p.strong.gamma_multiply(0.06));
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

/// Empty the undo history of a text box, which would keep what was typed in it: called in every frame for passwords and other secrets.
pub fn forget_undo(ctx: &egui::Context, id: egui::Id) {
    if let Some(mut state) = egui::TextEdit::load_state(ctx, id) {
        state.clear_undoer(); // (the history is shared with the stored state)
    }
}

/// egui's radio buttons and check boxes in `f` in the dialogs' look: an outlined box (the empty one must be seen, most of all on white),
/// the mark in the link colour, moved to black or white if it would not show in the box (custom themes). Colours come from `ui.visuals()`: some are drawn in menus of the sidebar, where `pal()` is the sidebar's.
pub fn outlined<R>(ui: &mut egui::Ui, f: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let was = ui.style().visuals.clone();
    let text_was = was.override_text_color;
    restyled(ui, |v| {
        let (edge, fill, text) = (was.weak_text_color(), was.window_fill, was.widgets.noninteractive.fg_stroke.color);
        let mark = crate::custom_theme::readable(was.hyperlink_color, &[fill], 3.0);
        v.override_text_color = text_was.or(Some(text)); // the words keep their colour; `fg_stroke` colours the mark
        for (w, edge) in [(&mut v.widgets.inactive, edge), (&mut v.widgets.hovered, text), (&mut v.widgets.active, mark)] {
            (w.bg_fill, w.bg_stroke, w.fg_stroke, w.corner_radius) = (fill, Stroke::new(1.0, edge), Stroke::new(2.0, mark), 4.into());
        }
    }, f)
}

/// One of a few exclusive options as a row: a radio circle, the label, a description under it. The whole row is the hit area.
pub fn radio_row(ui: &mut egui::Ui, on: bool, label: &str, desc: &str) -> Response {
    let p = pal();
    let w = ui.available_width();
    let text_w = w - 20.0 - sp::S3;
    let title = ui.painter().layout(label.into(), FontId::proportional(14.0), p.text, text_w);
    let sub = ui.painter().layout(desc.into(), FontId::proportional(CAPTION), p.muted, text_w);
    let h = title.size().y + sub.size().y + 2.0 + 2.0 * sp::S2;
    let (rect, r) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, format!("{label}, {desc}")));
    if ui.is_rect_visible(rect) {
        let g = ui.painter();
        if r.hovered() {
            g.rect_filled(rect.expand2(vec2(sp::S2, 0.0)), RADIUS, p.strong.gamma_multiply(0.06));
        }
        let c = egui::pos2(rect.left() + 10.0, rect.top() + sp::S2 + title.size().y / 2.0);
        g.circle_stroke(c, 8.0, Stroke::new(1.5, if on { p.accent } else { p.border_strong }));
        if on {
            g.circle_filled(c, 4.5, p.accent);
        }
        let x = rect.left() + 20.0 + sp::S3;
        let sub_y = rect.top() + sp::S2 + title.size().y + 2.0;
        g.galley(egui::pos2(x, rect.top() + sp::S2), title, p.text);
        g.galley(egui::pos2(x, sub_y), sub, p.muted);
        if r.has_focus() {
            g.rect_stroke(rect.shrink(1.0), RADIUS, Stroke::new(2.0, p.accent), egui::StrokeKind::Inside);
        }
    }
    r
}

/// A few exclusive options in one raised capsule (in lines when they are too wide), the chosen one filled. Returns whether the value changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let p = pal();
    let mut changed = false;
    // one line: a capsule; wrapped: the same radius still reads as a rounded box
    egui::Frame::new().fill(p.raised).corner_radius(16).inner_margin(2).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
            ui.spacing_mut().button_padding.x = sp::S3;
            for (v, label) in options {
                let on = *value == *v;
                let b = egui::Button::new(RichText::new(*label).color(if on { p.on_accent } else { p.muted }).strong()).fill(if on { p.accent } else { Color32::TRANSPARENT }).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(0.0, 28.0));
                let r = ui.add(b);
                if r.has_focus() {
                    // inside the edge, where it has a colour to stand against (an accent ring around the accent fill would not show)
                    ui.painter().rect_stroke(r.rect.shrink(2.0), PILL, Stroke::new(2.0, if on { p.on_accent } else { p.accent }), egui::StrokeKind::Inside);
                }
                let name = named(ui, label); // (outside the closure, which runs while egui's data is locked)
                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), on, &name));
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

/// Call first in every popup menu and submenu (egui gives a submenu none of its parent's spacing): 32 high lines that touch.
pub fn menu(ui: &mut egui::Ui) {
    let s = ui.spacing_mut();
    (s.interact_size.y, s.item_spacing.y, s.button_padding.x) = (CONTROL_H, 0.0, sp::S2);
}

/// One line of a popup menu; true when it was picked (the menu closes).
pub fn menu_item(ui: &mut egui::Ui, label: impl Into<egui::WidgetText>) -> bool {
    let r = ui.button(label.into());
    if r.gained_focus() {
        r.scroll_to_me(None); // the arrow keys reach lines a long list has scrolled away
    }
    #[cfg(test)]
    crate::icons::SEEN.with(|s| s.borrow_mut().push(("menu item".into(), r.rect)));
    let picked = r.clicked();
    if picked {
        ui.close();
    }
    picked
}

/// `menu_item` for a line that destroys, leaves or hides something.
pub fn menu_danger(ui: &mut egui::Ui, label: &str) -> bool {
    menu_item(ui, RichText::new(label).color(pal().error))
}

/// The line between groups of a menu: 1 pt with `S1` above and below.
pub fn menu_separator(ui: &mut egui::Ui) {
    ui.add(egui::Separator::default().spacing(1.0 + 2.0 * sp::S1));
}

/// The close button laid over a picture or video: a dark disc, readable on any picture, with the dialogs' close icon.
pub fn media_close(ui: &mut egui::Ui, center: egui::Pos2) -> Response {
    let at = egui::Rect::from_center_size(center, vec2(28.0, 28.0));
    let r = ui.interact(at, ui.make_persistent_id("media-close"), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Close"));
    #[cfg(test)]
    crate::icons::SEEN.with(|s| s.borrow_mut().push(("media close".into(), at)));
    ui.painter().circle_filled(center, 13.0, Color32::from_black_alpha(if r.hovered() { 210 } else { 140 }));
    if r.has_focus() {
        ui.painter().circle_stroke(center, 14.0, Stroke::new(2.0, pal().accent));
    }
    icons::paint(ui.painter(), at.shrink(5.0), Icon::Close, Color32::WHITE);
    r.on_hover_text("Close (Esc)")
}

/// The two halves of a `list_row`: call `actions` first (they are laid out at the right and their width is reserved), then `text`
/// (which truncates inside what is left), so a long text never runs under a button.
pub struct RowParts<'a> {
    name: &'a str,
    rect: egui::Rect,
    reserved: std::cell::Cell<f32>,
}

impl RowParts<'_> {
    pub fn actions(&self, ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(self.rect).layout(egui::Layout::right_to_left(egui::Align::Center)));
        child.spacing_mut().item_spacing.x = sp::S2;
        in_row(&mut child, self.name, add);
        self.reserved.set(child.min_rect().width() + sp::S2);
    }

    /// Leading picture, name and so on, left to right and centred; `ui.available_width()` is what the actions left.
    pub fn text(&self, ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
        let rect = egui::Rect::from_min_max(self.rect.min, egui::pos2((self.rect.right() - self.reserved.get()).max(self.rect.left() + 20.0), self.rect.bottom()));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
        add(&mut child);
    }
}

/// A row's two lines (`RowParts::text`), centred in the row and truncated; `gap` between them.
pub fn lines(ui: &mut egui::Ui, gap: f32, first: RichText, second: Option<RichText>) {
    let height = |ui: &mut egui::Ui, t: &RichText| {
        let style = ui.style().clone();
        ui.fonts_mut(|f| t.font_height(f, &style))
    };
    let h = height(ui, &first) + second.as_ref().map_or(0.0, |s| gap + height(ui, s));
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(((ui.available_height() - h) / 2.0).max(0.0));
        ui.add(egui::Label::new(first).truncate());
        if let Some(s) = second {
            ui.add_space(gap);
            ui.add(egui::Label::new(s).truncate());
        }
    });
}

/// One clickable list row (`label`: its screen-reader name), `height` high (44 for two lines, 36 for one): hover and selected fills.
/// `clicks`: a click on the row does something. Its text cannot be selected then, as that would take the click; in other rows it can.
/// `add` draws it with `RowParts`. The row's own response is the click target; buttons inside it take their own clicks.
pub fn list_row(ui: &mut egui::Ui, label: &str, height: f32, selected: bool, clicks: bool, add: impl FnOnce(&mut egui::Ui, &RowParts)) -> Response {
    let p = pal();
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, label));
    if r.gained_focus() {
        into_view(ui, &r); // Tab into a row out of view brings it into view
    }
    // made for every row, in view or not: what is drawn inside must not move the ids of the rows after it (Tab would lose its place)
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    child.style_mut().interaction.selectable_labels &= !clicks;
    if ui.is_rect_visible(rect) {
        let fill = if selected { p.accent.gamma_multiply(0.08) } else if ui.rect_contains_pointer(rect) { p.strong.gamma_multiply(0.06) } else { Color32::TRANSPARENT };
        ui.painter().rect_filled(rect, RADIUS, fill);
        if r.has_focus() {
            ui.painter().rect_stroke(rect.shrink(1.0), RADIUS, Stroke::new(2.0, p.accent), egui::StrokeKind::Inside);
        } else if selected {
            ui.painter().rect_stroke(rect.shrink(1.0), RADIUS, Stroke::new(1.0, p.accent), egui::StrokeKind::Inside); // (the tint alone is too faint to find)
        }
        add(&mut child, &RowParts { name: label, rect: rect.shrink2(vec2(sp::S3, 0.0)), reserved: std::cell::Cell::new(0.0) });
    }
    r
}

/// The height a list may take in a fixed-size body: what is left, minus `reserve` for what is drawn after it (a banner or a line with a button is `BANNER_H`), so nothing after the list runs into the footer.
pub fn list_height(ui: &egui::Ui, reserve: f32) -> f32 {
    (ui.available_height() - reserve).max(80.0)
}
pub const BANNER_H: f32 = 52.0;

/// `s` cut in the middle with an ellipsis to at most `max` characters (the end of a host name is the part that matters).
pub fn middle(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max || max < 3 {
        return s.chars().take(max).collect();
    }
    let (head, tail) = ((max - 1) / 2, max - 1 - (max - 1) / 2);
    format!("{}…{}", s.chars().take(head).collect::<String>(), s.chars().skip(n - tail).collect::<String>())
}

/// A box that takes the keyboard focus when its dialog opens (`first`: `Parts::first_frame`), even from the message box behind it, so the
/// first keystroke lands here; on later frames it asks only if nothing has the focus, so Tab can leave it.
pub fn focus_open(ui: &egui::Ui, r: &Response, first: bool) {
    if first {
        ui.memory_mut(|m| {
            if let Some(old) = m.focused() {
                m.surrender_focus(old);
            }
        });
        r.request_focus();
    } else if ui.memory(|m| m.focused().is_none() && m.allows_interaction(ui.layer_id())) && !r.lost_focus() {
        // (not from under another dialog, whose question would then have typed text land here)
        r.request_focus(); // not in the frame it was left: that would hide the Enter from `lost_focus()`
    }
}

/// Enter in a box that is not the dialog's first: the focus stays there, or `focus_open` of the first would take it next frame.
pub fn entered_keep(ui: &egui::Ui, r: &Response) -> bool {
    let entered = entered(ui, r);
    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        r.request_focus(); // a held Enter too
    }
    entered
}

/// A list's scroll area, back at the top on the first frame of an opening.
pub fn scroll_top(area: egui::ScrollArea, first: bool) -> egui::ScrollArea {
    if first { area.vertical_scroll_offset(0.0) } else { area }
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn a_long_name_is_cut_in_the_middle_and_keeps_its_end() {
        let host = format!("{}.evil.example.com", "a".repeat(200));
        let m = middle(&host, 40);
        assert_eq!(m.chars().count(), 40);
        assert!(m.ends_with("evil.example.com") && m.contains('…'));
        assert_eq!(middle("short", 40), "short");
        assert_eq!(middle("abcdef", 2), "ab");
    }

    #[test]
    fn a_rows_two_lines_are_centred_beside_its_button() {
        let ctx = egui::Context::default();
        crate::theme(&ctx);
        let (mut text, mut button) = (0.0, 0.0);
        for _ in 0..2 {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                list_row(ui, "row", 44.0, false, false, |ui, row| {
                    row.actions(ui, |ui| {
                        secondary(ui, "Join", true);
                        button = ui.min_rect().center().y;
                    });
                    row.text(ui, |ui| {
                        lines(ui, 0.0, RichText::new("Name"), Some(caption("About it")));
                        text = ui.min_rect().center().y;
                    });
                });
            });
            out.textures_delta.clear();
        }
        let shapes = ctx.run_ui(Default::default(), |ui| {
            list_row(ui, "row", 44.0, false, false, |ui, row| row.text(ui, |ui| lines(ui, 0.0, RichText::new("Name"), Some(caption("About it")))));
        });
        let ys: Vec<egui::Rect> = shapes.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.visual_bounding_rect()) } else { None }).collect();
        let mid = (ys.iter().map(|r| r.top()).fold(f32::MAX, f32::min) + ys.iter().map(|r| r.bottom()).fold(0.0, f32::max)) / 2.0;
        assert!((mid - button).abs() < 3.0, "text {mid} ({text}), button {button}");
    }

    #[test]
    fn tab_reaches_every_row_and_button_of_a_long_list() {
        let ctx = egui::Context::default();
        let (mut rows, mut buttons) = (std::collections::HashSet::new(), std::collections::HashSet::new());
        let frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput { events, ..Default::default() };
            ctx.run_ui(input, |ui| {
                egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
                    for _ in 0..40 {
                        list_row(ui, "row", 44.0, false, false, |ui, row| row.actions(ui, |ui| { secondary(ui, "Join", true); }));
                    }
                });
            })
            .textures_delta
            .clear();
        };
        frame(vec![]);
        for _ in 0..80 {
            frame(vec![egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
            for _ in 0..20 {
                frame(vec![]); // the list scrolls to the focused row
            }
            if let Some(r) = ctx.memory(|m| m.focused()).and_then(|f| ctx.read_response(f)) {
                if r.rect.height() == 44.0 { rows.insert(r.id) } else { buttons.insert(r.id) };
            }
        }
        assert_eq!((rows.len(), buttons.len()), (40, 40));
    }

    /// Double-clicks at `pos` and copies: the text copied.
    pub(crate) fn copied(ctx: &egui::Context, pos: egui::Pos2, mut ui: impl FnMut(&mut egui::Ui)) -> Option<String> {
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let mut copied = None;
        for events in [vec![], vec![egui::Event::PointerMoved(pos)], vec![button(true)], vec![button(false)], vec![button(true)], vec![button(false)], vec![egui::Event::Copy]] {
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, &mut ui);
            out.textures_delta.clear();
            copied = out.platform_output.commands.iter().find_map(|c| if let egui::OutputCommand::CopyText(t) = c { Some(t.clone()) } else { None }).or(copied);
        }
        copied
    }

    #[test]
    fn the_text_of_a_row_takes_the_click_or_can_be_copied() {
        for clicks in [true, false] {
            let ctx = egui::Context::default();
            crate::theme(&ctx);
            let mut clicked = false;
            let text = copied(&ctx, egui::pos2(60.0, 26.0), |ui| {
                clicked |= list_row(ui, "row", 36.0, false, clicks, |ui, row| row.text(ui, |ui| drop(ui.add(egui::Label::new("abcdefghijklmnopqrstuvwxyz").truncate())))).clicked();
            });
            assert_eq!((clicked, text.as_deref()), (clicks, (!clicks).then_some("abcdefghijklmnopqrstuvwxyz")));
        }
    }

    #[test]
    fn menu_lines_are_32_high_and_touch_and_a_separator_adds_9() {
        let ctx = egui::Context::default();
        icons::SEEN.with(|s| s.borrow_mut().clear());
        let mut out = ctx.run_ui(Default::default(), |ui| {
            menu(ui);
            menu_item(ui, "Mute");
            menu_item(ui, "Copy link");
            menu_separator(ui);
            menu_danger(ui, "Leave");
        });
        out.textures_delta.clear();
        let r: Vec<egui::Rect> = icons::SEEN.with(|s| s.borrow().iter().filter(|(n, _)| n == "menu item").map(|(_, r)| *r).collect());
        assert!(r.iter().all(|r| r.height() == CONTROL_H), "{r:?}");
        assert_eq!((r[1].top() - r[0].bottom(), r[2].top() - r[1].bottom()), (0.0, 9.0));
    }

    #[test]
    fn a_menu_line_that_takes_the_focus_is_scrolled_into_view() {
        let ctx = egui::Context::default();
        let tab = egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let mut view = egui::Rect::NOTHING;
        let mut frame = |events| {
            icons::SEEN.with(|s| s.borrow_mut().clear());
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                menu(ui);
                view = egui::ScrollArea::vertical().max_height(100.0).show(ui, |ui| (0..20).for_each(|i| { menu_item(ui, format!("line {i}")); })).inner_rect;
            });
            out.textures_delta.clear();
            view
        };
        (0..15).for_each(|_| { frame(vec![tab.clone()]); });
        (0..60).for_each(|_| { frame(vec![]); }); // the scroll is animated
        let view = frame(vec![]);
        let line = icons::SEEN.with(|s| s.borrow().iter().filter(|(n, _)| n == "menu item").nth(14).map(|(_, r)| *r)).unwrap();
        assert!(view.contains(line.center()), "line 15 {line:?} is outside {view:?}");
    }

    #[test]
    fn a_row_keeps_its_text_clear_of_its_buttons() {
        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(600.0, 300.0))), ..Default::default() };
        let (mut text_right, mut button_left) = (0.0, f32::MAX);
        for _ in 0..2 {
            let mut out = ctx.run_ui(input.clone(), |ui| {
                ui.set_width(400.0);
                list_row(ui, "row", 44.0, false, false, |ui, row| {
                    row.actions(ui, |ui| {
                        secondary(ui, "Join", true);
                        button_left = ui.min_rect().left();
                    });
                    row.text(ui, |ui| {
                        ui.add(egui::Label::new("x".repeat(250)).truncate());
                        text_right = ui.min_rect().right();
                    });
                });
            });
            out.textures_delta.clear();
        }
        assert!(text_right <= button_left, "250 characters end at {text_right}, the button starts at {button_left}");
    }
}
