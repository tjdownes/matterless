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

/// The two message boxes (0 the channel's, 1 the reply's) beside their text.
#[derive(Default)]
pub struct Boxes {
    /// Preview instead of editor in the channel box and the thread box, and the ids of their text boxes (the emoji picker and the
    /// formatting bar edit them from outside).
    pub preview: [bool; 2],
    pub ids: [Option<egui::Id>; 2],
    /// The box that had the keyboard last (0 message, 1 reply), and how many frames are left to hand it back after a window: see `refocus_box`.
    pub last: usize,
    pub refocus: u8,
}

/// What a click on a file card asks for.
pub enum CardAct {
    Remove(u64),
    Retry(u64),
}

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
/// it uploads, an error with Retry when it failed) and an x to remove it. `compact` (the narrow thread panel) makes them one line high.
/// The cards scroll when there are many, so the message list is never squeezed. Returns the click on a card, if any.
pub fn cards(ui: &mut egui::Ui, list: &[Att], compact: bool) -> Option<CardAct> {
    let mut act = None;
    let (w, h, th) = if compact { (ui.available_width() - 4.0, 32.0, 24.0) } else { (200.0, 56.0, THUMB) };
    egui::ScrollArea::vertical().id_salt("att_cards").max_height(if compact { 104.0 } else { 130.0 }).auto_shrink([false, true]).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            for a in list {
                // a new card fades in (the state is one small entry per attachment)
                let prev = ui.opacity();
                ui.set_opacity(prev * crate::motion::appear(ui.ctx(), egui::Id::NULL.with(("att_card", a.uid)), crate::motion::BASE));
                let failed = matches!(a.up, Up::Failed(_));
                let (rect, r) = ui.allocate_exact_size(vec2(w, h), if failed { Sense::click() } else { Sense::hover() });
                let state = match &a.up {
                    Up::Waiting => "waiting",
                    Up::Uploading => "uploading",
                    Up::Done(_) => "attached",
                    Up::Failed(_) => "failed, press to retry",
                };
                r.widget_info(|| egui::WidgetInfo::labeled(if failed { egui::Role::Button } else { egui::Role::Label }, true, format!("{}, {state}", a.name)));
                crate::kit::focus_ring(ui, &r);
                let p = ui.painter();
                p.rect(rect, 8, pal().raised, Stroke::new(1.0, if failed { pal().error } else { pal().border }), StrokeKind::Inside);
                let tr = egui::Rect::from_min_size(rect.left_top() + vec2(if compact { 5.0 } else { 8.0 }, (h - th) / 2.0), vec2(th, th));
                match &a.thumb {
                    Some(t) => {
                        // the middle square of the picture
                        let [pw, ph] = t.resolution();
                        let (fw, fh) = (pw as f32, ph as f32);
                        let s = fw.min(fh);
                        let (u, v) = ((1.0 - s / fw) / 2.0, (1.0 - s / fh) / 2.0);
                        egui::Image::new((t.id(), vec2(th, th))).uv(egui::Rect::from_min_max(egui::pos2(u, v), egui::pos2(1.0 - u, 1.0 - v))).corner_radius(6).paint_at(ui, tr);
                    }
                    None => {
                        p.rect_filled(tr, 6, pal().panel);
                        let icon = if compact { 14.0 } else { 20.0 };
                        icons::paint(p, egui::Rect::from_center_size(tr.center() - vec2(0.0, if compact { 0.0 } else { 4.0 }), vec2(icon, icon)), Icon::File, pal().muted);
                        if !compact {
                            let ext = a.name.rsplit_once('.').map(|(_, e)| e.chars().take(4).collect::<String>().to_uppercase()).unwrap_or_default();
                            p.text(tr.center_bottom() - vec2(0.0, 6.0), Align2::CENTER_CENTER, ext, FontId::proportional(8.5), pal().faint);
                        }
                    }
                }
                let text_x = tr.right() + 9.0;
                let width = rect.right() - text_x - 26.0;
                let (second, color) = match &a.up {
                    Up::Waiting => ("Waiting…".to_string(), pal().muted),
                    Up::Uploading => ("Uploading…".to_string(), pal().muted),
                    Up::Done(_) => (media::human_size(a.size as i64), pal().faint),
                    Up::Failed(_) => ("Failed. Click to retry".to_string(), pal().error),
                };
                if compact {
                    // one line: the name, then the state
                    let state_w = p.layout_no_wrap(second.clone(), FontId::proportional(11.5), color).size().x.min(width / 2.0);
                    fitted(p, egui::pos2(text_x, rect.center().y - 8.0), &a.name, 12.5, pal().text, width - state_w - 6.0);
                    fitted(p, egui::pos2(rect.right() - 26.0 - state_w, rect.center().y - 7.0), &second, 11.5, color, state_w);
                } else {
                    fitted(p, egui::pos2(text_x, rect.top() + 11.0), &a.name, 13.0, pal().text, width);
                    fitted(p, egui::pos2(text_x, rect.top() + 31.0), &second, 11.5, color, width);
                }
                if a.up == Up::Uploading {
                    p.rect_filled(tr, 6, Color32::from_black_alpha(110));
                    // a spinning arc drawn by hand: egui::Spinner asks for a repaint every frame, this one every 66 ms (see below)
                    let moving = !crate::motion::reduced();
                    let t = if moving { ui.input(|i| i.time) as f32 } else { 0.7 }; // still: the arc, and the bar in the middle
                    let (c, r_arc) = (tr.center(), th.min(18.0) / 2.0);
                    let arc = (0..=12).map(|k| { let a = t * 6.0 + k as f32 * 0.4; c + vec2(a.cos(), a.sin()) * r_arc }).collect();
                    ui.painter().add(egui::Shape::line(arc, Stroke::new(2.0, Color32::WHITE)));
                    // an indeterminate bar along the bottom edge (the body is sent in one piece: there is no byte count to show)
                    let bar = egui::Rect::from_min_max(egui::pos2(rect.left() + 6.0, rect.bottom() - 4.0), egui::pos2(rect.right() - 6.0, rect.bottom() - 2.0));
                    let seg = bar.width() * 0.3;
                    let x = bar.left() + (bar.width() + seg) * ((t * 0.9) % 1.0) - seg;
                    ui.painter().with_clip_rect(bar).rect_filled(egui::Rect::from_min_size(egui::pos2(x, bar.top()), vec2(seg, bar.height())), 1, pal().accent);
                    if moving {
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(66));
                    }
                }
                if let Up::Failed(e) = &a.up {
                    r.clone().on_hover_text(e);
                }
                if r.clicked() {
                    act = Some(CardAct::Retry(a.uid));
                }
                let xr = egui::Rect::from_center_size(egui::pos2(rect.right() - 15.0, rect.center().y.min(rect.top() + 15.0)), vec2(28.0, 28.0));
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
                ui.set_opacity(prev);
            }
        });
    });
    act
}

/// What the buttons asked for this frame.
#[derive(Default)]
pub struct Bar {
    pub toggle_format: bool,
    pub toggle_preview: bool,
    pub attach: bool,
    pub emoji: bool,
    pub send: bool,
    pub schedule: bool,
}

/// What the helpers read from the app for the preview.
pub struct Env<'a> {
    pub known: &'a markdown::Known,
    pub md: &'a std::cell::RefCell<egui_commonmark::CommonMarkCache>,
    pub guard: &'a std::cell::RefCell<HashMap<String, String>>,
    pub custom: &'a crate::custom_emoji::State,
}

/// One message box (the channel's or a thread's) for `show`.
pub struct Core<'a> {
    pub id: egui::Id,
    pub draft: &'a mut String,
    pub atts: &'a mut Vec<Att>,
    pub hint: &'a str,
    pub preview: bool,
    pub format_on: bool,
    /// The suggestion list is open: Tab, Esc and the arrows are the list's.
    pub keep_keys: bool,
    /// A window is open over the box (no shortcuts), and the paperclip and emoji buttons are off.
    pub modal: bool,
    /// The box had the focus when the frame began.
    pub focused: bool,
    /// The narrow thread panel: one-line cards.
    pub compact: bool,
    /// The text is being scheduled: it can be read, not changed.
    pub locked: bool,
    pub env: Env<'a>,
    /// The server offers scheduled messages.
    pub schedule: bool,
    /// What the server offers and what this message will carry (priority, burn-on-read): the channel box only (a reply is never either).
    pub send: Option<(&'a crate::priority::Caps, &'a mut crate::priority::SendOpts)>,
}

pub struct Out {
    pub edit: Option<egui::text_edit::TextEditOutput>,
    pub bar: Bar,
    pub retry: Option<u64>,
}

fn tip(gate: attach::Gate, has: bool) -> &'static str {
    match gate {
        attach::Gate::Uploading => "Waiting for the files to upload",
        attach::Gate::Failed => "A file did not upload: retry or remove it",
        attach::Gate::Ready if has => "Send",
        attach::Gate::Ready => "Nothing to send yet",
    }
}

/// Draw the box's insides: the file cards, the text (or its preview), the formatting bar and the row of buttons; apply the formatting
/// buttons and shortcuts to the draft. Sending, the file picker, the emoji picker and the toggles are for the caller (see `Out`).
pub fn show(ui: &mut egui::Ui, c: &mut Core) -> Out {
    let mut retry = None;
    let box_top = ui.cursor().top();
    // the chip row and the file cards fold in and out like the formatting bar (see below): the list above never jumps by a row
    let base = crate::motion::BASE;
    if let Some((caps, o)) = c.send.as_mut() {
        let open = crate::motion::fade(ui.ctx(), c.id.with("chips_open"), o.is_set(), base);
        crate::motion::collapse(ui, c.id.with("chips_h"), open, |ui| crate::priority::chips(ui, caps, o));
    }
    let open = crate::motion::fade(ui.ctx(), c.id.with("cards_open"), !c.atts.is_empty(), base);
    let mut act = None;
    crate::motion::collapse(ui, c.id.with("cards_h"), open, |ui| {
        if !c.atts.is_empty() {
            act = cards(ui, c.atts, c.compact);
            ui.add_space(6.0);
        }
    });
    match act {
        Some(CardAct::Remove(uid)) => {
            if let Some(n) = c.atts.iter().position(|a| a.uid == uid) {
                attach::forget(&c.atts.remove(n).path);
            }
        }
        Some(CardAct::Retry(uid)) => retry = Some(uid),
        None => {}
    }
    if c.focused && !c.modal && !c.locked && c.format_on && !c.preview && let Some(k) = shortcut(ui) {
        apply_format(ui.ctx(), c.id, c.draft, k);
    }
    let edit = text_area(ui, c);
    let gate = attach::gate(c.atts);
    let has = !c.draft.trim().is_empty() || !c.atts.is_empty();
    // the bar grows and folds over BASE (instant with Reduce motion), so the message list above moves smoothly instead of jumping
    let open = crate::motion::fade(ui.ctx(), c.id.with("fmt_open"), c.format_on, crate::motion::BASE);
    let sel = if open > 0.0 { selection(ui.ctx(), c.id, c.draft) } else { (0, 0) };
    let mut bar = Bar::default();
    crate::motion::collapse(ui, c.id.with("fmt_h"), open, |ui| {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (k, on) in format::active_kinds(c.draft, sel) {
                let tip = if k.keys().is_empty() { k.label().to_string() } else { format!("{} ({})", k.label(), k.keys()) };
                if icons::button(ui, k.into(), k.label(), &tip, !c.preview && on, !c.preview && !c.locked).clicked() {
                    apply_format(ui.ctx(), c.id, c.draft, k);
                }
            }
        });
    });
    ui.add_space(2.0);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        bar.toggle_format = icons::button(ui, Icon::Aa, "Formatting", "Formatting bar and Markdown preview", c.format_on, true).clicked();
        if c.format_on {
            bar.toggle_preview = icons::button(ui, Icon::Eye, "Preview", "Preview the message (read only)", c.preview, true).clicked();
        }
        if let Some((caps, o)) = c.send.as_mut() {
            crate::priority::buttons(ui, caps, o, box_top);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            bar.send = icons::send_button(ui, has && gate == attach::Gate::Ready, tip(gate, has)).clicked();
            if c.schedule {
                bar.schedule = icons::button(ui, Icon::Clock, "Schedule message", "Schedule this message for later", false, !c.modal && !c.locked && has && gate == attach::Gate::Ready).clicked();
            }
            ui.add_space(4.0);
            bar.attach = icons::button(ui, Icon::Paperclip, "Attach files", "Attach files (or drop them on the window, or paste a picture)", false, !c.modal).clicked();
            bar.emoji = icons::button(ui, Icon::Smile, "Emoji", "Add an emoji", false, !c.modal && !c.locked).clicked();
        });
    });
    Out { edit, bar, retry }
}

/// The text area, or the Markdown preview in its place (read only, at least as high as the editor was). `Some` with the editor's output
/// when the editor was shown.
fn text_area(ui: &mut egui::Ui, c: &mut Core) -> Option<egui::text_edit::TextEditOutput> {
    let height_id = c.id.with("editor_height");
    let min_h: f32 = ui.data(|d| d.get_temp(height_id)).unwrap_or(0.0);
    egui::ScrollArea::vertical().id_salt(c.id.with("scroll")).max_height(200.0).auto_shrink([false, true]).show(ui, |ui| {
        if c.preview {
            ui.set_min_height(min_h);
            preview(ui, c);
            None
        } else {
            // a `&str` buffer is egui's read-only text: typing, paste and undo change nothing
            let mut read_only = c.draft.as_str();
            let buffer: &mut dyn egui::TextBuffer = if c.locked { &mut read_only } else { &mut *c.draft };
            let mut edit = egui::TextEdit::multiline(buffer).id(c.id).frame(egui::Frame::NONE).margin(Margin::ZERO).desired_width(f32::INFINITY).desired_rows(1).hint_text(c.hint);
            if c.keep_keys {
                // While the suggestion list is open egui must not treat Tab and Esc as "move focus" / "leave the box" before we see them.
                edit = edit.event_filter(egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true });
            }
            let out = edit.show(ui);
            if !c.locked {
                crate::spell::mark(ui, &out, c.draft);
            }
            crate::a11y::name(&out.response, c.hint);
            ui.data_mut(|d| d.insert_temp(height_id, out.response.rect.height().min(200.0)));
            Some(out)
        }
    })
    .inner
}

/// The draft as it will look. The prepared Markdown is kept between frames while the draft does not change.
fn preview(ui: &mut egui::Ui, c: &Core) {
    if c.draft.trim().is_empty() {
        ui.label(RichText::new("Nothing to preview").color(pal().faint));
    } else if latex::is_plain(ui.ctx(), c.draft) {
        ui.add(egui::Label::new(RichText::new(text::clean(c.draft).into_owned()).color(pal().body)).wrap());
    } else {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (c.draft.as_str(), latex::inline_on(ui.ctx()), c.env.custom.version()).hash(&mut h);
        let (key, slot) = (h.finish(), c.id.with("prepared"));
        let (_, (prepared, spots)) = ui.data(|d| d.get_temp::<(u64, latex::Prepared)>(slot)).filter(|(k, _)| *k == key).unwrap_or_else(|| {
            let (out, mut spots) = latex::prepare(ui.ctx(), c.draft, c.env.known);
            spots.extend(markdown::emoji_spots(&out, |n| c.env.custom.id(n).is_some()));
            spots.sort_by_key(|(r, _)| r.start);
            let new = (key, (out, spots));
            ui.data_mut(|d| d.insert_temp(slot, new.clone()));
            new
        });
        // every frame, not only when the text was prepared: a link whose words name another site is checked like one in a posted
        // message before it opens, even if the guard was cleared meanwhile
        c.env.guard.borrow_mut().extend(markdown::disguised_links(&prepared));
        let now = ui.input(|i| i.time);
        let shown = markdown::pictured(&prepared, &spots, |n| latex::uri(ui, n).or_else(|| c.env.custom.texture_at(n, now, true).map(crate::custom_emoji::uri)));
        egui_commonmark::CommonMarkViewer::new().show(ui, &mut c.env.md.borrow_mut(), &shown);
    }
}

/// The shortcut pressed this frame, if any (call only while the box has the focus and no window is open). The modifiers must be exactly
/// these. Link, code and code block are Cmd+Alt+letter on macOS and Ctrl+Shift+letter elsewhere (Ctrl+Alt is AltGr on many keyboards).
pub fn shortcut(ui: &mut egui::Ui) -> Option<Kind> {
    use egui::{Key, Modifiers as M};
    let alt = if cfg!(target_os = "macos") { M::COMMAND | M::ALT } else { M::COMMAND | M::SHIFT };
    ui.input_mut(|i| {
        let table = [(alt, Key::K, Kind::Link), (alt, Key::E, Kind::Code), (alt, Key::C, Kind::CodeBlock), (M::COMMAND | M::SHIFT, Key::X, Kind::Strike), (M::COMMAND, Key::B, Kind::Bold), (M::COMMAND, Key::I, Kind::Italic)];
        table.into_iter().find(|(m, k, _)| i.modifiers.matches_exact(*m) && i.consume_key(*m, *k)).map(|(_, _, kind)| kind)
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

pub fn set_selection(ctx: &egui::Context, id: egui::Id, sel: Sel) {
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
