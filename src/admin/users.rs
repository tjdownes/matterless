// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Users page of the Admin console (spec 060, FR-010, FR-011): a read-only list with search, role and status filters and paging, and a
//! read-only detail view. Nothing here changes anything on the server.
//! Server data is hostile: every field is cleaned and capped, ids are checked, one page of rows is kept (the page you leave is dropped), and an
//! answer to an old query is ignored. Emails and names are shown because the page is for them, and never logged.
use super::perms;
use crate::api::{Client, safe_id};
use crate::post_view::clean_to;
use crate::settings::{self, pal};
use chrono::{Local, TimeZone};
use eframe::egui::{self, RichText};
use serde_json::{Value, json};

/// Rows per page (the server allows 200 per page; a smaller page keeps the table light), and the most a search returns (the server's default).
pub const PER_PAGE: usize = 50;
const SEARCH_MAX: usize = 100;
const TEAMS_MAX: usize = 50;
const TERM_MAX: usize = 100;
const ROW_H: f32 = 26.0;
const TABLE_H: f32 = 340.0;
/// Server roles that can be filtered on: (the `role` parameter, the label).
const ROLES: [(&str, &str); 6] = [("", "Any role"), ("system_admin", "System admin"), ("system_manager", "System manager"), ("system_user_manager", "User manager"), ("system_read_only_admin", "Read-only admin"), ("system_guest", "Guest")];

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Status {
    #[default]
    All,
    Active,
    Deactivated,
}

#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct Query {
    pub term: String,
    pub role: &'static str,
    pub status: Status,
    pub page: u32,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Row {
    pub id: String,
    pub username: String,
    pub name: String,
    pub email: String,
    pub role: String,
    /// Milliseconds since 1970, 0 when the server does not say.
    pub active_at: i64,
    pub off: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Detail {
    pub row: Row,
    pub nickname: String,
    pub position: String,
    pub roles: Vec<String>,
    pub sign_in: String,
    pub verified: Option<bool>,
    pub mfa: Option<bool>,
    pub created: i64,
    pub deactivated: i64,
    pub password_at: i64,
    /// `Err`: why the server's team list could not be read (short, cleaned).
    pub teams: Result<Vec<String>, String>,
}

pub enum Req {
    List(Query),
    Detail(String),
}

pub enum Ans {
    /// `cut`: a search returned as many matches as it may, so the list can be incomplete.
    List { rows: Vec<Row>, more: bool, cut: bool },
    Detail(Box<Detail>),
}

/// One cleaned, capped line of server text.
pub(super) fn cl(v: &Value, max: usize) -> String {
    clean_to(&v.as_str().unwrap_or("").replace(['\n', '\r', '\t'], " "), max) // a line break must not glue two words
}

pub(super) fn ms(v: &Value) -> i64 {
    v.as_i64().filter(|n| *n > 0).unwrap_or(0)
}

/// "Admin", "Guest"... for the roles string of a user; plain members are "Member". Unknown roles show their (cleaned) name.
fn role_label(roles: &[String]) -> String {
    let named: Vec<String> = roles
        .iter()
        .filter(|r| *r != "system_user")
        .map(|r| ROLES.iter().find(|(k, _)| k == r).map_or_else(|| clean_to(r, 30), |(_, l)| l.to_string()))
        .collect();
    if named.is_empty() { "Member".into() } else { named.join(", ") }
}

pub fn row(v: &Value) -> Option<Row> {
    let id = safe_id(v["id"].as_str()?).ok()?.to_string();
    let name = [cl(&v["first_name"], 40), cl(&v["last_name"], 40)].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" ");
    let roles = perms::role_names(v["roles"].as_str().unwrap_or(""));
    Some(Row { id, username: cl(&v["username"], 64), name, email: cl(&v["email"], 100), role: role_label(&roles), active_at: ms(&v["last_activity_at"]), off: ms(&v["delete_at"]) > 0 })
}

fn detail(v: &Value, teams: Result<&Value, String>) -> Option<Detail> {
    let teams = teams.map(|t| t.as_array().into_iter().flatten().take(TEAMS_MAX).map(|t| cl(&t["display_name"], 60)).filter(|n| !n.is_empty()).collect());
    let sign_in = match v["auth_service"].as_str().unwrap_or("") {
        "" => "Email and password".to_string(),
        other => clean_to(other, 20),
    };
    Some(Detail {
        row: row(v)?,
        nickname: cl(&v["nickname"], 64),
        position: cl(&v["position"], 64),
        roles: perms::role_names(v["roles"].as_str().unwrap_or("")),
        sign_in,
        verified: v["email_verified"].as_bool(),
        mfa: v["mfa_active"].as_bool(),
        created: ms(&v["create_at"]),
        deactivated: ms(&v["delete_at"]),
        password_at: ms(&v["last_password_update"]),
        teams,
    })
}

/// The GET path of a list page (no term): the server's own filters.
pub fn list_path(q: &Query) -> String {
    let mut p = format!("/users?page={}&per_page={PER_PAGE}", q.page);
    if !q.role.is_empty() && ROLES.iter().any(|(k, _)| *k == q.role) {
        p += &format!("&role={}", q.role);
    }
    match q.status {
        Status::All => {}
        Status::Active => p += "&active=true",
        Status::Deactivated => p += "&inactive=true",
    }
    p
}

/// The body of a search (the server's term search takes no page: the first `SEARCH_MAX` matches).
pub fn search_body(q: &Query) -> Value {
    let mut b = json!({"term": q.term, "allow_inactive": q.status != Status::Active, "limit": SEARCH_MAX});
    if !q.role.is_empty() {
        b["role"] = json!(q.role);
    }
    b
}

fn rows_of(v: &Value, q: &Query, cap: usize) -> Vec<Row> {
    let mut rows: Vec<Row> = v.as_array().into_iter().flatten().filter_map(row).filter(|r| q.status != Status::Deactivated || r.off).take(cap).collect();
    rows.shrink_to_fit();
    rows
}

/// Runs on a worker thread.
pub fn fetch(c: &Client, req: Req) -> Result<Ans, String> {
    let err = |e: Box<dyn std::error::Error>| friendly(&e.to_string(), FORBIDDEN);
    match req {
        Req::List(q) if q.term.is_empty() => {
            let v = c.get_value(&list_path(&q)).map_err(err)?;
            let more = v.as_array().is_some_and(|a| a.len() >= PER_PAGE);
            Ok(Ans::List { rows: rows_of(&v, &q, PER_PAGE), more, cut: false })
        }
        Req::List(q) => {
            let v = c.post_value("/users/search", search_body(&q)).map_err(err)?;
            let cut = v.as_array().is_some_and(|a| a.len() >= SEARCH_MAX);
            Ok(Ans::List { rows: rows_of(&v, &q, SEARCH_MAX), more: false, cut })
        }
        Req::Detail(id) => {
            let id = safe_id(&id).map_err(|e| e.to_string())?;
            let v = c.get_value(&format!("/users/{id}")).map_err(err)?;
            let teams = c.get_value(&format!("/users/{id}/teams")).map_err(|e| teams_reason(&e.to_string())); // best effort
            detail(&v, teams.as_ref().map_err(Clone::clone)).map(|d| Ans::Detail(Box::new(d))).ok_or_else(|| "the server sent a user without a valid id".to_string())
        }
    }
}

/// Why the team list is missing, in a few words.
fn teams_reason(e: &str) -> String {
    if e.starts_with("403") { "no permission".into() } else { clean_to(e, 60) }
}

const FORBIDDEN: &str = "You do not have permission to see users. Ask a system administrator for the Users read permission.";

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

#[derive(Default)]
pub struct UsersState {
    /// Counts requests; only the answer with the newest list number (or detail number) is used.
    seq: u64,
    list_seq: u64,
    detail_seq: u64,
    started: bool,
    q: Query,
    term_edit: String,
    rows: Vec<Row>,
    more: bool,
    cut: bool,
    loading: bool,
    err: Option<String>,
    open: Option<Row>,
    detail: Option<Detail>,
    detail_err: Option<String>,
}

impl UsersState {
    /// Forgets everything (the console closed) but not the count: an answer still on its way carries an older number and is ignored.
    pub fn reset(&mut self) {
        let n = self.seq + 1;
        *self = UsersState { seq: n, list_seq: n, detail_seq: n, ..Default::default() };
    }

    fn ask_list(&mut self) -> (u64, Req) {
        self.started = true;
        self.seq += 1;
        self.list_seq = self.seq;
        self.loading = true;
        self.err = None;
        (self.more, self.cut) = (false, false);
        self.rows.clear(); // the old page is dropped, not shown under the new query
        (self.seq, Req::List(self.q.clone()))
    }

    fn ask_detail(&mut self, row: Row) -> (u64, Req) {
        self.seq += 1;
        self.detail_seq = self.seq;
        self.detail = None;
        self.detail_err = None;
        let id = row.id.clone();
        self.open = Some(row);
        (self.seq, Req::Detail(id))
    }

    /// An answer from the worker.
    pub fn apply(&mut self, seq: u64, r: Result<Ans, String>) {
        match r {
            Ok(Ans::List { rows, more, cut }) if seq == self.list_seq => (self.rows, self.more, self.cut, self.loading) = (rows, more, cut, false),
            Ok(Ans::Detail(d)) if seq == self.detail_seq && self.open.as_ref().is_some_and(|o| o.id == d.row.id) => self.detail = Some(*d),
            Err(e) if seq == self.list_seq => (self.err, self.loading) = (Some(e), false),
            Err(e) if seq == self.detail_seq => self.detail_err = Some(e),
            _ => {} // an older query
        }
    }

    /// Fixture rows for the screenshot harness (demo mode sends no requests).
    pub fn demo(&mut self) {
        let people = [("tj", "TJ Downes", "system_user system_admin", 0), ("ivy", "Ivy Chen", "system_user", 0), ("bob", "Bob Marsh", "system_user", 0), ("jo", "Jo Silva", "system_guest", 0), ("kim", "Kim Ode", "system_user", 1_797_000_000_000i64)];
        self.rows = people
            .iter()
            .enumerate()
            .filter_map(|(i, (u, n, r, off))| row(&json!({"id": format!("u{i}"), "username": u, "first_name": n.split(' ').next(), "last_name": n.split(' ').nth(1), "email": format!("{u}@example.com"), "roles": r, "delete_at": off, "last_activity_at": 1_797_580_000_000i64 - i as i64 * 86_400_000})))
            .collect();
        self.started = true;
    }
}

pub(super) fn when(ms: i64, twelve: bool) -> String {
    match Local.timestamp_millis_opt(ms).single() {
        Some(t) if ms > 0 => settings::format_date_time(&t, twelve, true),
        _ => "-".into(),
    }
}

/// "2026-12-17", for the list's narrow column.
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

/// The page. Returns the request to send, if one is due.
pub fn view(ui: &mut egui::Ui, st: &mut UsersState, twelve: bool) -> Option<(u64, Req)> {
    ui.heading("Users");
    ui.label(RichText::new("Read-only: users are listed and shown here, not changed.").color(pal().muted));
    ui.add_space(6.0);
    if st.open.is_some() {
        return detail_view(ui, st, twelve);
    }
    let mut ask = !st.started;
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut st.term_edit).hint_text("Search name, username or email").char_limit(TERM_MAX).desired_width(220.0));
        if (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.button("Search").clicked() {
            st.q.term = st.term_edit.trim().to_string();
            (st.q.page, ask) = (0, true);
        }
        let label = ROLES.iter().find(|(k, _)| *k == st.q.role).map_or("Any role", |(_, l)| l);
        egui::ComboBox::from_id_salt("admin_users_role").selected_text(label).show_ui(ui, |ui| {
            for (k, l) in ROLES {
                if ui.selectable_value(&mut st.q.role, k, l).clicked() {
                    (st.q.page, ask) = (0, true);
                }
            }
        });
        let status = |s| match s {
            Status::All => "Any status",
            Status::Active => "Active",
            Status::Deactivated => "Deactivated",
        };
        egui::ComboBox::from_id_salt("admin_users_status").selected_text(status(st.q.status)).show_ui(ui, |ui| {
            for s in [Status::All, Status::Active, Status::Deactivated] {
                if ui.selectable_value(&mut st.q.status, s, status(s)).clicked() {
                    (st.q.page, ask) = (0, true);
                }
            }
        });
    });
    let mut out = ask.then(|| st.ask_list());
    ui.add_space(4.0);
    if let Some(e) = st.err.clone() {
        ui.colored_label(pal().danger, e);
        if ui.button("Try again").clicked() {
            out = Some(st.ask_list());
        }
    } else if st.loading {
        ui.label(RichText::new("Loading…").color(pal().muted));
    } else if st.rows.is_empty() {
        ui.label(RichText::new(if st.q.page > 0 { "No more users." } else { "No users match." }).color(pal().muted));
    } else if !st.q.term.is_empty() {
        ui.label(RichText::new(search_note(st.rows.len(), st.cut, st.q.status)).color(pal().muted));
    } else {
        let from = st.q.page as usize * PER_PAGE;
        ui.label(RichText::new(format!("Showing {} to {}", from + 1, from + st.rows.len())).color(pal().muted));
    }
    ui.add_space(4.0);
    if !st.rows.is_empty()
        && let Some(row) = users_table(ui, st)
    {
        out = Some(st.ask_detail(row));
    }
    if st.q.term.is_empty() && (st.q.page > 0 || st.more) {
        ui.horizontal(|ui| {
            if ui.add_enabled(st.q.page > 0 && !st.loading, egui::Button::new("‹ Previous")).clicked() {
                st.q.page -= 1;
                out = Some(st.ask_list());
            }
            ui.label(format!("Page {}", st.q.page + 1));
            if ui.add_enabled(st.more && !st.loading, egui::Button::new("Next ›")).clicked() {
                st.q.page += 1;
                out = Some(st.ask_list());
            }
        });
    }
    out
}

/// The line over search results: says so when the server's cap may have hidden matches (a Deactivated filter is applied after the cap).
fn search_note(shown: usize, cut: bool, status: Status) -> String {
    match (cut, status) {
        (false, _) => format!("{shown} found"),
        (true, Status::Deactivated) => format!("{shown} deactivated, filtered from the first {SEARCH_MAX} matches; others may be missing, narrow the search"),
        (true, _) => format!("{shown} shown, the first {SEARCH_MAX} matches; narrow the search to see others"),
    }
}

/// Column widths as shares of the table: user, email, role, last activity, status.
const COLS: [f32; 5] = [0.24, 0.29, 0.15, 0.16, 0.16];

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

fn users_table(ui: &mut egui::Ui, st: &UsersState) -> Option<Row> {
    let line = |row: &Row| {
        let who = if row.name.is_empty() { row.username.clone() } else { format!("{} (@{})", row.name, row.username) };
        let status = if row.off { "Deactivated" } else { "Active" };
        Line {
            cells: vec![if row.name.is_empty() { row.username.clone() } else { row.name.clone() }, dash(&row.email).into(), row.role.clone(), day(row.active_at), status.into()],
            dim: row.off,
            label: format!("{who}, {}, {}. Opens the user", row.role, status.to_lowercase()),
            hover: who,
        }
    };
    table(ui, "admin_users_rows", &["User", "Email", "Role", "Last activity", "Status"], &COLS, &st.rows, line).map(|i| st.rows[i].clone())
}

fn detail_view(ui: &mut egui::Ui, st: &mut UsersState, twelve: bool) -> Option<(u64, Req)> {
    if ui.button("‹ Back to users").clicked() {
        (st.open, st.detail, st.detail_err) = (None, None, None);
        return None;
    }
    ui.add_space(6.0);
    if let Some(e) = &st.detail_err {
        ui.colored_label(pal().danger, e);
        return None;
    }
    let Some(d) = &st.detail else {
        ui.label(RichText::new("Loading…").color(pal().muted));
        return None;
    };
    let r = &d.row;
    ui.label(RichText::new(if r.name.is_empty() { format!("@{}", r.username) } else { format!("{} (@{})", r.name, r.username) }).heading());
    if r.off {
        ui.colored_label(pal().danger, format!("Deactivated {}", when(d.deactivated, twelve)));
    }
    ui.add_space(6.0);
    let roles = if d.roles.is_empty() { "-".to_string() } else { d.roles.iter().map(|x| ROLES.iter().find(|(k, _)| k == x).map_or(x.as_str(), |(_, l)| l)).collect::<Vec<_>>().join(", ") };
    let teams = match &d.teams {
        Err(why) => format!("Not available ({why})"),
        Ok(t) if t.is_empty() => "None".to_string(),
        Ok(t) => t.join(", "),
    };
    let lines = [
        ("Email", dash(&r.email).to_string()),
        ("Email verified", yes_no(d.verified).into()),
        ("Nickname", dash(&d.nickname).to_string()),
        ("Position", dash(&d.position).to_string()),
        ("Roles", roles),
        ("Signs in with", d.sign_in.clone()),
        ("Multi-factor", yes_no(d.mfa).into()),
        ("Teams", teams),
        ("Created", when(d.created, twelve)),
        ("Last activity", when(r.active_at, twelve)),
        ("Password changed", when(d.password_at, twelve)),
    ];
    egui::Grid::new("admin_user_detail").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
        for (k, v) in lines {
            ui.label(RichText::new(k).color(pal().muted));
            ui.add(egui::Label::new(v).wrap());
            ui.end_row();
        }
    });
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(term: &str, role: &'static str, status: Status, page: u32) -> Query {
        Query { term: term.into(), role, status, page }
    }

    #[test]
    fn list_path_uses_the_servers_filters() {
        assert_eq!(list_path(&Query::default()), "/users?page=0&per_page=50");
        assert_eq!(list_path(&q("", "system_admin", Status::Active, 2)), "/users?page=2&per_page=50&role=system_admin&active=true");
        assert_eq!(list_path(&q("", "", Status::Deactivated, 0)), "/users?page=0&per_page=50&inactive=true");
        assert!(!list_path(&q("", "x&y=1", Status::All, 0)).contains("x&y"), "only known roles reach the URL");
    }

    #[test]
    fn search_body_keeps_inactive_unless_active_only() {
        let b = search_body(&q("al", "system_guest", Status::All, 0));
        assert_eq!((b["term"].as_str(), b["allow_inactive"].as_bool(), b["limit"].as_u64(), b["role"].as_str()), (Some("al"), Some(true), Some(100), Some("system_guest")));
        assert_eq!(search_body(&q("al", "", Status::Active, 0))["allow_inactive"], false);
        assert!(search_body(&q("al", "", Status::All, 0)).get("role").is_none());
    }

    #[test]
    fn rows_are_cleaned_capped_and_need_a_valid_id() {
        let v = json!({"id": "abc123", "username": "al\u{202e}ice", "first_name": "Al\nice", "last_name": "x".repeat(500), "email": "a@b.c", "roles": "system_user system_admin", "delete_at": 5, "last_activity_at": 99});
        let r = row(&v).unwrap();
        assert_eq!(r.username, "alice");
        assert!(r.name.chars().count() <= 82 && !r.name.contains('\n'));
        assert_eq!((r.role.as_str(), r.off, r.active_at), ("System admin", true, 99));
        assert!(row(&json!({"id": "../x", "username": "a"})).is_none());
        assert!(row(&json!({"username": "a"})).is_none());
        assert_eq!(row(&json!({"id": "a1", "roles": "system_user"})).unwrap().role, "Member");
    }

    #[test]
    fn deactivated_filter_applies_to_search_results_too() {
        let v = json!([{"id": "a1", "delete_at": 0}, {"id": "b2", "delete_at": 7}, 5]);
        assert_eq!(rows_of(&v, &q("x", "", Status::Deactivated, 0), 10).len(), 1);
        assert_eq!(rows_of(&v, &q("x", "", Status::All, 0), 10).len(), 2);
        assert_eq!(rows_of(&v, &q("x", "", Status::All, 0), 1).len(), 1, "capped");
    }

    #[test]
    fn detail_survives_a_refused_team_list() {
        let v = json!({"id": "a1", "username": "a", "auth_service": "gitlab", "mfa_active": true});
        let d = detail(&v, Err("no permission".into())).unwrap();
        assert_eq!((d.teams, d.sign_in.as_str(), d.mfa), (Err("no permission".to_string()), "gitlab", Some(true)));
        assert_eq!(teams_reason("403 Forbidden: x"), "no permission");
        let t = json!([{"display_name": "Ops"}, {"display_name": ""}]);
        assert_eq!(detail(&v, Ok(&t)).unwrap().teams, Ok(vec!["Ops".to_string()]));
    }

    #[test]
    fn a_capped_search_with_the_deactivated_filter_says_rows_may_be_missing() {
        // 99 active people and one deactivated one match: the cap is reached, the filter keeps one
        let all: Vec<Value> = (0..100).map(|i| json!({"id": format!("u{i}"), "delete_at": if i == 7 { 5 } else { 0 }})).collect();
        let kept = rows_of(&json!(all), &q("a", "", Status::Deactivated, 0), SEARCH_MAX);
        assert_eq!(kept.len(), 1);
        let note = search_note(kept.len(), true, Status::Deactivated);
        assert!(note.contains("first 100") && note.contains("missing"), "{note}");
        assert_eq!(search_note(3, false, Status::Deactivated), "3 found");
        assert!(search_note(100, true, Status::All).contains("narrow"));
    }

    #[test]
    fn closing_and_reopening_ignores_answers_to_the_old_page() {
        let mut s = UsersState::default();
        let (old, _) = s.ask_list();
        s.reset();
        let (new, _) = s.ask_list();
        assert_ne!(old, new);
        let rows = |id: &str| Ans::List { rows: vec![row(&json!({"id": id})).unwrap()], more: false, cut: false };
        s.apply(old, Ok(rows("old1")));
        assert!(s.rows.is_empty() && s.loading, "the slow answer from before the close changes nothing");
        s.apply(new, Ok(rows("new1")));
        assert_eq!(s.rows[0].id, "new1");
        // also when nothing was asked after the reset: an old answer matches no number
        let (late, _) = s.ask_list();
        s.reset();
        s.apply(late, Ok(rows("late")));
        assert!(s.rows.is_empty());
    }

    #[test]
    fn refusals_are_explained() {
        assert!(friendly("403 Forbidden: nope", FORBIDDEN).contains("permission"));
        assert!(friendly("401 Unauthorized: x", FORBIDDEN).contains("Sign in"));
        assert_eq!(friendly("502 Bad Gateway: x", FORBIDDEN), "502 Bad Gateway: x");
    }

    #[test]
    fn an_answer_to_an_old_query_is_ignored() {
        let mut s = UsersState::default();
        let (first, _) = s.ask_list();
        let (second, _) = s.ask_list();
        let rows = |id: &str| Ans::List { rows: vec![row(&json!({"id": id})).unwrap()], more: true, cut: false };
        s.apply(first, Ok(rows("old1")));
        assert!(s.rows.is_empty() && s.loading);
        s.apply(first, Err("boom".into()));
        assert!(s.err.is_none());
        s.apply(second, Ok(rows("new1")));
        assert_eq!((s.rows.len(), s.loading, s.more), (1, false, true));
        // a detail answer for a user that is no longer open is dropped as well
        let r = s.rows[0].clone();
        let (d1, _) = s.ask_detail(r.clone());
        let (d2, _) = s.ask_detail(r);
        let det = |id: &str| Ans::Detail(Box::new(detail(&json!({"id": id}), Err("x".into())).unwrap()));
        s.apply(d1, Ok(det("new1")));
        assert!(s.detail.is_none());
        s.apply(d2, Ok(det("new1")));
        assert!(s.detail.is_some());
    }

    #[test]
    fn the_page_draws_in_every_state() {
        let ctx = egui::Context::default();
        let mut s = UsersState::default();
        let run = |s: &mut UsersState| {
            let mut asked = None;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| asked = view(ui, s, false).map(|(n, _)| n));
            out.textures_delta.clear();
            asked
        };
        let n = run(&mut s).expect("the first frame asks for the list");
        assert!(run(&mut s).is_none(), "and only once");
        s.apply(n, Ok(Ans::List { rows: (0..500).map(|i| row(&json!({"id": format!("u{i}"), "username": "x"})).unwrap()).collect(), more: false, cut: false }));
        assert!(run(&mut s).is_none());
        s.apply(s.list_seq, Err("403 Forbidden: x".into()));
        assert!(run(&mut s).is_none());
    }
}
