// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Incoming Webhooks, Outgoing Webhooks and Slash Commands pages: a team's list, one open object with its secret masked, the create and
//! edit form, and the confirmation every change goes through. Data and requests are in `hooks.rs`.
use super::confirm::{Answer, Confirm};
use super::hooks::{Ans, Detail, FORBIDDEN, Input, Kind, Query, Req, Row, Write, blank, complete};
use super::list::{self, Ask, Item, Line, Pager, dash, friendly, table};
use crate::settings::pal;
use eframe::egui::{self, RichText};

const MASK: &str = "••••••••••••";
/// Write requests are numbered apart from the pager's reads.
const WRITES: u64 = 1 << 62;

impl list::Paged for Query {
    fn parts(&mut self) -> (&mut String, &mut u32) {
        (&mut self.term, &mut self.page)
    }
}

impl Item for Row {
    fn id(&self) -> &str {
        &self.id
    }
}

/// The open create or edit form.
struct Form {
    /// (id, `update_at`) when editing.
    edit: Option<(String, i64)>,
    was: Vec<String>,
    values: Vec<String>,
}

impl Form {
    fn new(d: Option<&Detail>, kind: Kind) -> Form {
        let was = d.map_or_else(|| blank(kind), Detail::values);
        Form { edit: d.map(|d| (d.row.id.clone(), d.stamp)), values: was.clone(), was }
    }

    /// What would be sent: everything for a new object, only the changed fields for an edit.
    fn changes(&self, kind: Kind) -> Vec<(&'static str, String)> {
        let changed = |i: usize| self.edit.is_none() || self.values[i].trim() != self.was[i].trim();
        kind.fields().iter().enumerate().filter(|(i, _)| changed(*i)).map(|(i, f)| (f.key, self.values[i].clone())).collect()
    }
}

#[derive(Default)]
pub struct State {
    kind: Kind,
    /// Asked once per opening of the console.
    teams_asked: bool,
    teams: Option<Result<Vec<(String, String)>, String>>,
    team: String,
    pager: Pager<Query, Row, Detail>,
    form: Option<Form>,
    confirm: Option<(Confirm, Write)>,
    /// The change on its way: no second one until it is answered.
    writing: Option<u64>,
    writes: u64,
    /// The server refused a change (no permission): read-only until the next sign-in.
    refused: bool,
    notice: Option<Result<String, String>>,
    /// The open secret is shown in clear.
    reveal: bool,
}

impl State {
    /// The console closed: everything held (and with it every secret) is dropped. A change on its way and a refusal stay.
    pub fn reset(&mut self) {
        let mut pager = std::mem::take(&mut self.pager);
        pager.reset();
        *self = State { pager, writing: self.writing, writes: self.writes, refused: self.refused, ..Default::default() };
    }

    fn leave_item(&mut self) {
        (self.form, self.confirm, self.notice, self.reveal) = (None, None, None, false);
    }

    fn switch(&mut self, kind: Kind, team: String) {
        if kind != self.kind || team != self.team {
            (self.kind, self.team) = (kind, team);
            self.leave_item();
            self.pager.reset();
        }
    }

    /// An answer from the worker. True when the server refused a change, so that my permissions are read again.
    pub fn apply(&mut self, seq: u64, r: Result<Ans, String>) -> bool {
        if self.writing == Some(seq) {
            self.writing = None;
            return self.wrote(r);
        }
        match r {
            Ok(Ans::Teams(t)) => self.teams = Some(Ok(t)),
            Ok(Ans::List { rows, more }) => self.pager.listed(seq, rows, more, false),
            Ok(Ans::Detail(d)) => self.pager.found(seq, &d.row.id.clone(), Ok(*d)),
            Ok(Ans::Wrote { .. }) => {}
            Err(e) if seq == 0 => self.teams = Some(Err(e)),
            Err(e) => self.pager.failed(seq, e),
        }
        false
    }

    fn wrote(&mut self, r: Result<Ans, String>) -> bool {
        match r {
            Ok(Ans::Wrote { done, id, detail }) => {
                (self.form, self.reveal) = (None, false);
                self.notice = Some(Ok(done.to_string()));
                match detail.filter(|d| d.kind == self.kind && d.team == self.team) {
                    Some(d) => (self.pager.open, self.pager.detail) = (Some(d.row.clone()), Some(Ok(*d))),
                    None if self.pager.open.as_ref().is_some_and(|o| o.id == id) => (self.pager.open, self.pager.detail) = (None, None),
                    None => {}
                }
                self.pager.restart_list();
                false
            }
            Ok(_) => false,
            Err(e) => {
                let refused = e.starts_with("403");
                self.refused |= refused;
                self.notice = Some(Err(friendly(&e, FORBIDDEN)));
                refused
            }
        }
    }

    /// The confirmation, over the console window. Returns the request once confirmed; `may` is asked again at the click.
    pub fn show_confirm(&mut self, ui: &mut egui::Ui, may: bool) -> Option<(u64, Req)> {
        let (mut c, w) = self.confirm.take()?;
        match c.show(ui) {
            Answer::Pending => self.confirm = Some((c, w)),
            Answer::Cancelled => {}
            Answer::Confirmed if !may || self.refused || self.writing.is_some() => self.notice = Some(Err("Nothing was changed: your permissions changed, or another change is still on its way.".into())),
            Answer::Confirmed => {
                self.writes += 1;
                let seq = WRITES + self.writes;
                (self.writing, self.notice) = (Some(seq), None);
                return Some((seq, Req::Write(Box::new(w))));
            }
        }
        None
    }

    pub fn confirm_open(&self) -> bool {
        self.confirm.is_some()
    }

    /// Screenshot scenes: the first object of the page opened.
    pub fn demo(&mut self, kind: Kind, open: bool) {
        let answer = |st: &mut State, seq, req: &Req| {
            st.apply(seq, super::hooks::demo_answer(req));
        };
        (self.teams_asked, self.kind, self.team) = (true, kind, "teamdemo".into());
        answer(self, 0, &Req::Teams);
        self.pager.q = Query { kind, team: self.team.clone(), ..Default::default() };
        let (seq, _) = self.pager.ask_list();
        answer(self, seq, &Req::List(self.pager.q.clone()));
        if let Some(r) = self.pager.rows.first().cloned().filter(|_| open) {
            let (seq, _) = self.pager.ask_detail(r);
            answer(self, seq, &Req::Detail(kind, "demo1".into()));
        }
    }

    fn team_name(&self) -> String {
        let found = self.teams.as_ref().and_then(|t| t.as_ref().ok()).and_then(|t| t.iter().find(|(id, _)| *id == self.team));
        found.map_or_else(String::new, |(_, n)| n.clone())
    }

    fn ask(&mut self, server: &str, verb: &str, name: &str, effect: &str, lines: Vec<String>, w: Write) {
        let object = format!("{} {name} in team {}", self.kind.noun(), self.team_name());
        let c = Confirm::new(server, verb, &object, effect).details(lines);
        let c = if matches!(w, Write::Delete { .. }) { c.typed(name) } else { c };
        self.confirm = Some((c, w));
    }
}

/// The page. Returns the request to send, if one is due.
pub fn view(ui: &mut egui::Ui, st: &mut State, kind: Kind, server: &str, can_write: bool) -> Option<(u64, Req)> {
    st.switch(kind, st.team.clone());
    ui.heading(match kind {
        Kind::Incoming => "Incoming Webhooks",
        Kind::Outgoing => "Outgoing Webhooks",
        Kind::Command => "Slash Commands",
    });
    let can_write = can_write && !st.refused;
    if !can_write {
        ui.label(RichText::new("Read-only: you may view this page but not change it.").color(pal().muted));
    }
    ui.add_space(6.0);
    if !st.teams_asked {
        st.teams_asked = true;
        return Some((0, Req::Teams));
    }
    let teams = match &st.teams {
        None => {
            ui.label(RichText::new("Loading teams…").color(pal().muted));
            return None;
        }
        Some(Err(e)) => {
            ui.colored_label(pal().danger, e);
            if ui.button("Try again").clicked() {
                st.teams = None;
                return Some((0, Req::Teams));
            }
            return None;
        }
        Some(Ok(t)) if t.is_empty() => {
            ui.label("No teams to show.");
            return None;
        }
        Some(Ok(t)) => t,
    };
    let items: Vec<(usize, &str)> = teams.iter().enumerate().map(|(i, t)| (i, t.1.as_str())).collect();
    let mut at = teams.iter().position(|t| t.0 == st.team).unwrap_or(0);
    let mut picked = st.team.is_empty();
    ui.horizontal(|ui| {
        ui.label("Team");
        picked |= list::combo(ui, "admin_hooks_team", &mut at, &items);
    });
    if picked {
        let team = teams[at].0.clone();
        st.switch(kind, team);
    }
    match &st.notice {
        Some(Ok(m)) => drop(ui.colored_label(pal().accent, m)),
        Some(Err(m)) => drop(ui.colored_label(pal().danger, m)),
        None => {}
    }
    if st.writing.is_some() {
        ui.label(RichText::new("Working…").color(pal().muted));
    }
    if st.form.is_some() {
        form_view(ui, st, server, can_write);
        None
    } else if st.pager.open.is_some() {
        detail_view(ui, st, server, can_write);
        None
    } else {
        if can_write && crate::kit::secondary(ui, "Add…", st.writing.is_none()) {
            st.leave_item();
            st.form = Some(Form::new(None, kind));
        }
        (st.pager.q.kind, st.pager.q.team) = (kind, st.team.clone());
        let texts = list::Texts { title: "", what: "entries", hint: "" };
        let line = |p: &mut Pager<Query, Row, Detail>| p.rows.is_empty().then(|| "None in this team (or none you may see).".to_string());
        let out = list::list(ui, &mut st.pager, &texts, |_, _| false, line, |ui, rows| rows_table(ui, rows, kind));
        out.map(|(seq, ask)| match ask {
            Ask::List(q) => (seq, Req::List(q)),
            Ask::Detail(id) => {
                st.leave_item();
                (seq, Req::Detail(kind, id))
            }
        })
    }
}

fn rows_table(ui: &mut egui::Ui, rows: &[Row], kind: Kind) -> Option<usize> {
    let heads = match kind {
        Kind::Incoming => ["Title", "Description"],
        Kind::Outgoing => ["Title", "Trigger words"],
        Kind::Command => ["Command", "Title"],
    };
    let line = |r: &Row| Line { cells: vec![r.name.clone(), dash(&r.second).to_string()], dim: false, hover: r.name.clone(), label: format!("{}. Opens the {}", r.name, kind.noun()) };
    table(ui, "admin_hooks_rows", &heads, &[0.35, 0.65], rows, line)
}

fn detail_view(ui: &mut egui::Ui, st: &mut State, server: &str, can_write: bool) {
    if ui.button("‹ Back to the list").clicked() {
        (st.pager.open, st.pager.detail) = (None, None);
        st.leave_item();
        return;
    }
    ui.add_space(6.0);
    let Some(d) = list::loaded(ui, &st.pager.detail) else { return };
    let (kind, idle) = (st.kind, st.writing.is_none());
    ui.label(RichText::new(&d.row.name).heading());
    ui.add_space(6.0);
    let values = d.values();
    let lines = kind.fields().iter().zip(&values).map(|(f, v)| {
        let shown = match f.input {
            Input::Flag => list::yes_no(Some(v == "true")).to_string(),
            Input::Choice(c) => c.iter().find(|x| x.0 == v).map_or(v.as_str(), |x| x.1).to_string(),
            _ => dash(v).to_string(),
        };
        (f.label, shown)
    });
    list::grid(ui, "admin_hook_detail", lines);
    ui.add_space(8.0);
    let secret = d.secret(server);
    ui.label(RichText::new(kind.secret_label()).strong());
    ui.horizontal_wrapped(|ui| {
        if secret.is_empty() {
            ui.label("Not sent by the server.");
            return;
        }
        ui.add(egui::Label::new(if st.reveal { secret.as_str() } else { MASK }).wrap());
        if ui.button(if st.reveal { "Hide" } else { "Show" }).clicked() {
            st.reveal = !st.reveal;
        }
        if ui.button("Copy").clicked() {
            ui.ctx().copy_text(secret.clone());
        }
    });
    if !can_write {
        return;
    }
    ui.add_space(8.0);
    let (id, stamp, name) = (d.row.id.clone(), d.stamp, d.row.name.clone());
    let (mut edit, mut regenerate, mut delete) = (false, false, false);
    ui.horizontal(|ui| {
        edit = crate::kit::secondary(ui, "Edit…", idle);
        regenerate = kind != Kind::Incoming && crate::kit::secondary(ui, "Regenerate token…", idle);
        delete = crate::kit::danger(ui, "Delete…", idle);
    });
    if edit {
        st.form = Some(Form::new(Some(d), kind));
        (st.notice, st.reveal) = (None, false);
    } else if regenerate {
        st.ask(server, "Regenerate the token of", &name, "The old token stops working at once; whatever checks it must be given the new one.", vec![], Write::Regenerate { kind, id, stamp });
    } else if delete {
        st.ask(server, "Delete", &name, "It is removed for good, and whatever uses it stops working.", vec![], Write::Delete { kind, id, stamp });
    }
}

fn form_view(ui: &mut egui::Ui, st: &mut State, server: &str, can_write: bool) {
    let (kind, idle) = (st.kind, st.writing.is_none());
    let Some(form) = &mut st.form else { return };
    for (i, f) in kind.fields().iter().enumerate() {
        let v = &mut form.values[i];
        match f.input {
            Input::Flag => {
                let mut on = v == "true";
                crate::kit::switch_row(ui, f.label, "", &mut on);
                *v = on.to_string();
            }
            Input::Choice(c) => {
                ui.horizontal(|ui| {
                    ui.label(f.label);
                    let mut cur = c.iter().position(|x| x.0 == v).unwrap_or(0);
                    let items: Vec<(usize, &str)> = c.iter().enumerate().map(|(n, x)| (n, x.1)).collect();
                    if list::combo(ui, f.key, &mut cur, &items) {
                        *v = c[cur].0.to_string();
                    }
                });
            }
            Input::Lines => drop(crate::kit::Field::new(f.label, v).rows(3).max(f.max).show(ui)),
            Input::Line | Input::Channel => drop(crate::kit::Field::new(f.label, v).max(f.max).show(ui)),
        }
        ui.add_space(4.0);
    }
    let changes = form.changes(kind);
    let ok = idle && can_write && !changes.is_empty() && complete(kind, &form.values);
    let (mut save, mut cancel) = (false, false);
    ui.horizontal(|ui| {
        save = crate::kit::secondary(ui, if form.edit.is_some() { "Save changes…" } else { "Create…" }, ok);
        cancel = crate::kit::secondary(ui, "Cancel", true);
    });
    if cancel {
        st.form = None;
    } else if save {
        let form = st.form.as_ref().expect("drawn above");
        let lines: Vec<String> = changes.iter().filter_map(|(k, v)| kind.fields().iter().find(|f| f.key == *k).filter(|_| form.edit.is_some() || !v.is_empty()).map(|f| format!("{}: {}", f.label, dash(&v.replace('\n', ", "))))).collect();
        match &form.edit {
            Some((id, stamp)) => {
                let (id, stamp) = (id.clone(), *stamp);
                let name = st.pager.open.as_ref().map_or_else(String::new, |r| r.name.clone());
                st.ask(server, "Save changes to", &name, "The fields listed below are changed.", lines, Write::Update { kind, id, stamp, values: changes });
            }
            None => {
                let effect = match kind {
                    Kind::Incoming => "Anyone who has its URL can post to the channel.",
                    Kind::Outgoing => "Matching messages are sent to the callback URLs.",
                    Kind::Command => "Running the command sends what was typed to the request URL.",
                };
                let name = changes.iter().find(|(k, v)| (*k == "trigger" || *k == "display_name") && !v.trim().is_empty()).map_or("(no title)", |c| c.1.trim()).to_string();
                let team = st.team.clone();
                st.ask(server, "Create", &name, effect, lines, Write::Create { kind, team, values: changes });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn detail(kind: Kind, id: &str) -> Detail {
        Detail::new(kind, json!({"id": id, "team_id": "teamdemo", "update_at": 7, "display_name": "N", "token": "SECRETTOKEN"}), "town".into()).unwrap()
    }

    fn frame(ctx: &egui::Context, st: &mut State, kind: Kind) -> (Option<Req>, String) {
        let mut req = None;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| req = view(ui, st, kind, "https://chat.example.com", true).map(|r| r.1));
        out.textures_delta.clear();
        let text = out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect::<Vec<_>>().join("\n");
        (req, text)
    }

    #[test]
    fn a_secret_is_drawn_only_after_show() {
        for kind in [Kind::Incoming, Kind::Outgoing, Kind::Command] {
            let ctx = egui::Context::default();
            let mut st = State::default();
            st.demo(kind, true);
            let (req, _) = frame(&ctx, &mut st, kind);
            assert!(req.is_none());
            let (_, text) = frame(&ctx, &mut st, kind);
            assert!(text.contains(MASK) && !text.contains("demotoken") && !text.contains("/hooks/demo1"), "{text}");
            st.reveal = true;
            let (_, text) = frame(&ctx, &mut st, kind);
            assert!(text.contains(if kind == Kind::Incoming { "/hooks/demo1" } else { "demotoken" }));
            st.reset();
            assert!(st.pager.detail.is_none() && !st.reveal);
        }
    }

    #[test]
    fn a_page_asks_for_teams_then_the_list_and_switching_forgets() {
        let ctx = egui::Context::default();
        let mut st = State::default();
        assert!(matches!(frame(&ctx, &mut st, Kind::Incoming).0, Some(Req::Teams)));
        st.apply(0, Ok(Ans::Teams(vec![("t1".into(), "One".into())])));
        assert!(matches!(frame(&ctx, &mut st, Kind::Incoming).0, Some(Req::List(q)) if q.team == "t1"));
        st.form = Some(Form::new(None, Kind::Incoming));
        assert!(matches!(frame(&ctx, &mut st, Kind::Command).0, Some(Req::List(q)) if q.kind == Kind::Command));
        assert!(st.form.is_none());
    }

    #[test]
    fn edits_send_only_what_changed() {
        let d = detail(Kind::Command, "c1");
        let mut f = Form::new(Some(&d), Kind::Command);
        assert!(f.changes(Kind::Command).is_empty());
        f.values[2] = "go".into();
        assert_eq!(f.changes(Kind::Command), [("trigger", "go".to_string())]);
        assert_eq!(Form::new(None, Kind::Command).changes(Kind::Command).len(), Kind::Command.fields().len());
    }

    #[test]
    fn a_refused_write_makes_the_page_read_only_and_writes_are_one_at_a_time() {
        let mut st = State { writing: Some(WRITES + 1), ..Default::default() };
        st.reset();
        assert_eq!(st.writing, Some(WRITES + 1), "closing the console allows no second write");
        assert!(st.apply(WRITES + 1, Err("403 Forbidden: no".into())));
        assert!(st.writing.is_none() && st.refused && st.notice == Some(Err(FORBIDDEN.into())));
        st.reset();
        assert!(st.refused);
    }

    #[test]
    fn a_write_answer_opens_the_result_only_in_its_own_list() {
        let mut st = State { kind: Kind::Outgoing, team: "teamdemo".into(), writing: Some(WRITES + 1), ..Default::default() };
        st.apply(WRITES + 1, Ok(Ans::Wrote { done: "Created.", id: String::new(), detail: Some(Box::new(detail(Kind::Outgoing, "o1"))) }));
        assert!(st.pager.open.is_some() && !st.reveal);
        st.writing = Some(WRITES + 2);
        st.apply(WRITES + 2, Ok(Ans::Wrote { done: "Deleted.", id: "o1".into(), detail: None }));
        assert!(st.pager.open.is_none() && st.pager.detail.is_none());
        st.switch(Kind::Command, "teamdemo".into());
        st.writing = Some(WRITES + 3);
        st.apply(WRITES + 3, Ok(Ans::Wrote { done: "Saved.", id: "o1".into(), detail: Some(Box::new(detail(Kind::Outgoing, "o1"))) }));
        assert!(st.pager.open.is_none(), "an answer for another page does not open there");
    }
}
