// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Users page of the Admin console (spec 060, FR-010, FR-011): a list with search, role and status filters and paging, and a detail view.
//! This file only reads; the changes to a user are in `actions.rs`.
//! Server data is hostile: every field is cleaned and capped, ids are checked, one page of rows is kept (the page you leave is dropped), and an
//! answer to an old query is ignored. Emails and names are shown because the page is for them, and never logged.
use super::list::{self, Ask, Item, Line, PER_PAGE, Paged, Pager, cl, combo, dash, day, friendly, ms, reason, table, when, yes_no, col, Col};
use super::actions::Want;
use super::{actions, hooks, perms, system_roles};
use crate::security::{self, Sess};
use crate::api::{Client, safe_id};
use crate::post_view::clean_to;
use eframe::egui;
use serde_json::{Value, json};

/// The most a search returns (the server's default).
const SEARCH_MAX: usize = 100;
const TEAMS_MAX: usize = 50;
/// The administrator roles: (the server's name, the label).
pub(super) const ADMIN_ROLES: [(&str, &str); 6] = [("system_admin", "System admin"), ("system_manager", "System manager"), ("system_user_manager", "User manager"), ("system_read_only_admin", "Read-only admin"), ("system_custom_group_admin", "Custom group manager"), ("system_shared_channel_manager", "Shared channel manager")];
/// Server roles that can be filtered on: (the `role` parameter, the label).
pub(super) const ROLES: [(&str, &str); 8] = {
    let [a, b, c, d, e, f] = ADMIN_ROLES;
    [("", "Any role"), a, b, c, d, e, f, ("system_guest", "Guest")]
};

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Status {
    #[default]
    All,
    Active,
    Deactivated,
}

pub(super) const STATUSES: [(Status, &str); 3] = [(Status::All, "Any status"), (Status::Active, "Active"), (Status::Deactivated, "Deactivated")];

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

/// A team the user is in.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Team {
    pub id: String,
    pub name: String,
    /// Team administrator; `None` when the memberships could not be read.
    pub admin: Option<bool>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Detail {
    pub row: Row,
    pub nickname: String,
    pub position: String,
    pub roles: Vec<String>,
    pub sign_in: String,
    pub mfa: Option<bool>,
    pub created: i64,
    pub deactivated: i64,
    /// `Err`: why the server's team list could not be read (short, cleaned).
    pub teams: Result<Vec<Team>, String>,
    /// Teams that can be joined to (id, name); empty when they could not be read.
    pub all_teams: Vec<(String, String)>,
    pub sessions: Result<Vec<Sess>, String>,
    pub bot: bool,
    /// The server's raw values as shown, to notice a change before writing (see `actions::stamp`).
    pub stamp: Vec<String>,
}

pub enum Req {
    List(Query),
    Detail(String, Want),
    /// Those with the role of the query, for the System Roles page.
    Holders(Query),
}

pub enum Ans {
    /// `cut`: a search returned as many matches as it may, so the list can be incomplete.
    List { rows: Vec<Row>, more: bool, cut: bool },
    Detail(Box<Detail>),
    Holders { rows: Vec<Row>, more: bool, facts: Option<Box<system_roles::Facts>> },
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

pub(super) fn detail(v: &Value, teams: Result<&Value, String>) -> Option<Detail> {
    let team = |t: &Value| {
        let id = safe_id(t["id"].as_str()?).ok()?.to_string();
        let name = cl(&t["display_name"], 60);
        (!name.is_empty()).then_some(Team { id, name, admin: None })
    };
    let teams = teams.map(|t| t.as_array().into_iter().flatten().filter_map(team).take(TEAMS_MAX).collect());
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
        mfa: v["mfa_active"].as_bool(),
        created: ms(&v["create_at"]),
        deactivated: ms(&v["delete_at"]),
        teams,
        all_teams: Vec::new(),
        sessions: Ok(Vec::new()),
        bot: v["is_bot"].as_bool() == Some(true),
        stamp: actions::stamp(v),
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
        Req::Holders(q) => system_roles::fetch(c, &q),
        Req::Detail(id, want) => read(c, &id, &want).map(|d| Ans::Detail(Box::new(d))),
    }
}

/// One user with their teams.
pub fn read(c: &Client, id: &str, want: &Want) -> Result<Detail, String> {
    let err = |e: Box<dyn std::error::Error>| friendly(&e.to_string(), FORBIDDEN);
    let id = safe_id(id).map_err(|e| e.to_string())?;
    let v = c.get_value(&format!("/users/{id}")).map_err(err)?;
    let teams = c.get_value(&format!("/users/{id}/teams")).map_err(|e| reason(&e.to_string())); // best effort
    let mut d = detail(&v, teams.as_ref().map_err(Clone::clone)).ok_or_else(|| "the server sent a user without a valid id".to_string())?;
    // the rest is best effort (a refusal hides that part only) and is not asked for unless an action would use it
    let [roles, teams, sessions] = extras(want, id, d.bot);
    if roles && let Ok(m) = c.get_value(&format!("/users/{id}/teams/members")) {
        team_roles(&mut d, &m);
    }
    if teams {
        d.all_teams = c.get_value("/teams?page=0&per_page=200").map(|v| hooks::teams_of(&v)).unwrap_or_default();
    }
    if sessions {
        d.sessions = c.get_value(&format!("/users/{id}/sessions")).map(|v| security::sessions(&v)).map_err(|e| reason(&e.to_string()));
    }
    Ok(d)
}

/// Which of (team roles, all teams, sessions) to read: nothing about myself, no sessions of a bot (it gets team actions only).
fn extras(want: &Want, id: &str, bot: bool) -> [bool; 3] {
    let other = want.me != id;
    [other && want.team_roles, other && want.all_teams, other && !bot && want.sessions]
}

/// Marks each team with whether the user administers it, from `GET /users/{id}/teams/members`.
fn team_roles(d: &mut Detail, members: &Value) {
    for t in d.teams.iter_mut().flatten() {
        let m = members.as_array().into_iter().flatten().find(|m| m["team_id"] == t.id.as_str());
        t.admin = m.map(|m| crate::teamdlg::is_admin(m, &Value::Null));
    }
}

const FORBIDDEN: &str = "You do not have permission to see users. Ask a system administrator for the Users read permission.";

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

pub type UsersState = Pager<Query, Row, Detail>;

fn request((seq, ask): (u64, Ask<Query>)) -> (u64, Req) {
    (seq, match ask { Ask::List(q) => Req::List(q), Ask::Detail(id) => Req::Detail(id, Want::default()) })
}

impl UsersState {
    /// An answer from the worker.
    pub fn apply(&mut self, seq: u64, r: Result<Ans, String>) {
        match r {
            Ok(Ans::List { rows, more, cut }) => self.listed(seq, rows, more, cut),
            Ok(Ans::Detail(d)) => self.found(seq, &d.row.id.clone(), Ok(*d)),
            Ok(Ans::Holders { .. }) => {}
            Err(e) => self.failed(seq, e),
        }
    }

    /// The user whose details are on screen.
    pub fn shown(&self) -> Option<&Detail> {
        self.detail.as_ref().and_then(|d| d.as_ref().ok())
    }

    /// After a change: show the user as just read (never what was hoped for), and list afresh on the way back.
    pub fn refreshed(&mut self, id: &str, d: Option<Box<Detail>>, outcome: &Result<String, String>) {
        self.restart_list();
        if let Some(row) = self.open.clone().filter(|o| o.id == id) {
            let (seq, _) = self.ask_detail(row);
            let lost = || format!("{} The user could not be read again: go back and open them.", outcome.as_ref().unwrap_or_else(|e| e));
            self.found(seq, id, d.map(|d| *d).ok_or_else(lost));
        }
    }

    /// Screenshot scene: the second fixture user, open.
    #[cfg(any(test, feature = "demo"))]
    pub fn demo_open(&mut self) {
        let Some(row) = self.rows.get(1).cloned() else { return };
        let v = json!({"id": row.id, "username": row.username, "first_name": "Ivy", "last_name": "Chen", "email": row.email, "position": "Designer", "roles": "system_user", "mfa_active": true, "create_at": 1_750_000_000_000i64});
        let mut d = detail(&v, Ok(&json!([{"id": "design", "display_name": "Design"}])));
        if let Some(d) = &mut d {
            team_roles(d, &json!([{"team_id": "design", "roles": "team_user"}]));
            d.all_teams = vec![("design".into(), "Design".into()), ("eng".into(), "Engineering".into())];
            d.sessions = Ok(security::sessions(&json!([{"id": "s1", "last_activity_at": 1_797_580_000_000i64, "props": {"browser": "Firefox", "os": "Linux"}}])));
        }
        let (seq, _) = self.ask_detail(row.clone());
        self.found(seq, &row.id, d.ok_or_else(String::new));
    }

    /// Fixture rows for the screenshot harness (demo mode sends no requests).
    #[cfg(any(test, feature = "demo"))]
    pub fn demo(&mut self) {
        let people = [("tj", "TJ Downes", "system_user system_admin", 0), ("ivy", "Ivy Chen", "system_user", 0), ("bob", "Bob Marsh", "system_user", 0), ("jo", "Jo Silva", "system_guest", 0), ("kim", "Kim Ode", "system_user", 1_797_000_000_000i64)];
        self.fill(people
            .iter()
            .enumerate()
            .filter_map(|(i, (u, n, r, off))| row(&json!({"id": format!("u{i}"), "username": u, "first_name": n.split(' ').next(), "last_name": n.split(' ').nth(1), "email": format!("{u}@example.com"), "roles": r, "delete_at": off, "last_activity_at": 1_797_580_000_000i64 - i as i64 * 86_400_000})))
            .collect());
    }
}

/// The page. `below` draws what follows a user's details (the actions). Returns the request to send, if one is due.
pub fn view(ui: &mut egui::Ui, st: &mut UsersState, twelve: bool, tools: impl FnOnce(&mut egui::Ui), below: impl FnOnce(&mut egui::Ui, &Detail)) -> Option<(u64, Req)> {
    let texts = list::Texts { title: "Users", what: "users", hint: "Search name, username or email" };
    ui.heading(texts.title);
    ui.label(egui::RichText::new("Open a user to see their account. Every change asks first.").color(crate::settings::pal().muted));
    ui.add_space(6.0);
    if st.open.is_some() {
        detail_view(ui, st, twelve, below);
        return None;
    }
    tools(ui);
    let filters = |ui: &mut egui::Ui, q: &mut Query| {
        combo(ui, "admin_users_role", &mut q.role, &ROLES) | combo(ui, "admin_users_status", &mut q.status, &STATUSES)
    };
    let line = |st: &mut UsersState| {
        if st.rows.is_empty() {
            Some("No users match.".into())
        } else {
            (!st.q.term.is_empty()).then(|| search_note(st.rows.len(), st.note, st.q.status))
        }
    };
    list::list(ui, st, &texts, filters, line, users_table).map(request)
}

/// The line over search results: says so when the server's cap may have hidden matches (a Deactivated filter is applied after the cap).
fn search_note(shown: usize, cut: bool, status: Status) -> String {
    match (cut, status) {
        (false, _) => format!("{shown} found"),
        (true, Status::Deactivated) => format!("{shown} deactivated, filtered from the first {SEARCH_MAX} matches; others may be missing, narrow the search"),
        (true, _) => format!("{shown} shown, the first {SEARCH_MAX} matches; narrow the search to see others"),
    }
}

const COLS: [Col; 5] = [col("User", 180.0, 2.0, 0), col("Email", 180.0, 2.2, 2), col("Role", 110.0, 1.0, 3), col("Last activity", 110.0, 0.6, 4), col("Status", 100.0, 0.6, 1)];

pub(super) fn users_table(ui: &mut egui::Ui, rows: &[Row]) -> Option<usize> {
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
    table(ui, "admin_users_rows", &COLS, rows, line, None)
}

fn detail_view(ui: &mut egui::Ui, st: &mut UsersState, twelve: bool, below: impl FnOnce(&mut egui::Ui, &Detail)) {
    if list::back(ui, st, "users") {
        return;
    }
    let Some(d) = list::loaded(ui, &st.detail) else { return };
    let r = &d.row;
    let heading = if r.name.is_empty() { format!("@{}", r.username) } else { format!("{} (@{})", r.name, r.username) };
    let gone = r.off.then(|| format!("Deactivated {}", when(d.deactivated, twelve)));
    let roles = if d.roles.is_empty() { "-".to_string() } else { d.roles.iter().map(|x| ROLES.iter().find(|(k, _)| k == x).map_or(x.as_str(), |(_, l)| l)).collect::<Vec<_>>().join(", ") };
    let teams = match &d.teams {
        Err(why) => format!("Not available ({why})"),
        Ok(t) if t.is_empty() => "None".to_string(),
        Ok(t) => t.iter().map(|t| t.name.as_str()).collect::<Vec<_>>().join(", "),
    };
    let lines = [
        ("Email", dash(&r.email).to_string()),
        ("Nickname", dash(&d.nickname).to_string()),
        ("Position", dash(&d.position).to_string()),
        ("Roles", roles),
        ("Signs in with", d.sign_in.clone()),
        ("Multi-factor", yes_no(d.mfa).into()),
        ("Teams", teams),
        ("Created", when(d.created, twelve)),
        ("Last activity", when(r.active_at, twelve)),
    ];
    list::sheet(ui, "admin_user_detail", &heading, gone, lines);
    below(ui, d);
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
        assert_eq!(reason("403 Forbidden: x"), "no permission");
        let t = json!([{"id": "o", "display_name": "Ops"}, {"id": "e", "display_name": ""}, {"id": "../x", "display_name": "Bad"}]);
        let mut d = detail(&v, Ok(&t)).unwrap();
        assert_eq!(d.teams, Ok(vec![Team { id: "o".into(), name: "Ops".into(), admin: None }]));
        team_roles(&mut d, &json!([{"team_id": "o", "scheme_admin": true}]));
        assert_eq!(d.teams.unwrap()[0].admin, Some(true));
    }

    #[test]
    fn extras_are_skipped_for_myself_and_bot_sessions() {
        let w = Want { me: "me".into(), team_roles: true, all_teams: true, sessions: true };
        assert_eq!(extras(&w, "u1", false), [true; 3]);
        assert_eq!(extras(&w, "me", false), [false; 3]);
        assert_eq!(extras(&w, "b1", true), [true, true, false]);
        assert_eq!(extras(&Want::default(), "u1", false), [false; 3]);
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
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| asked = view(ui, s, false, |_| (), |_, _| ()).map(|(n, _)| n));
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
