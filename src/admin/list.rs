// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! What the Admin list pages (Users, Teams, Channels) share: the list and detail state with its stale-answer rules, the search box, status line,
//! table, pager and detail sheet, and the helpers that clean server values.
use crate::post_view::clean_to;
use crate::settings::{self, pal};
use eframe::egui::{self, RichText};
use serde_json::{Value, json};

/// Rows per page (the server allows 200 per page; a smaller page keeps the table light).
pub const PER_PAGE: usize = 50;
const TERM_MAX: usize = 100;
const ROW_H: f32 = 36.0;
/// Widest a detail view or a form gets.
pub const FORM_W: f32 = 640.0;
/// The bar with the pager or the Save button.
const BAR_H: f32 = 40.0;

/// A table column: its narrowest width, its share of the spare width, and when it is left out (0: never; else the highest goes first).
pub(super) struct Col {
    pub head: &'static str,
    min: f32,
    flex: f32,
    drop: u8,
}

pub(super) const fn col(head: &'static str, min: f32, flex: f32, drop: u8) -> Col {
    Col { head, min, flex, drop }
}

/// The widths of `cols` in `w` points; 0 for a column that is left out.
fn widths(cols: &[Col], w: f32) -> Vec<f32> {
    let mut kept = vec![true; cols.len()];
    let need = |kept: &[bool]| cols.iter().zip(kept).filter(|x| *x.1).map(|x| x.0.min).sum::<f32>();
    while need(&kept) > w
        && let Some(i) = (0..cols.len()).filter(|&i| kept[i] && cols[i].drop > 0).max_by_key(|&i| cols[i].drop)
    {
        kept[i] = false;
    }
    let (min, flex) = (need(&kept), cols.iter().zip(&kept).filter(|x| *x.1).map(|x| x.0.flex).sum::<f32>());
    let spare = (w - min).max(0.0);
    cols.iter().zip(&kept).map(|(c, &k)| if !k { 0.0 } else if min > w { c.min * w / min } else { c.min + spare * c.flex / flex.max(1.0) }).collect()
}

/// A bar that stays at the bottom of the page's view while what is above it scrolls under it.
pub(super) fn sticky(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let (at, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), BAR_H), egui::Sense::hover());
    let y = at.top().min(ui.clip_rect().bottom() - BAR_H);
    let r = egui::Rect::from_min_size(egui::pos2(at.left(), y), at.size());
    ui.painter().rect_filled(r, 0.0, pal().ground);
    ui.interact(r, ui.scope_id().with("sticky"), egui::Sense::CLICK); // what is scrolled under it is not clicked through it
    ui.scope_builder(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::left_to_right(egui::Align::Center)), add);
}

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

    /// After a change: show this entry (none: the list). A detail answer still on its way is older, so it is ignored.
    pub(super) fn show(&mut self, now: Option<(R, D)>) {
        self.seq += 1;
        self.detail_seq = self.seq;
        (self.open, self.detail) = now.map_or((None, None), |(r, d)| (Some(r), Some(Ok(d))));
    }

    /// Fixture rows for the screenshot harness.
    #[cfg(any(test, feature = "demo"))]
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
    ui.horizontal_wrapped(|ui| {
        if !t.hint.is_empty() {
            // an empty hint: the server has no search for this list
            let r = ui.add(egui::TextEdit::singleline(&mut st.term_edit).hint_text(t.hint).char_limit(TERM_MAX).desired_width(220.0_f32.min(ui.available_width())));
            crate::a11y::name(&r, t.hint);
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
        sticky(ui, |ui| {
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

/// A filter dropdown (`name`: for a screen reader, which reads the choice after it); true when a choice was clicked.
pub(super) fn combo<T: Copy + PartialEq>(ui: &mut egui::Ui, salt: &str, name: &str, cur: &mut T, items: &[(T, &str)]) -> bool {
    let mut changed = false;
    let r = egui::ComboBox::from_id_salt(salt).selected_text(items.iter().find(|(k, _)| k == cur).map_or("", |(_, l)| l)).show_ui(ui, |ui| {
        for &(k, l) in items {
            changed |= ui.selectable_value(cur, k, l).clicked();
        }
    });
    crate::a11y::name(&r.response, name);
    changed
}

/// Set by the console: leaving the open item would lose something typed.
pub(super) fn draft_id() -> egui::Id {
    egui::Id::unique("admin_draft")
}

/// Set by `back` when it held back for that reason.
pub(super) fn asked_id() -> egui::Id {
    egui::Id::unique("admin_back_asked")
}

/// The "back" button of a detail view; true (and the row is closed) when it was clicked.
/// While something typed would be lost, the click is only noted (`back_asked`): the console asks first.
pub(super) fn back<Q, R, D>(ui: &mut egui::Ui, st: &mut Pager<Q, R, D>, what: &str) -> bool {
    ui.set_max_width(ui.available_width().min(FORM_W));
    let mut clicked = ui.button(format!("‹ Back to {what}")).clicked();
    if clicked && ui.data(|d| d.get_temp::<bool>(draft_id())).unwrap_or(false) {
        ui.data_mut(|d| d.insert_temp(asked_id(), true));
        clicked = false;
    }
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
    if crate::api::status(e) == Some(403) { "no permission".into() } else { cl(&json!(e), 60) }
}

/// The server's refusal in words an administrator can act on (`forbidden`: what a 403 means on this page).
pub(super) fn friendly(e: &str, forbidden: &str) -> String {
    if crate::api::status(e) == Some(403) {
        forbidden.into()
    } else if crate::api::status(e) == Some(401) {
        "Your session has ended. Sign in again.".into()
    } else {
        e.to_string()
    }
}

/// The error of a write request: without a refusal (a lost connection, a 502 to 504) the server may have made the change anyway.
pub(super) fn uncertain(e: String) -> String {
    if crate::scheduled::refused(&e) || crate::api::status(&e) == Some(501) { e } else { format!("The change may have been made ({e}). Check what is shown now before trying again.") }
}

/// A team's or channel's title: its display name, or the web name when it has none.
pub(super) fn title<'a>(display_name: &'a str, name: &'a str) -> &'a str {
    if display_name.is_empty() { name } else { display_name }
}

pub(super) fn when(ms: i64, twelve: bool) -> String {
    match crate::when(ms) {
        Some(t) if ms > 0 => settings::format_date_time(&t, twelve, true),
        _ => "-".into(),
    }
}

/// "2026-12-17", for a narrow column.
pub(super) fn day(ms: i64) -> String {
    match crate::when(ms) {
        Some(t) if ms > 0 => t.strftime("%Y-%m-%d").to_string(),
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

/// What a table keeps between frames: the row to move the focus to, the row last opened (to return to it) and when it was last drawn.
#[derive(Clone, Default)]
struct TableMem {
    want: Option<usize>,
    opened: Option<(usize, egui::Id)>, // a hash of its label: names are not kept
    /// The row with the focus: it is drawn even out of view, or egui would drop the focus.
    focus: Option<usize>,
    frame: u64,
    open_h: f32,
}

/// A row shown in full under itself, and how to draw it.
pub(super) type Open<'a> = Option<(usize, &'a dyn Fn(&mut egui::Ui))>;

/// The row that Up, Down, Home or End asks for on row `n`, which has the focus.
fn row_keys(ui: &egui::Ui, id: egui::Id, n: usize, last: usize) -> Option<usize> {
    ui.memory_mut(|m| m.set_focus_lock_filter(id, egui::EventFilter { vertical_arrows: true, ..Default::default() }));
    let to = [(egui::Key::ArrowDown, (n + 1).min(last)), (egui::Key::ArrowUp, n.saturating_sub(1)), (egui::Key::Home, 0), (egui::Key::End, last)];
    to.into_iter().find(|(k, _)| ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, *k))).map(|(_, to)| to)
}

/// A table of clickable rows in the page's own scroll area (only the rows in view are built), its header staying at the top of the view;
/// returns the index of the row clicked. Up, Down, Home and End move between rows. `open` is a row shown in full, and how to draw it.
pub(super) fn table<T>(ui: &mut egui::Ui, salt: &str, cols: &[Col], rows: &[T], line: impl Fn(&T) -> Line, open: Open) -> Option<usize> {
    table_of(ui, salt, cols, rows, line, open, true)
}

/// The same for rows that do nothing on a click: their text can be selected instead (in `table` it would take the row's click).
pub(super) fn read_table<T>(ui: &mut egui::Ui, salt: &str, cols: &[Col], rows: &[T], line: impl Fn(&T) -> Line) {
    table_of(ui, salt, cols, rows, line, None, false);
}

fn table_of<T>(ui: &mut egui::Ui, salt: &str, cols: &[Col], rows: &[T], line: impl Fn(&T) -> Line, open: Open, clicks: bool) -> Option<usize> {
    let id = ui.scope_id().with(salt);
    let w = ui.available_width();
    let widths = widths(cols, w);
    let cell = |ui: &mut egui::Ui, x: f32, i: usize, rect: egui::Rect, text: egui::WidgetText| {
        let r = egui::Rect::from_min_size(egui::pos2(rect.min.x + x, rect.min.y), egui::vec2((widths[i] - 8.0).max(0.0), rect.height()));
        ui.scope_builder(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| ui.add(egui::Label::new(text).truncate().selectable(!clicks))).inner
    };
    let xs: Vec<f32> = widths.iter().scan(0.0, |a, w| { let x = *a; *a += w; Some(x) }).collect();
    let mut mem: TableMem = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let frame = ui.ctx().cumulative_frame_nr();
    // back from an opened row: the focus returns to it
    if frame > mem.frame + 1
        && ui.memory(|m| m.focused()).is_none()
        && let Some((n, label)) = mem.opened.take()
        && rows.get(n).is_some_and(|r| egui::Id::NULL.with(&line(r).label) == label)
    {
        mem.want = Some(n);
    }
    mem.frame = frame;
    mem.want = mem.want.filter(|n| *n < rows.len()); // the list may have shrunk
    let clip = ui.clip_rect();
    let mut picked = None;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let (head, _) = ui.allocate_exact_size(egui::vec2(w, ROW_H), egui::Sense::hover());
        let body = ui.cursor().top();
        if let Some(n) = mem.want {
            let below = open.is_some_and(|(at, _)| at < n);
            let y = body + n as f32 * ROW_H + if below { mem.open_h } else { 0.0 };
            // with room for the header above and a bar below
            ui.scroll_to_rect(egui::Rect::from_min_max(egui::pos2(head.left(), y - ROW_H), egui::pos2(head.right(), y + ROW_H + BAR_H)), None);
            ui.ctx().request_repaint();
        }
        let mut block = |ui: &mut egui::Ui, from: usize, to: usize, mem: &mut TableMem| {
            let top = ui.cursor().top();
            let count = to - from;
            let first = (((clip.top() - top) / ROW_H).floor().max(0.0) as usize).min(count);
            let last = (((clip.bottom() - top) / ROW_H).ceil().max(0.0) as usize).clamp(first, count);
            let mut drawn: Vec<usize> = (from + first..from + last).chain([mem.want, mem.focus].into_iter().flatten().filter(|n| (from..to).contains(n))).collect();
            drawn.sort_unstable();
            drawn.dedup();
            let mut next = from;
            for n in drawn {
                ui.add_space((n - next) as f32 * ROW_H);
                next = n + 1;
                let l = line(&rows[n]);
                let (rect, _) = ui.allocate_exact_size(egui::vec2(w, ROW_H), egui::Sense::hover());
                let r = ui.interact(rect, id.with(("row", n)), egui::Sense::click()); // its own id: the focus stays on it while scrolling
                // what a narrow window leaves out of the row is still told
                let missing: String = cols.iter().enumerate().filter(|(i, _)| widths[*i] == 0.0).filter_map(|(i, c)| l.cells.get(i).map(|v| format!("\n{}: {v}", c.head))).collect();
                let label = format!("{}{}", l.label, missing.replace('\n', ", "));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label.clone()));
                ui.ctx().accesskit_node_builder(r.id, |b| {
                    b.set_position_in_set(n + 1);
                    b.set_size_of_set(rows.len());
                });
                if mem.want == Some(n) {
                    r.request_focus();
                    mem.want = None;
                    // one more frame, so that the arrow keys are the row's before the next press (egui moves the focus itself until then)
                    ui.ctx().request_repaint();
                }
                if r.has_focus() {
                    mem.focus = Some(n);
                    let to = row_keys(ui, r.id, n, rows.len() - 1);
                    if to.is_some() {
                        mem.want = to;
                        ui.ctx().request_repaint();
                    }
                }
                if r.hovered() || r.has_focus() {
                    ui.painter().rect_filled(rect, 3.0, pal().raised);
                }
                if r.has_focus() {
                    ui.painter().rect_stroke(rect.shrink(1.0), 3.0, egui::Stroke::new(2.0, pal().accent), egui::StrokeKind::Inside);
                }
                for (i, c) in l.cells.into_iter().enumerate() {
                    if widths[i] > 0.0 {
                        let said = crate::a11y::tree_on(ui.ctx()).then(|| format!("{}: {}", cols[i].head, crate::text::flat(&c, 200))); // (a cell on its own says its column)
                        let r = cell(ui, xs[i], i, rect, if l.dim { RichText::new(c).color(pal().muted).into() } else { c.into() });
                        if let Some(said) = said {
                            ui.ctx().accesskit_node_builder(r.id, |n| n.set_value(said));
                        }
                    }
                }
                if r.on_hover_text(format!("{}{missing}", l.hover)).clicked() {
                    picked = Some(n);
                    mem.opened = Some((n, egui::Id::NULL.with(&l.label)));
                }
            }
            ui.add_space((to - next) as f32 * ROW_H);
        };
        match open.filter(|o| o.0 < rows.len()) {
            Some((at, draw)) => {
                block(ui, 0, at + 1, &mut mem);
                mem.open_h = ui.scope(draw).response.rect.height();
                block(ui, at + 1, rows.len(), &mut mem);
            }
            None => block(ui, 0, rows.len(), &mut mem),
        }
        // the header last, over the rows scrolled under it
        let y = clip.top().clamp(head.top(), (ui.cursor().top() - ROW_H).max(head.top()));
        let at = egui::Rect::from_min_size(egui::pos2(head.left(), y), head.size());
        if y > head.top() {
            ui.painter().rect_filled(at, 0.0, pal().ground);
            ui.interact(at, id.with("head"), egui::Sense::CLICK); // not a Tab stop
        }
        for (i, c) in cols.iter().enumerate() {
            if widths[i] > 0.0 {
                cell(ui, xs[i], i, at, RichText::new(c.head).strong().into());
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(id, mem));
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Paged for (String, u32) {
        fn parts(&mut self) -> (&mut String, &mut u32) {
            (&mut self.0, &mut self.1)
        }
    }

    impl Item for &'static str {
        fn id(&self) -> &str {
            self
        }
    }

    /// The rules for a late answer that Users, Teams and Channels share.
    #[test]
    fn only_the_answer_to_the_last_question_counts() {
        let mut s = Pager::<(String, u32), &str, u32>::default();
        let (first, _) = s.ask_list();
        let (second, _) = s.ask_list();
        s.listed(first, vec!["old1"], true, true);
        s.failed(first, "boom".into());
        assert!(s.rows.is_empty() && s.loading && s.err.is_none() && !s.note);
        s.listed(second, vec!["new1"], true, false);
        assert_eq!((s.rows.as_slice(), s.loading, s.more), (["new1"].as_slice(), false, true));
        // the same for the open row
        let (d1, _) = s.ask_detail("new1");
        let (d2, _) = s.ask_detail("new1");
        s.found(d1, "new1", Ok(3));
        s.failed(d1, "boom".into());
        s.found(d2, "other", Ok(3));
        assert!(s.detail.is_none(), "not the older answer, nor one about another row");
        s.found(d2, "new1", Ok(3));
        assert_eq!(s.detail, Some(Ok(3)));
        let (d3, _) = s.ask_detail("new1");
        s.open = None; // Back
        s.failed(d3, "boom".into());
        s.found(d3, "new1", Ok(3));
        assert!(s.detail.is_none());
        // the console closed, and opened again
        let (old, _) = s.ask_list();
        s.reset();
        s.listed(old, vec!["late"], false, false);
        assert!(s.rows.is_empty(), "nothing was asked since");
        let (new, _) = s.ask_list();
        assert_ne!(old, new);
        s.listed(old, vec!["late"], false, false);
        assert!(s.rows.is_empty() && s.loading);
        s.listed(new, vec!["new1"], false, false);
        assert_eq!(s.rows, ["new1"]);
    }

    #[test]
    fn columns_are_left_out_by_priority_and_fill_the_width() {
        let cols = [col("a", 100.0, 1.0, 0), col("b", 100.0, 1.0, 2), col("c", 100.0, 0.0, 1)];
        assert_eq!(widths(&cols, 400.0), [150.0, 150.0, 100.0]);
        assert_eq!(widths(&cols, 250.0), [150.0, 0.0, 100.0]);
        assert_eq!(widths(&cols, 150.0), [150.0, 0.0, 0.0]);
        assert_eq!(widths(&cols, 50.0), [50.0, 0.0, 0.0]);
    }

    #[test]
    fn the_text_of_a_row_opens_it_or_can_be_copied() {
        for clicks in [true, false] {
            let ctx = egui::Context::default();
            crate::theme(&ctx);
            let mut picked = None;
            // (the first row, below the header)
            let text = crate::kit::tests::copied(&ctx, egui::pos2(20.0, 8.0 + 1.5 * ROW_H), |ui| {
                let line = |r: &&str| Line { cells: vec![r.to_string()], dim: false, hover: String::new(), label: r.to_string() };
                picked = picked.or(table_of(ui, "t", &[col("Name", 100.0, 1.0, 0)], &["alexander"], line, None, clicks));
            });
            assert_eq!((picked.is_some(), text.as_deref()), (clicks, (!clicks).then_some("alexander")));
        }
    }

    #[test]
    fn the_keyboard_moves_between_rows_past_the_ones_in_view() {
        let ctx = egui::Context::default();
        let rows: Vec<usize> = (0..100).collect();
        let cols = [col("n", 50.0, 1.0, 0)];
        let table_id = std::cell::Cell::new(egui::Id::NULL);
        let frame = |key: Option<egui::Key>| {
            let events = key.map(|key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }).into_iter().collect();
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))), events, focused: true, ..Default::default() };
            let mut focused = None;
            let mut out = ctx.run_ui(input, |ui| {
                egui::ScrollArea::vertical().animated(false).show(ui, |ui| {
                    let id = ui.scope_id().with("t");
                    table_id.set(id);
                    table(ui, "t", &cols, &rows, |n| Line { cells: vec![n.to_string()], dim: false, hover: n.to_string(), label: n.to_string() }, None);
                    focused = ui.memory(|m| m.focused()).and_then(|f| (0..100).find(|n| f == id.with(("row", *n))));
                });
            });
            out.textures_delta.clear();
            focused
        };
        frame(None);
        // focus the first row, then walk down past the bottom of the view and jump to the end
        ctx.data_mut(|d| d.get_temp_mut_or_default::<TableMem>(table_id.get()).want = Some(0));
        let settle = || {
            let mut at = None;
            for _ in 0..3 {
                at = frame(None);
            }
            at
        };
        assert_eq!(settle(), Some(0));
        for _ in 0..20 {
            frame(Some(egui::Key::ArrowDown));
            frame(None);
            frame(None);
        }
        assert_eq!(settle(), Some(20));
        frame(Some(egui::Key::End));
        assert_eq!(settle(), Some(99));
        frame(Some(egui::Key::Home));
        assert_eq!(settle(), Some(0));
    }
}
