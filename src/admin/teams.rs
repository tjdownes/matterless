// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Teams page of the Admin console (spec 060, FR-012): a read-only list with search and paging, and a read-only detail view.
//! Nothing here changes anything on the server. Server data is hostile: every field is cleaned and capped, ids are checked, one page of rows is
//! kept, and an answer to an old query is ignored. The team's invite id is a secret-ish value: it is never read into the state, so it can
//! neither be shown nor logged.
//! shortcut: no archived filter (the server's list has none: archived teams come with the rest and are marked), no member list (Manage members
//! in the team menu has one); both come with the write beads.
const FORBIDDEN: &str = "The server shows only the teams you may list, and you may list none. Ask a system administrator for permission to list teams.";
use super::users::{Line, cl, dash, day, friendly, ms, table, when, yes_no};
use crate::api::{Client, safe_id};
use crate::settings::pal;
use eframe::egui::{self, RichText};
use serde_json::{Value, json};

/// Rows per page (a smaller page than the server's 200 keeps the table light).
pub const PER_PAGE: usize = 50;
const TERM_MAX: usize = 100;
/// Column widths as shares of the table: name, web name, access, status, description.
const COLS: [f32; 5] = [0.24, 0.18, 0.12, 0.12, 0.34];

#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct Query {
    pub term: String,
    pub page: u32,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Row {
    pub id: String,
    pub display_name: String,
    pub name: String,
    /// "Open", "Invite only", or "-" when the server says nothing known.
    pub access: &'static str,
    pub description: String,
    pub archived: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Detail {
    pub row: Row,
    /// "Anyone can join" (`allow_open_invite`).
    pub joinable: Option<bool>,
    pub domains: String,
    pub created: i64,
    pub archived_at: i64,
    /// (all members, active members), or why the count could not be read (short, cleaned).
    pub members: Result<(i64, i64), String>,
}

pub enum Req {
    List(Query),
    Detail(String),
}

pub enum Ans {
    /// `unpaged`: the server would not page the search for this account's permissions, so these are its first matches only.
    List { rows: Vec<Row>, more: bool, unpaged: bool },
    Detail(Box<Detail>),
}

pub fn row(v: &Value) -> Option<Row> {
    let id = safe_id(v["id"].as_str()?).ok()?.to_string();
    let access = match v["type"].as_str() {
        Some("O") => "Open",
        Some("I") => "Invite only",
        _ => "-",
    };
    Some(Row { id, display_name: cl(&v["display_name"], 64), name: cl(&v["name"], 64), access, description: cl(&v["description"], 255), archived: ms(&v["delete_at"]) > 0 })
}

fn detail(v: &Value, stats: Result<&Value, String>) -> Option<Detail> {
    let members = stats.and_then(|s| Ok((s["total_member_count"].as_i64().ok_or("unexpected answer")?, s["active_member_count"].as_i64().unwrap_or(0))));
    let domains = cl(&v["allowed_domains"], 300);
    Some(Detail { row: row(v)?, joinable: v["allow_open_invite"].as_bool(), domains, created: ms(&v["create_at"]), archived_at: ms(&v["delete_at"]), members })
}

/// The GET path of a list page; `include_total_count` makes the answer `{teams, total_count}`.
pub fn list_path(page: u32) -> String {
    format!("/teams?page={page}&per_page={PER_PAGE}&include_total_count=true")
}

/// The body of a search: the server pages a search when both `page` and `per_page` are sent (and then answers `{teams, total_count}`).
pub fn search_body(q: &Query) -> Value {
    json!({"term": q.term, "page": q.page, "per_page": PER_PAGE})
}

/// Rows and "is there a next page" from either answer shape: `{teams, total_count}` or a bare array (a full page then means maybe more).
fn rows_of(v: &Value, page: u32) -> (Vec<Row>, bool) {
    let list = if v.is_array() { v } else { &v["teams"] };
    let rows: Vec<Row> = list.as_array().into_iter().flatten().filter_map(row).take(PER_PAGE).collect();
    let more = match v["total_count"].as_u64() {
        Some(total) => (page as u64 + 1) * (PER_PAGE as u64) < total,
        None => list.as_array().is_some_and(|a| a.len() >= PER_PAGE),
    };
    (rows, more)
}

/// The list answer; an unpaged search never has a next page.
fn list_ans(v: &Value, page: u32, unpaged: bool) -> Ans {
    let (rows, more) = rows_of(v, page);
    Ans::List { rows, more: more && !unpaged, unpaged }
}

/// The server answers 501 to a paged search from an account that may list only public or only private teams.
fn is_unpaged_refusal(e: &str) -> bool {
    e.starts_with("501")
}

/// Why the member count is missing, in a few words.
fn stats_reason(e: &str) -> String {
    if e.starts_with("403") { "no permission".into() } else { cl(&json!(e), 60) }
}

/// Runs on a worker thread.
pub fn fetch(c: &Client, req: Req) -> Result<Ans, String> {
    let err = |e: Box<dyn std::error::Error>| friendly(&e.to_string(), FORBIDDEN);
    match req {
        Req::List(q) => {
            if q.term.is_empty() {
                return Ok(list_ans(&c.get_value(&list_path(q.page)).map_err(err)?, q.page, false));
            }
            match c.post_value("/teams/search", search_body(&q)) {
                Err(e) if is_unpaged_refusal(&e.to_string()) => Ok(list_ans(&c.post_value("/teams/search", json!({"term": q.term})).map_err(err)?, 0, true)),
                r => Ok(list_ans(&r.map_err(err)?, q.page, false)),
            }
        }
        Req::Detail(id) => {
            let id = safe_id(&id).map_err(|e| e.to_string())?;
            let v = c.get_value(&format!("/teams/{id}")).map_err(err)?;
            let stats = c.get_value(&format!("/teams/{id}/stats")).map_err(|e| stats_reason(&e.to_string())); // best effort
            detail(&v, stats.as_ref().map_err(Clone::clone)).map(|d| Ans::Detail(Box::new(d))).ok_or_else(|| "the server sent a team without a valid id".to_string())
        }
    }
}

#[derive(Default)]
pub struct TeamsState {
    /// Counts requests; only the answer with the newest list number (or detail number) is used.
    seq: u64,
    list_seq: u64,
    detail_seq: u64,
    started: bool,
    q: Query,
    term_edit: String,
    rows: Vec<Row>,
    more: bool,
    unpaged: bool,
    loading: bool,
    err: Option<String>,
    open: Option<Row>,
    detail: Option<Detail>,
    detail_err: Option<String>,
}

impl TeamsState {
    /// Forgets everything (the console closed) but not the count: an answer still on its way carries an older number and is ignored.
    pub fn reset(&mut self) {
        let n = self.seq + 1;
        *self = TeamsState { seq: n, list_seq: n, detail_seq: n, ..Default::default() };
    }

    fn ask_list(&mut self) -> (u64, Req) {
        self.started = true;
        self.seq += 1;
        self.list_seq = self.seq;
        self.loading = true;
        self.err = None;
        (self.more, self.unpaged) = (false, false);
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
            Ok(Ans::List { rows, more, unpaged }) if seq == self.list_seq => (self.rows, self.more, self.unpaged, self.loading) = (rows, more, unpaged, false),
            Ok(Ans::Detail(d)) if seq == self.detail_seq && self.open.as_ref().is_some_and(|o| o.id == d.row.id) => self.detail = Some(*d),
            Err(e) if seq == self.list_seq => (self.err, self.loading) = (Some(e), false),
            Err(e) if seq == self.detail_seq && self.open.is_some() => self.detail_err = Some(e),
            _ => {} // an older query
        }
    }

    /// Fixture rows for the screenshot harness (demo mode sends no requests).
    pub fn demo(&mut self) {
        let teams = [("Engineering", "engineering", "O", "Everything we build and ship", 0), ("Design", "design", "O", "Product design and research", 0), ("Leadership", "leadership", "I", "", 0), ("Support", "support", "I", "Customer questions and escalations", 0), ("Old project", "old-project", "I", "Closed in 2025", 1_797_000_000_000i64)];
        self.rows = teams.iter().enumerate().filter_map(|(i, (d, n, t, desc, off))| row(&json!({"id": format!("t{i}"), "display_name": d, "name": n, "type": t, "description": desc, "delete_at": off}))).collect();
        self.started = true;
    }
}

/// The page. Returns the request to send, if one is due.
pub fn view(ui: &mut egui::Ui, st: &mut TeamsState, twelve: bool) -> Option<(u64, Req)> {
    ui.heading("Teams");
    ui.label(RichText::new("Read-only: teams are listed and shown here, not changed.").color(pal().muted));
    ui.add_space(6.0);
    if st.open.is_some() {
        return detail_view(ui, st, twelve);
    }
    let mut ask = !st.started;
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut st.term_edit).hint_text("Search team name").char_limit(TERM_MAX).desired_width(220.0));
        if (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.button("Search").clicked() {
            st.q.term = st.term_edit.trim().to_string();
            (st.q.page, ask) = (0, true);
        }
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
        let none = if st.q.page > 0 { "No more teams." } else if st.q.term.is_empty() { "No teams match." } else { "No teams found for this search (only teams you may list are searched)." };
        ui.label(RichText::new(none).color(pal().muted));
    } else if st.unpaged {
        ui.label(RichText::new(format!("{} found. Paging is not available for your permissions: these are the first matches, narrow the search to see others.", st.rows.len())).color(pal().muted));
    } else {
        let from = st.q.page as usize * PER_PAGE;
        ui.label(RichText::new(format!("Showing {} to {}", from + 1, from + st.rows.len())).color(pal().muted));
    }
    ui.add_space(4.0);
    if !st.rows.is_empty()
        && let Some(row) = teams_table(ui, st)
    {
        out = Some(st.ask_detail(row));
    }
    if st.q.page > 0 || st.more {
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

fn title(r: &Row) -> &str {
    if r.display_name.is_empty() { &r.name } else { &r.display_name }
}

fn teams_table(ui: &mut egui::Ui, st: &TeamsState) -> Option<Row> {
    let line = |r: &Row| {
        let status = if r.archived { "Archived" } else { "Active" };
        Line {
            cells: vec![title(r).into(), dash(&r.name).into(), r.access.into(), status.into(), dash(&r.description).into()],
            dim: r.archived,
            hover: format!("{} (~{})", title(r), r.name),
            label: format!("{}, {}, {}. Opens the team", title(r), r.access, status.to_lowercase()),
        }
    };
    table(ui, "admin_teams_rows", &["Team", "Web name", "Access", "Status", "Description"], &COLS, &st.rows, line).map(|i| st.rows[i].clone())
}

fn detail_view(ui: &mut egui::Ui, st: &mut TeamsState, twelve: bool) -> Option<(u64, Req)> {
    if ui.button("‹ Back to teams").clicked() {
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
    ui.label(RichText::new(title(r)).heading());
    if r.archived {
        ui.colored_label(pal().danger, format!("Archived {}", when(d.archived_at, twelve)));
    }
    ui.add_space(6.0);
    let members = match &d.members {
        Err(why) => format!("Not available ({why})"),
        Ok((all, active)) => format!("{all} ({active} active)"),
    };
    let lines = [
        ("Name", dash(&r.display_name).to_string()),
        ("Web name", dash(&r.name).to_string()),
        ("Description", dash(&r.description).to_string()),
        ("Access", r.access.to_string()),
        ("Anyone can join", yes_no(d.joinable).into()),
        ("Allowed email domains", dash(&d.domains).to_string()),
        ("Members", members),
        ("Created", day(d.created)),
    ];
    egui::Grid::new("admin_team_detail").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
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

    fn q(term: &str, page: u32) -> Query {
        Query { term: term.into(), page }
    }

    #[test]
    fn paths_and_bodies_page_on_the_server() {
        assert_eq!(list_path(2), "/teams?page=2&per_page=50&include_total_count=true");
        let b = search_body(&q("en", 1));
        assert_eq!((b["term"].as_str(), b["page"].as_u64(), b["per_page"].as_u64()), (Some("en"), Some(1), Some(50)));
    }

    #[test]
    fn rows_are_cleaned_capped_and_need_a_valid_id() {
        let v = json!({"id": "abc123", "display_name": "En\u{202e}g\nx", "name": "n".repeat(500), "type": "I", "description": "d".repeat(900), "delete_at": 5, "invite_id": "SECRET"});
        let r = row(&v).unwrap();
        assert_eq!(r.display_name, "Engx");
        assert!(r.name.chars().count() <= 65 && r.description.chars().count() <= 256);
        assert_eq!((r.access, r.archived), ("Invite only", true));
        assert!(!format!("{r:?}").contains("SECRET"));
        assert!(row(&json!({"id": "../x"})).is_none() && row(&json!({"name": "a"})).is_none());
        assert_eq!(row(&json!({"id": "a1", "type": "?"})).unwrap().access, "-");
        assert_eq!(row(&json!({"id": "a1", "type": "O"})).unwrap().access, "Open");
    }

    #[test]
    fn next_page_comes_from_the_total_or_a_full_page() {
        let teams = |n: usize| (0..n).map(|i| json!({"id": format!("t{i}")})).collect::<Vec<_>>();
        let obj = |n: usize, total: u64| json!({"teams": teams(n), "total_count": total});
        assert!(rows_of(&obj(50, 51), 0).1);
        assert!(!rows_of(&obj(50, 50), 0).1, "an exact last page has no empty page after it");
        assert!(!rows_of(&obj(1, 51), 1).1);
        assert!(rows_of(&json!(teams(50)), 0).1 && !rows_of(&json!(teams(3)), 0).1, "a bare array: a full page may have more");
        assert_eq!(rows_of(&json!(teams(60)), 0).0.len(), 50, "capped");
        assert!(rows_of(&json!("x"), 0).0.is_empty());
    }

    #[test]
    fn detail_survives_a_refused_count_and_never_holds_the_invite_id() {
        let v = json!({"id": "a1", "display_name": "T", "allow_open_invite": true, "allowed_domains": "a.com, b.com", "invite_id": "SECRET", "create_at": 9});
        let d = detail(&v, Err("no permission".into())).unwrap();
        assert_eq!((d.members.clone(), d.joinable, d.domains.as_str(), d.created), (Err("no permission".to_string()), Some(true), "a.com, b.com", 9));
        assert!(!format!("{d:?}").contains("SECRET"));
        let s = json!({"total_member_count": 7, "active_member_count": 5});
        assert_eq!(detail(&v, Ok(&s)).unwrap().members, Ok((7, 5)));
        assert_eq!(stats_reason("403 Forbidden: x"), "no permission");
        assert!(friendly("403 Forbidden: x", FORBIDDEN).contains("may list"));
        assert!(detail(&v, Ok(&json!({"active_member_count": 1}))).unwrap().members.is_err(), "no count is an error, not zero");
    }

    #[test]
    fn a_search_the_server_will_not_page_is_retried_without_a_next_page() {
        assert!(is_unpaged_refusal("501 Not Implemented: pagination") && !is_unpaged_refusal("403 Forbidden"));
        let full = json!((0..50).map(|i| json!({"id": format!("t{i}")})).collect::<Vec<_>>());
        assert!(matches!(list_ans(&full, 0, false), Ans::List { more: true, .. }));
        let Ans::List { rows, more, unpaged } = list_ans(&full, 0, true) else { panic!() };
        assert_eq!((rows.len(), more, unpaged), (50, false, true), "a full bare page has no next page when unpaged");
        let mut s = TeamsState::default();
        let (n, _) = s.ask_list();
        s.apply(n, Ok(list_ans(&full, 0, true)));
        assert!(s.unpaged);
        s.ask_list();
        assert!(!s.unpaged);
    }

    #[test]
    fn a_detail_error_after_going_back_is_dropped() {
        let mut s = TeamsState::default();
        let r = row(&json!({"id": "a1"})).unwrap();
        let (d, _) = s.ask_detail(r);
        s.open = None; // Back to teams
        s.apply(d, Err("boom".into()));
        assert!(s.detail_err.is_none());
    }

    #[test]
    fn closing_and_reopening_ignores_answers_to_the_old_page() {
        let mut s = TeamsState::default();
        let (old, _) = s.ask_list();
        s.reset();
        let (new, _) = s.ask_list();
        assert_ne!(old, new);
        let rows = |id: &str| Ans::List { rows: vec![row(&json!({"id": id})).unwrap()], more: false, unpaged: false };
        s.apply(old, Ok(rows("old1")));
        assert!(s.rows.is_empty() && s.loading, "the slow answer from before the close changes nothing");
        s.apply(new, Ok(rows("new1")));
        assert_eq!(s.rows[0].id, "new1");
        let (late, _) = s.ask_list();
        s.reset();
        s.apply(late, Ok(rows("late")));
        assert!(s.rows.is_empty());
    }

    #[test]
    fn an_answer_to_an_old_query_is_ignored() {
        let mut s = TeamsState::default();
        let (first, _) = s.ask_list();
        let (second, _) = s.ask_list();
        let rows = |id: &str| Ans::List { rows: vec![row(&json!({"id": id})).unwrap()], more: true, unpaged: false };
        s.apply(first, Ok(rows("old1")));
        assert!(s.rows.is_empty() && s.loading);
        s.apply(first, Err("boom".into()));
        assert!(s.err.is_none());
        s.apply(second, Ok(rows("new1")));
        assert_eq!((s.rows.len(), s.loading, s.more), (1, false, true));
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
        let mut s = TeamsState::default();
        let run = |s: &mut TeamsState| {
            let mut asked = None;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| asked = view(ui, s, false).map(|(n, _)| n));
            out.textures_delta.clear();
            asked
        };
        let n = run(&mut s).expect("the first frame asks for the list");
        assert!(run(&mut s).is_none(), "and only once");
        s.apply(n, Ok(Ans::List { rows: (0..500).map(|i| row(&json!({"id": format!("t{i}"), "name": "x"})).unwrap()).collect(), more: false, unpaged: false }));
        assert!(run(&mut s).is_none());
        s.apply(s.list_seq, Err("403 Forbidden: x".into()));
        assert!(run(&mut s).is_none());
        s.demo();
        let r = s.rows[0].clone();
        let (d, _) = s.ask_detail(r);
        assert!(run(&mut s).is_none(), "the detail draws while loading");
        s.apply(d, Ok(Ans::Detail(Box::new(detail(&json!({"id": "t0", "display_name": "E"}), Ok(&json!({"total_member_count": 3}))).unwrap()))));
        assert!(run(&mut s).is_none());
    }
}
