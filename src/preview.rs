// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The file viewer (spec 073): a picture (arrow keys for the next and previous one, zoom), the plain text of a file or the pages of a PDF
//! (`pdf.rs`), and copying a public link. The rules at the top are pure and tested. A file's bytes, name, type and size are hostile; its text is only ever drawn as plain labels.

use super::*;
use crate::api::CancelOnDrop;
use crate::icons::Icon;

/// Largest file read for a text preview, and what is kept of it.
pub const TEXT_MAX: u64 = 1 << 20;
const MAX_LINES: usize = 5000;
const MAX_COLS: usize = 1000;
/// Types shown as text, by the (sanitised) name's extension. Showing source is harmless: nothing is run or rendered.
const TEXT_EXT: [&str; 34] = [
    "txt", "md", "log", "json", "csv", "tsv", "yaml", "yml", "toml", "ini", "conf", "xml", "diff", "patch", "rs", "go", "c", "h", "cpp", "hpp", "java", "kt", "swift", "py", "rb", "js", "ts", "sh", "sql", "css", "html", "htm", "svg", "php",
];
pub const LINK_HINT: &str = "Anyone with the link can see the file without signing in";

pub fn is_gif(f: &FileInfo) -> bool {
    f.mime_type.eq_ignore_ascii_case("image/gif") || (f.mime_type.starts_with("application/octet-stream") && clean_name(&f.name).to_ascii_lowercase().ends_with(".gif"))
}

/// Drawn as a picture: a GIF, or an image the server made a preview for.
pub fn is_picture(f: &FileInfo) -> bool {
    is_gif(f) || (f.has_preview_image && f.mime_type.starts_with("image/"))
}

/// May this file be read as text in the app?
pub fn can_text(f: &FileInfo) -> bool {
    !is_picture(f) && (0..=TEXT_MAX as i64).contains(&f.size) && TEXT_EXT.contains(&files::ext_of(&files::safe_name(&f.name)).as_str())
}

/// The viewer's toolbar and name lines, the gap between its parts, and the least height that is shown between them.
const TOOLBAR_H: f32 = 30.0;
const NAME_H: f32 = 20.0;
const GAP: f32 = 6.0;
const VIEWER_LEAST: f32 = 80.0;

/// The inside of the viewer and of the player: it follows the window, never what is shown, so nothing jumps while things load.
pub fn modal_size(screen: egui::Vec2) -> egui::Vec2 {
    egui::vec2((screen.x * 0.85).min(screen.x - 64.0), screen.y - 80.0).max(egui::vec2(320.0, 240.0))
}

/// A part of exactly `size`: what is drawn in it cannot make the window larger.
pub fn slot(ui: &mut egui::Ui, size: egui::Vec2, layout: egui::Layout) -> egui::Ui {
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let mut part = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout));
    part.shrink_clip_rect(rect.expand(3.0)); // (room for focus rings)
    part
}

/// How the picture in the viewer is looked at. Another file, or closing, starts over.
#[derive(Default)]
pub struct Zoomed {
    pub id: String,
    /// None: fitted to the viewer.
    percent: Option<f32>,
    /// The scale it was last drawn at, and how far it was scrolled.
    was: (f32, egui::Vec2),
    /// The sharp copy (`Cmd::Sharp`), once asked for; its download ends when this is dropped.
    pub large: Option<PicState>,
    closed: CancelOnDrop,
}

impl Zoomed {
    /// The size the percentage is of turned out `1 / by` times as large: the same picture on the screen.
    pub fn rescale(&mut self, by: f32) {
        self.percent = self.percent.map(|p| p * by);
        self.was.0 *= by;
    }
}

/// The picture's own size: what the server says, turned as the copy is (a camera held upright), else the copy's.
fn real_size(f: &FileInfo, copy: egui::Vec2) -> egui::Vec2 {
    let real = egui::vec2(f.width as f32, f.height as f32);
    if real.x < 1.0 || real.y < 1.0 {
        copy.max(egui::vec2(1.0, 1.0))
    } else if (real.x > real.y) != (copy.x > copy.y) {
        egui::vec2(real.y, real.x)
    } else {
        real
    }
}

/// The picture in the room there is, `k` points for each pixel of its `natural` size, scrolled, dragged and moved by `pan` when larger.
fn picture_ui(ui: &mut egui::Ui, z: &mut Zoomed, texture: egui::TextureId, natural: egui::Vec2, k: f32, pan: egui::Vec2, name: &str) {
    let room = ui.available_size();
    let size = natural * k;
    let mut area = egui::ScrollArea::both().id_salt(("viewer-picture", &z.id)).max_width(room.x).max_height(room.y).min_scrolled_width(room.x).min_scrolled_height(room.y).auto_shrink([false, false]).scroll_source(egui::scroll_area::ScrollSource::ALL);
    ui.spacing_mut().scroll.kinetic.rubber_band = false;
    let (was, at) = z.was;
    if was > 0.0 && was != k {
        // what was in the middle stays there
        let pad = |of: egui::Vec2| ((room - of) / 2.0).max(egui::Vec2::ZERO);
        let middle = (at + room / 2.0 - pad(natural * was)) * (k / was) + pad(size);
        area = area.scroll_offset((middle - room / 2.0).max(egui::Vec2::ZERO));
    }
    let out = area.show(ui, |ui| {
        if pan != egui::Vec2::ZERO {
            ui.scroll_with_delta(pan * 60.0);
        }
        let (all, _) = ui.allocate_exact_size(size.max(room), egui::Sense::hover());
        let to = egui::Rect::from_center_size(all.center(), size);
        egui::Image::new((texture, natural)).corner_radius(8).paint_at(ui, to);
        let r = ui.interact(to, ui.scope_id().with("picture"), egui::Sense::hover());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, name));
        #[cfg(test)]
        crate::icons::SEEN.with(|s| s.borrow_mut().push(("viewer picture".into(), to)));
    });
    z.was = (k, out.state.clamped_offset());
}

/// A row of the Files window as the viewer wants it (the list only tells us a picture has a preview).
pub fn row_info(r: &files::Row) -> FileInfo {
    let gif = r.raw_name.to_ascii_lowercase().ends_with(".gif");
    let mime = if gif { "image/gif" } else if r.thumb { "image/*" } else if r.video { "video/*" } else { "" };
    FileInfo { id: r.id.clone(), name: r.raw_name.clone(), size: r.size, mime_type: mime.into(), has_preview_image: r.thumb, ..Default::default() }
}

/// Has the viewer something to show for this file?
pub fn can_view(f: &FileInfo) -> bool {
    is_picture(f) || can_text(f) || crate::pdf::can_pdf(f)
}

/// Is this one for the player (where the video helper runs)? A `burn`-on-read file is never put on the disk, so there only what fits in memory.
pub fn can_play(f: &FileInfo, burn: bool) -> bool {
    let max = if burn { video::MAX_PREVIEW_BYTES } else { crate::settings::play_max() };
    (1..=max as i64).contains(&f.size) && (is_sound(f) || f.mime_type.starts_with("video/"))
}

/// A sound file, by its name.
pub fn is_sound(f: &FileInfo) -> bool {
    ["mp3", "m4a", "aac", "ogg", "oga", "opus", "wav", "flac"].contains(&files::ext_of(&files::safe_name(&f.name)).as_str())
}

/// The lines to draw: bounded in number and length, without control or reordering characters. A zero byte means it is not text.
pub fn text_lines(bytes: &[u8]) -> Result<Vec<String>, String> {
    if bytes.contains(&0) {
        return Err("This does not look like a text file.".into());
    }
    let all = String::from_utf8_lossy(bytes);
    let mut rest = all.lines();
    let mut out: Vec<String> = rest
        .by_ref()
        .take(MAX_LINES)
        .map(|l| {
            let cut = l.char_indices().nth(MAX_COLS).map(|(i, _)| i);
            let l = l[..cut.unwrap_or(l.len())].replace('\t', "    ");
            let mut s: String = text::clean_name(&l).chars().filter(|c| !c.is_control()).collect();
            if cut.is_some() {
                s.push('…');
            }
            s
        })
        .collect();
    if rest.next().is_some() {
        out.push("… (the rest is not shown: Save the file to read it all)".into());
    }
    Ok(out)
}

/// A link from the server that may go to the clipboard: a bounded http(s) address, written out by the URL parser.
pub fn safe_link(raw: &str) -> Option<String> {
    if raw.len() > 2048 || raw.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let u = url::Url::parse(raw).ok()?;
    (matches!(u.scheme(), "http" | "https") && u.host_str().is_some()).then(|| u.to_string())
}

/// The picture before and after `current` among `files`, its position (from 1) and how many there are.
fn neighbours<'a>(files: impl Iterator<Item = &'a FileInfo>, current: &str) -> Option<(Option<&'a FileInfo>, Option<&'a FileInfo>, usize, usize)> {
    let all: Vec<&FileInfo> = files.filter(|f| is_picture(f)).collect();
    let i = all.iter().position(|f| f.id == current)?;
    Some((i.checked_sub(1).map(|p| all[p]), all.get(i + 1).copied(), i + 1, all.len()))
}

/// The text in the viewer: `lines` is None while it is on its way.
pub struct Text {
    id: String,
    lines: Option<Result<Vec<String>, String>>,
}

impl App {
    /// Ask for the public link of a file; the newest request wins. Never for a burn-on-read file (it is view only).
    pub fn copy_public_link(&mut self, id: &str) {
        if !self.caps.public_link || safe_id(id).is_err() || self.is_burn_file(id) {
            return;
        }
        self.fl.link_seq += 1;
        self.note("Getting the public link…".into(), None);
        self.cmd(Cmd::PublicLink { id: id.to_string(), life: self.fl.life, seq: self.fl.link_seq });
    }

    pub fn on_public_link(&mut self, life: u64, seq: u64, result: Result<String, String>) {
        if life != self.fl.life || seq != self.fl.link_seq {
            return; // an earlier request or session must not replace the clipboard
        }
        match result {
            Ok(link) => {
                let host = embeds::host_of(&link); // the server chose the address: say whose it is
                self.ctx.copy_text(link);
                self.note(format!("Public link to {host} copied. {LINK_HINT}."), None);
            }
            Err(e) => self.note(format!("Could not get a public link: {}", clean_to(&e, 200)), None),
        }
    }

    pub fn on_file_text(&mut self, id: String, life: u64, result: Result<Vec<String>, String>) {
        if life != self.fl.life {
            return;
        }
        if let Some(t) = self.fl.preview.as_mut().filter(|t| t.id == id && t.lines.is_none()) {
            t.lines = Some(result.map_err(|e| clean_to(&e, 200)));
        }
    }

    /// The pictures next to `id` in the channel's loaded messages, else in the open thread's.
    fn picture_neighbours(&self, id: &str) -> Option<(Option<FileInfo>, Option<FileInfo>, usize, usize)> {
        let found = neighbours(self.posts.iter().flat_map(|p| &p.metadata.files), id).or_else(|| neighbours(self.thread.iter().flat_map(|t| t.posts.iter()).flat_map(|p| &p.metadata.files), id))?;
        Some((found.0.cloned(), found.1.cloned(), found.2, found.3))
    }

    /// A GIF's still thumbnail has the same id as the GIF itself: forget it, so the viewer fetches the animation.
    pub(crate) fn drop_still(&mut self, f: &FileInfo) {
        if is_gif(f) && f.size <= media::GIF_MAX_BYTES as i64 && !matches!(self.pics.files.get(&f.id), Some(PicState::Animated(_))) {
            self.pics.files.remove(&f.id);
        }
    }

    /// Close the viewer and drop what it holds. Its downloads end now, not at the next frame: a hidden window may not draw one for a long time.
    pub(crate) fn close_viewer(&mut self) {
        self.media.viewer = None;
        self.fl.preview = None;
        self.fl.zoom = Zoomed::default(); // the sharp copy too
        self.close_pdf();
    }

    /// Asks for what the viewer shows, when it is not here or on its way.
    fn viewer_fetch(&mut self, f: &FileInfo, picture: bool, pdf: bool) {
        if picture {
            self.fl.preview = None;
            if !self.pics.files.contains_key(&f.id) {
                let animated = is_gif(f) && f.size <= media::GIF_MAX_BYTES as i64;
                self.pics.want_files.borrow_mut().push((f.id.clone(), if animated { Want::Gif } else { Want::Picture }));
            }
            self.pics.seen_files.borrow_mut().push(f.id.clone());
        } else if pdf {
            self.fl.preview = None;
            self.fl.pdf.get_or_insert_with(|| crate::pdf_view::View::new(&f.id));
        } else if self.fl.preview.as_ref().is_none_or(|t| t.id != f.id) {
            let ok = can_text(f);
            self.fl.preview = Some(Text { id: f.id.clone(), lines: (!ok).then(|| Err("This file cannot be shown here.".into())) });
            if ok {
                self.cmd(Cmd::FileText { id: f.id.clone(), life: self.fl.life });
            }
        }
    }

    /// The picture as it is drawn now: the copy to draw, its real size, the zoom that fits it, and whether to ask for the sharp copy.
    fn viewer_shown(&self, ui: &egui::Ui, f: &FileInfo, picture: bool, zoom: &Zoomed, body: egui::Vec2) -> Option<(egui::TextureId, egui::Vec2, f32, bool)> {
        let shown = match self.pics.files.get(&f.id).filter(|_| picture) {
            Some(PicState::Animated(a)) => {
                let (t, wait) = a.at(self.now);
                if let Some(wait) = wait {
                    ui.ctx().request_repaint_after(wait);
                }
                Some(t)
            }
            Some(PicState::Ready(t)) => Some(t),
            _ => None,
        };
        shown.map(|t| {
            let large = match &zoom.large {
                Some(PicState::Ready(large)) => Some(large),
                _ => None,
            };
            let small = t.resolution_vec2();
            // (a size nobody told is the sharp copy's, once that is here)
            let natural = large.filter(|_| f.width <= 0).map_or_else(|| real_size(f, small), |l| l.resolution_vec2());
            let fit = (body.x / natural.x).min(body.y / natural.y).clamp(0.01, 2.0); // a small picture is enlarged at most 2x
            let side = small.max_elem();
            let px = natural.max_elem() * zoom.percent.map_or(fit, |p| p / 100.0) * ui.ctx().pixels_per_point();
            // the small copy is what is drawn until it would be stretched (the large one, shrunk that far, shimmers)
            let copy = large.filter(|_| px > side + 1.0).unwrap_or(t);
            // fetched once the user zooms in, and only when the picture is, or may be, larger than the small copy
            let sharpen = zoom.percent.is_some_and(|p| p / 100.0 > fit) && zoom.large.is_none() && !is_gif(f) && side >= media::PICTURE.out_side as f32 && (f.width <= 0 || natural.max_elem() > side + 1.0);
            (copy.id(), natural, fit, sharpen)
        })
    }

    /// The viewer's buttons; `fit` is there once a picture is. What was pressed: save, save as, copy link, close.
    fn viewer_toolbar(&mut self, ui: &mut egui::Ui, zoom: &mut Zoomed, fit: Option<f32>, picture: bool, burn: bool) -> [bool; 4] {
        let [mut save, mut save_as, mut link, mut close] = [false; 4];
        if picture {
            let percent = fit.map(|fit| zoom.percent.unwrap_or(fit * 100.0));
            if let Some(to) = crate::pdf_view::zoom_buttons(ui, percent, f32::MAX) {
                zoom.percent = Some(to);
            }
            let (ready, free) = (fit.is_some(), !ui.ctx().text_edit_focused());
            if crate::icons::button(ui, Icon::FitPage, "Fit to window", "Fit to window (0)", ready && zoom.percent.is_none(), ready).clicked() || ready && free && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Num0)) {
                zoom.percent = None;
            }
            ui.separator();
        } else if let Some(v) = self.fl.pdf.as_mut() {
            v.zoom_bar(ui);
            ui.separator();
        }
        if !burn {
            save = crate::icons::action(ui, Icon::Download, "Save", "Save to your Downloads folder").clicked();
            save_as = crate::icons::action(ui, Icon::SaveAs, "Save as…", "Save as…: choose where to save it").clicked();
            link = self.caps.public_link && crate::icons::action(ui, Icon::Link, "Copy public link", &format!("Copy public link. {LINK_HINT}")).clicked();
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| close = crate::icons::action(ui, Icon::Close, "Close", "Close (Esc)").clicked());
        [save, save_as, link, close]
    }

    /// The viewer: a window over everything, Esc or a click outside closes it. It is as large for every file and state.
    pub(crate) fn show_viewer(&mut self, ui: &mut egui::Ui) {
        let Some(f) = self.media.viewer.clone() else {
            self.close_viewer();
            return;
        };
        if self.fl.zoom.id != f.id {
            self.fl.zoom = Zoomed { id: f.id.clone(), ..Default::default() };
        }
        let screen = ui.ctx().content_rect().size();
        let picture = is_picture(&f);
        let pdf = !picture && crate::pdf::can_pdf(&f);
        if self.fl.pdf.as_ref().is_some_and(|v| !pdf || v.id != f.id) {
            self.close_pdf();
        }
        self.viewer_fetch(&f, picture, pdf);
        let burn = self.is_burn_file(&f.id); // view only
        let near = if picture { self.picture_neighbours(&f.id) } else { None };
        // Shift first: a plain arrow would also take it
        let pan = if picture {
            use egui::{Key::*, Modifiers};
            ui.input_mut(|i| {
                let mut key = |m, k| f32::from(u8::from(i.consume_key(m, k)));
                egui::vec2(key(Modifiers::SHIFT, ArrowLeft) - key(Modifiers::SHIFT, ArrowRight), key(Modifiers::NONE, ArrowUp) - key(Modifiers::NONE, ArrowDown))
            })
        } else {
            egui::Vec2::ZERO
        };
        let mut go: Option<FileInfo> = None;
        if let Some((prev, next, _, of)) = &near
            && *of > 1
        {
            let (left, right) = ui.input_mut(|i| (i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft), i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight)));
            if left {
                go = prev.clone();
            }
            if right {
                go = next.clone();
            }
        }
        let text = self.fl.preview.take();
        let mut zoom = std::mem::take(&mut self.fl.zoom);
        let [mut save, mut save_as, mut link, mut close] = [false; 4];
        let mut notes: (bool, bool, bool) = Default::default();
        let mut sharpen = false;
        let resp = crate::motion::modal(ui.ctx(), ui.make_persistent_id("picture_viewer"))
            .frame(egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border)).corner_radius(12).inner_margin(Margin::same(12)))
            .show(ui.ctx(), |ui| {
                crate::a11y::window(ui, &f.name);
                let size = modal_size(screen);
                ui.set_width(size.x);
                ui.spacing_mut().item_spacing.y = GAP;
                let rest = size.y - TOOLBAR_H - NAME_H - 2.0 * GAP;
                // the save lines get their room below: what is shown shrinks for them, and they scroll when even that is not enough
                let notes_room = files::notes_height(&self.fl, ui).min((rest - GAP - VIEWER_LEAST).max(0.0));
                let body = egui::vec2(size.x, rest - if notes_room > 0.0 { notes_room + GAP } else { 0.0 });
                let shown = self.viewer_shown(ui, &f, picture, &zoom, body);
                sharpen = shown.is_some_and(|s| s.3);
                let mut bar = slot(ui, egui::vec2(size.x, TOOLBAR_H), egui::Layout::left_to_right(egui::Align::Center));
                [save, save_as, link, close] = self.viewer_toolbar(&mut bar, &mut zoom, shown.map(|s| s.2), picture, burn);
                let mut middle = slot(ui, body, egui::Layout::top_down(egui::Align::Center));
                {
                    let ui = &mut middle;
                    let say = |ui: &mut egui::Ui, t: &str| {
                        ui.add_space((body.y / 2.0 - 10.0).max(0.0));
                        ui.label(RichText::new(t).color(pal().muted))
                    };
                    if picture {
                        if let Some((texture, natural, fit, _)) = shown {
                            let k = zoom.percent.map_or(fit, |p| p / 100.0);
                            picture_ui(ui, &mut zoom, texture, natural, k, pan, &clean_name(&f.name));
                        } else {
                            let missing = matches!(self.pics.files.get(&f.id), Some(PicState::Missing));
                            let _status = say(ui, if missing { "This picture could not be loaded." } else { "Loading picture…" });
                            #[cfg(test)]
                            crate::icons::SEEN.with(|s| s.borrow_mut().push(("viewer status".into(), _status.rect)));
                        }
                    } else {
                        match text.as_ref().and_then(|t| t.lines.as_ref()) {
                            _ if pdf => drop(ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| self.pdf_ui(ui, body.y, burn))),
                            None => drop(say(ui, "Loading…")),
                            Some(Err(e)) => drop(say(ui, e)),
                            Some(Ok(lines)) if lines.is_empty() => drop(say(ui, "The file is empty.")),
                            Some(Ok(lines)) => {
                                let row = ui.text_style_height(&egui::TextStyle::Monospace);
                                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                                    egui::ScrollArea::both().id_salt(&f.id).min_scrolled_height(0.0).max_height(body.y).auto_shrink([false, false]).show_rows(ui, row, lines.len(), |ui, range| {
                                        for l in &lines[range] {
                                            ui.add(egui::Label::new(RichText::new(l).monospace().color(pal().text)).extend().selectable(!burn));
                                        }
                                    });
                                });
                            }
                        }
                    }
                }
                let mut line = slot(ui, egui::vec2(size.x, NAME_H), egui::Layout::left_to_right(egui::Align::Center));
                if let Some((_, _, n, of)) = &near
                    && *of > 1
                {
                    line.label(RichText::new(format!("{n} of {of}")).color(pal().muted)).on_hover_text("Left and Right arrow keys");
                }
                line.add(egui::Label::new(RichText::new(format!("{} ({})", clean_name(&f.name), media::human_size(f.size))).color(pal().muted)).truncate());
                if notes_room > 0.0 {
                    let mut below = slot(ui, egui::vec2(size.x, notes_room), egui::Layout::top_down(egui::Align::Min));
                    egui::ScrollArea::vertical().id_salt("viewer-notes").min_scrolled_height(0.0).max_height(notes_room).show(&mut below, |ui| {
                        notes = files::note_row(&self.fl, ui);
                        crate::a11y::reveal(ui);
                    });
                }
            });
        if sharpen {
            // a burn-on-read file is not downloaded whole for this
            let original = !burn && (1..=media::PICTURE.max_bytes as i64).contains(&f.size) && f.width.max(f.height) <= 4096;
            let side = ui.ctx().input(|i| i.max_texture_side).min(u32::MAX as usize) as u32;
            zoom.large = Some(PicState::Loading);
            self.cmd(Cmd::Sharp(crate::mediathreads::Sharp { id: f.id.clone(), original, side, closed: zoom.closed.0.clone() }));
        }
        self.fl.preview = text;
        self.fl.zoom = zoom;
        if save {
            self.file_action(&f.id, &f.name, false);
        }
        if save_as {
            self.save_as(&f.id, &f.name);
        }
        if link {
            self.copy_public_link(&f.id);
        }
        self.note_clicks(notes);
        if close || resp.should_close() {
            self.close_viewer();
        } else if go.is_some() {
            self.media.viewer = go;
            ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(id: &str, name: &str, mime: &str, preview: bool) -> FileInfo {
        FileInfo { id: id.into(), name: name.into(), mime_type: mime.into(), has_preview_image: preview, size: 10, ..Default::default() }
    }

    #[test]
    fn text_is_bounded_and_cleaned() {
        assert_eq!(text_lines(b"a\r\n\tb\x1b[31m \xe2\x80\xaec\n").unwrap(), ["a", "    b[31m c"]);
        assert_eq!(text_lines(&[0xff, b'x']).unwrap(), ["\u{FFFD}x"]);
        assert!(text_lines(b"MZ\0\0").is_err());
        let long = text_lines("é".repeat(5000).as_bytes()).unwrap();
        assert_eq!(long[0].chars().count(), MAX_COLS + 1);
        let many = text_lines("x\n".repeat(MAX_LINES + 50).as_bytes()).unwrap();
        assert_eq!(many.len(), MAX_LINES + 1);
        assert!(many[MAX_LINES].contains("not shown"));
    }

    #[test]
    fn only_small_files_with_a_text_name_are_read() {
        assert!(can_text(&file("a", "notes.TXT", "", false)) && can_text(&file("a", "../x.rs", "application/x-evil", false)));
        assert!(!can_text(&file("a", "x.pdf", "text/plain", false)) && !can_text(&file("a", "x.txt.exe", "text/plain", false)));
        assert!(!can_text(&FileInfo { size: TEXT_MAX as i64 + 1, ..file("a", "x.txt", "", false) }));
        assert!(!can_text(&file("a", "shot.svg", "image/svg+xml", true)), "a picture is shown as a picture");
    }

    #[test]
    fn sound_files_are_known_by_name_and_bounded() {
        assert!(is_sound(&file("a", "Song.MP3", "", false)) && is_sound(&file("a", "x.opus", "text/plain", false)));
        assert!(!is_sound(&file("a", "x.mp3.exe", "audio/mpeg", false)) && !is_sound(&file("a", "x.mid", "audio/midi", false)));
        let can = |name, mime, size, burn| can_play(&FileInfo { size, ..file("a", name, mime, false) }, burn);
        assert!(can("x.mp3", "", 9, true) && can("x.mov", "video/quicktime", 9, true) && !can("x.mp3", "", 0, false) && !can("x.txt", "text/plain", 9, false));
        let (memory, all) = (video::MAX_PREVIEW_BYTES as i64, crate::settings::play_max() as i64);
        assert!(can("x.mp3", "", all, false) && !can("x.mp3", "", all + 1, false) && can("x.mp3", "", memory, true) && !can("x.mp3", "", memory + 1, true));
    }

    #[test]
    fn links_must_be_plain_web_addresses() {
        assert_eq!(safe_link("https://chat.example.com/files/a/public?h=b").as_deref(), Some("https://chat.example.com/files/a/public?h=b"));
        for bad in ["", "javascript:alert(1)", "file:///etc/passwd", "https://a.example/ b", "https://a.example/\nrm", "/files/a", &format!("https://a.example/{}", "x".repeat(2100))] {
            assert_eq!(safe_link(bad), None, "{bad}");
        }
    }

    #[test]
    fn next_and_previous_skip_what_is_not_a_picture() {
        let all = [file("a", "a.png", "image/png", true), file("t", "t.txt", "text/plain", false), file("b", "b.gif", "image/gif", false), file("c", "c.jpg", "image/jpeg", true)];
        let (p, n, at, of) = neighbours(all.iter(), "b").unwrap();
        assert_eq!((p.unwrap().id.as_str(), n.unwrap().id.as_str(), at, of), ("a", "c", 2, 3));
        assert!(neighbours(all.iter(), "a").unwrap().0.is_none() && neighbours(all.iter(), "c").unwrap().1.is_none());
        assert!(neighbours(all.iter(), "t").is_none());
    }

    fn app() -> App {
        let mut app = demo::app(&egui::Context::default(), "main");
        (app.me, *app.channels) = (Some(demo::me()), demo::channels());
        app.logged_in = true;
        app.caps.public_link = true;
        app
    }

    #[test]
    fn switching_channel_closes_the_viewer() {
        let mut app = app();
        app.media.viewer = Some(file("t", "a.txt", "text/plain", false));
        app.fl.pdf = Some(crate::pdf_view::View::new("t"));
        app.fl.preview = Some(Text { id: "t".into(), lines: Some(Ok(vec!["secret".into()])) });
        app.open_channel(app.channels[0].id.clone());
        assert!(app.media.viewer.is_none() && app.fl.preview.is_none() && app.fl.pdf.is_none());
    }

    #[test]
    fn leaving_the_last_channel_closes_the_viewer() {
        let mut app = app();
        app.channels.clear();
        app.media.viewer = Some(file("t", "a.txt", "text/plain", false));
        app.leave_current();
        assert!(app.media.viewer.is_none());
    }

    #[test]
    fn a_gifs_still_thumbnail_is_dropped_before_viewing() {
        let mut app = app();
        app.pics.files.insert("g".into(), PicState::Missing);
        app.pics.files.insert("p".into(), PicState::Missing);
        app.drop_still(&file("g", "a.gif", "image/gif", true));
        app.drop_still(&file("p", "a.png", "image/png", true));
        assert!(!app.pics.files.contains_key("g") && app.pics.files.contains_key("p"));
    }

    #[test]
    fn a_burn_file_gets_no_public_link_and_stale_answers_are_dropped() {
        let mut app = app();
        app.burn.files.borrow_mut().insert("b".into());
        app.copy_public_link("b");
        assert_eq!(app.fl.link_seq, 0);
        app.copy_public_link("a");
        app.copy_public_link("c");
        let waiting = app.fl.note.as_ref().map(|n| n.text().to_string());
        app.on_public_link(app.fl.life, app.fl.link_seq - 1, Err("old request".into()));
        app.on_public_link(app.fl.life + 1, app.fl.link_seq, Err("old session".into()));
        assert_eq!(app.fl.note.as_ref().map(|n| n.text().to_string()), waiting);
        app.on_public_link(app.fl.life, app.fl.link_seq, Err("refused".into()));
        assert!(app.fl.note.as_ref().is_some_and(|n| n.text().contains("refused")));
        app.on_public_link(app.fl.life, app.fl.link_seq, Ok("https://files.example.net/files/x/public?h=1".into()));
        assert!(app.fl.note.as_ref().is_some_and(|n| n.text().contains("to files.example.net copied")));
    }

    #[test]
    fn the_viewers_close_button_closes_it() {
        for name in [("p", "a.png", "image/png"), ("t", "a.txt", "text/plain")] {
            let ctx = egui::Context::default();
            let mut app = demo::app(&ctx, "main");
            let frame = |app: &mut App, events| {
                crate::icons::SEEN.with(|s| s.borrow_mut().clear());
                crate::demo::frame(app, events);
            };
            frame(&mut app, vec![]);
            app.media.viewer = Some(file(name.0, name.1, name.2, name.0 == "p"));
            (0..3).for_each(|_| frame(&mut app, vec![]));
            let seen = |what: &str| crate::icons::SEEN.with(|s| s.borrow().iter().find(|(n, _)| n == what).map(|(_, r)| *r));
            let close = seen("Close").expect("a close button");
            if let Some(status) = seen("viewer status") {
                assert!(!status.intersects(close), "{status:?} under {close:?}");
            }
            assert_eq!(seen("viewer status").is_some(), name.0 == "p");
            let at = close.center();
            let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            frame(&mut app, vec![egui::Event::PointerMoved(at), press(true)]);
            frame(&mut app, vec![press(false)]);
            assert!(app.media.viewer.is_none(), "{}", name.1);
        }
    }

    #[test]
    fn the_viewer_moves_with_the_arrows_and_late_answers_are_dropped() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        let frame = crate::demo::frame;
        frame(&mut app, vec![]);
        app.posts.truncate(1);
        app.posts[0].metadata.files = vec![file("p1", "a.png", "image/png", true), file("p2", "b.png", "image/png", true)];
        app.media.viewer = Some(app.posts[0].metadata.files[0].clone());
        frame(&mut app, vec![]);
        let right = egui::Event::Key { key: egui::Key::ArrowRight, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        frame(&mut app, vec![right]);
        assert_eq!(app.media.viewer.as_ref().unwrap().id, "p2");
        // text: an answer for another file or another session changes nothing
        app.media.viewer = Some(file("t1", "a.txt", "text/plain", false));
        frame(&mut app, vec![]);
        app.on_file_text("t2".into(), app.fl.life, Ok(vec!["other".into()]));
        app.on_file_text("t1".into(), app.fl.life + 1, Ok(vec!["old".into()]));
        assert!(app.fl.preview.as_ref().unwrap().lines.is_none());
        app.on_file_text("t1".into(), app.fl.life, Ok(vec!["hello".into()]));
        frame(&mut app, vec![]);
        assert_eq!(app.fl.preview.as_ref().unwrap().lines, Some(Ok(vec!["hello".to_string()])));
        app.media.viewer = None;
        frame(&mut app, vec![]);
        assert!(app.fl.preview.is_none(), "the text is not kept once the viewer is closed");
        // a public link is only asked for when the server allows it
        app.copy_public_link("p1");
        assert_eq!(app.fl.link_seq, 0);
        app.caps.public_link = true;
        app.copy_public_link("p1");
        assert_eq!(app.fl.link_seq, 1);
    }

    fn seen(what: &str) -> Option<egui::Rect> {
        crate::icons::SEEN.with(|s| s.borrow().iter().find(|(n, _)| n == what).map(|(_, r)| *r))
    }

    fn draw(app: &mut App, events: Vec<egui::Event>) {
        for events in std::iter::once(events).chain((0..30).map(|_| vec![])) {
            crate::icons::SEEN.with(|s| s.borrow_mut().clear());
            crate::demo::frame(app, events);
        }
    }

    #[test]
    fn the_viewer_and_the_player_keep_one_size_whatever_they_show() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        draw(&mut app, vec![]);
        app.tx = std::sync::mpsc::channel().0;
        let tex = |w: usize, h: usize| PicState::Ready(ctx.load_texture("t", egui::ColorImage::filled([w, h], egui::Color32::BLACK), Default::default()));
        app.pics.files.insert("small".into(), tex(4, 4));
        app.pics.files.insert("wide".into(), tex(2000, 100));
        app.pics.files.insert("gone".into(), PicState::Missing);
        let mut corners = vec![];
        for f in [("small", "a.png", true), ("wide", "a.png", true), ("gone", "a.png", true), ("loading", "a.png", true), ("t", "a.txt", false), ("x", "a.zip", false), ("pdf", "a.pdf", false)] {
            app.media.viewer = Some(file(f.0, f.1, "image/png", f.2));
            draw(&mut app, vec![]);
            corners.push(seen("Close").expect("a close button").min);
            assert_eq!(seen("Open"), None, "{}", f.1);
            assert!(seen("Save").is_some() && seen("Save as…").is_some(), "{}", f.1);
        }
        assert!(corners.windows(2).all(|w| w[0].distance(w[1]) < 1.0), "{corners:?}");
        app.media.viewer = None;
        let mut pictures = vec![];
        for name in ["a.mp4", "a.mp3"] {
            app.media.player = Some(crate::player::Player::demo(&file(name, name, "video/mp4", false), 1000));
            draw(&mut app, vec![]);
            pictures.push(seen("player picture").expect("a player"));
        }
        assert_eq!(pictures[0], pictures[1]);
    }

    #[test]
    fn a_picture_is_zoomed_dragged_and_fitted_again_for_the_next_file() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        draw(&mut app, vec![]);
        app.tx = std::sync::mpsc::channel().0;
        for id in ["a", "b"] {
            app.pics.files.insert(id.into(), PicState::Ready(ctx.load_texture("t", egui::ColorImage::filled([2000, 2000], egui::Color32::BLACK), Default::default())));
        }
        let key = |key| vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];
        app.media.viewer = Some(file("a", "a.png", "image/png", true));
        draw(&mut app, vec![]);
        let fitted = seen("viewer picture").unwrap();
        draw(&mut app, key(egui::Key::Plus));
        let once = seen("viewer picture").unwrap();
        assert!(once.width() > fitted.width());
        draw(&mut app, key(egui::Key::Equals));
        let twice = seen("viewer picture").unwrap();
        assert!(twice.width() > once.width());
        let press = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let from = fitted.center();
        let to = from - egui::vec2(60.0, 40.0);
        for e in [egui::Event::PointerMoved(from), press(from, true), egui::Event::PointerMoved(to), egui::Event::PointerMoved(to - egui::vec2(1.0, 0.0))] {
            crate::demo::frame(&mut app, vec![e]);
        }
        draw(&mut app, vec![press(to, false)]);
        let dragged = seen("viewer picture").unwrap();
        assert!(dragged.min.x < twice.min.x - 30.0 && dragged.min.y < twice.min.y - 20.0, "{twice:?} {dragged:?}");
        draw(&mut app, key(egui::Key::Minus));
        assert!(seen("viewer picture").unwrap().width() < twice.width());
        draw(&mut app, key(egui::Key::Num0));
        assert_eq!(seen("viewer picture").unwrap().size(), fitted.size());
        draw(&mut app, key(egui::Key::Plus));
        app.media.viewer = Some(file("b", "b.png", "image/png", true));
        draw(&mut app, vec![]);
        assert_eq!(seen("viewer picture").unwrap().size(), fitted.size());
    }

    fn labels(app: &mut App) -> Vec<(String, bool)> {
        app.ctx.enable_accesskit();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))), ..Default::default() };
        let ctx = app.ctx.clone();
        let mut frame = || {
            let mut out = ctx.run_ui(input.clone(), |ui| app.show_viewer(ui));
            out.textures_delta.clear();
            out
        };
        let out = (0..4).map(|_| frame()).last().unwrap();
        out.platform_output.accesskit_update.map(|u| u.nodes).unwrap_or_default().iter().filter_map(|(_, n)| Some((n.label()?.to_string(), n.is_disabled()))).collect()
    }

    #[test]
    fn a_burn_files_viewer_has_no_way_to_save_or_link_and_zoom_waits_in_place() {
        let mut app = app();
        app.tx = std::sync::mpsc::channel().0;
        app.burn.files.borrow_mut().insert("b".into());
        for (id, burn) in [("b", true), ("a", false)] {
            app.media.viewer = Some(file(id, "a.png", "image/png", true));
            let seen = labels(&mut app);
            let has = |what: &str| seen.iter().any(|(l, _)| l == what);
            for what in ["Save", "Save as…", "Copy public link"] {
                assert_eq!(has(what), !burn, "{what}: {seen:?}");
            }
            // still loading: the zoom buttons are there already, out of reach
            for what in ["Zoom out", "Zoom in", "Fit to window"] {
                assert!(seen.iter().any(|(l, off)| l == what && *off), "{what}: {seen:?}");
            }
        }
    }

    #[test]
    fn a_photo_held_upright_swaps_the_servers_width_and_height() {
        let f = FileInfo { width: 400, height: 300, ..file("a", "a.jpg", "image/jpeg", true) };
        assert_eq!(real_size(&f, egui::vec2(90.0, 120.0)), egui::vec2(300.0, 400.0));
        assert_eq!(real_size(&f, egui::vec2(120.0, 90.0)), egui::vec2(400.0, 300.0));
        assert_eq!(real_size(&file("a", "a.jpg", "image/jpeg", true), egui::vec2(90.0, 120.0)), egui::vec2(90.0, 120.0));
    }

    #[test]
    fn the_viewer_fetches_a_sharp_copy_of_the_one_picture_it_shows() {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(2.0);
        let mut app = demo::app(&ctx, "main");
        draw(&mut app, vec![]);
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        let asked = || sent.try_iter().filter_map(|c| match c { Cmd::Sharp(job) => Some(job), _ => None }).collect::<Vec<_>>();
        let image = |w: usize, h: usize| Some(egui::ColorImage::filled([w, h], egui::Color32::BLACK));
        app.pics.files.insert("a".into(), PicState::Ready(ctx.load_texture("t", egui::ColorImage::filled([512, 1024], egui::Color32::BLACK), Default::default())));
        app.media.viewer = Some(FileInfo { width: 800, height: 1600, ..file("a", "a.png", "image/png", true) });
        draw(&mut app, vec![]);
        assert!(asked().is_empty(), "opening fetches nothing, however dense the screen");
        let key = |key, modifiers| vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }];
        for _ in 0..6 {
            draw(&mut app, key(egui::Key::Plus, egui::Modifiers::NONE));
        }
        let jobs = asked();
        assert_eq!(jobs.iter().map(|j| (j.id.as_str(), j.original)).collect::<Vec<_>>(), [("a", true)]);
        // 100% is the picture's own size, whichever copy is drawn
        let before = seen("viewer picture").unwrap();
        app.on_sharp("other".into(), image(4, 4));
        assert!(matches!(app.fl.zoom.large, Some(PicState::Loading)));
        app.on_sharp("a".into(), image(800, 1600));
        draw(&mut app, vec![]);
        assert!(matches!(app.fl.zoom.large, Some(PicState::Ready(_))));
        assert_eq!(seen("viewer picture").unwrap().size(), before.size());
        // Shift+arrows and Up/Down move a zoomed picture
        draw(&mut app, key(egui::Key::ArrowRight, egui::Modifiers::SHIFT));
        draw(&mut app, key(egui::Key::ArrowDown, egui::Modifiers::NONE));
        let moved = seen("viewer picture").unwrap();
        assert!(moved.min.x < before.min.x && moved.min.y < before.min.y, "{before:?} {moved:?}");
        assert!(!jobs[0].closed.is_on());
        app.open_channel(app.channels[0].id.clone());
        assert!(app.fl.zoom.large.is_none() && jobs[0].closed.is_on(), "dropped and ended with the viewer, before any frame");
        // a burn-on-read picture is never downloaded whole, only the server's preview of it
        app.burn.files.borrow_mut().insert("c".into());
        app.pics.files.insert("c".into(), PicState::Ready(ctx.load_texture("c", egui::ColorImage::filled([512, 1024], egui::Color32::BLACK), Default::default())));
        app.media.viewer = Some(FileInfo { width: 800, height: 1600, ..file("c", "c.png", "image/png", true) });
        draw(&mut app, vec![]);
        for _ in 0..6 {
            draw(&mut app, key(egui::Key::Plus, egui::Modifiers::NONE));
        }
        assert_eq!(asked().iter().map(|j| (j.id.as_str(), j.original)).collect::<Vec<_>>(), [("c", false)]);
        app.open_channel(app.channels[0].id.clone());
        // a size nobody told (the Files window) is the sharp copy's when it comes, and the picture stays as large as it is
        app.media.viewer = Some(file("a", "a.png", "image/png", true));
        draw(&mut app, vec![]);
        draw(&mut app, key(egui::Key::Plus, egui::Modifiers::NONE));
        assert_eq!(asked().len(), 1);
        let before = seen("viewer picture").unwrap().size();
        app.on_sharp("a".into(), image(1024, 2048));
        draw(&mut app, vec![]);
        assert!((seen("viewer picture").unwrap().size() - before).length() < 1.0);
    }
}
