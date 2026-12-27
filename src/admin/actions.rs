// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Changing a user from the Admin console (spec 060, User Story 3; bead mtl-b37.5): what may be offered, the confirmation for each change,
//! and the one request each confirmed change sends. Nothing is sent without that confirmation; nothing is retried.
//! The server decides what is allowed. The client offers only what the permissions it knows allow, never anything on your own account, and
//! the worker reads the user again right before writing: if they changed since they were shown, nothing is sent.
//! Endpoints and permissions were read in the server source (`channels/api4/user.go`, `authorization.go`).
use super::confirm::Confirm;
use super::list::{self, cl};
use super::perms::Access;
use super::users::{self, ADMIN_ROLES, Detail, Team};
use super::{member, pages};
use crate::api::{Client, safe_id};
use crate::teamdlg::{self, TeamReq};
use crate::settings::pal;
use eframe::egui::{self, RichText};
use serde_json::{Value, json};
use std::collections::HashSet;

/// The fields of a user that can be edited: (the server's name, the label, the server's longest).
const FIELDS: [(&str, &str, usize); 6] = [("username", "Username", 64), ("first_name", "First name", 64), ("last_name", "Last name", 64), ("nickname", "Nickname", 64), ("position", "Position", 128), ("email", "Email", 128)];
const USERNAME: usize = 0;
const EMAIL: usize = 5;
/// The server's longest password, in bytes.
const PASSWORD_MAX: usize = 72;
const ADMIN: &str = "system_admin";
const PASSWORD_ID: &str = "admin_user_password";
const STALE: &str = "This user changed on the server after you opened them. Nothing was changed: check the details and try again.";
const OWN: &str = "You cannot do this to your own account here. Use your profile, or ask another administrator.";

/// A typed password, overwritten when dropped. The space is taken up front so that typing does not leave copies behind.
/// shortcut: egui and the request body still make copies that are not overwritten; upgrade if `zeroize` and a masked widget of our own are wanted.
pub struct Secret(pub String);

impl Default for Secret {
    fn default() -> Self {
        Secret(String::with_capacity(PASSWORD_MAX * 4 + 8))
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        let mut b = std::mem::take(&mut self.0).into_bytes();
        b.fill(0);
        std::hint::black_box(&b);
    }
}

/// One change to one user.
pub enum Act {
    SetActive(bool),
    /// Email them the server's password reset link.
    ResetEmail,
    SetPassword(Secret),
    RemoveMfa,
    VerifyEmail,
    RevokeSessions,
    /// Give one of `ADMIN_ROLES` beside those held; `""` takes them all away.
    SetRole(&'static str),
    /// Take one of `ADMIN_ROLES` away.
    TakeRole(&'static str),
    /// Changed fields only: (the server's name, the new value).
    Patch(Vec<(&'static str, String)>),
    AddTeam(Team),
    /// Make them a team administrator (true) or a plain member.
    TeamAdmin(Team, bool),
    LeaveTeam(Team),
    /// One session: (its id, what it is).
    RevokeSession(String, String),
}

/// What is worth reading besides a user's account: only what some action offered on them would use.
#[derive(Clone, Default)]
pub struct Want {
    /// My own id: nothing is offered on myself.
    pub me: String,
    pub team_roles: bool,
    pub all_teams: bool,
    pub sessions: bool,
}

pub fn want(access: &Access, me: &str) -> Want {
    let write = !me.is_empty() && pages::find("users").is_some_and(|p| access.can_write(p));
    let may = |p: &str| write && access.may(p);
    Want { me: me.to_string(), team_roles: may("manage_team_roles") || may("remove_user_from_team") || may("add_user_to_team"), all_teams: may("add_user_to_team"), sessions: may("edit_other_users") }
}

/// A confirmed change on its way to the worker: who, what they looked like when shown, and what to do.
pub struct Write {
    pub id: String,
    stamp: Vec<String>,
    pub act: Act,
    /// For reading the user again afterwards.
    pub want: Want,
}

/// What can be offered for a user.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Activate,
    Deactivate,
    ResetEmail,
    SetPassword,
    RemoveMfa,
    VerifyEmail,
    Revoke,
    Role,
    Edit,
    AddTeam,
    TeamRole,
    LeaveTeam,
}

impl Act {
    /// The team it is about, or "".
    fn team(&self) -> &str {
        match self {
            Act::AddTeam(t) | Act::TeamAdmin(t, _) | Act::LeaveTeam(t) => &t.id,
            _ => "",
        }
    }

    fn kind(&self) -> Kind {
        match self {
            Act::SetActive(true) => Kind::Activate,
            Act::SetActive(false) => Kind::Deactivate,
            Act::ResetEmail => Kind::ResetEmail,
            Act::SetPassword(_) => Kind::SetPassword,
            Act::RemoveMfa => Kind::RemoveMfa,
            Act::VerifyEmail => Kind::VerifyEmail,
            Act::RevokeSessions | Act::RevokeSession(..) => Kind::Revoke,
            Act::AddTeam(_) => Kind::AddTeam,
            Act::TeamAdmin(..) => Kind::TeamRole,
            Act::LeaveTeam(_) => Kind::LeaveTeam,
            Act::SetRole(_) | Act::TakeRole(_) => Kind::Role,
            Act::Patch(_) => Kind::Edit,
        }
    }
}

/// What the server's user looked like, raw: the editable fields, then roles, sign-in service and whether deactivated.
pub fn stamp(v: &Value) -> Vec<String> {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let mut out: Vec<String> = FIELDS.iter().map(|f| s(f.0)).collect();
    out.extend([s("roles"), s("auth_service"), (list::ms(&v["delete_at"]) > 0).to_string()]);
    out
}

fn raw_roles(d: &Detail) -> &str {
    &d.stamp[FIELDS.len()]
}

fn auth(d: &Detail) -> &str {
    &d.stamp[FIELDS.len() + 1]
}

fn has_role(raw: &str, role: &str) -> bool {
    raw.split_whitespace().any(|r| r == role)
}

/// What may be offered for this user. Fails closed: without the Users write permission, without knowing who I am, on my own account, or on a
/// system administrator when I am not one, nothing is. A bot gets only its team memberships (its account is managed on the Bot Accounts page).
pub fn allowed(access: &Access, me: &str, d: &Detail) -> Vec<Kind> {
    let target_admin = has_role(raw_roles(d), "system_admin");
    if !pages::find("users").is_some_and(|p| access.can_write(p)) || me.is_empty() || d.row.id == me || (target_admin && !access.is_admin()) {
        return Vec::new();
    }
    // the directory owns LDAP accounts: the server refuses to activate, deactivate or set passwords there
    let ldap = auth(d) == "ldap";
    let guest = has_role(raw_roles(d), "system_guest");
    // my team roles are pooled into `access`, so these can offer more than a team allows; the server decides
    let teams = [(access.may("add_user_to_team"), Kind::AddTeam), (access.may("manage_team_roles") && !guest, Kind::TeamRole), (access.may("remove_user_from_team"), Kind::LeaveTeam)];
    let teams = teams.into_iter().filter(|t| t.0).map(|t| t.1);
    if d.bot {
        return if d.row.off { Vec::new() } else { teams.collect() };
    }
    if d.row.off {
        return if ldap { Vec::new() } else { vec![Kind::Activate] };
    }
    let has_email = !d.stamp[EMAIL].is_empty();
    let edit_others = access.may("edit_other_users");
    let mut out = Vec::new();
    let mut add = |ok: bool, k: Kind| {
        if ok {
            out.push(k);
        }
    };
    add(!ldap, Kind::Deactivate);
    add(auth(d).is_empty() && has_email, Kind::ResetEmail);
    add(auth(d).is_empty(), Kind::SetPassword);
    add(edit_others && d.mfa == Some(true), Kind::RemoveMfa);
    add(edit_others, Kind::Revoke);
    add(edit_others, Kind::Edit);
    add(access.may("manage_roles") && !guest, Kind::Role);
    add(access.is_admin() && has_email, Kind::VerifyEmail); // the server tells nobody else whether it is verified already
    out.extend(teams);
    out
}

/// The new `roles` string: without the roles in `gone`, with `add` (if any); everything else stays.
fn new_roles(raw: &str, gone: &[&str], add: &str) -> String {
    let kept = raw.split_whitespace().filter(|r| !["system_user", add].contains(r) && !gone.contains(r));
    std::iter::once("system_user").chain(kept).chain((!add.is_empty()).then_some(add)).collect::<Vec<_>>().join(" ")
}

/// The one request of a change. `fresh` is the user as just read.
fn request(id: &str, fresh: &[String], act: &Act) -> Result<(&'static str, String, Value), String> {
    let user = |tail: &str| format!("/users/{id}{tail}");
    let team = |t: &Team, req: TeamReq| teamdlg::http(&t.id, &req).map(|(m, p, b)| (m, p, b.unwrap_or(Value::Null)));
    Ok(match act {
        Act::AddTeam(t) => ("POST", format!("/teams/{}/members", safe_id(&t.id).map_err(|e| e.to_string())?), crate::teams::join_body(&t.id, id)?),
        Act::TeamAdmin(t, admin) => return team(t, TeamReq::SetAdmin { user: id.into(), admin: *admin }),
        Act::LeaveTeam(t) => return team(t, TeamReq::Remove { user: id.into() }),
        Act::RevokeSession(s, _) => ("POST", user("/sessions/revoke"), json!({"session_id": s})),
        Act::SetActive(on) => ("PUT", user("/active"), json!({"active": on})),
        Act::ResetEmail => ("POST", "/users/password/reset/send".into(), json!({"email": fresh[EMAIL]})),
        Act::SetPassword(p) => ("PUT", user("/password"), json!({"new_password": p.0})),
        Act::RemoveMfa => ("PUT", user("/mfa"), json!({"activate": false})),
        Act::VerifyEmail => ("POST", user("/email/verify/member"), json!({})),
        Act::RevokeSessions => ("POST", user("/sessions/revoke/all"), json!({})),
        Act::SetRole("") => ("PUT", user("/roles"), json!({"roles": new_roles(&fresh[FIELDS.len()], &ADMIN_ROLES.map(|r| r.0), "")})),
        Act::SetRole(r) => ("PUT", user("/roles"), json!({"roles": new_roles(&fresh[FIELDS.len()], &[], r)})),
        Act::TakeRole(r) => ("PUT", user("/roles"), json!({"roles": new_roles(&fresh[FIELDS.len()], &[r], "")})),
        Act::Patch(changes) => ("PUT", user("/patch"), Value::Object(changes.iter().map(|(k, v)| (k.to_string(), json!(v))).collect())),
    })
}

fn done(act: &Act) -> &'static str {
    match act {
        Act::SetActive(true) => "Activated.",
        Act::SetActive(false) => "Deactivated.",
        Act::ResetEmail => "The server accepted the password reset request.",
        Act::SetPassword(_) => "Password set.",
        Act::RemoveMfa => "Multi-factor authentication removed.",
        Act::VerifyEmail => "Email marked as verified.",
        Act::RevokeSessions => "Sessions revoked.",
        Act::SetRole(_) | Act::TakeRole(_) => "Roles changed.",
        Act::Patch(_) => "Saved.",
        Act::AddTeam(_) => "Added to the team.",
        Act::TeamAdmin(..) => "Team role changed.",
        Act::LeaveTeam(_) => "Removed from the team.",
        Act::RevokeSession(..) => "Session revoked.",
    }
}

/// The checks made on the worker just before writing: not my own account, and the user is still as shown.
fn check(me: &str, w: &Write, fresh: &Value) -> Result<(), &'static str> {
    if me.is_empty() || me == w.id {
        Err(OWN)
    } else if fresh["id"].as_str() != Some(w.id.as_str()) || stamp(fresh) != w.stamp {
        Err(STALE)
    } else {
        Ok(())
    }
}

fn send(c: &Client, w: &Write) -> Result<String, String> {
    let e = |x: Box<dyn std::error::Error>| x.to_string();
    let id = safe_id(&w.id).map_err(e)?;
    let me = c.me().map_err(e)?.id;
    let fresh = c.get_value(&format!("/users/{id}")).map_err(e)?;
    check(&me, w, &fresh)?;
    let (method, path, body) = request(id, &w.stamp, &w.act)?;
    c.raw(method, &path, (!body.is_null()).then_some(body)).map_err(|x| list::uncertain(x.to_string()))?;
    Ok(done(&w.act).to_string())
}

/// Runs on a worker thread: the change (sent at most once), then the user read again, whatever happened.
pub fn write(c: &Client, w: Write) -> (Result<String, String>, Option<Box<Detail>>) {
    let r = send(c, &w);
    (r, users::read(c, &w.id, &w.want).ok().map(Box::new))
}

/// What the person has typed or is waiting for on the open user. Memory only.
#[derive(Default)]
pub struct Actions {
    /// The user the fields below belong to.
    for_id: String,
    password: Secret,
    role: Option<&'static str>,
    /// The team chosen under "Add to a team".
    pub(super) add_team: String,
    /// The open edit form, and the values it was opened from: if the user changes, the form is dropped.
    edit: Option<(Vec<String>, [String; 6])>,
    /// A change is on its way: no second one until it has been answered.
    pub busy: bool,
    /// What the server refused to change (no permission), as (user, team): an empty team means the user. Nothing more is offered there until
    /// the next sign-in.
    refused: HashSet<(String, String)>,
    /// The team of the change on its way, empty when it is not about a team.
    sent_team: String,
    /// (user id, how the last change ended).
    notice: Option<(String, Result<String, String>)>,
}

impl Actions {
    /// The console closed: drop what was typed. `busy` and `refused` stay.
    pub fn reset(&mut self) {
        *self = Actions { busy: self.busy, sent_team: std::mem::take(&mut self.sent_team), refused: std::mem::take(&mut self.refused), ..Default::default() };
    }

    /// Something typed for user `d` that is not sent: a password, or changed profile fields.
    pub fn drafts(&self, d: Option<&Detail>) -> bool {
        let Some(d) = d.filter(|d| d.row.id == self.for_id) else { return false };
        self.password_typed() || self.edit.as_ref().is_some_and(|(_, typed)| !changes(d, typed).is_empty())
    }

    pub fn password_typed(&self) -> bool {
        !self.password.0.is_empty()
    }

    /// Page `id` is showing: a password typed for a user does not outlive the Users page (the user and profile edits do).
    pub fn shown_page(&mut self, id: &str) {
        if id != "users" && self.password_typed() {
            self.password = Secret::default();
        }
    }

    #[cfg(test)]
    pub fn type_password(&mut self, user: &str, typed: &str) {
        (self.for_id, self.password.0) = (user.to_string(), typed.to_string());
    }

    /// No user is open: drop what was typed. The last answer stays.
    pub fn forget(&mut self) {
        if !self.for_id.is_empty() {
            let notice = self.notice.take();
            self.reset();
            self.notice = notice;
        }
    }

    /// A change is being sent.
    pub fn sending(&mut self, w: &Write) {
        self.busy = true;
        self.sent_team = w.act.team().to_string();
    }

    pub fn refused(&self, user: &str, team: &str) -> bool {
        self.refused.contains(&(user.to_string(), team.to_string()))
    }

    /// A change was answered.
    pub fn wrote(&mut self, id: String, r: Result<String, String>) {
        self.busy = false;
        self.role = None;
        if r.is_ok() {
            self.edit = None;
        }
        let team = std::mem::take(&mut self.sent_team);
        if r.as_ref().is_err_and(|e| crate::api::status(e) == Some(403)) {
            self.refused.insert((id.clone(), team));
        }
        let r = r.map_err(|e| list::friendly(&e, &format!("You do not have permission to do that. ({})", cl(&json!(e), 200))));
        self.notice = Some((id, r));
    }
}

fn prefill(d: &Detail) -> [String; 6] {
    std::array::from_fn(|i| cl(&json!(d.stamp[i]), FIELDS[i].2))
}

/// Only the fields the person changed (what was shown is compared, so a cleaned value left alone is never written back).
fn changes(d: &Detail, typed: &[String; 6]) -> Vec<(&'static str, String)> {
    let was = prefill(d);
    (0..FIELDS.len()).filter(|&i| typed[i].trim() != was[i].trim()).map(|i| (FIELDS[i].0, typed[i].trim().to_string())).collect()
}

/// The administrator roles they hold, or (`held` false) do not hold: (role, label).
fn admin_roles(d: &Detail, held: bool) -> Vec<(&'static str, &'static str)> {
    ADMIN_ROLES.into_iter().filter(|(k, _)| has_role(raw_roles(d), k) == held).collect()
}

/// Taking the system administrator role (`admin`) from someone asks for their name.
fn demotion(d: &Detail, admin: bool, c: Confirm) -> Confirm {
    if admin { c.risk("They can no longer administer the server, and only another system administrator can give the role back.").typed(&d.stamp[USERNAME]) } else { c }
}

fn role_label(role: &str) -> &'static str {
    ADMIN_ROLES.iter().find(|r| r.0 == role).map_or("", |r| r.1)
}

/// Giving and taking the administrator roles.
fn roles_section(ui: &mut egui::Ui, st: &mut Actions, d: &Detail, on: bool) -> Option<Act> {
    let mut act = None;
    ui.add_space(6.0);
    ui.label(RichText::new("Administrator roles").strong());
    let held = admin_roles(d, true);
    if !held.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for (role, label) in &held {
                if crate::kit::secondary(ui, &format!("Take away {label}…"), on) {
                    act = Some(Act::TakeRole(role));
                }
            }
            if held.len() > 1 && crate::kit::secondary(ui, "Take all away…", on) {
                act = Some(Act::SetRole(""));
            }
        });
    }
    let mut free = admin_roles(d, false);
    if free.is_empty() {
        return act;
    }
    free.insert(0, ("", "Choose a role")); // none is preselected
    // (the answer to a change puts the choice back to none)
    ui.add_enabled_ui(on, |ui| ui.horizontal_wrapped(|ui| {
        let mut pick = st.role.filter(|r| free.iter().any(|f| f.0 == *r)).unwrap_or("");
        if list::combo(ui, "admin_user_role", "Role to give", &mut pick, &free) {
            st.role = Some(pick);
        }
        if crate::kit::secondary(ui, "Give role…", !pick.is_empty()) {
            act = Some(Act::SetRole(pick));
        }
    }));
    let note = "Without a licence for delegated administration the server accepts only System admin and Custom group manager.";
    ui.add(egui::Label::new(RichText::new(note).color(pal().muted)).wrap());
    act
}

/// The confirmation of a change (FR-020) and the change itself.
pub(super) fn ask(server: &str, d: &Detail, act: Act) -> (Confirm, Write) {
    let user = &d.row.username;
    let object = if d.row.name.is_empty() { format!("user @{user}") } else { format!("user @{user} ({})", d.row.name) };
    let new = |verb: &str, effect: &str| Confirm::new(server, verb, &object, effect);
    let c = match &act {
        Act::SetActive(true) => new("Activate", "They can sign in again."),
        Act::SetActive(false) => new("Deactivate", "They are signed out everywhere and cannot sign in until activated. Their messages stay."),
        Act::ResetEmail => new("Send password reset to", &format!("The server emails a password reset link to {}.", d.stamp[EMAIL])).button("Send email"),
        Act::SetPassword(_) => new("Set the password of", "Their password is replaced by the one you typed. You must give it to them safely.").button("Set password").typed(&d.stamp[USERNAME]),
        Act::RemoveMfa => new("Remove multi-factor from", "Multi-factor authentication is switched off for them.").button("Remove").risk("Until they set it up again, the password alone signs in."),
        Act::VerifyEmail => new("Verify the email of", &format!("{} counts as verified without any proof from them. The server does not say whether it already is.", d.stamp[EMAIL])).button("Mark as verified"),
        Act::RevokeSessions => new("Revoke all sessions of", "They are signed out on every device and must sign in again.").button("Revoke sessions"),
        Act::SetRole("") => demotion(d, has_role(raw_roles(d), ADMIN), new("Take all administrator roles from", "They become a plain member; other roles they hold stay.").button("Take all away").details(admin_roles(d, true).iter().map(|r| format!("Takes away: {}", r.1)).collect())),
        Act::SetRole(r) => {
            let c = new("Give an administrator role to", "They get it beside the roles they hold.").button("Give role").details(vec![format!("Role: {}", role_label(r))]).typed_or(&d.stamp[USERNAME], super::confirm::GRANT_WORD);
            if *r == ADMIN { c.risk("A system administrator can read and change everything on the server.") } else { c }
        }
        Act::TakeRole(r) => demotion(d, *r == ADMIN, new("Take an administrator role from", "The other roles they hold stay.").button("Take role away").details(vec![format!("Role: {}", role_label(r))])),
        Act::AddTeam(t) => new("Add", &format!("They join the team {} and see its open channels.", t.name)).button("Add to team").details(vec![format!("Team: {}", t.name)]),
        Act::TeamAdmin(t, true) => new("Make a team admin of", &format!("They can manage the team {}, its members and its channels.", t.name)).button("Make team admin").details(vec![format!("Team: {}", t.name)]).typed_or(&d.stamp[USERNAME], super::confirm::GRANT_WORD),
        Act::TeamAdmin(t, false) => new("Remove the team admin role from", &format!("They stay a member of {} but no longer manage it.", t.name)).button("Make member").details(vec![format!("Team: {}", t.name)]),
        Act::LeaveTeam(t) => new("Remove", &format!("They leave the team {} and lose access to its channels.", t.name)).button("Remove from team").details(vec![format!("Team: {}", t.name)]),
        Act::RevokeSession(_, what) => new("Revoke a session of", "That device is signed out and must sign in again.").button("Revoke session").details(vec![format!("Session: {what}")]),
        Act::Patch(list) => {
            let was = prefill(d);
            let lines = list.iter().filter_map(|(k, v)| FIELDS.iter().position(|f| f.0 == *k).map(|i| format!("{}: {} → {}", FIELDS[i].1, list::dash(&was[i]), list::dash(v)))).collect();
            let c = new("Save changes to", "Their profile is changed as listed below.").button("Save changes").details(lines);
            if list.iter().any(|(k, _)| *k == FIELDS[EMAIL].0) { c.risk("A new email address may need to be verified, and it receives their password resets.") } else { c }
        }
    };
    (c, Write { id: d.row.id.clone(), stamp: d.stamp.clone(), act, want: Want::default() })
}

/// The buttons under a user's details. Returns the confirmation to open when one was clicked.
pub fn section(ui: &mut egui::Ui, st: &mut Actions, access: &Access, me: &str, server: &str, d: &Detail) -> Option<(Confirm, Write)> {
    let field = egui::Id::unique(PASSWORD_ID);
    if st.for_id != d.row.id {
        st.for_id.clone_from(&d.row.id);
        (st.password, st.role, st.edit) = (Secret::default(), None, None);
        st.add_team.clear();
    }
    ui.add_space(12.0);
    if let Some((_, r)) = st.notice.as_ref().filter(|n| n.0 == d.row.id) {
        match r {
            Ok(m) => ui.colored_label(pal().accent, m),
            Err(m) => ui.colored_label(pal().danger, m),
        };
        ui.add_space(6.0);
    }
    if st.busy {
        ui.label(RichText::new("Working…").color(pal().muted));
    }
    let kinds = if st.refused(&d.row.id, "") { Vec::new() } else { allowed(access, me, d) };
    if kinds.is_empty() {
        let why = if d.row.id == me { OWN } else { "No changes can be made to this user with your permissions, or to this kind of account." };
        ui.label(RichText::new(why).color(pal().muted));
        return None;
    }
    let has = |k: Kind| kinds.contains(&k);
    let on = !st.busy;
    let mut act = None;
    let button = |ui: &mut egui::Ui, label: &str| crate::kit::secondary(ui, label, on);
    ui.label(RichText::new("Actions").strong());
    ui.horizontal_wrapped(|ui| {
        for (kind, label, make) in [
            (Kind::Activate, "Activate…", (|| Act::SetActive(true)) as fn() -> Act),
            (Kind::Deactivate, "Deactivate…", || Act::SetActive(false)),
            (Kind::ResetEmail, "Send password reset email…", || Act::ResetEmail),
            (Kind::Revoke, "Revoke all sessions…", || Act::RevokeSessions),
            (Kind::RemoveMfa, "Remove multi-factor…", || Act::RemoveMfa),
            (Kind::VerifyEmail, "Mark email as verified…", || Act::VerifyEmail),
        ] {
            if has(kind) && button(ui, label) {
                act = Some(make());
            }
        }
    });
    if has(Kind::Role) {
        act = roles_section(ui, st, d, on).or(act);
    }
    if let Some(a) = member::section(ui, st, &kinds, d, on) {
        act = Some(a);
    }
    if has(Kind::SetPassword) {
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("Temporary password").id;
            ui.add(egui::TextEdit::singleline(&mut st.password.0).id(field).password(true).char_limit(PASSWORD_MAX).desired_width(200.0)).labelled_by(label);
            crate::kit::forget_undo(ui.ctx(), field);
            let fits = !st.password.0.is_empty() && st.password.0.len() <= PASSWORD_MAX;
            if crate::kit::secondary(ui, "Set password…", on && fits) {
                act = Some(Act::SetPassword(std::mem::take(&mut st.password)));
            }
        });
    }
    if has(Kind::Edit) {
        ui.add_space(6.0);
        if st.edit.as_ref().is_some_and(|e| e.0 != d.stamp) {
            st.edit = None;
        }
        if let Some((_, typed)) = &mut st.edit {
            egui::Grid::new("admin_user_edit").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
                for (i, (_, label, max)) in FIELDS.iter().enumerate() {
                    let l = ui.label(*label).id;
                    ui.add(egui::TextEdit::singleline(&mut typed[i]).char_limit(*max).desired_width(260.0)).labelled_by(l);
                    ui.end_row();
                }
            });
            let list = changes(d, typed);
            let mut close = false;
            ui.horizontal_wrapped(|ui| {
                if crate::kit::secondary(ui, "Save changes…", on && !list.is_empty()) {
                    act = Some(Act::Patch(list));
                }
                close = button(ui, "Discard");
            });
            if close {
                st.edit = None;
            }
        } else if button(ui, "Edit profile fields…") {
            st.edit = Some((d.stamp.clone(), prefill(d)));
        }
    }
    let act = act?;
    st.notice = None;
    Some(ask(server, d, act))
}

/// May this confirmed change still be sent? Asked again at the click: permissions may have been re-read while the dialog was open.
pub fn still_allowed(st: &Actions, access: &Access, me: &str, d: &Detail, w: &Write) -> bool {
    !st.busy && !st.refused(&w.id, "") && !st.refused(&w.id, w.act.team()) && d.row.id == w.id && d.stamp == w.stamp && allowed(access, me, d).contains(&w.act.kind())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(extra: Value) -> Value {
        let mut v = json!({"id": "u1", "username": "bob", "email": "bob@x.io", "roles": "system_user"});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    }

    fn det(extra: Value) -> Detail {
        users::detail(&user(extra), Err("x".into())).unwrap()
    }

    fn admin_access() -> Access {
        Access::from_roles(&["system_admin".to_string()], &Value::Null)
    }

    fn manager(perms: &[&str]) -> Access {
        Access::from_roles(&["system_user_manager".to_string()], &json!([{"permissions": perms}]))
    }

    const WRITE: &str = "sysconsole_write_user_management_users";

    #[test]
    fn nothing_without_write_permission_on_myself_on_bots_or_on_admins_above_me() {
        let admin = admin_access();
        let d = det(json!({}));
        assert!(!allowed(&admin, "me", &d).is_empty());
        assert!(allowed(&admin, "u1", &d).is_empty(), "my own account");
        assert!(allowed(&admin, "", &d).is_empty(), "who I am is unknown");
        assert!(allowed(&manager(&["sysconsole_read_user_management_users"]), "me", &d).is_empty(), "read only");
        assert!(allowed(&Access::default(), "me", &d).is_empty());
        assert_eq!(allowed(&admin, "me", &det(json!({"is_bot": true}))), [Kind::AddTeam, Kind::TeamRole, Kind::LeaveTeam]);
        let boss = det(json!({"roles": "system_user system_admin"}));
        assert!(allowed(&manager(&[WRITE, "edit_other_users", "manage_roles"]), "me", &boss).is_empty());
        assert!(allowed(&admin, "me", &boss).contains(&Kind::Deactivate));
    }

    #[test]
    fn each_action_needs_its_own_permission_and_state() {
        use Kind::*;
        let d = det(json!({"mfa_active": true}));
        assert_eq!(allowed(&manager(&[WRITE]), "me", &d), [Deactivate, ResetEmail, SetPassword]);
        assert_eq!(allowed(&manager(&[WRITE, "edit_other_users"]), "me", &d), [Deactivate, ResetEmail, SetPassword, RemoveMfa, Revoke, Edit]);
        assert_eq!(allowed(&manager(&[WRITE, "remove_user_from_team"]), "me", &d), [Deactivate, ResetEmail, SetPassword, LeaveTeam]);
        assert!(!allowed(&admin_access(), "me", &det(json!({"roles": "system_guest"}))).contains(&TeamRole));
        assert!(allowed(&manager(&[WRITE, "manage_roles"]), "me", &d).contains(&Role));
        assert!(!allowed(&manager(&[WRITE]), "me", &d).contains(&VerifyEmail));
        assert!(allowed(&admin_access(), "me", &d).contains(&VerifyEmail));
        assert_eq!(allowed(&admin_access(), "me", &det(json!({"delete_at": 5}))), [Activate]);
        let ldap = allowed(&admin_access(), "me", &det(json!({"auth_service": "ldap"})));
        assert!(!ldap.contains(&Deactivate) && !ldap.contains(&SetPassword) && !ldap.contains(&ResetEmail));
        assert!(allowed(&admin_access(), "me", &det(json!({"auth_service": "ldap", "delete_at": 1}))).is_empty());
        assert!(!allowed(&admin_access(), "me", &det(json!({"roles": "system_guest"}))).contains(&Role));
    }

    #[test]
    fn a_changed_user_or_my_own_account_is_never_written() {
        let d = det(json!({}));
        let (_, w) = ask("s", &d, Act::SetActive(false));
        assert_eq!(check("me", &w, &user(json!({}))), Ok(()));
        assert_eq!(check("u1", &w, &user(json!({}))), Err(OWN));
        assert_eq!(check("", &w, &user(json!({}))), Err(OWN));
        for changed in [json!({"roles": "system_user system_admin"}), json!({"email": "new@x.io"}), json!({"delete_at": 9}), json!({"username": "rob"}), json!({"position": "CEO"}), json!({"id": "u2"})] {
            assert_eq!(check("me", &w, &user(changed.clone())), Err(STALE), "{changed}");
        }
        // and at the click: another open user, or a permission taken away meanwhile
        let st = Actions::default();
        assert!(still_allowed(&st, &admin_access(), "me", &d, &w));
        assert!(!still_allowed(&st, &Access::default(), "me", &d, &w));
        assert!(!still_allowed(&st, &admin_access(), "me", &det(json!({"id": "u2"})), &w));
        assert!(!still_allowed(&Actions { busy: true, ..Default::default() }, &admin_access(), "me", &d, &w), "one at a time");
    }

    #[test]
    fn the_requests_match_the_server() {
        let fresh = stamp(&user(json!({"roles": "system_user system_post_all system_manager"})));
        let r = |a: Act| {
            let (m, p, b) = request("u1", &fresh, &a).unwrap();
            format!("{m} {p} {b}")
        };
        assert_eq!(r(Act::SetActive(false)), r#"PUT /users/u1/active {"active":false}"#);
        assert_eq!(r(Act::ResetEmail), r#"POST /users/password/reset/send {"email":"bob@x.io"}"#);
        assert_eq!(r(Act::SetPassword(Secret("hunter22".into()))), r#"PUT /users/u1/password {"new_password":"hunter22"}"#);
        assert_eq!(r(Act::RemoveMfa), r#"PUT /users/u1/mfa {"activate":false}"#);
        assert_eq!(r(Act::VerifyEmail), "POST /users/u1/email/verify/member {}");
        assert_eq!(r(Act::RevokeSessions), "POST /users/u1/sessions/revoke/all {}");
        assert_eq!(r(Act::SetRole("system_admin")), r#"PUT /users/u1/roles {"roles":"system_user system_post_all system_manager system_admin"}"#);
        assert_eq!(r(Act::SetRole("system_manager")), r#"PUT /users/u1/roles {"roles":"system_user system_post_all system_manager"}"#, "not twice");
        assert_eq!(r(Act::TakeRole("system_manager")), r#"PUT /users/u1/roles {"roles":"system_user system_post_all"}"#);
        assert_eq!(r(Act::SetRole("")), r#"PUT /users/u1/roles {"roles":"system_user system_post_all"}"#);
        assert_eq!(r(Act::Patch(vec![("position", "Ops".into())])), r#"PUT /users/u1/patch {"position":"Ops"}"#);
        let t = |id: &str| Team { id: id.into(), name: "Ops".into(), admin: None };
        assert_eq!(r(Act::AddTeam(t("t1"))), r#"POST /teams/t1/members {"team_id":"t1","user_id":"u1"}"#);
        assert_eq!(r(Act::TeamAdmin(t("t1"), true)), r#"PUT /teams/t1/members/u1/schemeRoles {"scheme_admin":true,"scheme_user":true}"#);
        assert_eq!(r(Act::LeaveTeam(t("t1"))), "DELETE /teams/t1/members/u1 null");
        assert_eq!(r(Act::RevokeSession("s1".into(), "x".into())), r#"POST /users/u1/sessions/revoke {"session_id":"s1"}"#);
        assert!(request("u1", &fresh, &Act::LeaveTeam(t("../x"))).is_err());
    }

    #[test]
    fn nothing_is_written_when_the_user_changed_or_is_me() {
        let send_to = |me: &'static str, now: &'static str| {
            let (c, asked) = super::super::crud::serve(vec![(200, me), (200, now), (200, "{}")]);
            let r = send(&c, &ask("s", &det(json!({"roles": "system_user system_admin system_manager"})), Act::TakeRole("system_admin")).1);
            let asked = asked.lock().unwrap().clone();
            (r, asked)
        };
        const ME: &str = r#"{"id":"me","username":"me"}"#;
        const SHOWN: &str = r#"{"id":"u1","username":"bob","email":"bob@x.io","roles":"system_user system_admin system_manager"}"#;
        let (r, asked) = send_to(ME, SHOWN);
        assert!(r.is_ok());
        assert_eq!(asked[1..], ["GET /users/u1".to_string(), r#"PUT /users/u1/roles {"roles":"system_user system_manager"}"#.to_string()]);
        // another administrator took the manager role away meanwhile: it is not given back
        let (r, asked) = send_to(ME, r#"{"id":"u1","username":"bob","email":"bob@x.io","roles":"system_user system_admin"}"#);
        assert!(r.is_err_and(|e| e == STALE) && asked.len() == 2, "{asked:?}");
        let (r, asked) = send_to(r#"{"id":"u1","username":"bob"}"#, SHOWN);
        assert!(r.is_err_and(|e| e == OWN) && asked.len() == 2, "{asked:?}");
    }

    #[test]
    fn roles_held_and_not_held_and_the_questions_about_them() {
        let d = det(json!({"roles": "system_user system_admin system_manager"}));
        let names = |held| admin_roles(&d, held).iter().map(|r| r.0).collect::<Vec<_>>();
        assert_eq!(names(true), ["system_admin", "system_manager"]);
        assert_eq!(names(false), ["system_user_manager", "system_read_only_admin", "system_custom_group_admin", "system_shared_channel_manager"]);
        let q = |d: &Detail, act| ask("s", d, act).0;
        assert_eq!(q(&d, Act::SetRole("")).details, ["Takes away: System admin", "Takes away: System manager"]);
        for act in [Act::SetRole(""), Act::TakeRole("system_admin")] {
            let c = q(&d, act);
            assert!(c.prompt().as_deref() == Some("Type bob to confirm") && c.risk_text().contains("no longer administer"));
        }
        assert!(q(&d, Act::TakeRole("system_manager")).prompt().is_none());
        assert!(q(&det(json!({"roles": "system_user system_manager"})), Act::SetRole("")).prompt().is_none());
        // no role is preselected
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| drop(section(ui, &mut Actions::default(), &admin_access(), "me", "s", &d)));
        out.textures_delta.clear();
        assert!(format!("{:?}", out.shapes).contains("Choose a role"));
    }

    /// The answer to a change puts the choice back to none, so nothing can be chosen before it.
    #[test]
    fn a_role_is_chosen_only_while_no_change_is_on_its_way() {
        for busy in [true, false] {
            let ctx = egui::Context::default();
            let (d, mut st) = (det(json!({})), Actions { busy, ..Default::default() });
            let mut texts = |events| {
                let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| drop(section(ui, &mut st, &admin_access(), "me", "s", &d)));
                out.textures_delta.clear();
                out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect().center())) } else { None }).collect::<Vec<_>>()
            };
            texts(vec![]);
            let pos = texts(vec![]).into_iter().find(|t| t.0 == "Choose a role").unwrap().1;
            let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![egui::Event::PointerMoved(pos)], vec![button(true)], vec![button(false)], vec![]] {
                texts(events);
            }
            assert_eq!(texts(vec![]).iter().any(|t| t.0 == "Custom group manager"), !busy);
        }
    }

    #[test]
    fn only_edited_fields_are_sent_even_when_the_shown_value_was_cleaned() {
        let d = det(json!({"first_name": "Bo\u{202e}b", "position": "x".repeat(128)}));
        let mut typed = prefill(&d);
        assert!(changes(&d, &typed).is_empty());
        assert_eq!(typed[4].len(), 128, "not cut shorter than the server allows");
        typed[EMAIL] = " b@y.io ".into();
        assert_eq!(changes(&d, &typed), [("email", "b@y.io".to_string())]);
    }

    #[test]
    fn confirmations_name_the_user_and_ask_for_the_name_on_risky_ones() {
        let d = det(json!({"first_name": "Bob"}));
        let (c, _) = ask("chat.example.com", &d, Act::SetActive(false));
        assert_eq!(c.title(), "Deactivate user @bob (Bob)?");
        assert!(c.prompt().is_none());
        let team = |admin| Act::TeamAdmin(Team { id: "t1".into(), name: "Ops".into(), admin: None }, admin);
        for act in [Act::SetPassword(Secret("s3cret-pw".into())), Act::SetRole("system_admin"), Act::SetRole("system_custom_group_admin"), team(true)] {
            let (c, _) = ask("s", &d, act);
            assert_eq!(c.prompt().as_deref(), Some("Type bob to confirm"));
            assert!(!c.ready() && !c.lines().concat().contains("s3cret"), "the password is never shown");
        }
        assert!(ask("s", &d, team(false)).0.prompt().is_none());
        for name in ["al\u{202E}ice", "al\u{200B}ice"] {
            let d = det(json!({"username": name}));
            for act in [Act::SetRole("system_admin"), Act::SetRole("system_custom_group_admin"), team(true)] {
                assert_eq!(ask("s", &d, act).0.prompt().as_deref(), Some("Type GRANT to confirm"), "a name that looks like another");
            }
        }
        let (c, _) = ask("s", &d, Act::Patch(vec![("email", "new@x.io".into())]));
        assert!(c.title().starts_with("Save changes to user @bob"));
        assert_eq!(c.details, ["Email: bob@x.io → new@x.io"]);
        // the server never says whether the address is verified already, so the question must not claim that it is not
        let (c, _) = ask("s", &d, Act::VerifyEmail);
        assert!(c.lines().concat().contains("does not say whether it already is"));
    }

    #[test]
    fn a_refusal_hides_the_actions_and_reset_keeps_it() {
        let mut st = Actions { busy: true, ..Default::default() };
        st.reset();
        assert!(st.busy, "closing the console does not allow a second write");
        st.wrote("u1".into(), Err("403 Forbidden: nope".into()));
        assert!(!st.busy && st.refused("u1", ""));
        st.for_id = "u1".into();
        st.password.0.push_str("abc");
        st.forget();
        assert!(st.password.0.is_empty() && st.notice.is_some(), "leaving the user drops the password, not the answer");
        st.password.0.push_str("abc");
        st.reset();
        assert!(st.refused("u1", "") && st.password.0.is_empty() && st.notice.is_none());
        let d = det(json!({}));
        let (_, w) = ask("s", &d, Act::SetActive(false));
        assert!(!still_allowed(&st, &admin_access(), "me", &d, &w));
        // only that user: the next one is still offered
        let other = det(json!({"id": "u2"}));
        let (_, w) = ask("s", &other, Act::SetActive(false));
        assert!(still_allowed(&st, &admin_access(), "me", &other, &w));
    }

    #[test]
    fn a_refused_team_change_blocks_only_that_team() {
        let d = det(json!({}));
        let t = |id: &str| Team { id: id.into(), name: "T".into(), admin: None };
        let leave = |id: &str| ask("s", &d, Act::LeaveTeam(t(id))).1;
        let mut st = Actions::default();
        st.sending(&leave("a"));
        st.reset();
        st.wrote("u1".into(), Err("403 Forbidden: no".into()));
        let may = |w: &Write| still_allowed(&st, &admin_access(), "me", &d, w);
        assert!(!may(&leave("a")));
        assert!(may(&leave("b")) && may(&ask("s", &d, Act::SetActive(false)).1));
    }

    #[test]
    fn a_lost_answer_says_the_change_may_have_happened() {
        let lost: Box<dyn std::error::Error> = Box::new(ureq::Error::ConnectionFailed);
        assert!(list::uncertain(lost.to_string()).contains("may have been made"));
        let said: Box<dyn std::error::Error> = "403 Forbidden: x".into();
        assert_eq!(list::uncertain(said.to_string()), "403 Forbidden: x");
    }

    #[test]
    fn nothing_extra_is_read_without_permission() {
        let w = want(&manager(&[WRITE, "add_user_to_team"]), "me");
        assert!(w.team_roles && w.all_teams && !w.sessions);
        let w = want(&manager(&["edit_other_users", "add_user_to_team"]), "me");
        assert!(!w.team_roles && !w.all_teams && !w.sessions, "no Users write permission");
    }

    #[test]
    fn egui_keeps_no_history_of_a_typed_password() {
        let ctx = egui::Context::default();
        let mut st = Actions::default();
        let d = det(json!({}));
        let id = egui::Id::unique(PASSWORD_ID);
        let mut time = 0.0;
        let mut frame = |st: &mut Actions, events: Vec<egui::Event>| {
            time += 2.0; // long enough for egui to make an undo point
            ctx.memory_mut(|m| m.request_focus(id));
            let input = egui::RawInput { events, time: Some(time), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| drop(section(ui, st, &admin_access(), "me", "s", &d)));
            out.textures_delta.clear();
        };
        frame(&mut st, vec![]);
        for t in ["sec", "ret"] {
            frame(&mut st, vec![egui::Event::Text(t.into())]);
            frame(&mut st, vec![]);
        }
        assert_eq!(st.password.0, "secret", "the field was typed into");
        let state = egui::text_edit::TextEditState::load(&ctx, id).unwrap();
        let other = (state.cursor.char_range().unwrap_or_default(), String::new());
        assert!(!state.undoer().has_undo(&other), "nothing to undo back to");
    }

    #[test]
    fn the_buttons_draw_and_nothing_is_asked_without_a_click() {
        let ctx = egui::Context::default();
        let mut st = Actions::default();
        for d in [det(json!({"mfa_active": true})), det(json!({"delete_at": 3})), det(json!({"id": "me"}))] {
            st.edit = Some((d.stamp.clone(), prefill(&d)));
            for _ in 0..3 {
                let mut asked = false;
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| asked = section(ui, &mut st, &admin_access(), "me", "s", &d).is_some());
                out.textures_delta.clear();
                assert!(!asked);
            }
        }
    }
}
