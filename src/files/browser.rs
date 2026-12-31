// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The channel's file browser (spec 078): a grid of pictures or a one-line list, with search, filters, sort and a menu per file.
//! What is shown is worked out once per change (`arrange`), only the lines in view are drawn, and a picture is asked for only while
//! the list stands still. Every text of a file is hostile: names are cleaned and bounded when the row is read (`parse_page`).

use super::*;

/// What a file is, by its name (the server's `mime_type` is the sender's claim; `thumb` means the server made a picture of it).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Picture,
    Video,
    Sound,
    Document,
    Other,
}

pub(crate) fn kind_of(r: &Row) -> Kind {
    match ext_of(&safe_name(&r.raw_name)).as_str() {
        _ if r.thumb => Kind::Picture,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "heic" => Kind::Picture,
        "mp4" | "mov" | "m4v" | "webm" | "mkv" | "avi" => Kind::Video,
        "mp3" | "wav" | "m4a" | "aac" | "flac" | "ogg" | "oga" | "opus" => Kind::Sound,
        "pdf" | "txt" | "md" | "log" | "json" | "csv" | "tsv" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp" | "rtf" | "pages" | "numbers" => Kind::Document,
        _ => Kind::Other,
    }
}

impl Kind {
    fn icon(self) -> Icon {
        match self {
            Kind::Picture => Icon::Picture,
            Kind::Video => Icon::Video,
            Kind::Sound => Icon::Sound,
            Kind::Document | Kind::Other => Icon::File,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Kind::Picture => "picture",
            Kind::Video => "video",
            Kind::Sound => "audio",
            Kind::Document => "document",
            Kind::Other => "file",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum Sort {
    #[default]
    Newest,
    Name,
    Size,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum View {
    #[default]
    Grid,
    List,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct Filter {
    pub query: String,
    pub kind: Option<Kind>,
    /// A user id; "" is anyone.
    pub person: String,
    pub sort: Sort,
}

/// The rows that pass the filter, in the order asked for, as indexes into `rows` (which are newest first).
pub(crate) fn arrange(rows: &[Row], f: &Filter) -> Vec<usize> {
    let words = plain_words(&f.query).to_lowercase();
    let named = |name: &str| words.split_whitespace().all(|w| name.contains(w));
    let pass = |r: &Row| (words.is_empty() || named(&r.name.to_lowercase())) && f.kind.is_none_or(|k| kind_of(r) == k) && (f.person.is_empty() || r.user_id == f.person);
    let mut shown: Vec<usize> = (0..rows.len()).filter(|&i| pass(&rows[i])).collect();
    match f.sort {
        Sort::Newest => {}
        Sort::Name => shown.sort_by_cached_key(|&i| rows[i].name.to_lowercase()),
        Sort::Size => shown.sort_by_key(|&i| std::cmp::Reverse(rows[i].size)),
    }
    shown
}

/// Where a key takes the keyboard from item `at` of `n`, drawn `cols` to a line. Down from the last full line goes to the last item.
pub(crate) fn step(at: usize, n: usize, cols: usize, key: egui::Key) -> usize {
    use egui::Key;
    let (cols, last) = (cols.max(1), n.saturating_sub(1));
    match key {
        Key::ArrowLeft => at.saturating_sub(1),
        Key::ArrowRight => (at + 1).min(last),
        Key::ArrowUp if at >= cols => at - cols,
        Key::ArrowDown if at / cols < last / cols => (at + cols).min(last),
        Key::Home => 0,
        Key::End => last,
        _ => at,
    }
}

/// What a click (or Enter) on a file does: see it here, play it here, or show its menu. Handing a file to another program is never
/// the click itself: it is the menu's labelled **Open** (docs/decisions.md, 2026-12-26).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Primary {
    View,
    Play,
    Menu,
}

/// `burn`: a burn-on-read file is seen at its message only, so nothing of it is offered here.
pub(crate) fn primary(r: &Row, video_ok: bool, burn: bool) -> Primary {
    let info = preview::row_info(r);
    match () {
        _ if burn => Primary::Menu,
        _ if preview::can_view(&info) => Primary::View,
        _ if video_ok && preview::can_play(&info, false) => Primary::Play,
        _ => Primary::Menu,
    }
}

/// "Dec 25", with the year when it is not this one.
pub(crate) fn short_date(t: &jiff::ZonedDateTime, this_year: i16) -> String {
    t.strftime(if t.year() == this_year { "%b %-d" } else { "%b %-d, %Y" }).to_string()
}

pub(crate) fn count(n: usize) -> String {
    format!("{n} file{}", if n == 1 { "" } else { "s" })
}

/// The part of the picture to draw so that it fills a box of aspect `want` (width / height) without being stretched.
pub(crate) fn cover(nat: egui::Vec2, want: f32) -> egui::Rect {
    let have = nat.x.max(1.0) / nat.y.max(1.0);
    let (w, h) = if have > want { (want / have, 1.0) } else { (1.0, have / want) };
    egui::Rect::from_center_size(egui::pos2(0.5, 0.5), vec2(w, h))
}

/// How the window stands: the filter, what passes it, who can be picked, and what is selected.
#[derive(Default)]
pub(super) struct Look {
    filter: Filter,
    /// `arrange` of the rows, made again only when `stale` (the rows or the filter changed) or a name arrived.
    shown: Vec<usize>,
    /// The people who sent a listed file (id, cleaned name), by name.
    people: Vec<(String, String)>,
    pub stale: bool,
    names: usize,
    /// Selected file ids, and where a Shift+click starts from.
    picked: HashSet<String>,
    anchor: Option<String>,
    /// The item that takes the keyboard as soon as it is drawn (an arrow key went there).
    focus: Option<String>,
    /// Where the list was scrolled to last frame, and whether it stood still then: pictures are only asked for at rest.
    offset: f32,
    still: bool,
    /// When the filter last changed (the input's time).
    typed: f64,
    /// The status line as a screen reader last heard it.
    said: String,
}

/// What one frame of the window asked for.
#[derive(Default)]
struct Out {
    act: Option<Act>,
    /// The index (in `shown`) of the item that has the keyboard.
    at: Option<usize>,
    focused: bool,
    /// The index of the file whose menu is open.
    menu: Option<usize>,
    /// The end of the list is in view (or nothing is listed): the next page is wanted.
    more: bool,
    /// "Retry", "Load more", "Clear filters", "Clear selection", "Save N files", Cmd/Ctrl+A.
    retry: bool,
    research: bool,
    recheck: bool,
    asked: bool,
    unfilter: bool,
    clear: bool,
    save_all: bool,
    all: bool,
    /// What was clicked in the save lines.
    notes: (bool, bool, bool),
}

enum Act {
    View(FileInfo),
    Play(FileInfo),
    Save { id: String, name: String, open: bool },
    SaveAs(String, String),
    Link(String),
    Jump(String),
    Toggle(usize),
    Range(usize),
}

/// What every item of a frame is drawn with.
struct Draw<'a> {
    app: &'a App,
    look: &'a Look,
    burning: &'a HashSet<&'a str>,
    view: View,
    twelve: bool,
    year: i16,
    /// How many files are shown: each says its place among them.
    n: usize,
    /// A menu or list is open: the arrow keys are its own.
    popup: bool,
}

const GAP: f32 = 12.0;
const TILE_MIN: f32 = 176.0;
/// Under a tile's picture: the name and one line about it.
const TILE_TEXT: f32 = 46.0;
const LIST_H: f32 = 40.0;
/// The line under the list (how many files, and the selection's buttons), with the gap before and after it.
const STATUS_H: f32 = crate::kit::CONTROL_H + 2.0 * crate::kit::sp::S2;

/// A file name on one line of `width`: whole when it fits, else cut in the middle (the extension stays in sight).
fn name_line(ui: &egui::Ui, name: &str, width: f32) -> Arc<egui::Galley> {
    const LEAST: usize = 9; // four characters, "…" and the last four: narrow enough for every tile, and the extension shows
    let lay = |text: String| ui.painter().layout_no_wrap(text, FontId::proportional(13.5), pal().text);
    let (mut fit, mut line) = (name.chars().count(), lay(name.to_string()));
    // (guessed from the average width: once is enough for most names, a few times for wide letters at the ends; egui keeps the layouts)
    for _ in 0..8 {
        if line.size().x <= width {
            return line;
        }
        fit = ((fit as f32 * width / line.size().x) as usize).saturating_sub(1).max(LEAST);
        line = lay(crate::kit::middle(name, fit));
    }
    one_line(ui, &crate::kit::middle(name, fit.min(LEAST)), 13.5, pal().text, width) // (a made-up name, such as wide letters among hundreds of marks without a width)
}

/// One line of text, cut with an ellipsis at `width`.
fn one_line(ui: &egui::Ui, text: &str, size: f32, color: Color32, width: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), FontId::proportional(size), color);
    job.wrap = egui::text::TextWrapping { max_width: width.max(0.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    ui.painter().layout_job(job)
}

impl Draw<'_> {
    fn burn(&self, id: &str) -> bool {
        self.burning.contains(id) || self.app.burn.files.borrow().contains(id) || self.app.fl.locked.contains_key(id)
    }

    fn prim(&self, r: &Row) -> Primary {
        primary(r, self.app.pics.video_ok, self.burn(&r.id))
    }

    fn who(&self, r: &Row) -> String {
        if r.user_id.is_empty() { "someone".to_string() } else { self.app.names.get(&r.user_id).map_or_else(|| "…".to_string(), |n| clean_to(n, 40)) }
    }

    /// The picture of a file, or the icon of its kind with its extension.
    fn thumb(&self, ui: &egui::Ui, rect: egui::Rect, r: &Row, burn: bool) {
        let p = pal();
        ui.painter().rect_filled(rect, CornerRadius::same(6), p.ground);
        if r.thumb && !burn {
            let pics = &self.app.pics;
            let small = self.view == View::List;
            let held = pics.tiles.get(&if small { Key::Thumb(r.id.clone()) } else { Key::Tile(r.id.clone()) });
            // (said every frame it is drawn, so it is kept; a list that is moving passes pictures nobody will look at: none is asked for)
            if held.is_some() || self.look.still {
                pics.want_files.borrow_mut().push((r.id.clone(), if small { Want::Thumb } else { Want::Tile }));
            }
            if let Some((PicState::Ready(t), _)) = held {
                egui::Image::new((t.id(), rect.size())).uv(cover(t.resolution_vec2(), rect.aspect_ratio())).corner_radius(6).paint_at(ui, rect);
                return;
            }
        }
        // a video's poster only when the message list has made it already: making one here would download the whole video
        if r.video && !burn && self.app.pics.video_len.contains_key(&r.id) && let Some(PicState::Ready(t)) = self.app.pics.files.get(&r.id) {
            self.app.pics.seen_files.borrow_mut().push(r.id.clone());
            egui::Image::new((t.id(), rect.size())).uv(cover(t.resolution_vec2(), rect.aspect_ratio())).corner_radius(6).paint_at(ui, rect);
            let badge = rect.size().min_elem().min(36.0);
            ui.painter().circle_filled(rect.center(), badge / 2.0, Color32::from_black_alpha(160));
            icons::paint(ui.painter(), egui::Rect::from_center_size(rect.center(), vec2(badge * 0.6, badge * 0.6)), Icon::Video, Color32::WHITE);
            return;
        }
        let small = rect.height() < 48.0;
        let side = if small { 18.0 } else { 40.0 };
        let icon = if burn { Icon::Flame } else { kind_of(r).icon() };
        let at = if small { rect.center() } else { rect.center() - vec2(0.0, 10.0) };
        icons::paint(ui.painter(), egui::Rect::from_center_size(at, vec2(side, side)), icon, p.muted);
        let ext = ext_of(&safe_name(&r.raw_name)).to_uppercase();
        if !small && !burn && !ext.is_empty() && ext.chars().count() <= 5 {
            ui.painter().text(at + vec2(0.0, 36.0), egui::Align2::CENTER_CENTER, ext, FontId::proportional(12.0), p.muted);
        }
    }

    /// One file: the whole tile or line is the button, and "⋯" beside its name is its menu.
    fn item(&self, ui: &mut egui::Ui, rect: egui::Rect, idx: usize, r: &Row, out: &mut Out) {
        let p = pal();
        let id = egui::Id::unique(("files-item", &r.id)); // by file, not by place: what is drawn above changes as the list scrolls
        let more_id = id.with("more");
        // (asked before the file is drawn: on the frame of a Tab the focus has left it by then, and "⋯" must be its next stop)
        let near = ui.memory(|m| m.has_focus(id) || m.has_focus(more_id));
        let resp = ui.interact(rect, id, Sense::click());
        let burn = self.burn(&r.id);
        let picked = self.look.picked.contains(&r.id);
        let risky = is_risky(&r.raw_name);
        let prim = self.prim(r);
        let who = self.who(r);
        let date = when(r.create_at);
        let short = date.as_ref().map_or_else(String::new, |d| short_date(d, self.year));
        let full = || date.as_ref().map_or_else(String::new, |d| crate::settings::format_date_time(d, self.twelve, true)); // (only a tooltip or a screen reader asks)
        let size = media::human_size(r.size);
        let checking = self.app.fl.locked.contains_key(&r.id);
        let note = if checking { ", its message is not checked yet" } else if burn { ", burn-on-read: view it at its message" } else if risky { ", program or script: only Save" } else { "" };
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, picked, format!("{}, {}, {size}, from {who}, {}{note}, {} of {}", r.name, kind_of(r).word(), full(), idx + 1, self.n)));
        if self.look.focus.as_deref() == Some(r.id.as_str()) {
            resp.request_focus();
            out.focused = true;
        }
        if resp.gained_focus() {
            resp.scroll_to_me(None);
        }
        // while a menu is open the keys are its own: the arrows move in it, and Esc closes it and comes back to its file
        let menus = [id.with("menu"), id.with("context"), more_id.with("menu")];
        let open = menus.iter().any(|m| egui::Popup::is_id_open(ui.ctx(), *m));
        if open {
            out.menu = Some(idx);
        }
        if resp.has_focus() && !self.popup {
            out.at = Some(idx);
            // the arrow keys move by the list's own order (`step`), also to lines that are not drawn
            ui.memory_mut(|m| m.set_focus_lock_filter(id, egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() }));
        }
        // the keyboard goes on from the file that was clicked (arrows, Cmd/Ctrl+A), and into the menu a right click opens
        // (asking for the focus again also ends the hold on the arrows: egui keeps that with the focus)
        if resp.clicked() || resp.secondary_clicked() {
            resp.request_focus();
        }
        // Enter or Space on the file under its own open menu only closes the menu: the file behind it is not acted on
        let shut = open && resp.clicked() && ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space));
        if shut {
            menus.iter().for_each(|m| egui::Popup::close_id(ui.ctx(), *m));
        }
        if resp.clicked() && !shut {
            let mods = ui.input(|i| i.modifiers);
            let info = || preview::row_info(r);
            out.act = match prim {
                _ if mods.shift => Some(Act::Range(idx)),
                _ if mods.command || !self.look.picked.is_empty() => Some(Act::Toggle(idx)),
                Primary::View => Some(Act::View(info())),
                Primary::Play => Some(Act::Play(info())),
                Primary::Menu => None,
            };
        }
        // (a click that selects opens no menu; one that is open stays when a "Save all" selects what failed)
        if prim == Primary::Menu && !shut && (egui::Popup::is_id_open(ui.ctx(), menus[0]) || self.look.picked.is_empty() && !ui.input(|i| i.modifiers.command || i.modifiers.shift)) {
            egui::Popup::menu(&resp).id(menus[0]).show(|ui| self.menu(ui, r, idx, out));
        }
        egui::Popup::context_menu(&resp).id(menus[1]).show(|ui| self.menu(ui, r, idx, out));
        let grid = self.view == View::Grid;
        let more_at = if grid { egui::pos2(rect.right() - 16.0, rect.bottom() - TILE_TEXT + 17.0) } else { egui::pos2(rect.right() - 20.0, rect.center().y) };
        // (reached by Tab only from its own file: one stop per file, not two)
        let more = ui.interact(egui::Rect::from_center_size(more_at, vec2(24.0, 24.0)), more_id, if near { Sense::click() } else { Sense::CLICK });
        more.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Actions for {}", r.name)));
        if more.clicked() {
            more.request_focus();
        }
        egui::Popup::menu(&more).id(menus[2]).show(|ui| self.menu(ui, r, idx, out));
        if !ui.is_rect_visible(rect) {
            return;
        }
        let fill = if picked { p.accent.gamma_multiply(0.14) } else if resp.hovered() || more.hovered() { p.strong.gamma_multiply(0.06) } else { Color32::TRANSPARENT };
        ui.painter().rect_filled(rect, 8, fill);
        if resp.has_focus() {
            ui.painter().rect_stroke(rect, 8, Stroke::new(2.0, p.accent), egui::StrokeKind::Inside);
        } else if picked {
            ui.painter().rect_stroke(rect, 8, Stroke::new(1.0, p.accent), egui::StrokeKind::Inside);
        }
        // (who sent it is in the list view, the tooltip and the filter: a tile's line stays short enough never to be cut)
        let flag = if checking { "checking…" } else if burn { "burn-on-read" } else if risky { "only Save" } else { "" };
        let flag_color = if risky && !burn { p.away } else { p.muted };
        let mark;
        if grid {
            let pic = egui::Rect::from_min_max(rect.min + vec2(4.0, 4.0), egui::pos2(rect.right() - 4.0, rect.bottom() - TILE_TEXT));
            self.thumb(ui, pic, r, burn);
            mark = pic.left_top() + vec2(16.0, 16.0);
            let (left, width) = (rect.left() + 8.0, rect.width() - 16.0);
            ui.painter().galley(egui::pos2(left, pic.bottom() + 6.0), name_line(ui, &r.name, width - 24.0), p.text);
            let about = if burn { flag.to_string() } else if risky { format!("{size}  ·  {flag}") } else { format!("{size}  ·  {short}") };
            let line = one_line(ui, &about, crate::kit::CAPTION, flag_color, width);
            ui.painter().galley(egui::pos2(left, pic.bottom() + 25.0), line, flag_color);
        } else {
            let pic = egui::Rect::from_center_size(egui::pos2(rect.left() + 24.0, rect.center().y), vec2(32.0, 32.0));
            self.thumb(ui, pic, r, burn);
            mark = pic.center();
            // name | size | who | date | menu: fixed columns at the right, the name takes the rest; nothing wraps
            // (a flagged file says so where the sender and the date would be)
            let mut right = rect.right() - 40.0;
            // (from the right; `flush`: sizes line up at their right)
            let mut cell = |w: f32, text: &str, color: Color32, flush: bool| {
                let g = one_line(ui, text, crate::kit::CAPTION, color, w);
                let x = if flush { right - g.size().x } else { right - w };
                ui.painter().galley(egui::pos2(x, rect.center().y - g.size().y / 2.0), g, color);
                right -= w + GAP;
            };
            let (who_w, date_w) = (132.0, 92.0);
            if burn {
                cell(who_w + GAP + date_w, if checking { "checking its message…" } else { "burn-on-read: view it at its message" }, flag_color, false);
            } else if risky {
                cell(who_w + GAP + date_w, "program or script: only Save", flag_color, false);
            } else {
                cell(date_w, &short, p.muted, false);
                cell(who_w, &who, p.muted, false);
            }
            cell(64.0, if burn { "" } else { &size }, p.muted, true);
            let name = name_line(ui, &r.name, right - (rect.left() + 48.0));
            ui.painter().galley(egui::pos2(rect.left() + 48.0, rect.center().y - name.size().y / 2.0), name, p.text);
        }
        if picked {
            ui.painter().circle_filled(mark, 10.0, p.accent);
            ui.painter().line(vec![mark + vec2(-4.5, 0.0), mark + vec2(-1.0, 3.5), mark + vec2(5.0, -3.5)], Stroke::new(2.0, p.on_accent));
        }
        crate::kit::focus_ring(ui, &more);
        icons::paint(ui.painter(), more.rect.shrink(4.0), Icon::More, if more.hovered() || more.has_focus() { p.text } else { p.muted });
        let name = &r.name;
        (resp | more).on_hover_ui_at_pointer(|ui| {
            ui.set_max_width(360.0);
            ui.label(RichText::new(name).color(pal().text));
            ui.label(crate::kit::caption(&format!("{size}  ·  {who}  ·  {}", full())));
        });
    }

    /// Everything that can be done with one file. The same lines whether it came from "⋯", a right click or a click on a file that only has a menu.
    fn menu(&self, ui: &mut egui::Ui, r: &Row, idx: usize, out: &mut Out) {
        use crate::kit::menu_item;
        let (burn, risky, picked, prim) = (self.burn(&r.id), is_risky(&r.raw_name), self.look.picked.contains(&r.id), self.prim(r));
        crate::kit::menu(ui);
        let note = |ui: &mut egui::Ui, text: &str| drop(ui.label(RichText::new(text).size(11.5).color(pal().away)));
        if burn {
            note(ui, if self.app.fl.locked.contains_key(&r.id) { "Not checked yet: view it at its message" } else { "Burn-on-read: view it at its message" });
        } else {
            match prim {
                Primary::View if menu_item(ui, "Preview") => out.act = Some(Act::View(preview::row_info(r))),
                Primary::Play if menu_item(ui, "Play") => out.act = Some(Act::Play(preview::row_info(r))),
                _ => {}
            }
            if can_open(&r.raw_name) && menu_item(ui, "Open") {
                out.act = Some(Act::Save { id: r.id.clone(), name: r.raw_name.clone(), open: true });
            }
            if menu_item(ui, "Save") {
                out.act = Some(Act::Save { id: r.id.clone(), name: r.raw_name.clone(), open: false });
            }
            if menu_item(ui, "Save as…") {
                out.act = Some(Act::SaveAs(r.id.clone(), r.raw_name.clone()));
            }
            if risky {
                note(ui, "Program or script: only Save,\nnever open it unless you trust the sender");
            }
        }
        if !r.post.is_empty() || (!burn && self.app.caps.public_link) {
            crate::kit::menu_separator(ui);
        }
        if !r.post.is_empty() && menu_item(ui, "Go to message") {
            out.act = Some(Act::Jump(r.post.clone()));
        }
        if !burn && self.app.caps.public_link && menu_item(ui, "Copy public link") {
            out.act = Some(Act::Link(r.id.clone()));
        }
        if !burn {
            crate::kit::menu_separator(ui);
            if menu_item(ui, if picked { "Deselect" } else { "Select" }) {
                out.act = Some(Act::Toggle(idx));
            }
        }
    }
}

/// What passes the filter, again. What it hides is selected no longer: "Save N files" saves what is in sight.
fn rearrange(rows: &[Row], l: &mut Look) {
    l.shown = arrange(rows, &l.filter);
    if !l.picked.is_empty() {
        let shown: HashSet<&str> = l.shown.iter().map(|&i| rows[i].id.as_str()).collect();
        l.picked.retain(|id| shown.contains(id.as_str()));
    }
}

/// What a "Save all" could not save is selected again, to try once more: only what is in sight, and not into a selection made meanwhile.
pub(super) fn pick_again(d: &mut Dlg, lost: &HashSet<String>) {
    if d.look.picked.is_empty() {
        d.look.picked = d.look.shown.iter().filter_map(|&i| d.rows.get(i)).filter(|r| lost.contains(&r.id)).map(|r| r.id.clone()).collect();
    }
}

/// The box is asked of the server this long after the last change, and from this many characters.
const SEARCH_WAIT: f64 = 0.4;
const SEARCH_LEAST: usize = 2;

/// So many pages are fetched unasked while the view is not full; then "Load more" asks.
const AUTO_PAGES: u8 = 3;

impl App {
    /// Work out again what is shown, when the rows, the filter or the known names changed.
    fn files_refresh(&self, d: &mut Dlg) {
        let l = &mut d.look;
        if !l.stale && l.names == self.names.len() {
            return;
        }
        let mut seen = HashSet::new();
        l.people = d.rows.iter().filter(|r| seen.insert(r.user_id.as_str())).filter_map(|r| Some((r.user_id.clone(), clean_to(self.names.get(&r.user_id)?, 40)))).collect();
        l.people.sort_by_cached_key(|p| p.1.to_lowercase());
        if !seen.contains(l.filter.person.as_str()) {
            l.filter.person.clear();
        }
        rearrange(&d.rows, l);
        (l.stale, l.names) = (false, self.names.len());
    }

    /// Search, kind, person, sort and the view. Returns whether the filter changed.
    /// `over`: the viewer or the player is open over the window, so the search box does not take the keyboard.
    fn files_toolbar(ui: &mut egui::Ui, l: &mut Look, view: &mut View, first: bool, over: bool) -> bool {
        let before = l.filter.clone();
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 130.0).max(120.0);
            ui.allocate_ui(vec2(w, crate::kit::CONTROL_H), |ui| {
                let r = crate::kit::search_field(ui, egui::Id::unique("files-search"), &mut l.filter.query, "Search file names", 80);
                if !over {
                    crate::kit::focus_open(ui, &r, first);
                }
            });
            crate::kit::in_row(ui, "View", |ui| _ = crate::kit::segmented(ui, view, &[(View::Grid, "Grid"), (View::List, "List")]));
        });
        ui.horizontal_wrapped(|ui| {
            let kinds = [(None, "All"), (Some(Kind::Picture), "Pictures"), (Some(Kind::Video), "Video"), (Some(Kind::Sound), "Audio"), (Some(Kind::Document), "Documents"), (Some(Kind::Other), "Other")];
            crate::kit::in_row(ui, "Kind", |ui| _ = crate::kit::segmented(ui, &mut l.filter.kind, &kinds));
            let who = l.people.iter().find(|p| p.0 == l.filter.person).map_or("anyone", |p| p.1.as_str()).to_string();
            let from = crate::kit::dropdown(ui, "files-person", |ui, combo| combo.selected_text(format!("From {who}")).width(170.0).show_ui(ui, |ui| {
                ui.selectable_value(&mut l.filter.person, String::new(), "Anyone");
                for (id, name) in &l.people {
                    ui.selectable_value(&mut l.filter.person, id.clone(), name);
                }
            }));
            from.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, format!("Sent by: {who}")));
            let sorts = [(Sort::Newest, "Newest first"), (Sort::Name, "By name"), (Sort::Size, "Largest first")];
            let now = sorts.iter().find(|s| s.0 == l.filter.sort).map_or("", |s| s.1);
            let sort = crate::kit::dropdown(ui, "files-sort", |ui, combo| combo.selected_text(now).width(120.0).show_ui(ui, |ui| {
                for (s, label) in sorts {
                    ui.selectable_value(&mut l.filter.sort, s, label);
                }
            }));
            sort.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, format!("Sort: {now}")));
        });
        l.filter != before
    }

    /// Screenshot scenes: the list view, some files selected.
    #[cfg(any(test, feature = "demo"))]
    pub(crate) fn demo_files_look(&mut self, list: bool, picked: &[&str]) {
        self.fl.view = if list { View::List } else { View::Grid };
        if let Some(d) = self.fl.dlg.as_mut() {
            d.look.picked = picked.iter().map(|s| s.to_string()).collect();
        }
    }

    /// The channel's files window.
    pub fn files_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut dlg) = self.fl.dlg.take() else {
            // however the window closed. Those on their way stay: opened again, they count, so no more than a few are ever queued
            self.pics.tiles.retain(|_, t| matches!(t.0, PicState::Loading));
            self.fl.unlock_window(); // (elsewhere a file is judged by its message, which is there)
            return;
        };
        self.files_refresh(&mut dlg);
        let mut view = self.fl.view;
        let mut out = Out::default();
        let burning: HashSet<&str> = self.burn_files_shown().collect(); // one pass over the posts, not one per file
        let title = std::mem::take(&mut dlg.title);
        let resp = crate::dialog::Dialog::new("files-list", &title).size(crate::dialog::Size::Xl).show(ui, |ui, parts| {
            let first = parts.first_frame;
            parts.body(ui, |ui, _| self.files_body(ui, &mut dlg, &mut view, first, &burning, &mut out));
        });
        drop(burning);
        dlg.title = title;
        self.fl.view = view;
        self.files_apply(ui, dlg, out, resp.close);
    }

    /// Inside the window: the toolbar, the files or why there are none, the status line and the save lines.
    fn files_body(&self, ui: &mut egui::Ui, dlg: &mut Dlg, view: &mut View, first: bool, burning: &HashSet<&str>, out: &mut Out) {
        // under another window (the viewer, the player) nothing here keeps the keyboard: egui's Tab cannot leave a widget under a modal, and typing
        // would land in it (`a11y::keep_focus` in the dialog gives it back when that window closes)
        // (any window: the link dialogs open over this one too)
        let over = self.media.viewer.is_some() || self.media.player.is_some() || ui.memory(|m| m.top_modal_layer()).is_some_and(|l| l != ui.layer_id());
        if over && let Some(id) = ui.memory(|m| m.focused()).filter(|id| ui.ctx().read_response(*id).is_some_and(|r| r.layer_id == ui.layer_id())) {
            ui.memory_mut(|m| m.surrender_focus(id));
        }
        let Dlg { rows, look, auto, .. } = &mut *dlg;
        if Self::files_toolbar(ui, look, view, first, over) {
            rearrange(rows, look);
            look.typed = ui.input(|i| i.time);
            *auto = 0;
        }
        if let Some(e) = &dlg.error {
            ui.horizontal(|ui| {
                let w = ui.available_width() - 80.0; // (the button and the gap)
                ui.allocate_ui_with_layout(vec2(w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| crate::kit::banner(ui, crate::kit::Tone::Error, &format!("Could not load the list: {e}")));
                out.retry = crate::kit::secondary(ui, "Retry", true);
            });
        }
        let (rows, look) = (&dlg.rows, &mut dlg.look);
        let n = look.shown.len();
        // (a page that added nothing is not followed by another unasked: a server that repeats itself would be asked for ever;
        // nor are more than a few that leave the view unfilled: a search with few matches would walk the whole list)
        let idle = dlg.more && !dlg.loading && dlg.error.is_none();
        let unasked = dlg.grew && dlg.auto < AUTO_PAGES;
        // (with words in the box the server is asked for them: walking the pages is then only for a search that failed)
        let words = plain_words(&look.filter.query);
        let search = words.chars().count() >= SEARCH_LEAST;
        let pending = search && (dlg.searching || words != dlg.sought);
        let may_more = idle && unasked && (!search || dlg.search_failed);
        let cut_room = if dlg.cut { 24.0 } else { 0.0 };
        let note_room = notes_height(&self.fl, ui);
        let height = (ui.available_height() - STATUS_H - cut_room - note_room).max(LIST_H);
        if n == 0 {
            egui::ScrollArea::vertical().id_salt("files-none").min_scrolled_height(0.0).max_height(height).auto_shrink([false, false]).show(ui, |ui| {
                match (rows.is_empty(), dlg.loading || dlg.more) {
                    _ if dlg.error.is_some() => {}
                    (true, true) => drop(ui.label(crate::kit::muted("Loading…"))),
                    (true, false) => crate::kit::empty_state(ui, Icon::File, "No files in this channel"),
                    (false, older) => {
                        let looking = dlg.loading || may_more;
                        let what = if pending { "No files match yet. Searching…" } else if looking { "No files match yet. Looking through older files…" } else if older { "No files match among those loaded so far" } else { "No files match" };
                        crate::kit::empty_state(ui, Icon::Search, what);
                        ui.vertical_centered(|ui| out.unfilter = crate::kit::secondary(ui, "Clear filters", true));
                    }
                }
                crate::a11y::reveal(ui);
            });
            out.more = may_more; // nothing to scroll: go on looking
        } else {
            self.files_list(ui, dlg, (*view, first, over), (height, may_more), burning, out);
        }
        let (rows, look) = (&dlg.rows, &mut dlg.look); // (again: the list had the window's state)
        ui.horizontal(|ui| {
            ui.set_height(crate::kit::CONTROL_H);
            let picked = rows.iter().filter(|r| look.picked.contains(&r.id));
            // (nothing selected: no pass over the rows)
            let (some, bytes) = if look.picked.is_empty() { (0, 0) } else { picked.fold((0, 0), |(n, b), r| (n + 1, i64::saturating_add(b, r.size))) };
            let mut text = if n == rows.len() { count(n) } else { format!("{n} of {}", count(rows.len())) };
            if dlg.loading && !rows.is_empty() {
                text += "  ·  loading more…";
            }
            if pending {
                text += "  ·  searching…";
            } else if search && dlg.search_failed {
                text += "  ·  the server search failed";
            }
            if some > 0 {
                text += &format!("  ·  {some} selected ({})", media::human_size(bytes));
            }
            // (painted, and told to a screen reader when it has settled: not for every page on its way)
            let line = one_line(ui, &text, crate::kit::CAPTION, pal().muted, ui.available_width());
            let (rect, said) = ui.allocate_exact_size(line.size(), Sense::hover());
            ui.painter().galley(rect.min, line, pal().muted);
            if !dlg.loading && !out.more && !pending {
                look.said = text;
            }
            said.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &look.said));
            crate::a11y::live(&said, ui.ctx(), egui::accesskit::Live::Polite);
            if search && dlg.search_failed && !dlg.searching {
                out.research = crate::kit::secondary(ui, "Retry search", true);
            }
            if self.fl.check_failed && !self.fl.locked.is_empty() {
                out.recheck = crate::kit::secondary(ui, "Check again", true);
            }
            // (also while words are typed: the search takes only the server's first matches)
            if idle && (!unasked || (search && !dlg.search_failed)) {
                out.asked = crate::kit::secondary(ui, "Load more", true);
            }
            if some > 0 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    out.save_all = crate::kit::secondary_tip(ui, &format!("Save {}", count(some)), true, "Save them to your Downloads folder");
                    out.clear = crate::kit::secondary(ui, "Clear selection", true);
                });
            }
        });
        if dlg.cut {
            ui.label(crate::kit::muted(&format!("This server lists only the newest {UNPAGED} files.")));
        }
        // (many saves and a long result in a small window: they scroll, so that every button can be reached)
        // shortcut: about 11 pt are left for them in the smallest window with Extra large text while "Could not load the list" shows; scroll the whole body if that matters.
        // And in a small window the list can shrink to 40 pt while files are saved: less than a grid tile (about 170 pt), so only a strip of it shows
        egui::ScrollArea::vertical().id_salt("files-notes").min_scrolled_height(0.0).max_height(ui.available_height()).auto_shrink([false, true]).show(ui, |ui| {
            out.notes = note_row(&self.fl, ui);
            crate::a11y::reveal(ui);
        });
    }

    /// The lines of files in view, and the keys that move among them. `how`: the view, the window's first frame, another window over this one.
    fn files_list(&self, ui: &mut egui::Ui, dlg: &mut Dlg, how: (View, bool, bool), room: (f32, bool), burning: &HashSet<&str>, out: &mut Out) {
        let ((view, first, over), (height, may_more)) = (how, room);
        let twelve = self.settings.is_12h(&self.lang);
        let (rows, look) = (&dlg.rows, &mut dlg.look);
        let n = look.shown.len();
        let mut full = false; // (the view has more lines than fit)
        let width = ui.available_width() - ui.spacing().scroll.allocated_width();
        let cols = if view == View::Grid { (((width + GAP) / (TILE_MIN + GAP)).floor() as usize).max(1) } else { 1 };
        let tile_w = (width - GAP * (cols - 1) as f32) / cols as f32;
        let (line_h, gap) = if view == View::Grid { (tile_w * 0.66 + TILE_TEXT, GAP) } else { (LIST_H, 2.0) };
        let lines = n.div_ceil(cols);
        let draw = Draw { app: self, look, burning, view, twelve, year: crate::dates::now().year(), n, popup: egui::Popup::is_any_open(ui.ctx()) };
        let mut go: Option<usize> = None;
        let spacing = std::mem::replace(&mut ui.spacing_mut().item_spacing.y, gap);
        let area = crate::kit::scroll_top(egui::ScrollArea::vertical().id_salt("files-items").min_scrolled_height(0.0).max_height(height).auto_shrink([false, false]), first).show_rows(ui, line_h, lines, |ui, range| {
            let top = ui.max_rect().top();
            let (left, start) = (ui.max_rect().left(), range.start);
            let line_rect = |line: usize| egui::Rect::from_min_size(egui::pos2(left, top + (line as f32 - start as f32) * (line_h + gap)), vec2(width, line_h));
            out.more = may_more && range.end >= lines;
            full = range.end < lines;
            for line in range.clone() {
                let (rect, _) = ui.allocate_exact_size(vec2(width, line_h), Sense::hover());
                for col in 0..cols {
                    let Some(&row) = look.shown.get(line * cols + col) else { break };
                    let tile = egui::Rect::from_min_size(rect.min + vec2(col as f32 * (tile_w + GAP), 0.0), vec2(tile_w, line_h));
                    draw.item(ui, tile, line * cols + col, &rows[row], out);
                }
            }
            // the keyboard: arrows, Home and End move by the list's order; the line they reach is scrolled to and drawn next
            if let Some(at) = out.at.filter(|_| !over) {
                let key = ui.input(|i| [egui::Key::ArrowLeft, egui::Key::ArrowRight, egui::Key::ArrowUp, egui::Key::ArrowDown, egui::Key::Home, egui::Key::End].into_iter().find(|k| i.key_pressed(*k)));
                let to = key.map_or(at, |k| step(at, n, cols, k));
                if to != at {
                    ui.scroll_to_rect_animation(line_rect(to / cols), None, egui::style::ScrollAnimation::none());
                    go = Some(to);
                }
                out.all = ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::A));
            }
            crate::a11y::reveal(ui);
        });
        ui.spacing_mut().item_spacing.y = spacing;
        if full {
            dlg.auto = 0;
        }
        ui.add_space(spacing - gap); // (the area was followed by the lines' gap, not the body's)
        if out.focused {
            look.focus = None;
        }
        // (Esc takes the focus from everything, a line picked with Enter or Space takes it along: the search box would have it next)
        if let Some(i) = out.menu.filter(|_| ui.input(|i| [egui::Key::Escape, egui::Key::Enter, egui::Key::Space].into_iter().any(|k| i.key_pressed(k)))) {
            look.focus = look.shown.get(i).map(|&row| rows[row].id.clone());
            ui.ctx().request_repaint();
        }
        if let Some(to) = go {
            look.focus = Some(rows[look.shown[to]].id.clone());
            ui.ctx().request_repaint();
        }
        let offset = area.state.clamped_offset().y;
        (look.still, look.offset) = (offset == look.offset, offset);
        if !look.still {
            ui.ctx().request_repaint(); // the pictures of where it stops
        }
    }

    /// Do what the frame asked for, then keep the window or close it.
    fn files_apply(&mut self, ui: &mut egui::Ui, mut dlg: Dlg, out: Out, close: bool) {
        let look = &mut dlg.look;
        let id_at = |look: &Look, i: usize| look.shown.get(i).and_then(|&row| dlg.rows.get(row)).map(|r| r.id.clone());
        let mut jump = None;
        // (one pass over the messages for a selection, not one per file)
        let selecting = out.all || matches!(out.act, Some(Act::Toggle(_) | Act::Range(_)));
        let burn: HashSet<String> = if selecting { self.burn_files_shown().map(str::to_string).chain(self.burn.files.borrow().iter().cloned()).chain(self.fl.locked.keys().cloned()).collect() } else { HashSet::new() };
        match out.act {
            Some(Act::Toggle(i)) => {
                if let Some(id) = id_at(look, i).filter(|id| !burn.contains(id)) {
                    if !look.picked.remove(&id) {
                        look.picked.insert(id.clone());
                    }
                    look.anchor = Some(id);
                }
            }
            Some(Act::Range(i)) => {
                let from = look.anchor.as_ref().and_then(|a| look.shown.iter().position(|&row| dlg.rows[row].id == *a));
                if from.is_none() {
                    look.anchor = id_at(look, i); // (none yet, or its file is hidden or gone)
                }
                let from = from.unwrap_or(i);
                for k in from.min(i)..=from.max(i) {
                    if let Some(id) = id_at(look, k).filter(|id| !burn.contains(id)) {
                        look.picked.insert(id);
                    }
                }
            }
            Some(Act::View(f)) => {
                self.drop_still(&f);
                // (picked from a menu, the focus was on "⋯" or gone: the dialog remembers the file for when the viewer closes)
                ui.memory_mut(|m| m.request_focus(egui::Id::unique(("files-item", &f.id))));
                self.media.viewer = Some(f);
                ui.ctx().request_repaint();
            }
            Some(Act::Play(f)) => {
                self.play_media(ui.ctx(), &f);
                // (`play_media` takes the focus from everything; the dialog remembers this file for when the player closes)
                ui.memory_mut(|m| m.request_focus(egui::Id::unique(("files-item", &f.id))));
            }
            Some(Act::Save { id, name, open }) => self.file_action(&id, &name, open),
            Some(Act::SaveAs(id, name)) => self.save_as(&id, &name),
            Some(Act::Link(id)) => self.copy_public_link(&id),
            Some(Act::Jump(post)) => jump = Some(post),
            None => {}
        }
        if out.all {
            let ids: Vec<String> = look.shown.iter().map(|&row| dlg.rows[row].id.clone()).filter(|id| !burn.contains(id)).collect();
            look.picked.extend(ids);
        }
        if out.unfilter {
            (look.filter, look.stale) = (Filter { sort: look.filter.sort, ..Default::default() }, true);
        }
        dlg.auto = if out.asked || out.unfilter { 0 } else { dlg.auto + u8::from(out.more) };
        if out.clear {
            look.picked.clear();
        }
        if out.save_all {
            let files = dlg.rows.iter().filter(|r| look.picked.contains(&r.id)).map(|r| (r.id.clone(), r.raw_name.clone())).collect();
            look.picked.clear();
            self.save_all(files);
        }
        if look.picked.is_empty() {
            look.anchor = None; // (however the selection went: a later Shift+click starts a new one)
        }
        if out.recheck {
            self.check_posts(&[]);
        }
        if out.research {
            dlg.sought.clear(); // (the same words are asked again)
        }
        let words = plain_words(&dlg.look.filter.query);
        let mut search = None;
        if words.chars().count() < SEARCH_LEAST {
            if !dlg.sought.is_empty() || !dlg.found.is_empty() {
                dlg.rows.retain(|r| !dlg.found.contains(&r.id));
                dlg.found.clear();
                dlg.sought.clear();
                (dlg.search_failed, dlg.look.stale) = (false, true);
                ui.ctx().request_repaint();
            }
        } else if !dlg.searching && words != dlg.sought {
            let wait = dlg.look.typed + SEARCH_WAIT - ui.input(|i| i.time);
            if wait > 0.0 {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(wait));
            } else {
                search = Some(words);
            }
        }
        if !close && jump.is_none() {
            self.fl.dlg = Some(dlg);
        } else {
            self.fl.seq += 1; // a page on its way belongs to no window
        }
        if let Some(post) = jump {
            self.jump_to(post);
        }
        if out.more || out.asked || out.retry {
            self.fetch_files(out.retry);
        }
        if let Some(words) = search {
            self.search_files(words);
        }
        self.note_clicks(out.notes);
    }
}

#[cfg(test)]
mod tests;
