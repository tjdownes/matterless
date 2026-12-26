// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Teams page of the Admin console (spec 060, FR-012): a list with search and paging, and a detail view.
//! This file only reads; the members and the confirmed changes are `spaces.rs`. Server data is hostile: every field is cleaned and capped, ids are checked, one page of rows is
//! kept, and an answer to an old query is ignored. The team's invite id is a secret-ish value: it is never read into the state, so it can
//! neither be shown nor logged.
//! shortcut: no archived filter (the server's list has none: archived teams come with the rest and are marked).
const FORBIDDEN: &str = "The server shows only the teams you may list, and you may list none. Ask a system administrator for permission to list teams.";
use super::spaces;
use super::list::{self, Ask, Item, Line, PER_PAGE, Paged, Pager, cl, dash, day, friendly, ms, page_of, reason, table, title, when, yes_no, col, Col};
use crate::api::{Client, safe_id};
use eframe::egui;
use serde_json::{Value, json};

const COLS: [Col; 5] = [col("Team", 180.0, 2.0, 0), col("Web name", 140.0, 1.2, 4), col("Access", 100.0, 0.5, 2), col("Status", 90.0, 0.5, 1), col("Description", 220.0, 3.0, 3)];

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
    /// The id of its team override scheme ("": the system scheme).
    pub scheme: String,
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
    /// What the server sent, to notice a change before writing.
    pub stamp: Vec<String>,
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
    Some(Row { id, display_name: cl(&v["display_name"], 64), name: cl(&v["name"], 64), access, description: cl(&v["description"], 255), archived: ms(&v["delete_at"]) > 0, scheme: cl(&v["scheme_id"], 64) })
}

fn detail(v: &Value, stats: Result<&Value, String>) -> Option<Detail> {
    let members = stats.and_then(|s| Ok((s["total_member_count"].as_i64().ok_or("unexpected answer")?, s["active_member_count"].as_i64().unwrap_or(0))));
    let domains = cl(&v["allowed_domains"], 300);
    Some(Detail { row: row(v)?, joinable: v["allow_open_invite"].as_bool(), domains, created: ms(&v["create_at"]), archived_at: ms(&v["delete_at"]), members, stamp: spaces::stamp(v) })
}

/// The GET path of a list page; `include_total_count` makes the answer `{teams, total_count}`.
pub fn list_path(page: u32) -> String {
    format!("/teams?page={page}&per_page={PER_PAGE}&include_total_count=true")
}

/// The body of a search: the server pages a search when both `page` and `per_page` are sent (and then answers `{teams, total_count}`).
pub fn search_body(q: &Query) -> Value {
    json!({"term": q.term, "page": q.page, "per_page": PER_PAGE})
}

fn rows_of(v: &Value, page: u32) -> (Vec<Row>, bool) {
    page_of(v, "teams", page, PER_PAGE, row)
}

/// The list answer; an unpaged search never has a next page.
fn list_ans(v: &Value, page: u32, unpaged: bool) -> Ans {
    let (rows, more) = rows_of(v, page);
    Ans::List { rows, more: more && !unpaged, unpaged }
}

/// The server answers 501 to a paged search from an account that may list only public or only private teams.
fn is_unpaged_refusal(e: &str) -> bool {
    crate::api::status(e) == Some(501)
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
            let stats = c.get_value(&format!("/teams/{id}/stats")).map_err(|e| reason(&e.to_string())); // best effort
            detail(&v, stats.as_ref().map_err(Clone::clone)).map(|d| Ans::Detail(Box::new(d))).ok_or_else(|| "the server sent a team without a valid id".to_string())
        }
    }
}

impl Paged for Query {
    fn parts(&mut self) -> (&mut String, &mut u32) {
        (&mut self.term, &mut self.page)
    }
}

impl Item for Row {
    fn id(&self) -> &str {
        &self.id
    }
}

pub type TeamsState = Pager<Query, Row, Detail>;

fn request((seq, ask): (u64, Ask<Query>)) -> (u64, Req) {
    (seq, match ask { Ask::List(q) => Req::List(q), Ask::Detail(id) => Req::Detail(id) })
}

impl TeamsState {
    /// An answer from the worker.
    pub fn apply(&mut self, seq: u64, r: Result<Ans, String>) {
        match r {
            Ok(Ans::List { rows, more, unpaged }) => self.listed(seq, rows, more, unpaged),
            Ok(Ans::Detail(d)) => self.found(seq, &d.row.id.clone(), Ok(*d)),
            Err(e) => self.failed(seq, e),
        }
    }

    /// The team whose details are on screen.
    pub fn shown(&self) -> Option<&Detail> {
        self.open.as_ref().and(self.detail.as_ref()).and_then(|d| d.as_ref().ok())
    }

    /// After a change: the team as just read. When it could not be read, how the change ended is said here (nothing else of the page is drawn).
    pub fn refreshed(&mut self, id: &str, d: Option<Box<Detail>>, outcome: &Result<String, String>) {
        let lost = format!("{} The team could not be read again: go back and open it.", outcome.as_ref().unwrap_or_else(|e| e));
        self.replace(id, d.map(|d| (d.row.clone(), Ok(*d))), &lost);
    }

    /// Screenshot scene: the first fixture team, open.
    #[cfg(any(test, feature = "demo"))]
    pub fn demo_open(&mut self) {
        let Some(row) = self.rows.first().cloned() else { return };
        let v = json!({"id": row.id, "display_name": row.display_name, "name": row.name, "type": "O", "allow_open_invite": true, "create_at": 1_750_000_000_000i64});
        let (seq, _) = self.ask_detail(row.clone());
        self.found(seq, &row.id, detail(&v, Ok(&json!({"total_member_count": 3, "active_member_count": 3}))).ok_or_else(String::new));
    }

    /// Fixture rows for the screenshot harness (demo mode sends no requests).
    #[cfg(any(test, feature = "demo"))]
    pub fn demo(&mut self) {
        let teams = [("Engineering", "engineering", "O", "Everything we build and ship", 0), ("Design", "design", "O", "Product design and research", 0), ("Leadership", "leadership", "I", "", 0), ("Support", "support", "I", "Customer questions and escalations", 0), ("Old project", "old-project", "I", "Closed in 2025", 1_797_000_000_000i64)];
        self.fill(teams.iter().enumerate().filter_map(|(i, (d, n, t, desc, off))| row(&json!({"id": format!("t{i}"), "display_name": d, "name": n, "type": t, "description": desc, "delete_at": off}))).collect());
    }
}

/// The page. `below` draws what follows a team's details (actions and members). Returns the request to send, if one is due.
pub fn view(ui: &mut egui::Ui, st: &mut TeamsState, twelve: bool, below: impl FnOnce(&mut egui::Ui, &Detail)) -> Option<(u64, Req)> {
    let texts = list::Texts { title: "Teams", what: "teams", hint: "Search team name" };
    list::intro(ui, &texts);
    if st.open.is_some() {
        detail_view(ui, st, twelve, below);
        return None;
    }
    let line = |st: &mut TeamsState| {
        if st.rows.is_empty() {
            Some(if st.q.term.is_empty() { "No teams match." } else { "No teams found for this search (only teams you may list are searched)." }.into())
        } else {
            st.note.then(|| format!("{} found. Paging is not available for your permissions: these are the first matches, narrow the search to see others.", st.rows.len()))
        }
    };
    list::list(ui, st, &texts, |_, _| false, line, teams_table).map(request)
}

fn teams_table(ui: &mut egui::Ui, rows: &[Row]) -> Option<usize> {
    let line = |r: &Row| {
        let status = if r.archived { "Archived" } else { "Active" };
        Line {
            cells: vec![title(&r.display_name, &r.name).into(), dash(&r.name).into(), r.access.into(), status.into(), dash(&r.description).into()],
            dim: r.archived,
            hover: format!("{} (~{})", title(&r.display_name, &r.name), r.name),
            label: format!("{}, {}, {}. Opens the team", title(&r.display_name, &r.name), r.access, status.to_lowercase()),
        }
    };
    table(ui, "admin_teams_rows", &COLS, rows, line, None)
}

fn detail_view(ui: &mut egui::Ui, st: &mut TeamsState, twelve: bool, below: impl FnOnce(&mut egui::Ui, &Detail)) {
    if list::back(ui, st, "teams") {
        return;
    }
    let Some(d) = list::loaded(ui, &st.detail) else { return };
    let r = &d.row;
    let gone = r.archived.then(|| format!("Archived {}", when(d.archived_at, twelve)));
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
    list::sheet(ui, "admin_team_detail", title(&r.display_name, &r.name), gone, lines);
    below(ui, d);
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
        assert_eq!(r.display_name, "Eng x");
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
        assert_eq!(reason("403 Forbidden: x"), "no permission");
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
        assert!(s.note);
        s.ask_list();
        assert!(!s.note);
    }

    #[test]
    fn a_detail_error_after_going_back_is_dropped() {
        let mut s = TeamsState::default();
        let r = row(&json!({"id": "a1"})).unwrap();
        let (d, _) = s.ask_detail(r);
        s.open = None; // Back to teams
        s.apply(d, Err("boom".into()));
        assert!(s.detail.is_none());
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
    fn a_failed_re_read_still_says_how_the_change_ended() {
        for outcome in [Ok("Archived.".to_string()), Err("403 Forbidden: no".to_string())] {
            let mut s = TeamsState::default();
            let (_, _) = s.ask_detail(row(&json!({"id": "a1"})).unwrap());
            s.refreshed("a1", None, &outcome);
            let Some(Err(shown)) = &s.detail else { panic!() };
            assert!(shown.starts_with(outcome.as_ref().unwrap_or_else(|e| e)) && shown.contains("could not be read again"), "{shown}");
        }
    }

    #[test]
    fn the_page_draws_in_every_state() {
        let ctx = egui::Context::default();
        let mut s = TeamsState::default();
        let run = |s: &mut TeamsState| {
            let mut asked = None;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| asked = view(ui, s, false, |_, _| {}).map(|(n, _)| n));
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
