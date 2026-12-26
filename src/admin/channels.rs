// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Channels page of the Admin console (spec 060, FR-013): a list of the server's channels (public, private, archived) with search,
//! type and archived filters and paging, and a detail view. This file only reads; the members and the confirmed changes are `spaces.rs`.
//! Server data is hostile: every field is cleaned and capped, ids are checked, one page of rows is kept, and an answer to an old query is ignored.
//! Private channel names are sensitive: the server sends them only to an account with the Channels read permission, and they are never logged.
//! shortcut: one endpoint for every list (`POST /channels/search` pages, filters and names the team; `GET /channels` has no type filter and no
//! team name); opening a channel reads no `GET /channels/{id}` (a search row is the whole channel; `spaces.rs` reads it around a change); the
//! member count is read only in the detail (one request per row is not cheap).
const FORBIDDEN: &str = "You do not have permission to see channels. Ask a system administrator for the Channels read permission.";
use super::spaces;
use super::list::{self, Ask, Item, Line, PER_PAGE, Paged, Pager, cl, combo, dash, day, friendly, ms, page_of, reason, table, title, when, col, Col};
use crate::api::{Client, safe_id};
use eframe::egui;
use serde_json::{Value, json};

const COLS: [Col; 6] = [col("Channel", 180.0, 2.0, 0), col("Web name", 140.0, 1.2, 5), col("Team", 130.0, 1.2, 3), col("Type", 80.0, 0.4, 2), col("Status", 90.0, 0.4, 1), col("Purpose", 220.0, 3.0, 4)];

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Kind {
    #[default]
    Any,
    Public,
    Private,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Archived {
    #[default]
    Any,
    Active,
    Only,
}

#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct Query {
    pub term: String,
    pub kind: Kind,
    pub archived: Archived,
    pub page: u32,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Row {
    pub id: String,
    pub display_name: String,
    pub name: String,
    /// The team's display name, empty when the server sends none.
    pub team: String,
    /// "Public", "Private", "Direct" (not listed by this page) or "-".
    pub kind: &'static str,
    pub purpose: String,
    pub header: String,
    pub created: i64,
    pub archived_at: i64,
    /// What the server sent, to notice a change before writing.
    pub stamp: Vec<String>,
}

pub enum Req {
    List(Query),
    /// The member count of one channel.
    Members(String),
}

pub enum Ans {
    List { rows: Vec<Row>, more: bool },
    /// (channel id, the count, or why it could not be read, short and cleaned)
    Members(String, Result<i64, String>),
}

pub fn row(v: &Value) -> Option<Row> {
    let id = safe_id(v["id"].as_str()?).ok()?.to_string();
    let kind = match v["type"].as_str() {
        Some("O") => "Public",
        Some("P") => "Private",
        Some("D" | "G") => "Direct",
        _ => "-",
    };
    let team = [&v["team_display_name"], &v["team_name"]].iter().map(|t| cl(t, 64)).find(|t| !t.is_empty()).unwrap_or_default();
    Some(Row { id, display_name: cl(&v["display_name"], 64), name: cl(&v["name"], 64), team, kind, purpose: cl(&v["purpose"], 255), header: cl(&v["header"], 500), created: ms(&v["create_at"]), archived_at: ms(&v["delete_at"]), stamp: spaces::stamp(v) })
}

/// The body of a list page or search: the server pages it when both `page` and `per_page` are sent (and then answers `{channels, total_count}`).
/// `deleted` lists only archived channels, `include_deleted` both.
pub fn search_body(q: &Query) -> Value {
    let mut b = json!({"term": q.term, "page": q.page, "per_page": PER_PAGE});
    match q.kind {
        Kind::Any => {}
        Kind::Public => b["public"] = json!(true),
        Kind::Private => b["private"] = json!(true),
    }
    match q.archived {
        Archived::Any => b["include_deleted"] = json!(true),
        Archived::Active => {}
        Archived::Only => b["deleted"] = json!(true),
    }
    b
}

fn members(v: &Value) -> Result<i64, String> {
    v["member_count"].as_i64().ok_or_else(|| "unexpected answer".into())
}

/// Runs on a worker thread.
pub fn fetch(c: &Client, req: Req) -> Result<Ans, String> {
    let err = |e: Box<dyn std::error::Error>| friendly(&e.to_string(), FORBIDDEN);
    match req {
        Req::List(q) => {
            let v = c.post_value("/channels/search", search_body(&q)).map_err(err)?;
            let (rows, more) = page_of(&v, "channels", q.page, PER_PAGE, row);
            Ok(Ans::List { rows, more })
        }
        Req::Members(id) => {
            let id = safe_id(&id).map_err(|e| e.to_string())?;
            let n = c.get_value(&format!("/channels/{id}/stats")).map_err(|e| reason(&e.to_string())).and_then(|v| members(&v)); // best effort
            Ok(Ans::Members(id.to_string(), n))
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

/// The detail request answers only the member count.
pub type ChannelsState = Pager<Query, Row, i64>;

fn request((seq, ask): (u64, Ask<Query>)) -> (u64, Req) {
    (seq, match ask { Ask::List(q) => Req::List(q), Ask::Detail(id) => Req::Members(id) })
}

impl ChannelsState {
    /// An answer from the worker.
    pub fn apply(&mut self, seq: u64, r: Result<Ans, String>) {
        match r {
            Ok(Ans::List { rows, more }) => self.listed(seq, rows, more, false),
            Ok(Ans::Members(id, n)) => self.found(seq, &id, n),
            // a list error is shown whole, a count error inside the detail's line
            Err(e) if seq == self.list_seq => self.failed(seq, e),
            Err(e) => self.failed(seq, cl(&json!(e), 60)),
        }
    }

    /// The channel whose details are on screen.
    pub fn shown(&self) -> Option<&Row> {
        self.open.as_ref()
    }

    /// After a change: the channel as just read, keeping the team's name (one channel is sent without it).
    pub fn refreshed(&mut self, id: &str, fresh: Option<(Box<Row>, Result<i64, String>)>) {
        let team = self.open.as_ref().map(|o| o.team.clone()).unwrap_or_default();
        self.replace(id, fresh.map(|(row, n)| (Row { team, ..*row }, n)), "not read again: go back and open the channel");
    }

    /// Screenshot scene: the third fixture channel, open.
    #[cfg(any(test, feature = "demo"))]
    pub fn demo_open(&mut self) {
        let Some(row) = self.rows.get(2).cloned() else { return };
        let (seq, _) = self.ask_detail(row.clone());
        self.found(seq, &row.id, Ok(3));
    }

    /// Fixture rows for the screenshot harness (demo mode sends no requests).
    #[cfg(any(test, feature = "demo"))]
    pub fn demo(&mut self) {
        let chans = [("Town Square", "town-square", "O", "Engineering", "Company-wide announcements", 0), ("Off-Topic", "off-topic", "O", "Engineering", "Water cooler chat", 0), ("Release planning", "release-planning", "P", "Engineering", "Dates and blockers", 0), ("Design reviews", "design-reviews", "P", "Design", "", 0), ("Hiring", "hiring", "P", "Leadership", "Open roles", 0), ("Old project", "old-project", "O", "Support", "Closed in 2025", 1_797_000_000_000i64)];
        self.fill(chans.iter().enumerate().filter_map(|(i, (d, n, t, team, p, off))| row(&json!({"id": format!("c{i}"), "display_name": d, "name": n, "type": t, "team_display_name": team, "purpose": p, "delete_at": off, "create_at": 1_700_000_000_000i64}))).collect());
    }
}

/// The page. `below` draws what follows a channel's details (actions and members). Returns the request to send, if one is due.
pub fn view(ui: &mut egui::Ui, st: &mut ChannelsState, twelve: bool, below: impl FnOnce(&mut egui::Ui, &Row)) -> Option<(u64, Req)> {
    let texts = list::Texts { title: "Channels", what: "channels", hint: "Search name or purpose" };
    list::intro(ui, &texts);
    if st.open.is_some() {
        detail_view(ui, st, twelve, below);
        return None;
    }
    let filters = |ui: &mut egui::Ui, q: &mut Query| {
        let kinds = [(Kind::Any, "Any type"), (Kind::Public, "Public"), (Kind::Private, "Private")];
        let states = [(Archived::Any, "Any status"), (Archived::Active, "Active"), (Archived::Only, "Archived")];
        combo(ui, "admin_channels_kind", &mut q.kind, &kinds) | combo(ui, "admin_channels_archived", &mut q.archived, &states)
    };
    let line = |st: &mut ChannelsState| st.rows.is_empty().then(|| "No channels match.".into());
    list::list(ui, st, &texts, filters, line, channels_table).map(request)
}

fn status(r: &Row) -> &'static str {
    if r.archived_at > 0 { "Archived" } else { "Active" }
}

fn channels_table(ui: &mut egui::Ui, rows: &[Row]) -> Option<usize> {
    let line = |r: &Row| Line {
        cells: vec![title(&r.display_name, &r.name).into(), dash(&r.name).into(), dash(&r.team).into(), r.kind.into(), status(r).into(), dash(&r.purpose).into()],
        dim: r.archived_at > 0,
        hover: format!("{} (~{}), {}", title(&r.display_name, &r.name), r.name, dash(&r.team)),
        label: format!("{}, {}, {}, {}. Opens the channel", title(&r.display_name, &r.name), dash(&r.team), r.kind.to_lowercase(), status(r).to_lowercase()),
    };
    table(ui, "admin_channels_rows", &COLS, rows, line, None)
}

fn detail_view(ui: &mut egui::Ui, st: &mut ChannelsState, twelve: bool, below: impl FnOnce(&mut egui::Ui, &Row)) {
    if list::back(ui, st, "channels") {
        return;
    }
    let Some(r) = st.open.as_ref() else { return };
    let gone = (r.archived_at > 0).then(|| format!("Archived {}", when(r.archived_at, twelve)));
    let count = match &st.detail {
        None => "Loading…".to_string(),
        Some(Err(why)) => format!("Not available ({why})"),
        Some(Ok(n)) => n.to_string(),
    };
    let lines = [("Name", dash(&r.display_name).to_string()), ("Web name", dash(&r.name).to_string()), ("Team", dash(&r.team).to_string()), ("Type", r.kind.to_string()), ("Purpose", dash(&r.purpose).to_string()), ("Header", dash(&r.header).to_string()), ("Members", count), ("Created", day(r.created))];
    list::sheet(ui, "admin_channel_detail", title(&r.display_name, &r.name), gone, lines);
    below(ui, r);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(term: &str, kind: Kind, archived: Archived, page: u32) -> Query {
        Query { term: term.into(), kind, archived, page }
    }

    #[test]
    fn bodies_page_and_filter_on_the_server() {
        let b = search_body(&q("en", Kind::Any, Archived::Any, 1));
        assert_eq!((b["term"].as_str(), b["page"].as_u64(), b["per_page"].as_u64(), b["include_deleted"].as_bool()), (Some("en"), Some(1), Some(50), Some(true)));
        assert!(b.get("public").is_none() && b.get("private").is_none() && b.get("deleted").is_none());
        let b = search_body(&q("", Kind::Private, Archived::Only, 0));
        assert_eq!((b["private"].as_bool(), b["deleted"].as_bool()), (Some(true), Some(true)));
        assert!(b.get("include_deleted").is_none() && b.get("public").is_none());
        let b = search_body(&q("", Kind::Public, Archived::Active, 0));
        assert_eq!(b["public"].as_bool(), Some(true));
        assert!(b.get("include_deleted").is_none() && b.get("deleted").is_none());
    }

    #[test]
    fn rows_are_cleaned_capped_and_need_a_valid_id() {
        let v = json!({"id": "abc123", "display_name": "Pri\u{202e}v\nx", "name": "n".repeat(500), "type": "P", "team_display_name": "Eng", "team_name": "eng", "purpose": "d".repeat(900), "header": "h".repeat(900), "delete_at": 5, "team_id": "SECRET"});
        let r = row(&v).unwrap();
        assert_eq!((r.display_name.as_str(), r.team.as_str(), r.kind, r.archived_at), ("Priv x", "Eng", "Private", 5));
        assert!(r.name.chars().count() <= 65 && r.purpose.chars().count() <= 256 && r.header.chars().count() <= 501);
        assert!(!format!("{r:?}").contains("SECRET"), "the team id is not read");
        assert!(row(&json!({"id": "../x"})).is_none() && row(&json!({"name": "a"})).is_none());
        assert_eq!(row(&json!({"id": "a1", "type": "O", "team_name": "t"})).unwrap().team, "t", "the web name stands in for a missing team title");
        assert_eq!((row(&json!({"id": "a1", "type": "G"})).unwrap().kind, row(&json!({"id": "a1"})).unwrap().kind), ("Direct", "-"));
    }

    #[test]
    fn the_next_page_comes_from_the_total() {
        let chans = |n: usize| (0..n).map(|i| json!({"id": format!("c{i}")})).collect::<Vec<_>>();
        let obj = |n: usize, total: u64| json!({"channels": chans(n), "total_count": total});
        assert!(page_of(&obj(50, 51), "channels", 0, PER_PAGE, row).1);
        assert!(!page_of(&obj(50, 50), "channels", 0, PER_PAGE, row).1, "an exact last page has no empty page after it");
        assert_eq!(page_of(&obj(60, 99), "channels", 0, PER_PAGE, row).0.len(), 50, "capped");
    }

    #[test]
    fn the_member_count_is_strict_and_a_refusal_is_short() {
        assert_eq!(members(&json!({"member_count": 7, "guest_count": 1})), Ok(7));
        assert!(members(&json!({"guest_count": 1})).is_err(), "no count is an error, not zero");
        assert_eq!(reason("403 Forbidden: x"), "no permission");
        assert!(friendly("403 Forbidden: x", FORBIDDEN).contains("Channels read"));
    }

    #[test]
    fn closing_and_reopening_ignores_answers_to_the_old_page() {
        let mut s = ChannelsState::default();
        let (old, _) = s.ask_list();
        s.reset();
        let (new, _) = s.ask_list();
        assert_ne!(old, new);
        let rows = |id: &str| Ans::List { rows: vec![row(&json!({"id": id})).unwrap()], more: false };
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
        let mut s = ChannelsState::default();
        let (first, _) = s.ask_list();
        let (second, _) = s.ask_list();
        let rows = |id: &str| Ans::List { rows: vec![row(&json!({"id": id})).unwrap()], more: true };
        s.apply(first, Ok(rows("old1")));
        s.apply(first, Err("boom".into()));
        assert!(s.rows.is_empty() && s.loading && s.err.is_none());
        s.apply(second, Ok(rows("new1")));
        assert_eq!((s.rows.len(), s.loading, s.more), (1, false, true));
        let r = s.rows[0].clone();
        let (d1, _) = s.ask_detail(r.clone());
        let (d2, _) = s.ask_detail(r);
        s.apply(d1, Ok(Ans::Members("new1".into(), Ok(3))));
        assert!(s.detail.is_none());
        s.apply(d2, Ok(Ans::Members("other".into(), Ok(3))));
        assert!(s.detail.is_none(), "another channel's count is not shown");
        s.apply(d2, Ok(Ans::Members("new1".into(), Ok(3))));
        assert_eq!(s.detail, Some(Ok(3)));
        let (d3, _) = s.ask_detail(row(&json!({"id": "new1"})).unwrap());
        s.open = None; // Back to channels
        s.apply(d3, Err("boom".into()));
        assert!(s.detail.is_none());
    }

    #[test]
    fn the_page_draws_in_every_state() {
        let ctx = egui::Context::default();
        let mut s = ChannelsState::default();
        let run = |s: &mut ChannelsState| {
            let mut asked = None;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| asked = view(ui, s, false, |_, _| {}).map(|(n, _)| n));
            out.textures_delta.clear();
            asked
        };
        let n = run(&mut s).expect("the first frame asks for the list");
        assert!(run(&mut s).is_none(), "and only once");
        s.apply(n, Ok(Ans::List { rows: (0..500).map(|i| row(&json!({"id": format!("c{i}"), "name": "x"})).unwrap()).collect(), more: false }));
        assert!(run(&mut s).is_none());
        s.apply(s.list_seq, Err("403 Forbidden: x".into()));
        assert!(run(&mut s).is_none());
        s.demo();
        let r = s.rows[0].clone();
        let (d, _) = s.ask_detail(r);
        assert!(run(&mut s).is_none(), "the detail draws while loading");
        s.apply(d, Ok(Ans::Members("c0".into(), Ok(3))));
        assert!(run(&mut s).is_none());
    }
}
