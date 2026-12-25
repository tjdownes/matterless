// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Small widgets shared by several windows: the user's picture or initials, day dividers and the labelled text field.

use crate::PicState;
use crate::settings::pal;
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Margin, RichText, Sense, Stroke, vec2};
use std::collections::HashMap;

/// Like `ui.put`, but the layout cursor stays where it was: egui's `put` moves it to just below the widget, which pulls whatever is
/// laid out next up under a header or row that the widget was only drawn on top of.
pub(crate) fn put_at(ui: &mut egui::Ui, rect: egui::Rect, widget: impl egui::Widget) -> egui::Response {
    ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::centered_and_justified(egui::Direction::TopDown))).add(widget)
}

pub(crate) const AVATARS: [Color32; 6] = [
    Color32::from_rgb(0x7c, 0xc4, 0xff),
    Color32::from_rgb(0xff, 0xb8, 0x6b),
    Color32::from_rgb(0xb6, 0x9c, 0xff),
    Color32::from_rgb(0x6f, 0xdc, 0x9f),
    Color32::from_rgb(0xff, 0x9e, 0xb5),
    Color32::from_rgb(0xe8, 0xd4, 0x6a),
];

pub(crate) fn initials(s: &str) -> String {
    let w: Vec<&str> = s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let i: String = if w.len() >= 2 {
        w.iter().take(2).filter_map(|w| w.chars().next()).collect()
    } else {
        w.first().map(|w| w.chars().take(2).collect()).unwrap_or_default()
    };
    i.to_uppercase()
}

pub(crate) fn avatar_color(user_id: &str) -> Color32 {
    AVATARS[user_id.bytes().map(usize::from).sum::<usize>() % AVATARS.len()]
}

pub(crate) fn avatar_texture<'a>(avatars: &'a HashMap<String, PicState>, id: &str) -> Option<&'a egui::TextureHandle> {
    match avatars.get(id) {
        Some(PicState::Ready(t)) => Some(t),
        _ => None,
    }
}

/// The user's picture in a rounded square, or their coloured initials.
pub(crate) fn avatar(ui: &mut egui::Ui, id: &str, name: &str, size: f32, picture: Option<&egui::TextureHandle>) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    avatar_at(ui, rect, id, name, picture);
}

pub(crate) fn avatar_at(ui: &mut egui::Ui, rect: egui::Rect, id: &str, name: &str, picture: Option<&egui::TextureHandle>) {
    let radius = CornerRadius::same((rect.width() * 0.22).round() as u8);
    match picture {
        Some(t) => {
            put_at(ui, rect, egui::Image::new((t.id(), rect.size())).corner_radius(radius)); // (not `put`: it would move the cursor to under the picture)
        }
        None => {
            ui.painter().rect_filled(rect, radius, avatar_color(id));
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, initials(name), FontId::proportional(rect.width() * 0.38), Color32::from_rgb(0x0d, 0x10, 0x14));
        }
    }
}

pub(crate) fn day_divider(ui: &mut egui::Ui, text: &str) {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text)); // painted text is not in the screen reader's tree
    let font = FontId::proportional(12.0);
    let w = ui.painter().layout_no_wrap(text.into(), font, pal().faint).size().x;
    let (y, mid) = (rect.center().y, rect.center().x);
    let line = Stroke::new(1.0, pal().border);
    ui.painter().line_segment([egui::pos2(rect.left(), y), egui::pos2(mid - w / 2.0 - 12.0, y)], line);
    ui.painter().line_segment([egui::pos2(mid + w / 2.0 + 12.0, y), egui::pos2(rect.right(), y)], line);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(12.0), pal().faint);
}

/// The "New messages" line: like a day divider, in the accent color.
pub(crate) fn new_messages_line(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let font = FontId::proportional(12.0);
    let w = ui.painter().layout_no_wrap("New messages".into(), font.clone(), pal().accent).size().x;
    let (y, mid) = (rect.center().y, rect.center().x);
    let line = Stroke::new(1.0, pal().accent);
    ui.painter().line_segment([egui::pos2(rect.left(), y), egui::pos2(mid - w / 2.0 - 12.0, y)], line);
    ui.painter().line_segment([egui::pos2(mid + w / 2.0 + 12.0, y), egui::pos2(rect.right(), y)], line);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, "New messages", font, pal().accent);
}

pub(crate) fn field(ui: &mut egui::Ui, label: &str, text: &mut String, password: bool) -> egui::Response {
    let caption = ui.label(RichText::new(label).size(12.0).color(pal().muted)).id;
    // an outline and the raised colour: in the light theme the page colour was the box's colour, so the box could not be seen at all
    let r = ui
        .scope(|ui| {
            let v = ui.visuals_mut();
            v.extreme_bg_color = pal().panel;
            v.widgets.inactive.bg_stroke = Stroke::new(1.0, pal().border);
            ui.add(egui::TextEdit::singleline(text).id_salt(label).password(password).desired_width(f32::INFINITY).margin(Margin::symmetric(12, 11)))
        })
        .inner
        .labelled_by(caption);
    // as in `kit::Field`: egui's undo history would keep what was typed
    if password && let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), r.id) {
        state.clear_undoer();
    }
    ui.add_space(8.0);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn egui_keeps_no_history_of_a_login_password() {
        let ctx = egui::Context::default();
        let (mut typed, mut time, mut id) = (String::new(), 0.0, None::<egui::Id>);
        let mut frame = |typed: &mut String, events: Vec<egui::Event>| {
            time += 2.0; // long enough for egui to make an undo point
            if let Some(id) = id {
                ctx.memory_mut(|m| m.request_focus(id));
            }
            let input = egui::RawInput { events, time: Some(time), ..Default::default() };
            ctx.run_ui(input, |ui| id = Some(field(ui, "Password", typed, true).id)).textures_delta.clear();
            id
        };
        frame(&mut typed, vec![]);
        let mut last = None;
        for t in ["sec", "ret"] {
            frame(&mut typed, vec![egui::Event::Text(t.into())]);
            last = frame(&mut typed, vec![]);
        }
        assert_eq!(typed, "secret", "the field was typed into");
        let state = egui::TextEdit::load_state(&ctx, last.unwrap()).unwrap();
        let other = (state.cursor.char_range().unwrap_or_default(), String::new());
        assert!(!state.undoer().has_undo(&other), "nothing to undo back to");
    }

    #[test]
    fn avatar_colour_is_stable_per_id() {
        assert_eq!(avatar_color("abc"), avatar_color("abc"));
        assert_eq!(avatar_color(""), AVATARS[0]);
    }

    #[test]
    fn initials_from_names_and_usernames() {
        assert_eq!(initials("Team America"), "TA");
        assert_eq!(initials("tj"), "TJ");
        assert_eq!(initials("maya.ortiz"), "MO");
        assert_eq!(initials(""), "");
    }
}
