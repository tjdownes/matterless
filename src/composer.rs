// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The message box (spec 062), shared by the channel box and the thread reply box: file cards with a thumbnail and the state of
//! their upload, the text area (or the Markdown preview in its place), the formatting bar and the bottom row of icon buttons, and the
//! edits the bar and its shortcuts make to the draft.

use super::*;
use attach::{Att, Up};
use egui::text::{CCursor, CCursorRange};
use format::{Kind, Sel};
use icons::Icon;

/// What a click on a file card asks for.
pub enum CardAct {
    Remove(u64),
    Retry(u64),
}

const CARD_W: f32 = 200.0;
const CARD_H: f32 = 56.0;
const THUMB: f32 = 40.0;

/// One line of fitted text (cut with an ellipsis) at `pos`.
fn fitted(p: &egui::Painter, pos: egui::Pos2, text: &str, size: f32, color: Color32, width: f32) {
    let mut job = egui::text::LayoutJob::simple(text.to_string(), FontId::proportional(size), color, width);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    let g = p.layout_job(job);
    p.galley(pos, g, color);
}

/// The cards of a box's files: a picture shows its thumbnail, other files a file icon; each has its state (spinner and a moving bar while
/// it uploads, an error with Retry when it failed) and an X to remove it.
pub fn cards(ui: &mut egui::Ui, list: &[Att]) -> Option<CardAct> {
    let mut act = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for a in list {
            let failed = matches!(a.up, Up::Failed(_));
            let (rect, r) = ui.allocate_exact_size(vec2(CARD_W, CARD_H), if failed { Sense::click() } else { Sense::hover() });
            let state = match &a.up {
                Up::Uploading => "uploading",
                Up::Done(_) => "attached",
                Up::Failed(_) => "failed, press to retry",
            };
            r.widget_info(|| egui::WidgetInfo::labeled(if failed { egui::Role::Button } else { egui::Role::Label }, true, format!("{}, {state}", a.name)));
            let p = ui.painter();
            p.rect(rect, 8, pal().raised, Stroke::new(1.0, if failed { pal().error } else { pal().border }), StrokeKind::Inside);
            let tr = egui::Rect::from_min_size(rect.left_top() + vec2(8.0, (CARD_H - THUMB) / 2.0), vec2(THUMB, THUMB));
            match &a.thumb {
                Some(t) => {
                    // the middle square of the picture
                    let [w, h] = t.resolution();
                    let (fw, fh) = (w as f32, h as f32);
                    let s = fw.min(fh);
                    let (u, v) = ((1.0 - s / fw) / 2.0, (1.0 - s / fh) / 2.0);
                    egui::Image::new((t.id(), vec2(THUMB, THUMB))).uv(egui::Rect::from_min_max(egui::pos2(u, v), egui::pos2(1.0 - u, 1.0 - v))).corner_radius(6).paint_at(ui, tr);
                }
                None => {
                    p.rect_filled(tr, 6, pal().panel);
                    icons::paint(p, egui::Rect::from_center_size(tr.center() - vec2(0.0, 4.0), vec2(20.0, 20.0)), Icon::File, pal().muted);
                    let ext = a.name.rsplit_once('.').map(|(_, e)| e.chars().take(4).collect::<String>().to_uppercase()).unwrap_or_default();
                    p.text(tr.center_bottom() - vec2(0.0, 6.0), Align2::CENTER_CENTER, ext, FontId::proportional(8.5), pal().faint);
                }
            }
            let text_x = tr.right() + 9.0;
            let width = rect.right() - text_x - 26.0;
            fitted(p, egui::pos2(text_x, rect.top() + 11.0), &a.name, 13.0, pal().text, width);
            let (second, color) = match &a.up {
                Up::Uploading => ("Uploading…".to_string(), pal().muted),
                Up::Done(_) => (media::human_size(a.size as i64), pal().faint),
                Up::Failed(_) => ("Failed. Click to retry".to_string(), pal().error),
            };
            fitted(p, egui::pos2(text_x, rect.top() + 31.0), &second, 11.5, color, width);
            if a.up == Up::Uploading {
                p.rect_filled(tr, 6, Color32::from_black_alpha(110));
                egui::Spinner::new().size(18.0).color(Color32::WHITE).paint_at(ui, egui::Rect::from_center_size(tr.center(), vec2(18.0, 18.0)));
                // an indeterminate bar along the bottom edge (the body is sent in one piece: there is no byte count to show)
                let t = ui.input(|i| i.time) as f32;
                let bar = egui::Rect::from_min_max(egui::pos2(rect.left() + 6.0, rect.bottom() - 4.0), egui::pos2(rect.right() - 6.0, rect.bottom() - 2.0));
                let seg = bar.width() * 0.3;
                let x = bar.left() + (bar.width() + seg) * ((t * 0.9) % 1.0) - seg;
                ui.painter().with_clip_rect(bar).rect_filled(egui::Rect::from_min_size(egui::pos2(x, bar.top()), vec2(seg, bar.height())), 1, pal().accent);
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
            }
            if failed && let Up::Failed(e) = &a.up {
                r.clone().on_hover_text(e);
            }
            if r.clicked() {
                act = Some(CardAct::Retry(a.uid));
            }
            let xr = egui::Rect::from_center_size(egui::pos2(rect.right() - 15.0, rect.top() + 15.0), vec2(28.0, 28.0));
            let x = ui.interact(xr, ui.scope_id().with(("remove_att", a.uid)), Sense::click());
            x.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Remove {}", a.name)));
            let p = ui.painter();
            let cx = xr.center();
            p.circle_filled(cx, 9.0, if x.hovered() { pal().border_strong } else { pal().panel });
            icons::paint(p, egui::Rect::from_center_size(cx, vec2(10.0, 10.0)), Icon::Close, pal().text);
            if x.has_focus() {
                p.circle_stroke(cx, 10.5, Stroke::new(2.0, pal().accent));
            }
            if x.on_hover_text("Remove").clicked() {
                act = Some(CardAct::Remove(a.uid));
            }
        }
    });
    act
}

/// What the buttons asked for this frame.
#[derive(Default)]
pub struct Bar {
    pub fmt: Option<Kind>,
    pub toggle_format: bool,
    pub toggle_preview: bool,
    pub attach: bool,
    pub emoji: bool,
    pub send: bool,
}

pub struct BarIn<'a> {
    pub format_on: bool,
    pub preview: bool,
    pub attach_ok: bool,
    pub can_send: bool,
    pub send_tip: &'a str,
    pub text: &'a str,
    pub sel: Sel,
}

/// The formatting bar (when it is on) and the row under the text: Aa and Preview on the left, emoji, attach and Send on the right.
pub fn bar(ui: &mut egui::Ui, i: &BarIn) -> Bar {
    let mut o = Bar::default();
    if i.format_on {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for k in Kind::ALL {
                let tip = if k.keys().is_empty() { k.label().to_string() } else { format!("{} ({})", k.label(), k.keys()) };
                if icons::button(ui, k.into(), k.label(), &tip, !i.preview && format::active(k, i.text, i.sel), !i.preview).clicked() {
                    o.fmt = Some(k);
                }
            }
        });
    }
    ui.add_space(2.0);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        o.toggle_format = icons::button(ui, Icon::Aa, "Formatting", "Formatting bar and Markdown preview", i.format_on, true).clicked();
        if i.format_on {
            o.toggle_preview = icons::button(ui, Icon::Eye, "Preview", "Preview the message (read only)", i.preview, true).clicked();
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            o.send = icons::send_button(ui, i.can_send, i.send_tip).clicked();
            ui.add_space(4.0);
            o.attach = icons::button(ui, Icon::Paperclip, "Attach files", "Attach files (or drop them on the window, or paste a picture)", false, i.attach_ok).clicked();
            o.emoji = icons::button(ui, Icon::Smile, "Emoji", "Add an emoji", false, i.attach_ok).clicked();
        });
    });
    o
}

/// The text area, or the Markdown preview in its place (read only, at least as high as the editor was). `Some` with the editor's output
/// when the editor was shown.
#[allow(clippy::too_many_arguments)]
pub fn text_area(ui: &mut egui::Ui, id: egui::Id, draft: &mut String, hint: &str, preview: bool, keep_keys: bool, known: &markdown::Known, md: &std::cell::RefCell<egui_commonmark::CommonMarkCache>, guard: &std::cell::RefCell<HashMap<String, String>>) -> Option<egui::text_edit::TextEditOutput> {
    let height_id = id.with("editor_height");
    let min_h: f32 = ui.data(|d| d.get_temp(height_id)).unwrap_or(0.0);
    egui::ScrollArea::vertical().id_salt(id.with("scroll")).max_height(200.0).auto_shrink([false, true]).show(ui, |ui| {
        if preview {
            ui.set_min_height(min_h);
            if draft.trim().is_empty() {
                ui.label(RichText::new("Nothing to preview").color(pal().faint));
            } else if markdown::is_plain(draft) {
                ui.add(egui::Label::new(RichText::new(text::clean(draft).into_owned()).color(pal().body)).wrap());
            } else {
                let prepared = markdown::prepare(draft, known);
                // a link whose words name another site is checked like one in a posted message before it opens
                guard.borrow_mut().extend(markdown::disguised_links(&prepared));
                egui_commonmark::CommonMarkViewer::new().show(ui, &mut md.borrow_mut(), &prepared);
            }
            None
        } else {
            let mut edit = egui::TextEdit::multiline(draft).id(id).frame(egui::Frame::NONE).margin(Margin::ZERO).desired_width(f32::INFINITY).desired_rows(1).hint_text(hint);
            if keep_keys {
                // While the suggestion list is open egui must not treat Tab and Esc as "move focus" / "leave the box" before we see them.
                edit = edit.event_filter(egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true });
            }
            let out = edit.show(ui);
            ui.data_mut(|d| d.insert_temp(height_id, out.response.rect.height().min(200.0)));
            Some(out)
        }
    })
    .inner
}

/// The shortcut pressed this frame, if any (call only while the box has the focus and no window is open). The more specific
/// shortcuts come first: egui ignores an extra Shift or Alt when it matches.
pub fn shortcut(ui: &mut egui::Ui) -> Option<Kind> {
    use egui::{Key, Modifiers as M};
    ui.input_mut(|i| {
        let table = [(M::COMMAND | M::ALT, Key::K, Kind::Link), (M::COMMAND | M::ALT, Key::E, Kind::Code), (M::COMMAND | M::ALT, Key::C, Kind::CodeBlock), (M::COMMAND | M::SHIFT, Key::X, Kind::Strike), (M::COMMAND, Key::B, Kind::Bold), (M::COMMAND, Key::I, Kind::Italic)];
        table.into_iter().find(|(m, k, _)| i.consume_key(*m, *k)).map(|(_, _, kind)| kind)
    })
}

/// The selection of the text box with this id, in characters (the cursor when nothing is selected); the end of the text if unknown.
pub fn selection(ctx: &egui::Context, id: egui::Id, text: &str) -> Sel {
    let end = text.chars().count();
    egui::TextEdit::load_state(ctx, id).and_then(|s| s.cursor.char_range()).map_or((end, end), |r| {
        let (a, b) = (r.primary.index, r.secondary.index);
        (a.min(b).into(), a.max(b).into())
    })
}

fn set_selection(ctx: &egui::Context, id: egui::Id, sel: Sel) {
    let mut st = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(sel.0), CCursor::new(sel.1))));
    st.store(ctx, id);
    ctx.memory_mut(|m| m.request_focus(id));
    ctx.request_repaint();
}

/// Apply a formatting button to the draft at the box's selection, and put the cursor back in the box.
pub fn apply_format(ctx: &egui::Context, id: egui::Id, draft: &mut String, kind: Kind) {
    let (text, sel) = format::apply(kind, draft, selection(ctx, id, draft));
    *draft = text;
    set_selection(ctx, id, sel);
}

/// Put `piece` (an emoji) at the box's selection.
pub fn insert_at(ctx: &egui::Context, id: egui::Id, draft: &mut String, piece: &str) {
    let (text, at) = format::insert(draft, selection(ctx, id, draft), piece);
    *draft = text;
    set_selection(ctx, id, (at, at));
}
