// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! What the Admin list pages (Users, Teams, Channels) share: the list and detail state with its stale-answer rules, the search box, status line,
//! table, pager and detail sheet, and the helpers that clean server values.
use crate::post_view::clean_to;
use crate::settings::{self, pal};
use chrono::{Local, TimeZone};
use eframe::egui::{self, RichText};
use serde_json::{Value, json};

/// Rows per page (the server allows 200 per page; a smaller page keeps the table light).
pub const PER_PAGE: usize = 50;
const TERM_MAX: usize = 100;
const ROW_H: f32 = 26.0;
const TABLE_H: f32 = 340.0;

/// A list query: its search term and page number.
pub(super) trait Paged: Clone + Default {
    fn parts(&mut self) -> (&mut String, &mut u32);
}

/// A table row that can be opened.
pub(super) trait Item: Clone {
    fn id(&self) -> &str;
}

/// The request that is due.
#[derive(Debug)]
pub(super) enum Ask<Q> {
    List(Q),
    Detail(String),
}

/// One list page with its open row: `Q` the query, `R` a row, `D` what the detail request answers.
pub struct Pager<Q, R, D> {
    /// Counts requests; only the answer with the newest list number (or detail number) is used.
    seq: u64,
    pub(super) list_seq: u64,
    detail_seq: u64,
    started: bool,
    pub(super) q: Q,
    term_edit: String,
    pub(super) rows: Vec<R>,
    pub(super) more: bool,
    /// The server's answer is incomplete (a capped search, or one it would not page).
    pub(super) note: bool,
    pub(super) loading: bool,
    pub(super) err: Option<String>,
    pub(super) open: Option<R>,
    pub(super) detail: Option<Result<D, String>>,
}

impl<Q: Default, R, D> Default for Pager<Q, R, D> {
    fn default() -> Self {
        Pager { seq: 0, list_seq: 0, detail_seq: 0, started: false, q: Q::default(), term_edit: String::new(), rows: Vec::new(), more: false, note: false, loading: false, err: None, open: None, detail: None }
    }
}

impl<Q: Paged, R: Item, D> Pager<Q, R, D> {
    /// Forgets everything (the console closed) but not the count: an answer still on its way carries an older number and is ignored.
    pub fn reset(&mut self) {
        let n = self.seq + 1;
        *self = Pager { seq: n, list_seq: n, detail_seq: n, ..Default::default() };
    }

    pub(super) fn ask_list(&mut self) -> (u64, Ask<Q>) {
        self.started = true;
        self.seq += 1;
        self.list_seq = self.seq;
        self.loading = true;
        self.err = None;
        (self.more, self.note) = (false, false);
        self.rows.clear(); // the old page is dropped, not shown under the new query
        (self.seq, Ask::List(self.q.clone()))
    }

    pub(super) fn ask_detail(&mut self, row: R) -> (u64, Ask<Q>) {
        self.seq += 1;
        self.detail_seq = self.seq;
        self.detail = None;
        let id = row.id().to_string();
        self.open = Some(row);
        (self.seq, Ask::Detail(id))
    }

    /// A list answer; dropped when it belongs to an older query.
    pub(super) fn listed(&mut self, seq: u64, rows: Vec<R>, more: bool, note: bool) {
        if seq == self.list_seq {
            (self.rows, self.more, self.note, self.loading) = (rows, more, note, false);
        }
    }

    /// A detail answer about row `id`; dropped unless it is the newest one and that row is still open.
    pub(super) fn found(&mut self, seq: u64, id: &str, d: Result<D, String>) {
        if seq == self.detail_seq && self.open.as_ref().is_some_and(|o| o.id() == id) {
            self.detail = Some(d);
        }
    }

    /// A request that failed.
    pub(super) fn failed(&mut self, seq: u64, e: String) {
        if seq == self.list_seq {
            (self.err, self.loading) = (Some(e), false);
        } else if seq == self.detail_seq && self.open.is_some() {
            self.detail = Some(Err(e));
        }
    }

    /// The rows are out of date: ask again when the list is next drawn.
    pub(super) fn restart_list(&mut self) {
        self.started = false;
    }

    /// After a change: show row `id` as just read (`lost` when it could not be), and list afresh on the way back.
    pub(super) fn replace(&mut self, id: &str, fresh: Option<(R, Result<D, String>)>, lost: &str) {
        self.restart_list();
        if self.open.as_ref().is_some_and(|o| o.id() == id) {
            self.seq += 1;
            self.detail_seq = self.seq; // an older detail answer is out of date
            self.detail = Some(match fresh {
                Some((row, d)) => {
                    self.open = Some(row);
                    d
                }
                None => Err(lost.to_string()),
            });
        }
    }

    /// Fixture rows for the screenshot harness.
    pub(super) fn fill(&mut self, rows: Vec<R>) {
        self.rows = rows;
        self.started = true;
    }
}

/// What differs between the pages above the table.
pub(super) struct Texts {
    pub title: &'static str,
    /// "users", "teams", "channels".
    pub what: &'static str,
    pub hint: &'static str,
}

pub(super) fn intro(ui: &mut egui::Ui, t: &Texts) {
    ui.heading(t.title);
    ui.label(RichText::new(format!("Open one of the {} to see it. Every change asks first.", t.what)).color(pal().muted));
    ui.add_space(6.0);
}

/// The list: search box and `filters` (true when one changed), then the status line, the table and the pager. `line` is the page's own status
/// (its empty-list text, or a note about search results); `None` shows "Showing x to y". Returns the request to send, if one is due.
pub(super) fn list<Q: Paged, R: Item, D>(
    ui: &mut egui::Ui,
    st: &mut Pager<Q, R, D>,
    t: &Texts,
    filters: impl FnOnce(&mut egui::Ui, &mut Q) -> bool,
    line: impl FnOnce(&mut Pager<Q, R, D>) -> Option<String>,
    rows: impl FnOnce(&mut egui::Ui, &[R]) -> Option<usize>,
) -> Option<(u64, Ask<Q>)> {
    let mut ask = !st.started;
    ui.horizontal(|ui| {
        if !t.hint.is_empty() {
            // an empty hint: the server has no search for this list
            let r = ui.add(egui::TextEdit::singleline(&mut st.term_edit).hint_text(t.hint).char_limit(TERM_MAX).desired_width(220.0));
            if (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.button("Search").clicked() {
                let (term, page) = st.q.parts();
                (*term, *page, ask) = (st.term_edit.trim().to_string(), 0, true);
            }
        }
        if filters(ui, &mut st.q) {
            (*st.q.parts().1, ask) = (0, true);
        }
    });
    let mut out = ask.then(|| st.ask_list());
    ui.add_space(4.0);
    let page = *st.q.parts().1;
    if let Some(e) = st.err.clone() {
        ui.colored_label(pal().danger, e);
        if ui.button("Try again").clicked() {
            out = Some(st.ask_list());
        }
    } else if st.loading {
        ui.label(RichText::new("Loading…").color(pal().muted));
    } else {
        let text = if st.rows.is_empty() && page > 0 {
            format!("No more {}.", t.what)
        } else {
            let from = page as usize * PER_PAGE;
            line(st).unwrap_or_else(|| format!("Showing {} to {}", from + 1, from + st.rows.len()))
        };
        ui.label(RichText::new(text).color(pal().muted));
    }
    ui.add_space(4.0);
    if !st.rows.is_empty()
        && let Some(i) = rows(ui, &st.rows)
    {
        out = Some(st.ask_detail(st.rows[i].clone()));
    }
    if page > 0 || st.more {
        ui.horizontal(|ui| {
            let mut to = None;
            if ui.add_enabled(page > 0 && !st.loading, egui::Button::new("‹ Previous")).clicked() {
                to = Some(page - 1);
            }
            ui.label(format!("Page {}", page + 1));
            if ui.add_enabled(st.more && !st.loading, egui::Button::new("Next ›")).clicked() {
                to = Some(page + 1);
            }
            if let Some(to) = to {
                *st.q.parts().1 = to;
                out = Some(st.ask_list());
            }
        });
    }
    out
}

/// A filter dropdown; true when a choice was clicked.
pub(super) fn combo<T: Copy + PartialEq>(ui: &mut egui::Ui, salt: &str, cur: &mut T, items: &[(T, &str)]) -> bool {
    let mut changed = false;
    egui::ComboBox::from_id_salt(salt).selected_text(items.iter().find(|(k, _)| k == cur).map_or("", |(_, l)| l)).show_ui(ui, |ui| {
        for &(k, l) in items {
            changed |= ui.selectable_value(cur, k, l).clicked();
        }
    });
    changed
}

/// The "back" button of a detail view; true (and the row is closed) when it was clicked.
pub(super) fn back<Q, R, D>(ui: &mut egui::Ui, st: &mut Pager<Q, R, D>, what: &str) -> bool {
    let clicked = ui.button(format!("‹ Back to {what}")).clicked();
    if clicked {
        (st.open, st.detail) = (None, None);
    } else {
        ui.add_space(6.0);
    }
    clicked
}

/// The answer of a detail request, or what is shown while there is none.
pub(super) fn loaded<'a, D>(ui: &mut egui::Ui, d: &'a Option<Result<D, String>>) -> Option<&'a D> {
    match d {
        Some(Ok(d)) => return Some(d),
        Some(Err(e)) => {
            ui.colored_label(pal().danger, e);
        }
        None => {
            ui.label(RichText::new("Loading…").color(pal().muted));
        }
    }
    None
}

/// The detail of one row: a heading, a red line when it is gone, and name/value lines.
pub(super) fn sheet<const N: usize>(ui: &mut egui::Ui, id: &str, heading: &str, gone: Option<String>, lines: [(&str, String); N]) {
    ui.label(RichText::new(heading).heading());
    if let Some(g) = gone {
        ui.colored_label(pal().danger, g);
    }
    ui.add_space(6.0);
    grid(ui, id, lines);
}

/// Name and value lines.
pub(super) fn grid<'a>(ui: &mut egui::Ui, id: &str, lines: impl IntoIterator<Item = (&'a str, String)>) {
    egui::Grid::new(id).num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
        for (k, v) in lines {
            ui.label(RichText::new(k).color(pal().muted));
            ui.add(egui::Label::new(v).wrap());
            ui.end_row();
        }
    });
}

/// One cleaned, capped line of server text.
pub(super) fn cl(v: &Value, max: usize) -> String {
    clean_to(&v.as_str().unwrap_or("").replace(['\n', '\r', '\t'], " "), max) // a line break must not glue two words
}

pub(super) fn ms(v: &Value) -> i64 {
    v.as_i64().filter(|n| *n > 0).unwrap_or(0)
}

/// Why a part of the detail is missing, in a few words.
pub(super) fn reason(e: &str) -> String {
    if e.starts_with("403") { "no permission".into() } else { cl(&json!(e), 60) }
}

/// The server's refusal in words an administrator can act on (`forbidden`: what a 403 means on this page).
pub(super) fn friendly(e: &str, forbidden: &str) -> String {
    if e.starts_with("403") {
        forbidden.into()
    } else if e.starts_with("401") {
        "Your session has ended. Sign in again.".into()
    } else {
        e.to_string()
    }
}

/// The error of a write request: without a refusal (a lost connection, a 502 to 504) the server may have made the change anyway.
pub(super) fn uncertain(e: String) -> String {
    if crate::scheduled::refused(&e) || e.starts_with("501") { e } else { format!("The change may have been made ({e}). Check what is shown now before trying again.") }
}

/// A team's or channel's title: its display name, or the web name when it has none.
pub(super) fn title<'a>(display_name: &'a str, name: &'a str) -> &'a str {
    if display_name.is_empty() { name } else { display_name }
}

pub(super) fn when(ms: i64, twelve: bool) -> String {
    match Local.timestamp_millis_opt(ms).single() {
        Some(t) if ms > 0 => settings::format_date_time(&t, twelve, true),
        _ => "-".into(),
    }
}

/// "2026-12-17", for a narrow column.
pub(super) fn day(ms: i64) -> String {
    match Local.timestamp_millis_opt(ms).single() {
        Some(t) if ms > 0 => t.format("%Y-%m-%d").to_string(),
        _ => "-".into(),
    }
}

pub(super) fn dash(s: &str) -> &str {
    if s.is_empty() { "-" } else { s }
}

pub(super) fn yes_no(v: Option<bool>) -> &'static str {
    match v {
        Some(true) => "Yes",
        Some(false) => "No",
        None => "-",
    }
}

/// Rows and "is there a next page" from a server-paged answer: `{<key>, total_count}` or a bare array (a full page then means maybe more).
pub(super) fn page_of<T>(v: &Value, key: &str, page: u32, per: usize, f: impl Fn(&Value) -> Option<T>) -> (Vec<T>, bool) {
    let list = if v.is_array() { v } else { &v[key] };
    let rows = list.as_array().into_iter().flatten().filter_map(f).take(per).collect();
    let more = match v["total_count"].as_u64() {
        Some(total) => (page as u64 + 1) * (per as u64) < total,
        None => list.as_array().is_some_and(|a| a.len() >= per),
    };
    (rows, more)
}

/// What a table row shows: its cells, whether it is dimmed (archived, deactivated), the hover text and the screen-reader label.
pub(super) struct Line {
    pub cells: Vec<String>,
    pub dim: bool,
    pub hover: String,
    pub label: String,
}

/// A virtualised table (only the visible rows are built) of clickable rows; returns the index of the row clicked. `cols` are shares of the width.
pub(super) fn table<T>(ui: &mut egui::Ui, salt: &str, heads: &[&str], cols: &[f32], rows: &[T], line: impl Fn(&T) -> Line) -> Option<usize> {
    let w = ui.available_width();
    let widths: Vec<f32> = cols.iter().map(|c| c * w).collect();
    let cell = |ui: &mut egui::Ui, x: f32, i: usize, rect: egui::Rect, text: egui::WidgetText| {
        let r = egui::Rect::from_min_size(egui::pos2(rect.min.x + x, rect.min.y), egui::vec2(widths[i] - 6.0, rect.height()));
        ui.scope_builder(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| ui.add(egui::Label::new(text).truncate()));
    };
    let xs: Vec<f32> = widths.iter().scan(0.0, |a, w| { let x = *a; *a += w; Some(x) }).collect();
    let (head, _) = ui.allocate_exact_size(egui::vec2(w, ROW_H), egui::Sense::hover());
    for (i, t) in heads.iter().enumerate() {
        cell(ui, xs[i], i, head, RichText::new(*t).strong().into());
    }
    let mut picked = None;
    egui::ScrollArea::vertical().id_salt(salt).max_height(TABLE_H).auto_shrink([false, true]).show_rows(ui, ROW_H, rows.len(), |ui, range| {
        for (n, row) in rows.iter().enumerate().skip(range.start).take(range.len()) {
            let l = line(row);
            let (rect, r) = ui.allocate_exact_size(egui::vec2(w, ROW_H), egui::Sense::click());
            let r = r.on_hover_text(&l.hover);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, l.label.clone()));
            if r.hovered() {
                ui.painter().rect_filled(rect, 3.0, pal().raised);
            }
            for (i, c) in l.cells.into_iter().enumerate() {
                cell(ui, xs[i], i, rect, if l.dim { RichText::new(c).color(pal().muted).into() } else { c.into() });
            }
            if r.clicked() {
                picked = Some(n);
            }
        }
    });
    picked
}
