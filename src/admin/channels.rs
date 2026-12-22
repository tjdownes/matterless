// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Channels page of the Admin console (spec 060, FR-013): a read-only list of the server's channels (public, private, archived) with search,
//! type and archived filters and paging, and a read-only detail view. Nothing here changes anything on the server.
//! Server data is hostile: every field is cleaned and capped, ids are checked, one page of rows is kept, and an answer to an old query is ignored.
//! Private channel names are sensitive: the server sends them only to an account with the Channels read permission, and they are never logged.
//! shortcut: one endpoint for every list (`POST /channels/search` pages, filters and names the team; `GET /channels` has no type filter and no
//! team name) and no `GET /channels/{id}` (a search row is the whole channel); the member count is read only in the detail (one request per
//! row is not cheap); no member list, which comes with the write bead.
const FORBIDDEN: &str = "You do not have permission to see channels. Ask a system administrator for the Channels read permission.";
use super::users::{Line, cl, dash, day, friendly, ms, page_of, table, when};
use crate::api::{Client, safe_id};
use crate::settings::pal;
use eframe::egui::{self, RichText};
use serde_json::{Value, json};

/// Rows per page (a smaller page than the server's 200 keeps the table light).
pub const PER_PAGE: usize = 50;
const TERM_MAX: usize = 100;
/// Column widths as shares of the table: channel, name, team, type, status, purpose.
const COLS: [f32; 6] = [0.20, 0.15, 0.15, 0.09, 0.10, 0.31];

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
    Some(Row { id, display_name: cl(&v["display_name"], 64), name: cl(&v["name"], 64), team, kind, purpose: cl(&v["purpose"], 255), header: cl(&v["header"], 500), created: ms(&v["create_at"]), archived_at: ms(&v["delete_at"]) })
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

/// Why the member count is missing, in a few words.
fn stats_reason(e: &str) -> String {
    if e.starts_with("403") { "no permission".into() } else { cl(&json!(e), 60) }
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
            let n = c.get_value(&format!("/channels/{id}/stats")).map_err(|e| stats_reason(&e.to_string())).and_then(|v| members(&v)); // best effort
            Ok(Ans::Members(id.to_string(), n))
        }
    }
}

#[derive(Default)]
pub struct ChannelsState {
    /// Counts requests; only the answer with the newest list number (or detail number) is used.
    seq: u64,
    list_seq: u64,
    detail_seq: u64,
    started: bool,
    q: Query,
    term_edit: String,
    rows: Vec<Row>,
    more: bool,
    loading: bool,
    err: Option<String>,
    open: Option<Row>,
    count: Option<Result<i64, String>>,
}

impl ChannelsState {
    /// Forgets everything (the console closed) but not the count: an answer still on its way carries an older number and is ignored.
    pub fn reset(&mut self) {
        let n = self.seq + 1;
        *self = ChannelsState { seq: n, list_seq: n, detail_seq: n, ..Default::default() };
    }

    fn ask_list(&mut self) -> (u64, Req) {
        self.started = true;
        self.seq += 1;
        self.list_seq = self.seq;
        self.loading = true;
        self.err = None;
        self.more = false;
        self.rows.clear(); // the old page is dropped, not shown under the new query
        (self.seq, Req::List(self.q.clone()))
    }

    fn ask_detail(&mut self, row: Row) -> (u64, Req) {
        self.seq += 1;
        self.detail_seq = self.seq;
        self.count = None;
        let id = row.id.clone();
        self.open = Some(row);
        (self.seq, Req::Members(id))
    }

    /// An answer from the worker.
    pub fn apply(&mut self, seq: u64, r: Result<Ans, String>) {
        match r {
            Ok(Ans::List { rows, more }) if seq == self.list_seq => (self.rows, self.more, self.loading) = (rows, more, false),
            Ok(Ans::Members(id, n)) if seq == self.detail_seq && self.open.as_ref().is_some_and(|o| o.id == id) => self.count = Some(n),
            Err(e) if seq == self.list_seq => (self.err, self.loading) = (Some(e), false),
            Err(e) if seq == self.detail_seq && self.open.is_some() => self.count = Some(Err(cl(&json!(e), 60))),
            _ => {} // an older query
        }
    }

    /// Fixture rows for the screenshot harness (demo mode sends no requests).
    pub fn demo(&mut self) {
        let chans = [("Town Square", "town-square", "O", "Engineering", "Company-wide announcements", 0), ("Off-Topic", "off-topic", "O", "Engineering", "Water cooler chat", 0), ("Release planning", "release-planning", "P", "Engineering", "Dates and blockers", 0), ("Design reviews", "design-reviews", "P", "Design", "", 0), ("Hiring", "hiring", "P", "Leadership", "Open roles", 0), ("Old project", "old-project", "O", "Support", "Closed in 2025", 1_797_000_000_000i64)];
        self.rows = chans.iter().enumerate().filter_map(|(i, (d, n, t, team, p, off))| row(&json!({"id": format!("c{i}"), "display_name": d, "name": n, "type": t, "team_display_name": team, "purpose": p, "delete_at": off, "create_at": 1_700_000_000_000i64}))).collect();
        self.started = true;
    }
}

fn combo<T: Copy + PartialEq>(ui: &mut egui::Ui, salt: &str, cur: &mut T, items: [(T, &str); 3]) -> bool {
    let mut changed = false;
    egui::ComboBox::from_id_salt(salt).selected_text(items.iter().find(|(k, _)| k == cur).map_or("", |(_, l)| l)).show_ui(ui, |ui| {
        for (k, l) in items {
            changed |= ui.selectable_value(cur, k, l).clicked();
        }
    });
    changed
}

/// The page. Returns the request to send, if one is due.
pub fn view(ui: &mut egui::Ui, st: &mut ChannelsState, twelve: bool) -> Option<(u64, Req)> {
    ui.heading("Channels");
    ui.label(RichText::new("Read-only: channels are listed and shown here, not changed.").color(pal().muted));
    ui.add_space(6.0);
    if st.open.is_some() {
        return detail_view(ui, st, twelve);
    }
    let mut ask = !st.started;
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut st.term_edit).hint_text("Search name or purpose").char_limit(TERM_MAX).desired_width(220.0));
        if (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.button("Search").clicked() {
            st.q.term = st.term_edit.trim().to_string();
            (st.q.page, ask) = (0, true);
        }
        let kinds = [(Kind::Any, "Any type"), (Kind::Public, "Public"), (Kind::Private, "Private")];
        let states = [(Archived::Any, "Any status"), (Archived::Active, "Active"), (Archived::Only, "Archived")];
        if combo(ui, "admin_channels_kind", &mut st.q.kind, kinds) | combo(ui, "admin_channels_archived", &mut st.q.archived, states) {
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
        ui.label(RichText::new(if st.q.page > 0 { "No more channels." } else { "No channels match." }).color(pal().muted));
    } else {
        let from = st.q.page as usize * PER_PAGE;
        ui.label(RichText::new(format!("Showing {} to {}", from + 1, from + st.rows.len())).color(pal().muted));
    }
    ui.add_space(4.0);
    if !st.rows.is_empty()
        && let Some(row) = channels_table(ui, st)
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

fn status(r: &Row) -> &'static str {
    if r.archived_at > 0 { "Archived" } else { "Active" }
}

fn channels_table(ui: &mut egui::Ui, st: &ChannelsState) -> Option<Row> {
    let line = |r: &Row| Line {
        cells: vec![title(r).into(), dash(&r.name).into(), dash(&r.team).into(), r.kind.into(), status(r).into(), dash(&r.purpose).into()],
        dim: r.archived_at > 0,
        hover: format!("{} (~{}), {}", title(r), r.name, dash(&r.team)),
        label: format!("{}, {}, {}, {}. Opens the channel", title(r), dash(&r.team), r.kind.to_lowercase(), status(r).to_lowercase()),
    };
    table(ui, "admin_channels_rows", &["Channel", "Web name", "Team", "Type", "Status", "Purpose"], &COLS, &st.rows, line).map(|i| st.rows[i].clone())
}

fn detail_view(ui: &mut egui::Ui, st: &mut ChannelsState, twelve: bool) -> Option<(u64, Req)> {
    if ui.button("‹ Back to channels").clicked() {
        (st.open, st.count) = (None, None);
        return None;
    }
    ui.add_space(6.0);
    let r = st.open.as_ref()?;
    ui.label(RichText::new(title(r)).heading());
    if r.archived_at > 0 {
        ui.colored_label(pal().danger, format!("Archived {}", when(r.archived_at, twelve)));
    }
    ui.add_space(6.0);
    let count = match &st.count {
        None => "Loading…".to_string(),
        Some(Err(why)) => format!("Not available ({why})"),
        Some(Ok(n)) => n.to_string(),
    };
    let lines = [("Name", dash(&r.display_name).to_string()), ("Web name", dash(&r.name).to_string()), ("Team", dash(&r.team).to_string()), ("Type", r.kind.to_string()), ("Purpose", dash(&r.purpose).to_string()), ("Header", dash(&r.header).to_string()), ("Members", count), ("Created", day(r.created))];
    egui::Grid::new("admin_channel_detail").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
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
        assert_eq!(stats_reason("403 Forbidden: x"), "no permission");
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
        assert!(s.count.is_none());
        s.apply(d2, Ok(Ans::Members("other".into(), Ok(3))));
        assert!(s.count.is_none(), "another channel's count is not shown");
        s.apply(d2, Ok(Ans::Members("new1".into(), Ok(3))));
        assert_eq!(s.count, Some(Ok(3)));
        let (d3, _) = s.ask_detail(row(&json!({"id": "new1"})).unwrap());
        s.open = None; // Back to channels
        s.apply(d3, Err("boom".into()));
        assert!(s.count.is_none());
    }

    #[test]
    fn the_page_draws_in_every_state() {
        let ctx = egui::Context::default();
        let mut s = ChannelsState::default();
        let run = |s: &mut ChannelsState| {
            let mut asked = None;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| asked = view(ui, s, false).map(|(n, _)| n));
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
