// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Incoming Webhooks, Outgoing Webhooks and Slash Commands pages: a team's list, one open object with its secret masked, the create and
//! edit form, and the confirmation every change goes through. Data and requests are in `hooks.rs`.
use super::confirm::Confirm;
use super::crud::{self, Entry, MASK, Page};
use super::hooks::{Ans, Detail, FORBIDDEN, Input, Kind, Query, Req, Row, Write, blank, complete};
use super::list::{self, Item, Line, dash, friendly, table, col};
use crate::settings::pal;
use eframe::egui::{self, RichText};
use std::collections::HashSet;

impl Item for Row {
    fn id(&self) -> &str {
        &self.id
    }
}

impl Entry<Row> for Detail {
    fn row(&self) -> Row {
        self.row.clone()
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
        let was = d.map_or_else(|| blank(kind), |d| d.values.clone());
        Form { edit: d.map(|d| (d.row.id.clone(), d.stamp)), values: was.clone(), was }
    }

    /// What would be sent: everything for a new object, only the changed fields for an edit.
    fn changes(&self, kind: Kind) -> Vec<(&'static str, String)> {
        let changed = |i: usize| self.edit.is_none() || self.values[i].trim() != self.was[i].trim();
        kind.fields().iter().enumerate().filter(|(i, _)| changed(*i)).map(|(i, f)| (f.key, self.values[i].clone())).collect()
    }

    /// May be sent: a new object needs its required fields; an edit only must not empty one it changes (a field that could not be read, such as
    /// a private channel's name, stays as it is when left empty).
    fn ready(&self, kind: Kind) -> bool {
        match self.edit {
            None => complete(kind, &self.values),
            Some(_) => {
                let changes = self.changes(kind);
                !changes.is_empty() && changes.iter().all(|(k, v)| !v.trim().is_empty() || !kind.fields().iter().any(|f| f.key == *k && f.required))
            }
        }
    }
}

#[derive(Default)]
pub struct State {
    kind: Kind,
    /// Asked once per opening of the console.
    teams_asked: bool,
    teams: Option<Result<Vec<(String, String)>, String>>,
    team: String,
    page: Page<Row, Write, Detail>,
    form: Option<Form>,
    /// The page and team the last change was sent from.
    sent_from: (Kind, String),
    /// Where the server refused a change (no permission): that team's page of that kind is read-only until the next sign-in.
    refused: HashSet<(Kind, String)>,
    /// The open secret is shown in clear.
    reveal: bool,
}

impl State {
    /// The console closed: everything held (and with it every secret) is dropped. A change on its way and a refusal stay.
    pub fn reset(&mut self) {
        self.page.reset();
        *self = State { page: std::mem::take(&mut self.page), sent_from: std::mem::take(&mut self.sent_from), refused: std::mem::take(&mut self.refused), ..Default::default() };
    }

    /// The console shows page `id`: leaving these pages drops what they held, so that nothing (a revealed secret least of all) is there on return.
    pub fn shown_page(&mut self, id: &str) {
        if Kind::from_page(id).is_none() && self.teams_asked {
            self.reset();
        }
    }

    /// Something typed in the form.
    pub fn drafts(&self) -> bool {
        self.form.as_ref().is_some_and(|f| f.values != f.was)
    }

    /// Back to the list. False: it was showing.
    pub fn back(&mut self) -> bool {
        let was = self.form.is_some() || self.page.pager.open.is_some();
        if self.form.take().is_none() {
            self.page.back();
            self.leave_item();
        }
        was
    }

    fn leave_item(&mut self) {
        (self.form, self.reveal) = (None, false);
        self.page.quiet();
    }

    fn switch(&mut self, kind: Kind, team: String) {
        if kind != self.kind || team != self.team {
            (self.kind, self.team) = (kind, team);
            self.leave_item();
            self.page.pager.reset();
        }
    }

    /// An answer from the worker. True when the server refused a change, so that my permissions are read again.
    pub fn apply(&mut self, seq: u64, r: Result<Ans, String>) -> bool {
        let r = match r {
            Ok(Ans::Teams(t)) => {
                self.teams = Some(Ok(t));
                return false;
            }
            Err(e) if seq == 0 => {
                self.teams = Some(Err(e));
                return false;
            }
            Ok(Ans::List { rows, more }) => Ok(crud::Ans::List { rows, more }),
            Ok(Ans::Detail(d)) => Ok(crud::Ans::Detail(d)),
            // (one of another kind is never shown here, whatever its id)
            Ok(Ans::Wrote { done, detail }) => Ok(crud::Ans::Wrote { done, row: detail.filter(|d| d.kind == self.kind), secret: None }),
            Ok(Ans::Unsure(e)) => Ok(crud::Ans::Unsure(e)),
            Err(e) => Err(e),
        };
        // a create belongs to the list; anything else to the open entry, whose form this is
        let here = self.sent_from.0 == self.kind && self.sent_from.1 == self.team;
        let shown = here.then(|| self.page.pager.open.as_ref().map_or_else(String::new, |o| o.id.clone()));
        let Some(done) = self.page.apply(seq, r, shown.as_deref(), |e| friendly(e, FORBIDDEN)) else { return false };
        if done.close_form {
            (self.form, self.reveal) = (None, false);
        }
        if done.refused {
            self.refused.insert(self.sent_from.clone());
        }
        done.refused
    }

    /// The confirmation, over the console window. Returns the request once confirmed; `may` is asked again at the click.
    pub fn show_confirm(&mut self, ui: &mut egui::Ui, may: bool) -> Option<(u64, Req)> {
        let (seq, req) = self.page.show_confirm(ui, may && !self.read_only())?;
        self.sent_from = (self.kind, self.team.clone());
        Some((seq, self.request(req)))
    }

    /// A request of the shared page, for this kind and team.
    fn request(&self, r: crud::Req<Write>) -> Req {
        match r {
            crud::Req::List(q) => Req::List(Query { kind: self.kind, team: self.team.clone(), term: q.term, page: q.page }),
            crud::Req::Detail(id) => Req::Detail(self.kind, id),
            crud::Req::Write(w) => Req::Write(w),
        }
    }

    fn read_only(&self) -> bool {
        self.refused.contains(&(self.kind, self.team.clone()))
    }

    pub fn confirm_open(&self) -> bool {
        self.page.confirm_open()
    }

    /// Screenshot scenes: the first object of the page opened.
    #[cfg(any(test, feature = "demo"))]
    pub fn demo(&mut self, kind: Kind, open: bool) {
        (self.teams_asked, self.kind, self.team) = (true, kind, "teamdemo".into());
        self.apply(0, super::hooks::demo_answer(&Req::Teams));
        let answer = |st: &mut State, due| {
            let (seq, r) = st.page.request(due);
            st.apply(seq, super::hooks::demo_answer(&st.request(r)));
        };
        let due = self.page.pager.ask_list();
        answer(self, due);
        if let Some(r) = self.page.pager.rows.first().cloned().filter(|_| open) {
            let due = self.page.pager.ask_detail(r);
            answer(self, due);
        }
    }

    fn team_name(&self) -> String {
        let found = self.teams.as_ref().and_then(|t| t.as_ref().ok()).and_then(|t| t.iter().find(|(id, _)| *id == self.team));
        found.map_or_else(String::new, |(_, n)| n.clone())
    }

    fn ask(&mut self, server: &str, verb: &str, name: &str, effect: &str, lines: Vec<String>, w: Write) {
        let object = format!("{} {name} in team {}", self.kind.noun(), self.team_name());
        let c = Confirm::new(server, verb, &object, effect).details(lines);
        let (c, id) = match &w {
            Write::Create { .. } => (c.button("Create"), String::new()),
            Write::Update { id, .. } => (c.button("Save changes"), id.clone()),
            Write::Regenerate { id, .. } => (c.button("Regenerate token"), id.clone()),
            Write::Delete { id, .. } => (c.button("Delete").typed(name), id.clone()),
        };
        self.page.ask(c, w, &id, format!("{} {name}", self.kind.noun()));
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
    // picking another team drops the form, so not while something is typed in it
    ui.add_enabled_ui(!st.drafts(), |ui| ui.horizontal_wrapped(|ui| {
        ui.label("Team");
        picked |= list::combo(ui, "admin_hooks_team", "Team", &mut at, &items);
    }));
    if picked {
        let team = teams[at].0.clone();
        st.switch(kind, team);
    }
    let can_write = can_write && !st.read_only();
    st.page.status(ui, can_write);
    if st.form.is_some() || st.page.pager.open.is_some() {
        ui.set_max_width(ui.available_width().min(list::FORM_W));
    }
    if st.form.is_some() {
        form_view(ui, st, server, can_write);
        None
    } else if st.page.pager.open.is_some() {
        detail_view(ui, st, server, can_write);
        None
    } else {
        if can_write && crate::kit::secondary(ui, "Add…", st.page.idle()) {
            st.leave_item();
            st.form = Some(Form::new(None, kind));
        }
        let texts = list::Texts { title: "", what: "entries", hint: "" };
        let line = |ui: &mut egui::Ui, rows: &[Row]| rows_table(ui, rows, kind);
        let out = list::list(ui, &mut st.page.pager, &texts, |_, _| false, |p| p.rows.is_empty().then(|| "None in this team (or none you may see).".to_string()), line);
        out.map(|due| {
            let (seq, req) = st.page.request(due);
            if matches!(req, crud::Req::Detail(_)) {
                st.leave_item();
            }
            (seq, st.request(req))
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
    table(ui, "admin_hooks_rows", &[col(heads[0], 180.0, 1.0, 0), col(heads[1], 180.0, 1.8, 1)], rows, line, None)
}

fn detail_view(ui: &mut egui::Ui, st: &mut State, server: &str, can_write: bool) {
    if ui.button("‹ Back to the list").clicked() {
        st.back();
        return;
    }
    ui.add_space(6.0);
    let Some(d) = list::loaded(ui, &st.page.pager.detail) else { return };
    let (kind, idle) = (st.kind, st.page.idle());
    ui.label(RichText::new(&d.row.name).heading());
    ui.add_space(6.0);
    let lines = kind.fields().iter().zip(&d.values).map(|(f, v)| {
        let shown = match f.input {
            Input::Channel if d.channel_unread => "(could not be read)".to_string(),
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
    ui.horizontal_wrapped(|ui| {
        edit = crate::kit::secondary(ui, "Edit…", idle);
        regenerate = kind != Kind::Incoming && crate::kit::secondary(ui, "Regenerate token…", idle);
        delete = crate::kit::danger(ui, "Delete…", idle);
    });
    if edit {
        st.form = Some(Form::new(Some(d), kind));
        st.reveal = false;
        st.page.quiet();
    } else if regenerate {
        st.ask(server, "Regenerate the token of", &name, "The old token stops working at once; whatever checks it must be given the new one.", vec![], Write::Regenerate { kind, id, stamp });
    } else if delete {
        st.ask(server, "Delete", &name, "It is removed for good, and whatever uses it stops working.", vec![], Write::Delete { kind, id, stamp });
    }
}

fn form_view(ui: &mut egui::Ui, st: &mut State, server: &str, can_write: bool) {
    let (kind, idle) = (st.kind, st.page.idle());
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
                ui.horizontal_wrapped(|ui| {
                    ui.label(f.label);
                    let mut cur = c.iter().position(|x| x.0 == v).unwrap_or(0);
                    let items: Vec<(usize, &str)> = c.iter().enumerate().map(|(n, x)| (n, x.1)).collect();
                    if list::combo(ui, f.key, f.label, &mut cur, &items) {
                        *v = c[cur].0.to_string();
                    }
                });
            }
            Input::Lines => drop(crate::kit::Field::new(f.label, v).rows(3).max(f.max).show(ui)),
            Input::Line | Input::Channel => drop(crate::kit::Field::new(f.label, v).max(f.max).show(ui)),
        }
        ui.add_space(4.0);
    }
    if form.edit.is_some() && st.page.pager.detail.as_ref().is_some_and(|d| d.as_ref().is_ok_and(|d| d.channel_unread)) {
        ui.label(RichText::new("The current channel could not be read: leave the channel empty to keep it.").color(pal().muted));
    }
    let changes = form.changes(kind);
    let ok = idle && can_write && form.ready(kind);
    let (mut save, mut cancel) = (false, false);
    ui.horizontal_wrapped(|ui| {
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
                let name = st.page.pager.open.as_ref().map_or_else(String::new, |r| r.name.clone());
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
            assert!(st.page.pager.detail.is_none() && !st.reveal);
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
        let mut st = State { kind: Kind::Command, team: "t1".into(), ..Default::default() };
        let seq = sent(&mut st, "c1");
        st.reset();
        assert!(!st.page.idle(), "closing the console allows no second write");
        assert!(st.apply(seq, Err("403 Forbidden: no".into())));
        assert!(st.page.idle() && matches!(st.page.notice(), Some(Err(m)) if m.starts_with("slash command N") && m.contains(FORBIDDEN)));
        st.reset();
        for (kind, team, locked) in [(Kind::Command, "t1", true), (Kind::Command, "t2", false), (Kind::Incoming, "t1", false)] {
            (st.kind, st.team) = (kind, team.into());
            assert_eq!(st.read_only(), locked, "only where the server refused");
        }
    }

    #[test]
    fn a_confirmed_change_is_not_sent_where_the_server_refused_one() {
        for refused in [false, true] {
            let mut st = State { kind: Kind::Command, team: "t1".into(), ..Default::default() };
            st.ask("s", "Create", "N", "e", vec![], Write::Create { kind: Kind::Command, team: "t1".into(), values: vec![] });
            if refused {
                st.refused.insert((Kind::Command, "t1".into()));
            }
            let ctx = egui::Context::default();
            let key = |key, pressed| egui::Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Default::default() };
            let mut sent = None;
            // Tab to Close, Cancel and the button, Enter
            for k in [None, Some(egui::Key::Tab), Some(egui::Key::Tab), Some(egui::Key::Tab), Some(egui::Key::Enter)] {
                let events = k.map(|k| vec![key(k, true), key(k, false)]).unwrap_or_default();
                let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| sent = st.show_confirm(ui, true));
                out.textures_delta.clear();
            }
            assert!(!st.confirm_open(), "the button was pressed");
            assert_eq!((sent.is_some(), st.page.notice().is_some()), (!refused, refused));
        }
    }

    /// A delete of `id` on its way (an empty id: a create).
    fn sent(st: &mut State, id: &str) -> u64 {
        let (kind, team) = (st.kind, st.team.clone());
        let w = if id.is_empty() { Write::Create { kind, team, values: vec![] } } else { Write::Delete { kind, id: id.into(), stamp: 7 } };
        let what = format!("{} N", kind.noun());
        (st.sent_from.0, st.sent_from.1) = (kind, st.team.clone());
        st.page.sent_as(w, id, &what)
    }

    fn wrote(done: &'static str, id: &str) -> Result<Ans, String> {
        Ok(Ans::Wrote { done, detail: Some(Box::new(detail(Kind::Outgoing, id))) })
    }

    fn outgoing() -> State {
        State { kind: Kind::Outgoing, team: "teamdemo".into(), teams_asked: true, ..Default::default() }
    }

    #[test]
    fn a_late_answer_touches_only_its_own_entry() {
        let mut st = outgoing();
        let seq = sent(&mut st, "");
        st.apply(seq, wrote("Created.", "o1"));
        assert!(st.page.pager.open.as_ref().is_some_and(|o| o.id == "o1"), "the new one opens from the list");
        let seq = sent(&mut st, "o1");
        st.apply(seq, Ok(Ans::Wrote { done: "Deleted.", detail: None }));
        assert!(st.page.pager.open.is_none() && st.page.pager.detail.is_none());
        // another entry is opened while a change is on its way
        for written in ["", "o1"] {
            let seq = sent(&mut st, written);
            let other = detail(Kind::Outgoing, "o2");
            (st.page.pager.open, st.page.pager.detail, st.reveal) = (Some(other.row.clone()), Some(Ok(other)), true);
            st.apply(seq, wrote("Saved.", "o1"));
            assert!(st.page.pager.open.as_ref().is_some_and(|o| o.id == "o2") && st.reveal);
            assert_eq!(st.page.notice(), Some(&Ok("Saved. (outgoing webhook N)".into())));
            (st.page.pager.open, st.page.pager.detail) = (None, None);
        }
        let seq = sent(&mut st, "o1");
        st.switch(Kind::Command, "teamdemo".into());
        st.apply(seq, wrote("Saved.", "o1"));
        assert!(st.page.pager.open.is_none(), "an answer for another page does not open there");
    }

    #[test]
    fn a_lost_answer_says_it_may_have_happened_and_goes_back_to_a_fresh_list() {
        for written in ["", "o1"] {
            let mut st = outgoing();
            let seq = sent(&mut st, written);
            if written.is_empty() {
                st.form = Some(Form::new(None, Kind::Outgoing));
            } else {
                let d = detail(Kind::Outgoing, written);
                (st.page.pager.open, st.page.pager.detail) = (Some(d.row.clone()), Some(Ok(d)));
            }
            st.page.pager.fill(vec![]);
            st.apply(seq, Ok(Ans::Unsure("timeout".into())));
            assert!(matches!(st.page.notice(), Some(Err(m)) if m.contains("may have been made")));
            assert!(st.form.is_none() && st.page.pager.open.is_none() && st.page.idle());
            let ctx = egui::Context::default();
            st.teams = Some(Ok(vec![("teamdemo".into(), "T".into())]));
            assert!(matches!(frame(&ctx, &mut st, Kind::Outgoing).0, Some(Req::List(_))), "the list is read again");
        }
    }

    #[test]
    fn leaving_the_pages_drops_the_secret_the_form_and_the_notice() {
        let mut st = State::default();
        st.demo(Kind::Command, true);
        let seq = sent(&mut st, "gone");
        st.apply(seq, Ok(Ans::Wrote { done: "x", detail: None }));
        st.reveal = true;
        assert!(st.page.notice().is_some());
        st.form = Some(Form::new(None, Kind::Command));
        st.shown_page("outgoing_hooks");
        assert!(st.page.pager.detail.is_some(), "another of these pages: `view` handles that");
        st.shown_page("users");
        assert!(!st.reveal && st.page.pager.detail.is_none() && st.page.pager.open.is_none() && st.form.is_none() && st.page.notice().is_none() && !st.teams_asked);
    }

    #[test]
    fn an_edit_is_not_blocked_by_a_channel_name_that_could_not_be_read() {
        for kind in [Kind::Incoming, Kind::Outgoing] {
            let d = Detail::new(kind, json!({"id": "h1", "channel_id": "c1", "callback_urls": ["https://x"]}), String::new()).unwrap();
            let mut f = Form::new(Some(&d), kind);
            assert!(!f.ready(kind), "nothing changed yet");
            f.values[0] = "New title".into();
            assert!(f.ready(kind));
        }
        let d = Detail::new(Kind::Incoming, json!({"id": "h1"}), "town".into()).unwrap();
        let mut f = Form::new(Some(&d), Kind::Incoming);
        f.values[2].clear();
        assert!(!f.ready(Kind::Incoming), "a required field is not emptied");
        assert!(!Form::new(None, Kind::Incoming).ready(Kind::Incoming));
    }

    #[test]
    fn a_refusal_keeps_the_form_and_an_answer_for_another_page_leaves_this_one_alone() {
        let mut st = outgoing();
        let d = detail(Kind::Outgoing, "o1");
        st.form = Some(Form::new(Some(&d), Kind::Outgoing));
        (st.page.pager.open, st.page.pager.detail) = (Some(d.row.clone()), Some(Ok(d)));
        let seq = sent(&mut st, "o1");
        st.apply(seq, Err("400 Bad Request: no".into()));
        assert!(st.form.is_some() && st.page.pager.open.is_some());
        for id in ["", "o1"] {
            let seq = sent(&mut st, id);
            st.switch(Kind::Command, "teamdemo".into());
            st.form = Some(Form::new(None, Kind::Command));
            st.apply(seq, Ok(Ans::Unsure("timeout".into())));
            assert!(st.form.is_some() && st.page.notice().is_some());
            st.switch(Kind::Outgoing, "teamdemo".into());
        }
    }
}
