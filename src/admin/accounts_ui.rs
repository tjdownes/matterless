// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Bot Accounts page, and on the Users page "Add user" and "Revoke all users' sessions". Every change is confirmed first. A new token is
//! held in memory only until "Done" or until the page is left, and drawn masked.
use super::accounts::{Ans, Bot, Req, TOKENS_MAX, Token, TokenAct, Write, refusal};
use super::actions::Secret;
use super::confirm::Confirm;
use super::crud::Page;
use super::list::{self, Item, Line, dash, table, col};
use crate::settings::pal;
use eframe::egui::{self, RichText};

/// Stands where a bot's id would be, for a change from the Users page (no id has a `*`).
const USERS: &str = "*users";
/// (server name, label, the server's longest).
const BOT_FIELDS: [(&str, &str, usize); 3] = [("username", "Username", 64), ("display_name", "Display name", 64), ("description", "Description", 1024)];
const USER_FIELDS: [(&str, usize); 4] = [("Email", 128), ("Username", 64), ("First name", 64), ("Last name", 64)];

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

#[derive(Default)]
pub struct State {
    /// The bots, and the one change at a time that the Users page shares with them.
    page: Page<Bot, Write>,
    form: Option<BotForm>,
    user: Option<UserForm>,
    token_name: String,
    /// The typed username of the open bot's new owner.
    new_owner: String,
}

impl State {
    /// The console closed or my permissions went: drop everything typed or secret. A change on its way stays, and so does a token nobody
    /// has seen yet (only signing out drops that: it cannot be fetched again).
    pub fn reset(&mut self) {
        self.page.reset();
        *self = State { page: std::mem::take(&mut self.page), ..Default::default() };
    }

    /// The console shows page `id`.
    pub fn shown_page(&mut self, id: &str) {
        if id != "users" {
            self.user = None;
        }
        if id != "bots" {
            self.form = None;
            self.forget_typed();
            self.page.once.drop_seen();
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
        self.page.once.shown()
    }

    pub fn drafts(&self) -> bool {
        self.user_draft() || self.bot_draft() || self.token_shown()
    }

    pub fn close_user_form(&mut self) {
        self.user = None;
    }

    /// What was typed for the open bot is not meant for the next one.
    fn forget_typed(&mut self) {
        self.token_name.clear();
        self.new_owner.clear();
    }

    /// Back to the list. False: it was showing.
    pub fn back(&mut self) -> bool {
        self.forget_typed();
        self.form.take().is_some() || self.page.back()
    }

    /// Drop what was typed, and the token that was seen.
    pub fn discard(&mut self) {
        (self.user, self.form) = (None, None);
        self.page.once.drop_seen();
    }

    /// The new-user form is open: it takes the Users page's place.
    pub fn adding_user(&self) -> bool {
        self.user.is_some()
    }

    pub fn confirm_open(&self) -> bool {
        self.page.confirm_open()
    }

    /// An answer from the worker. `Some(refused)` when it answered a change (the Users list is then out of date).
    pub fn apply(&mut self, seq: u64, r: Result<Ans, String>) -> Option<bool> {
        let (wrote, new_token) = (matches!(&r, Ok(Ans::Wrote { .. })), matches!(&r, Ok(Ans::Wrote { token: Some(_), .. })));
        // only one of the two forms can be open: each is dropped with its page
        let form = if self.user.is_some() { Some(USERS) } else { self.form.as_ref().map(|f| f.edit.as_ref().map_or("", |e| e.0.as_str())) };
        let done = self.page.apply(seq, r.map(Into::into), form, refusal)?;
        if done.close_form {
            (self.user, self.form) = (None, None);
        }
        if new_token {
            self.token_name.clear();
        }
        if wrote {
            self.new_owner.clear();
        }
        Some(done.refused)
    }

    /// The confirmation, over the console window. Returns the request once confirmed; `may` is asked again at the click.
    pub fn show_confirm(&mut self, ui: &mut egui::Ui, may: impl Fn(&Write) -> bool) -> Option<(u64, Req)> {
        let may = may(self.page.asked()?);
        self.page.show_confirm(ui, may)
    }

    fn ask(&mut self, c: Confirm, w: Write) {
        let (id, what) = self.about(&w);
        self.page.ask(c, w, &id, what);
    }

    /// The entry a change is about (empty: a new bot), and its name for the notice.
    fn about(&self, w: &Write) -> (String, String) {
        match w {
            Write::CreateUser { username, .. } => (USERS.into(), format!("user @{}", username.trim())),
            Write::RevokeEveryone => (USERS.into(), "all users".into()),
            Write::CreateBot(v) => (String::new(), format!("bot @{}", v.first().map_or("", |v| v.1.trim()))),
            Write::PatchBot { id, .. } | Write::SetBot { id, .. } | Write::NewToken { id, .. } | Write::SetToken { id, .. } | Write::Assign { id, .. } => (id.clone(), self.page.pager.open.as_ref().map_or_else(String::new, |b| format!("bot @{}", b.username))),
        }
    }

    /// Screenshot scene: the list, the bot open.
    #[cfg(any(test, feature = "demo"))]
    pub fn demo(&mut self) {
        self.page.demo(|r| super::accounts::demo_answer(r).map(Into::into));
    }
}

/// Above the Users list: the two changes that are not about one listed user. Only a system administrator sees them.
pub fn users_tools(ui: &mut egui::Ui, st: &mut State, server: &str, is_admin: bool) {
    ui.add_space(8.0);
    st.page.status(ui, true);
    if !is_admin {
        return;
    }
    let idle = st.page.idle();
    ui.horizontal_wrapped(|ui| {
        if crate::kit::secondary(ui, "Add user…", idle) {
            st.user = Some(UserForm::default());
            st.page.quiet();
        }
        if crate::kit::danger(ui, "Revoke all users' sessions…", idle) {
            let c = Confirm::new(server, "Revoke all sessions of", "every user", "Everyone, you included, is signed out on every device and must sign in again.").button("Revoke all sessions").typed("REVOKE");
            st.ask(c, Write::RevokeEveryone);
        }
    });
}

pub fn add_user(ui: &mut egui::Ui, st: &mut State, server: &str) {
    ui.set_max_width(ui.available_width().min(list::FORM_W));
    ui.heading("Add user");
    ui.label(RichText::new("The account is created with its email marked verified. Give the person the password safely.").color(pal().muted));
    st.page.status(ui, true);
    let idle = st.page.idle();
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
        st.ask(c, Write::CreateUser { email, username, first, last, password });
    }
}

/// The Bot Accounts page; `settings` draws what is above the list. Returns the request to send, if one is due.
pub fn bots(ui: &mut egui::Ui, st: &mut State, server: &str, can_write: bool, settings: impl FnOnce(&mut egui::Ui)) -> Option<(u64, Req)> {
    ui.heading("Bot Accounts");
    st.page.status(ui, can_write);
    st.page.once.show(ui, "token");
    if st.form.is_some() || st.page.pager.open.is_some() {
        ui.set_max_width(ui.available_width().min(list::FORM_W));
    }
    if st.form.is_some() {
        bot_form(ui, st, server, can_write);
        None
    } else if st.page.pager.open.is_some() {
        bot_view(ui, st, server, can_write);
        None
    } else {
        settings(ui);
        if can_write && crate::kit::secondary(ui, "Add bot…", st.page.idle()) {
            st.form = Some(BotForm::new(None));
            st.page.quiet();
        }
        let texts = list::Texts { title: "", what: "bots", hint: "" };
        let out = list::list(ui, &mut st.page.pager, &texts, |_, _| false, |p| p.rows.is_empty().then(|| "No bot accounts (or none you may see).".to_string()), rows_table);
        out.map(|due| st.page.request(due))
    }
}

fn rows_table(ui: &mut egui::Ui, rows: &[Bot]) -> Option<usize> {
    let line = |b: &Bot| {
        let status = if b.off { "Disabled" } else { "Enabled" };
        Line { cells: vec![b.username.clone(), dash(&b.name).into(), status.into()], dim: b.off, hover: b.username.clone(), label: format!("{}, {status}. Opens the bot", b.username) }
    };
    table(ui, "admin_bots_rows", &[col("Username", 180.0, 1.0, 0), col("Display name", 180.0, 1.3, 2), col("Status", 90.0, 0.3, 1)], rows, line, None)
}

fn bot_view(ui: &mut egui::Ui, st: &mut State, server: &str, can_write: bool) {
    if list::back(ui, &mut st.page.pager, "bots") {
        st.page.quiet();
        st.forget_typed();
        return;
    }
    let Some(b) = list::loaded(ui, &st.page.pager.detail) else { return };
    let gone = b.off.then(|| "Disabled".to_string());
    list::sheet(ui, "admin_bot", &format!("@{}", b.username), gone, [("Display name", dash(&b.name).to_string()), ("Description", dash(&b.description).to_string()), ("Owner", dash(&b.owner).to_string())]);
    let idle = st.page.idle();
    let token = tokens_view(ui, b, can_write, idle);
    if !can_write {
        return;
    }
    let (mut edit, mut toggle, mut make) = (false, false, false);
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        edit = crate::kit::secondary(ui, "Edit…", idle);
        toggle = crate::kit::secondary(ui, if b.off { "Enable…" } else { "Disable…" }, idle);
    });
    if !b.off {
        ui.add_space(8.0);
        crate::kit::Field::new("New access token: what is it for?", &mut st.token_name).max(255).show(ui);
        make = crate::kit::secondary(ui, "Create token…", idle && !st.token_name.trim().is_empty() && !st.page.once.held());
    }
    ui.add_space(8.0);
    crate::kit::Field::new("New owner: username", &mut st.new_owner).max(65).show(ui);
    let assign = crate::kit::secondary(ui, "Change owner…", idle && !st.new_owner.trim().is_empty());
    let (object, id, stamp, on) = (format!("bot @{}", b.username), b.id.clone(), b.stamp, b.off);
    if edit {
        st.form = Some(BotForm::new(Some(b)));
        st.page.quiet();
    } else if toggle {
        let (verb, effect) = if on { ("Enable", "It can post and its tokens work again.") } else { ("Disable", "It can no longer post and its tokens stop working.") };
        st.ask(Confirm::new(server, verb, &object, effect), Write::SetBot { id, stamp, on });
    } else if make {
        let c = Confirm::new(server, "Create a token for", &object, "Whoever holds the token can act as this bot. The token never expires: it works until it is revoked or the bot is disabled.").button("Create token");
        st.ask(c, Write::NewToken { id, description: st.token_name.clone() });
    } else if assign {
        let to = st.new_owner.trim().trim_start_matches('@').to_string();
        st.ask(owner_question(server, &object, &b.owner, &to), Write::Assign { id, stamp, to });
    } else if let Some((t, act)) = token {
        st.ask(token_question(server, &object, &t, act), Write::SetToken { id, token: t, act });
    }
}

/// The bot's tokens; the button that was clicked.
fn tokens_view(ui: &mut egui::Ui, b: &Bot, can_write: bool, idle: bool) -> Option<(Token, TokenAct)> {
    let muted = |ui: &mut egui::Ui, t: String| drop(ui.label(RichText::new(t).color(pal().muted)));
    let mut out = None;
    ui.add_space(8.0);
    ui.label(RichText::new("Access tokens").strong());
    let tokens = match &b.tokens {
        Ok(t) => t,
        Err(why) => {
            muted(ui, format!("Not available ({why})"));
            return None;
        }
    };
    if tokens.is_empty() {
        muted(ui, "None.".into());
    } else if tokens.len() >= TOKENS_MAX {
        muted(ui, format!("Only the first {TOKENS_MAX} are listed."));
    }
    for t in tokens {
        ui.push_id(&t.id, |ui| {
            ui.horizontal_wrapped(|ui| {
                let life = match t.expires {
                    0 => "never expires".to_string(),
                    e if e < jiff::Timestamp::now().as_millisecond() => format!("expired {}", list::day(e)),
                    e => format!("expires {}", list::day(e)),
                };
                ui.label(format!("{} ({}{life})", dash(&t.description), if t.on { "" } else { "disabled, " }));
                if !can_write {
                    return;
                }
                let (label, act) = if t.on { ("Disable token…", TokenAct::Disable) } else { ("Enable token…", TokenAct::Enable) };
                crate::kit::in_row(ui, dash(&t.description), |ui| {
                    if crate::kit::secondary(ui, label, idle) {
                        out = Some((t.clone(), act));
                    }
                    if crate::kit::danger(ui, "Revoke token…", idle) {
                        out = Some((t.clone(), TokenAct::Revoke));
                    }
                });
            });
        });
    }
    out
}

fn owner_question(server: &str, bot: &str, owner: &str, to: &str) -> Confirm {
    let c = Confirm::new(server, "Change the owner of", bot, "The new owner can manage this bot, create a token for it and act with all the bot's rights. The present owner may no longer be able to manage it, but tokens they have keep working.");
    let c = c.button("Change owner").details(vec![format!("Owner: {} -> @{to}", dash(owner))]);
    // (a user's owner line starts with "@")
    if owner.starts_with("The plugin") { c.risk("This bot belongs to a plugin, which may stop finding it.") } else { c }
}

fn token_question(server: &str, bot: &str, t: &Token, act: TokenAct) -> Confirm {
    let object = format!("a token of {bot}");
    let c = match act {
        TokenAct::Revoke => Confirm::new(server, "Revoke", &object, "It stops working at once and for good: whatever uses it needs a new one.").button("Revoke token").typed("REVOKE"),
        TokenAct::Disable => Confirm::new(server, "Disable", &object, "It stops working at once, until it is enabled again.").button("Disable token"),
        TokenAct::Enable => Confirm::new(server, "Enable", &object, "Whoever holds it can act as this bot again.").button("Enable token"),
    };
    c.details(vec![format!("Token: {}", dash(&t.description)), format!("Token ID: {}", t.id)])
}

fn bot_form(ui: &mut egui::Ui, st: &mut State, server: &str, can_write: bool) {
    let idle = st.page.idle();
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
        st.ask(c.details(lines), w);
    }
}

#[cfg(test)]
mod tests {
    use super::super::crud::MASK;
    use super::*;

    fn frame(ctx: &egui::Context, st: &mut State) -> String {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| drop(bots(ui, st, "s", true, |_| ())));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect::<Vec<_>>().join("\n")
    }

    /// `w` was confirmed.
    fn send(st: &mut State, w: Write) -> u64 {
        let (id, what) = st.about(&w);
        st.page.sent_as(w, &id, &what)
    }

    #[test]
    fn a_new_token_is_masked_and_dropped_when_the_page_is_left_after_seeing_it() {
        let ctx = egui::Context::default();
        let mut st = State::default();
        st.demo();
        let seq = send(&mut st, Write::NewToken { id: "bot1".into(), description: "ci".into() });
        st.reset();
        assert!(!st.page.idle(), "closing the console allows no second write");
        assert_eq!(st.apply(seq, Ok(Ans::Wrote { done: "Token created.", bot: None, token: Some(Secret("tokensecret1".into())) })), Some(false));
        st.shown_page("users");
        assert!(st.page.once.held(), "not seen yet: kept, or it would be lost");
        frame(&ctx, &mut st);
        let text = frame(&ctx, &mut st);
        assert!(text.contains(MASK) && !text.contains("tokensecret1"), "{text}");
        st.shown_page("users");
        assert!(!st.page.once.held());
    }

    #[test]
    fn tokens_are_listed_and_only_revoking_asks_for_a_word() {
        let ctx = egui::Context::default();
        let mut st = State::default();
        st.demo();
        let text = frame(&ctx, &mut st);
        for want in ["@ivy", "CI server (never expires)", "Old laptop (disabled, expire", "Disable token…", "Enable token…", "Revoke token…"] {
            assert!(text.contains(want), "{want}: {text}");
        }
        let t = Token { id: "t1".into(), description: "c\u{202e}i".into(), on: true, expires: 0 };
        let ask = |act| token_question("s", "bot @b", &t, act);
        assert_eq!(ask(TokenAct::Revoke).prompt().as_deref(), Some("Type REVOKE to confirm"));
        assert!(ask(TokenAct::Disable).ready() && ask(TokenAct::Enable).ready());
        let c = owner_question("s", "bot @b", "The plugin com.x", "ivy");
        assert!(c.lines().concat().contains("act with all the bot's rights") && c.risk_text().contains("plugin"));
        assert_eq!(ask(TokenAct::Revoke).details, ["Token: ci", "Token ID: t1"]);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| drop(bots(ui, &mut st, "s", false, |_| ())));
        out.textures_delta.clear();
        assert!(!format!("{:?}", out.shapes).contains("Revoke token"), "read-only");
    }

    #[test]
    fn what_was_typed_for_one_bot_is_not_there_for_the_next() {
        let mut st = State::default();
        for leave in [|st: &mut State| assert!(st.back()), |st: &mut State| st.shown_page("users")] {
            st.demo();
            (st.token_name, st.new_owner) = ("ci".into(), "ivy".into());
            leave(&mut st);
            assert!(st.token_name.is_empty() && st.new_owner.is_empty());
        }
    }

    #[test]
    fn an_unseen_token_survives_a_reset() {
        let mut st = State::default();
        st.page.once.set("bot @b".into(), Secret("t".into()));
        st.reset();
        assert!(st.page.once.held());
        frame(&egui::Context::default(), &mut st);
        st.reset();
        assert!(!st.page.once.held());
    }

    #[test]
    fn a_late_answer_does_not_reopen_and_a_failed_read_back_closes() {
        let mut st = State::default();
        st.demo();
        let off = || Write::SetBot { id: "bot1".into(), stamp: 1, on: false };
        let done = |b: Option<Box<Bot>>| Ok(Ans::Wrote { done: "x", bot: b, token: None });
        let b = st.page.pager.open.clone().unwrap();
        let seq = send(&mut st, off());
        (st.page.pager.open, st.page.pager.detail) = (None, None); // Back
        st.apply(seq, done(Some(Box::new(b.clone()))));
        assert!(st.page.pager.open.is_none(), "not reopened");
        (st.page.pager.open, st.page.pager.detail) = (Some(b.clone()), Some(Ok(b)));
        let seq = send(&mut st, off());
        st.apply(seq, done(None));
        assert!(st.page.pager.open.is_none() && st.page.pager.detail.is_none(), "no stale bot with buttons");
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
        let seq = send(&mut st, Write::RevokeEveryone);
        assert_eq!(st.apply(seq, Err("403 Forbidden: no".into())), Some(true));
        assert!(matches!(st.page.notice(), Some(Err(m)) if m.starts_with("all users") && m.contains("403 Forbidden: no")));
    }

    #[test]
    fn an_answer_closes_only_the_form_it_came_from() {
        let new_bot = || Write::CreateBot(vec![("username", "bb".into())]);
        let unsure = || Ok(Ans::Unsure("timeout".into()));
        // from the Users page
        let mut st = State { user: Some(UserForm::default()), ..Default::default() };
        let seq = send(&mut st, Write::RevokeEveryone);
        assert_eq!(st.apply(seq, unsure()), Some(false));
        assert!(st.user.is_none());
        // a refusal keeps what was typed
        let mut st = State { form: Some(BotForm::new(None)), ..Default::default() };
        let seq = send(&mut st, new_bot());
        st.apply(seq, Err("400 Bad Request: taken".into()));
        assert!(st.form.is_some());
        // a new bot opens from its form; its answer leaves the new-user form alone
        let b = super::super::accounts::bot(&serde_json::json!({"user_id": "b1", "username": "bb"})).unwrap();
        let seq = send(&mut st, new_bot());
        st.apply(seq, Ok(Ans::Wrote { done: "Bot created.", bot: Some(Box::new(b)), token: None }));
        assert!(st.form.is_none() && st.page.pager.open.as_ref().is_some_and(|o| o.id == "b1"));
        assert_eq!(st.page.notice(), Some(&Ok("Bot created. (bot @bb)".into())));
        let mut st = State { user: Some(UserForm::default()), ..Default::default() };
        let seq = send(&mut st, new_bot());
        st.apply(seq, unsure());
        assert!(st.user.is_some() && st.page.pager.open.is_none());
    }
}
