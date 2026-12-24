// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Bot Accounts page, and on the Users page "Add user" and "Revoke all users' sessions". Every change is confirmed first. A new token is
//! held in memory only until "Done" or until the page is left, and drawn masked.
use super::accounts::{Ans, Bot, Query, Req, Write, demo_answer, refusal};
use super::actions::Secret;
use super::confirm::{Answer, Confirm};
use super::list::{self, Ask, Item, Line, Pager, dash, table, col};
use crate::settings::pal;
use eframe::egui::{self, RichText};

const MASK: &str = "••••••••••••";
/// Write requests are numbered apart from the pager's reads.
const WRITES: u64 = 1 << 62;
/// (server name, label, the server's longest).
const BOT_FIELDS: [(&str, &str, usize); 3] = [("username", "Username", 64), ("display_name", "Display name", 64), ("description", "Description", 1024)];
const USER_FIELDS: [(&str, usize); 4] = [("Email", 128), ("Username", 64), ("First name", 64), ("Last name", 64)];

impl list::Paged for Query {
    fn parts(&mut self) -> (&mut String, &mut u32) {
        (&mut self.term, &mut self.page)
    }
}

impl Item for Bot {
    fn id(&self) -> &str {
        &self.id
    }
}

struct BotForm {
    /// (id, `update_at`) when editing.
    edit: Option<(String, i64)>,
    was: [String; 3],
    values: [String; 3],
}

impl BotForm {
    fn new(b: Option<&Bot>) -> BotForm {
        let was = b.map_or_else(Default::default, |b| [b.username.clone(), b.name.clone(), b.description.clone()]);
        BotForm { edit: b.map(|b| (b.id.clone(), b.stamp)), values: was.clone(), was }
    }

    /// What would be sent: the filled fields of a new bot, the changed ones of an edit.
    fn changes(&self) -> Vec<(&'static str, String)> {
        let send = |i: usize| if self.edit.is_some() { self.values[i].trim() != self.was[i].trim() } else { !self.values[i].trim().is_empty() };
        (0..3).filter(|&i| send(i)).map(|i| (BOT_FIELDS[i].0, self.values[i].clone())).collect()
    }

    fn ready(&self) -> bool {
        !self.values[0].trim().is_empty() && !self.changes().is_empty()
    }
}

#[derive(Default)]
struct UserForm {
    values: [String; 4],
    password: Secret,
}

struct Sent {
    seq: u64,
    what: String,
    /// The bot it changes (empty: a new one); `None` for a change from the Users page.
    bot: Option<String>,
}

#[derive(Default)]
pub struct State {
    pager: Pager<Query, Bot, Bot>,
    form: Option<BotForm>,
    user: Option<UserForm>,
    token_name: String,
    /// (whose, the token): shown until "Done".
    token: Option<(String, Secret)>,
    reveal: bool,
    /// The token has been on screen, so leaving the page drops it.
    seen: bool,
    confirm: Option<(Confirm, Write)>,
    /// The change on its way: no second one until it is answered.
    writing: Option<Sent>,
    writes: u64,
    notice: Option<Result<String, String>>,
}

impl State {
    /// The console closed or my permissions went: drop everything typed or secret. A change on its way stays, and so does a token nobody
    /// has seen yet (only signing out drops that: it cannot be fetched again).
    pub fn reset(&mut self) {
        let mut pager = std::mem::take(&mut self.pager);
        pager.reset();
        let token = self.token.take().filter(|_| !self.seen);
        *self = State { pager, token, writing: self.writing.take(), writes: self.writes, ..Default::default() };
    }

    /// The console shows page `id`.
    pub fn shown_page(&mut self, id: &str) {
        if id != "users" {
            self.user = None;
        }
        if id != "bots" {
            self.form = None;
            if std::mem::take(&mut self.seen) {
                (self.token, self.reveal) = (None, false);
            }
        }
    }

    /// Something typed in the new-user form.
    pub fn user_draft(&self) -> bool {
        self.user.as_ref().is_some_and(|f| !f.password.0.is_empty() || f.values.iter().any(|v| !v.is_empty()))
    }

    /// Something typed in the bot form.
    pub fn bot_draft(&self) -> bool {
        self.form.as_ref().is_some_and(|f| f.values != f.was)
    }

    /// A new token is on screen: it cannot be shown again.
    pub fn token_shown(&self) -> bool {
        self.token.is_some() && self.seen
    }

    pub fn drafts(&self) -> bool {
        self.user_draft() || self.bot_draft() || self.token_shown()
    }

    pub fn close_user_form(&mut self) {
        self.user = None;
    }

    /// Back to the list. False: it was showing.
    pub fn back(&mut self) -> bool {
        if self.form.take().is_some() {
            return true;
        }
        self.pager.detail = None;
        self.pager.open.take().is_some()
    }

    pub fn discard_token(&mut self) {
        if self.seen {
            (self.token, self.reveal, self.seen) = (None, false, false);
        }
    }

    /// Drop what was typed, and the token that was seen.
    pub fn discard(&mut self) {
        (self.user, self.form) = (None, None);
        self.discard_token();
    }

    /// The new-user form is open: it takes the Users page's place.
    pub fn adding_user(&self) -> bool {
        self.user.is_some()
    }

    pub fn confirm_open(&self) -> bool {
        self.confirm.is_some()
    }

    /// An answer from the worker. `Some(refused)` when it answered a change (the Users list is then out of date).
    pub fn apply(&mut self, seq: u64, r: Result<Ans, String>) -> Option<bool> {
        if let Some(sent) = self.writing.take_if(|s| s.seq == seq) {
            return Some(self.wrote(sent, r));
        }
        match r {
            Ok(Ans::List { rows, more }) => self.pager.listed(seq, rows, more, false),
            Ok(Ans::Detail(b)) => self.pager.found(seq, &b.id.clone(), Ok(*b)),
            Ok(Ans::Wrote { .. } | Ans::Unsure(_)) => {}
            Err(e) => self.pager.failed(seq, e),
        }
        None
    }

    fn wrote(&mut self, sent: Sent, r: Result<Ans, String>) -> bool {
        let what = sent.what;
        // the answer only touches what it belongs to: the person may have gone Back and opened something else
        let form_of = |f: &BotForm| f.edit.as_ref().map_or("", |e| e.0.as_str()).to_string();
        let own_form = self.form.as_ref().is_some_and(|f| sent.bot == Some(form_of(f)));
        let own_open = self.pager.open.as_ref().is_some_and(|o| sent.bot.as_deref() == Some(o.id.as_str()));
        match r {
            Ok(Ans::Wrote { done, bot, token }) => {
                self.notice = Some(Ok(format!("{done} ({what})")));
                if sent.bot.is_none() {
                    self.user = None;
                }
                if let Some(t) = token {
                    (self.token, self.reveal, self.seen) = (Some((what, t)), false, false);
                    self.token_name.clear();
                }
                // show the bot as read back, if it is the open one or the new one still waited for
                match bot {
                    Some(b) if own_open || (own_form && self.pager.open.is_none()) => (self.pager.open, self.pager.detail) = (Some((*b).clone()), Some(Ok(*b))),
                    // it could not be read back: what is shown is out of date, so back to the list
                    None if own_open => (self.pager.open, self.pager.detail) = (None, None),
                    _ => {}
                }
                if own_form {
                    self.form = None;
                }
            }
            Ok(Ans::Unsure(e)) => {
                self.notice = Some(Err(format!("No answer from the server ({e}): the change ({what}) may have been made. Check before trying again.")));
                if sent.bot.is_none() {
                    self.user = None;
                }
                if own_form {
                    self.form = None;
                }
                if own_open {
                    (self.pager.open, self.pager.detail) = (None, None);
                }
            }
            Ok(_) => {}
            Err(e) => {
                let refused = e.starts_with("403");
                self.notice = Some(Err(format!("{what}: {}", refusal(&e))));
                return refused;
            }
        }
        self.pager.restart_list();
        false
    }

    /// The confirmation, over the console window. Returns the request once confirmed; `may` is asked again at the click.
    pub fn show_confirm(&mut self, ui: &mut egui::Ui, may: impl Fn(&Write) -> bool) -> Option<(u64, Req)> {
        let (mut c, w) = self.confirm.take()?;
        match c.show(ui) {
            Answer::Pending => self.confirm = Some((c, w)),
            Answer::Cancelled => {}
            Answer::Confirmed if !may(&w) || self.writing.is_some() => self.notice = Some(Err("Nothing was changed: your permissions changed, or another change is still on its way.".into())),
            Answer::Confirmed => return Some(self.send(w)),
        }
        None
    }

    fn send(&mut self, w: Write) -> (u64, Req) {
        self.writes += 1;
        let seq = WRITES + self.writes;
        let open = self.pager.open.as_ref().map_or_else(String::new, |b| format!("bot @{}", b.username));
        let what = match &w {
            Write::CreateUser { username, .. } => format!("user @{}", username.trim()),
            Write::RevokeEveryone => "all users".into(),
            Write::CreateBot(v) => format!("bot @{}", v.first().map_or("", |v| v.1.trim())),
            _ => open,
        };
        let bot = match &w {
            Write::CreateUser { .. } | Write::RevokeEveryone => None,
            Write::CreateBot(_) => Some(String::new()),
            Write::PatchBot { id, .. } | Write::SetBot { id, .. } | Write::NewToken { id, .. } => Some(id.clone()),
        };
        (self.writing, self.notice) = (Some(Sent { seq, what, bot }), None);
        (seq, Req::Write(Box::new(w)))
    }

    fn status(&self, ui: &mut egui::Ui) {
        match &self.notice {
            Some(Ok(m)) => drop(ui.colored_label(pal().accent, m)),
            Some(Err(m)) => drop(ui.colored_label(pal().danger, m)),
            None => {}
        }
        if self.writing.is_some() {
            ui.label(RichText::new("Working…").color(pal().muted));
        }
    }

    /// Screenshot scene: the list, the bot open.
    pub fn demo(&mut self) {
        let (seq, _) = self.pager.ask_list();
        self.apply(seq, demo_answer(&Req::List(Query::default())));
        if let Some(b) = self.pager.rows.first().cloned() {
            let (seq, _) = self.pager.ask_detail(b);
            self.apply(seq, demo_answer(&Req::Detail("bot1".into())));
        }
    }
}

/// Above the Users list: the two changes that are not about one listed user. Only a system administrator sees them.
pub fn users_tools(ui: &mut egui::Ui, st: &mut State, server: &str, is_admin: bool) {
    ui.add_space(8.0);
    st.status(ui);
    if !is_admin {
        return;
    }
    let idle = st.writing.is_none();
    ui.horizontal_wrapped(|ui| {
        if crate::kit::secondary(ui, "Add user…", idle) {
            (st.user, st.notice) = (Some(UserForm::default()), None);
        }
        if crate::kit::danger(ui, "Revoke all users' sessions…", idle) {
            let c = Confirm::new(server, "Revoke all sessions of", "every user", "Everyone, you included, is signed out on every device and must sign in again.").button("Revoke all sessions").typed("REVOKE");
            st.confirm = Some((c, Write::RevokeEveryone));
        }
    });
}

pub fn add_user(ui: &mut egui::Ui, st: &mut State, server: &str) {
    ui.set_max_width(ui.available_width().min(list::FORM_W));
    ui.heading("Add user");
    ui.label(RichText::new("The account is created with its email marked verified. Give the person the password safely.").color(pal().muted));
    st.status(ui);
    let idle = st.writing.is_none();
    let Some(form) = &mut st.user else { return };
    for ((label, max), v) in USER_FIELDS.iter().zip(&mut form.values) {
        crate::kit::Field::new(label, v).max(*max).show(ui);
    }
    crate::kit::Field::new("Password", &mut form.password.0).password().max(72).show(ui);
    let ok = idle && !form.values[0].trim().is_empty() && !form.values[1].trim().is_empty() && !form.password.0.is_empty() && form.password.0.len() <= 72;
    let (mut create, mut cancel) = (false, false);
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        create = crate::kit::secondary(ui, "Create user…", ok);
        cancel = crate::kit::secondary(ui, "Cancel", true);
    });
    if cancel {
        st.user = None;
    } else if create {
        let [email, username, first, last] = form.values.clone();
        // a copy, so that the form survives Cancel on the question and a refusal by the server
        let mut password = Secret::default();
        password.0.push_str(&form.password.0);
        let c = Confirm::new(server, "Create", &format!("user @{}", username.trim()), "A new account that can sign in at once.").button("Create user").details(vec![format!("Email: {}", email.trim())]);
        st.confirm = Some((c, Write::CreateUser { email, username, first, last, password }));
    }
}

/// The Bot Accounts page. Returns the request to send, if one is due.
pub fn bots(ui: &mut egui::Ui, st: &mut State, server: &str, can_write: bool) -> Option<(u64, Req)> {
    ui.heading("Bot Accounts");
    if !can_write {
        ui.label(RichText::new("Read-only: you may view this but not change it.").color(pal().muted));
    }
    st.status(ui);
    token_box(ui, st);
    if st.form.is_some() || st.pager.open.is_some() {
        ui.set_max_width(ui.available_width().min(list::FORM_W));
    }
    if st.form.is_some() {
        bot_form(ui, st, server, can_write);
        None
    } else if st.pager.open.is_some() {
        bot_view(ui, st, server, can_write);
        None
    } else {
        if can_write && crate::kit::secondary(ui, "Add bot…", st.writing.is_none()) {
            (st.form, st.notice) = (Some(BotForm::new(None)), None);
        }
        let texts = list::Texts { title: "", what: "bots", hint: "" };
        let line = |p: &mut Pager<Query, Bot, Bot>| p.rows.is_empty().then(|| "No bot accounts (or none you may see).".to_string());
        let out = list::list(ui, &mut st.pager, &texts, |_, _| false, line, rows_table);
        out.map(|(seq, ask)| match ask {
            Ask::List(q) => (seq, Req::List(q)),
            Ask::Detail(id) => {
                st.notice = None;
                (seq, Req::Detail(id))
            }
        })
    }
}

fn rows_table(ui: &mut egui::Ui, rows: &[Bot]) -> Option<usize> {
    let line = |b: &Bot| {
        let status = if b.off { "Disabled" } else { "Enabled" };
        Line { cells: vec![b.username.clone(), dash(&b.name).into(), status.into()], dim: b.off, hover: b.username.clone(), label: format!("{}, {status}. Opens the bot", b.username) }
    };
    table(ui, "admin_bots_rows", &[col("Username", 180.0, 1.0, 0), col("Display name", 180.0, 1.3, 2), col("Status", 90.0, 0.3, 1)], rows, line, None)
}

fn token_box(ui: &mut egui::Ui, st: &mut State) {
    let Some((whose, token)) = &st.token else { return };
    st.seen = true;
    let mut done = false;
    ui.add_space(6.0);
    ui.label(RichText::new(format!("New token for {whose}. Copy it now: it is not shown again.")).color(pal().warn_text).strong());
    ui.horizontal_wrapped(|ui| {
        ui.add(egui::Label::new(if st.reveal { token.0.as_str() } else { MASK }).wrap());
        if ui.button(if st.reveal { "Hide" } else { "Show" }).clicked() {
            st.reveal = !st.reveal;
        }
        if ui.button("Copy").clicked() {
            ui.ctx().copy_text(token.0.clone());
        }
        done = ui.button("Done").clicked();
    });
    ui.add_space(6.0);
    if done {
        (st.token, st.reveal, st.seen) = (None, false, false);
    }
}

fn bot_view(ui: &mut egui::Ui, st: &mut State, server: &str, can_write: bool) {
    if list::back(ui, &mut st.pager, "bots") {
        st.notice = None;
        st.token_name.clear();
        return;
    }
    let Some(b) = list::loaded(ui, &st.pager.detail) else { return };
    let gone = b.off.then(|| "Disabled".to_string());
    list::sheet(ui, "admin_bot", &format!("@{}", b.username), gone, [("Display name", dash(&b.name).to_string()), ("Description", dash(&b.description).to_string())]);
    if !can_write {
        return;
    }
    let idle = st.writing.is_none();
    let (mut edit, mut toggle, mut make) = (false, false, false);
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        edit = crate::kit::secondary(ui, "Edit…", idle);
        toggle = crate::kit::secondary(ui, if b.off { "Enable…" } else { "Disable…" }, idle);
    });
    if !b.off {
        ui.add_space(8.0);
        crate::kit::Field::new("New access token: what is it for?", &mut st.token_name).max(255).show(ui);
        make = crate::kit::secondary(ui, "Create token…", idle && !st.token_name.trim().is_empty() && st.token.is_none());
    }
    let (object, id, stamp, on) = (format!("bot @{}", b.username), b.id.clone(), b.stamp, b.off);
    if edit {
        (st.form, st.notice) = (Some(BotForm::new(Some(b))), None);
    } else if toggle {
        let (verb, effect) = if on { ("Enable", "It can post and its tokens work again.") } else { ("Disable", "It can no longer post and its tokens stop working.") };
        st.confirm = Some((Confirm::new(server, verb, &object, effect), Write::SetBot { id, stamp, on }));
    } else if make {
        let c = Confirm::new(server, "Create a token for", &object, "Whoever holds the token can act as this bot. The token never expires: it works until it is revoked or the bot is disabled.").button("Create token");
        st.confirm = Some((c, Write::NewToken { id, description: st.token_name.clone() }));
    }
}

fn bot_form(ui: &mut egui::Ui, st: &mut State, server: &str, can_write: bool) {
    let idle = st.writing.is_none();
    let Some(form) = &mut st.form else { return };
    for ((_, label, max), v) in BOT_FIELDS.iter().zip(&mut form.values) {
        crate::kit::Field::new(label, v).max(*max).show(ui);
    }
    let (mut save, mut cancel) = (false, false);
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        save = crate::kit::secondary(ui, if form.edit.is_some() { "Save changes…" } else { "Create bot…" }, idle && can_write && form.ready());
        cancel = crate::kit::secondary(ui, "Cancel", true);
    });
    if cancel {
        st.form = None;
    } else if save {
        let values = form.changes();
        let lines = values.iter().filter_map(|(k, v)| BOT_FIELDS.iter().find(|f| f.0 == *k).map(|f| format!("{}: {}", f.1, dash(v)))).collect();
        let object = format!("bot @{}", if form.edit.is_some() { &form.was[0] } else { form.values[0].trim() });
        let (c, w) = match &form.edit {
            Some((id, stamp)) => (Confirm::new(server, "Save changes to", &object, "The fields listed below are changed.").button("Save changes"), Write::PatchBot { id: id.clone(), stamp: *stamp, values }),
            None => (Confirm::new(server, "Create", &object, "A new bot account that you own.").button("Create bot"), Write::CreateBot(values)),
        };
        st.confirm = Some((c.details(lines), w));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &egui::Context, st: &mut State) -> String {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| drop(bots(ui, st, "s", true)));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn a_new_token_is_masked_and_dropped_when_the_page_is_left_after_seeing_it() {
        let ctx = egui::Context::default();
        let mut st = State::default();
        st.demo();
        let (seq, _) = st.send(Write::NewToken { id: "bot1".into(), description: "ci".into() });
        st.reset();
        assert!(st.writing.is_some(), "closing the console allows no second write");
        assert_eq!(st.apply(seq, Ok(Ans::Wrote { done: "Token created.", bot: None, token: Some(Secret("tokensecret1".into())) })), Some(false));
        st.shown_page("users");
        assert!(st.token.is_some(), "not seen yet: kept, or it would be lost");
        frame(&ctx, &mut st);
        let text = frame(&ctx, &mut st);
        assert!(text.contains(MASK) && !text.contains("tokensecret1"), "{text}");
        st.shown_page("users");
        assert!(st.token.is_none());
    }

    #[test]
    fn an_unseen_token_survives_a_reset() {
        let mut st = State { token: Some(("bot @b".into(), Secret("t".into()))), ..Default::default() };
        st.reset();
        assert!(st.token.is_some());
        st.seen = true;
        st.reset();
        assert!(st.token.is_none());
    }

    #[test]
    fn a_late_answer_does_not_reopen_and_a_failed_read_back_closes() {
        let mut st = State::default();
        st.demo();
        let off = || Write::SetBot { id: "bot1".into(), stamp: 1, on: false };
        let done = |b: Option<Box<Bot>>| Ok(Ans::Wrote { done: "x", bot: b, token: None });
        let b = st.pager.open.clone().unwrap();
        let (seq, _) = st.send(off());
        (st.pager.open, st.pager.detail) = (None, None); // Back
        st.apply(seq, done(Some(Box::new(b.clone()))));
        assert!(st.pager.open.is_none(), "not reopened");
        (st.pager.open, st.pager.detail) = (Some(b.clone()), Some(Ok(b)));
        let (seq, _) = st.send(off());
        st.apply(seq, done(None));
        assert!(st.pager.open.is_none() && st.pager.detail.is_none(), "no stale bot with buttons");
    }

    #[test]
    fn edits_send_what_changed_and_a_new_bot_what_is_filled() {
        let b = super::super::accounts::bot(&serde_json::json!({"user_id": "b1", "username": "bb", "description": "d"})).unwrap();
        let mut f = BotForm::new(Some(&b));
        assert!(!f.ready(), "nothing changed");
        f.values[2].clear();
        assert_eq!(f.changes(), [("description", String::new())]);
        let mut f = BotForm::new(None);
        f.values[1] = "Name".into();
        assert!(!f.ready(), "a username is needed");
        f.values[0] = "bb".into();
        assert_eq!(f.changes().len(), 2);
    }

    #[test]
    fn a_refused_change_says_so_and_asks_for_permissions_again() {
        let mut st = State::default();
        let (seq, _) = st.send(Write::RevokeEveryone);
        assert_eq!(st.apply(seq, Err("403 Forbidden: no".into())), Some(true));
        assert!(matches!(&st.notice, Some(Err(m)) if m.starts_with("all users") && m.contains("403 Forbidden: no")));
    }
}
