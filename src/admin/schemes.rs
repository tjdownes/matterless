// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Permissions page of the Admin console (spec 060): what each role may do in the system scheme and in the team override
//! schemes (`POST /roles/names`, `GET /schemes`), and a channel's moderation (`GET /channels/{id}/moderations`, licensed servers only).
//! Server data is hostile: names are checked and capped. The only changes are the confirmed ones in `schemes_edit.rs` and `schemes_team.rs`.
//! shortcut: the first 60 team schemes and 50 channel search results; `sysconsole_*` permissions are left out (the System Roles page's job).
use super::channels;
use super::confirm::{Answer, Confirm};
use super::list::{self, Line, cl, friendly, read_table, title, col, Col};
use super::perms::role_names;
use super::schemes_edit::{self as edit, Changes, LEVELS, ModChanges, Role, RoleWrite};
use super::schemes_team as team;
use super::stats::Slot;
use super::teams;
use crate::api::{Client, safe_id};
use crate::settings::pal;
use eframe::egui::{self, RichText};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const FORBIDDEN: &str = "You do not have permission to see this. Ask a system administrator for the Permissions read permission.";
const SCHEMES_MAX: usize = 60;
/// Most permissions the table lists (all roles of a scheme together; `view` says when it is full), and most in one role to edit.
pub const PERMS_MAX: usize = 2000;

const ADMIN: &str = "system_admin";
const HEADS: [&str; 7] = ["Permission", "Guest", "Member", "Channel", "Team", "Playbook", "System"];
/// The same columns in full, for hover text and screen readers.
const WHO: [&str; COLUMNS] = ["guests", "members", "channel admins", "team admins", "playbook and run admins", "system admins"];
const COLUMNS: usize = 6;

/// One scheme: its roles by column (as in `WHO`).
#[derive(Clone, Debug, PartialEq)]
pub struct Scheme {
    pub id: String,
    pub title: String,
    /// By level (`schemes_edit::SYSTEM`, `TEAM`, `CHANNEL`, `PLAYBOOK`, `RUN`); "" where the column has no role there.
    pub roles: [[String; LEVELS]; COLUMNS],
    /// Display name and description, longer than `title`: what the edit form starts with.
    /// shortcut: line breaks in a description show as spaces, and are lost when it is edited here.
    pub text: [String; 2],
    /// `update_at`, to notice a change before writing.
    pub stamp: i64,
}

pub fn system_scheme() -> Scheme {
    let roles = [
        ["system_guest", "team_guest", "channel_guest", "", ""],
        ["system_user", "team_user", "channel_user", "playbook_member", "run_member"],
        ["", "", "channel_admin", "", ""],
        ["", "team_admin", "", "", ""],
        ["", "", "", "playbook_admin", "run_admin"],
        [ADMIN, "", "", "", ""],
    ];
    Scheme { id: String::new(), title: "System scheme".into(), roles: roles.map(|r| r.map(str::to_string)), text: Default::default(), stamp: 0 }
}

fn scheme(v: &Value) -> Option<Scheme> {
    let id = safe_id(v["id"].as_str()?).ok()?.to_string();
    let r = |k: &str| role_names(v[k].as_str().unwrap_or("")).into_iter().next().unwrap_or_default();
    // a key the server does not send reads as "", no role
    let roles = [
        ["", "default_team_guest_role", "default_channel_guest_role", "", ""],
        ["", "default_team_user_role", "default_channel_user_role", "default_playbook_member_role", "default_run_member_role"],
        ["", "", "default_channel_admin_role", "", ""],
        ["", "default_team_admin_role", "", "", ""],
        ["", "", "", "default_playbook_admin_role", "default_run_admin_role"],
        [""; LEVELS],
    ];
    let roles = roles.map(|keys| keys.map(r));
    Some(Scheme { id, title: title(&cl(&v["display_name"], 64), &cl(&v["name"], 64)).to_string(), roles, text: [cl(&v["display_name"], 128), cl(&v["description"], 1024)], stamp: list::ms(&v["update_at"]) })
}

/// A permission as words, and which columns have it.
#[derive(Clone, Debug, PartialEq)]
pub struct Perm {
    name: String,
    has: [bool; COLUMNS],
}

/// "create_public_channel" as "Create public channel".
pub fn words(name: &str) -> String {
    let s = name.replace('_', " ");
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// The table of a scheme from the answer of `POST /roles/names`.
fn matrix(s: &Scheme, answer: &Value) -> Result<Vec<Perm>, String> {
    let roles = answer.as_array().ok_or("unexpected answer")?;
    let mut all: BTreeMap<String, [bool; COLUMNS]> = BTreeMap::new();
    for role in roles.iter().take(20) {
        let Some(name) = role["name"].as_str() else { continue };
        let columns: Vec<usize> = (0..COLUMNS).filter(|&i| s.roles[i].iter().any(|r| r == name)).collect();
        if columns.is_empty() && name == ADMIN {
            continue; // read with an override scheme, but not part of it
        }
        for p in role["permissions"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            let ok = !p.is_empty() && p.len() <= 100 && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
            if ok && !p.starts_with("sysconsole_") && (all.len() < PERMS_MAX || all.contains_key(p)) {
                let has = all.entry(p.to_string()).or_default();
                columns.iter().for_each(|&i| has[i] = true);
            }
        }
    }
    Ok(all.into_iter().map(|(name, has)| Perm { name: words(&name), has }).collect())
}

/// The server's moderated permissions: nothing else is ever sent back.
const MODERATED: [&str; 5] = ["create_post", "create_reactions", "manage_members", "use_channel_mentions", "manage_bookmarks"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    /// `None`: not offered for this role.
    value: Option<bool>,
    enabled: Option<bool>,
}

impl Cell {
    /// The present value, if the server says it may be changed.
    pub fn changeable(self) -> Option<bool> {
        self.value.filter(|_| self.enabled == Some(true))
    }

    /// "Yes", "No", "-" (not offered), "(locked)" when the scheme does not let it be changed.
    fn text(self) -> String {
        match self.value {
            Some(v) => format!("{}{}", if v { "Yes" } else { "No" }, if self.enabled == Some(false) { " (locked)" } else { "" }),
            None => "-".into(),
        }
    }
}

/// One moderated permission of a channel.
#[derive(Clone, Debug, PartialEq)]
pub struct Moderation {
    pub key: String,
    members: Cell,
    guests: Cell,
}

impl Moderation {
    pub fn cell(&self, guests: bool) -> Cell {
        if guests { self.guests } else { self.members }
    }
}

pub fn moderations(v: &Value) -> Result<Vec<Moderation>, String> {
    let cell = |r: &Value| Cell { value: r["value"].as_bool(), enabled: r["enabled"].as_bool() };
    let rows = v.as_array().ok_or("unexpected answer")?;
    Ok(rows.iter().take(20).map(|m| Moderation { key: cl(&m["name"], 64), members: cell(&m["roles"]["members"]), guests: cell(&m["roles"]["guests"]) }).collect())
}

pub enum Req {
    Schemes,
    /// The roles of one scheme, and the teams that use it (none for the system scheme).
    Roles(Box<Scheme>),
    Channels(String),
    Moderations(String),
    SaveRoles(Vec<RoleWrite>),
    /// The channel, what was shown, and the patch.
    SaveModerations(String, Vec<Moderation>, Value),
    /// A change to a team override scheme or to who uses it.
    Team(team::Write),
    /// Teams by name, to add one to a scheme.
    Teams(String),
}

pub enum Ans {
    Schemes(Vec<Scheme>),
    /// The table, the teams using the scheme (none for the system scheme) or why they are not known, and the roles as given.
    Roles(Vec<Perm>, TeamsUsing, Vec<Role>),
    Channels(Vec<channels::Row>),
    Moderations(Vec<Moderation>),
    Saved,
    /// A `Req::Team` was done: the scheme to show next.
    Team(String),
    Teams(Vec<teams::Row>),
}

type TeamsUsing = Result<Vec<teams::Row>, String>;

/// Runs on a worker thread.
pub fn fetch(c: &Client, req: Req) -> Result<Ans, String> {
    let err = |e: Box<dyn std::error::Error>| friendly(&e.to_string(), FORBIDDEN);
    Ok(match req {
        Req::Schemes => {
            let v = c.get_value(&format!("/schemes?scope=team&page=0&per_page={SCHEMES_MAX}")).map_err(err)?;
            Ans::Schemes(v.as_array().ok_or("unexpected answer")?.iter().filter_map(scheme).take(SCHEMES_MAX).collect())
        }
        Req::Roles(s) => {
            let mut names: Vec<&str> = s.roles.iter().flatten().map(String::as_str).filter(|n| !n.is_empty() && *n != ADMIN).collect();
            names.push(ADMIN); // for an override scheme too: it tells which permissions this server knows
            let answer = c.post_value("/roles/names", json!(names)).map_err(err)?;
            let table = matrix(&s, &answer)?;
            // best effort: it needs the Teams read permission
            let teams = if s.id.is_empty() { Ok(Vec::new()) } else { team::teams_of(c, &s.id) };
            Ans::Roles(table, teams, edit::roles(&answer))
        }
        Req::Channels(term) => {
            let q = channels::Query { term, ..Default::default() };
            let v = c.post_value("/channels/search", channels::search_body(&q)).map_err(err)?;
            Ans::Channels(list::page_of(&v, "channels", 0, list::PER_PAGE, channels::row).0)
        }
        Req::Moderations(id) => {
            let id = safe_id(&id).map_err(|e| e.to_string())?;
            // without a licence the server refuses with 403: its own words say so
            let v = c.get_value(&format!("/channels/{id}/moderations")).map_err(|e| e.to_string())?;
            Ans::Moderations(moderations(&v)?)
        }
        // the server's own words on a refusal: a missing licence and a missing permission read differently
        Req::SaveRoles(writes) => {
            edit::save_roles(c, &writes)?;
            Ans::Saved
        }
        Req::SaveModerations(id, shown, patch) => {
            edit::save_moderations(c, &id, &shown, patch)?;
            Ans::Saved
        }
        Req::Team(w) => Ans::Team(team::write(c, w)?),
        Req::Teams(term) => match teams::fetch(c, teams::Req::List(teams::Query { term, page: 0 }))? {
            teams::Ans::List { rows, .. } => Ans::Teams(rows),
            _ => return Err("unexpected answer".into()),
        },
    })
}

#[derive(Default)]
pub struct State {
    count: u64,
    schemes: Slot<Vec<Scheme>>,
    /// The id of the shown scheme ("" is the system scheme).
    pick: String,
    roles: Slot<(Vec<Perm>, TeamsUsing, Vec<Role>)>,
    filter: String,
    term: String,
    found: Slot<Vec<channels::Row>>,
    /// The name of the channel whose moderation is shown.
    channel: String,
    channel_id: String,
    moderation: Slot<Vec<Moderation>>,
    /// The role editor is open, on this column.
    editing: bool,
    column: usize,
    changes: Changes,
    mod_changes: ModChanges,
    /// The name form and the team search of an override scheme.
    team: team::State,
    confirm: Option<(Confirm, Req)>,
    /// The save on its way, or how the last one went.
    save: Slot<()>,
    /// It was a moderation save (else a role save).
    saved_moderation: bool,
}

impl State {
    /// Ticked and not saved.
    pub fn drafts(&self) -> bool {
        !self.changes.is_empty() || !self.mod_changes.is_empty() || self.team.unsaved()
    }

    /// A team override scheme is shown: its roles need one more permission to write.
    pub fn on_override(&self) -> bool {
        !self.pick.is_empty()
    }

    pub fn confirm_open(&self) -> bool {
        self.confirm.is_some()
    }

    fn saving(&self) -> bool {
        self.save.seq != 0 && self.save.data.is_none()
    }

    /// The question before a save. `may`: whether I may still send this request.
    pub fn show_confirm(&mut self, ui: &mut egui::Ui, may: impl Fn(&Req) -> bool) -> Option<(u64, Req)> {
        let (mut c, req) = self.confirm.take()?;
        if !may(&req) {
            return None;
        }
        match c.show(ui) {
            Answer::Pending => {
                self.confirm = Some((c, req));
                None
            }
            Answer::Confirmed => Some(self.send(req)),
            Answer::Cancelled => None,
        }
    }

    /// Forgets everything but the count, so that an answer still on its way is ignored.
    pub fn reset(&mut self) {
        *self = State { count: self.count, ..Default::default() };
    }

    fn send(&mut self, req: Req) -> (u64, Req) {
        self.saved_moderation = matches!(req, Req::SaveModerations(..));
        self.save.ask(&mut self.count, req)
    }

    /// True when a save was refused for lack of permission.
    pub fn apply(&mut self, seq: u64, r: Result<Ans, String>) -> bool {
        if seq == self.save.seq {
            if let Ok(Ans::Team(next)) = &r {
                self.pick.clone_from(next);
                self.team = team::State::default();
            }
            let r = r.map(|_| ());
            let refused = r.as_ref().is_err_and(|e| crate::api::status(e) == Some(403));
            self.save.data = Some(r);
            // whatever happened, show what the server has now; the other section's ticks stay
            self.moderation = Slot::default();
            if self.saved_moderation {
                self.mod_changes.clear();
            } else {
                self.schemes = Slot::default();
                self.team.found = Slot::default();
                self.roles = Slot::default(); // and the moderation's limits come from these
                self.changes.clear();
            }
            return refused;
        }
        macro_rules! take {
            ($($slot:ident).+, $p:pat => $v:expr) => {
                if seq == self.$($slot).+.seq {
                    self.$($slot).+.data = Some(r.and_then(|a| match a {
                        $p => Ok($v),
                        _ => Err("unexpected answer".into()),
                    }));
                    return false;
                }
            };
        }
        take!(schemes, Ans::Schemes(s) => s);
        take!(roles, Ans::Roles(t, teams, roles) => (t, teams, roles));
        take!(found, Ans::Channels(c) => c);
        take!(team.found, Ans::Teams(t) => t);
        if seq == self.moderation.seq
            && let Ok(Ans::Moderations(rows)) = &r
        {
            // a tick the server now already has, or no longer lets be changed, is no longer a change
            self.mod_changes.retain(|(key, guests), on| rows.iter().any(|m| &m.key == key && m.cell(*guests).changeable() == Some(!*on)));
        }
        take!(moderation, Ans::Moderations(m) => m);
        false
    }
}

/// What I may do on this page.
#[derive(Clone, Copy, Default)]
pub struct Can {
    /// Read channels, so their moderation is offered.
    pub channels: bool,
    pub edit: bool,
    /// Also write the roles of team override schemes.
    pub edit_override: bool,
    pub moderate: bool,
}

/// The page. Returns the request to send, if one is due.
pub fn view(ui: &mut egui::Ui, st: &mut State, can: Can, server: &str) -> Option<(u64, Req)> {
    ui.heading("Permissions");
    ui.label(RichText::new(if can.edit { "Which roles may do what. Nothing changes until you review and confirm it." } else { "Read-only: which roles may do what." }).color(pal().muted));
    save_line(ui, st);
    ui.add_space(6.0);
    // one request a frame: the list first, then the shown scheme
    if st.schemes.seq == 0 {
        return Some(st.schemes.ask(&mut st.count, Req::Schemes));
    }
    if st.schemes.data.is_none() && !st.pick.is_empty() {
        // read again after a change: until the list is here, the picked scheme is not in it
        ui.label(RichText::new("Loading team override schemes…").color(pal().muted));
        return None;
    }
    let overrides: &[Scheme] = match &st.schemes.data {
        Some(Ok(s)) => s,
        _ => &[],
    };
    let system = system_scheme();
    let shown = overrides.iter().find(|s| s.id == st.pick).unwrap_or(&system);
    let mut pick = shown.id.clone();
    let r = egui::ComboBox::from_id_salt("admin_scheme").selected_text(&shown.title).width(260.0).show_ui(ui, |ui| {
        for s in std::iter::once(&system).chain(overrides) {
            ui.selectable_value(&mut pick, s.id.clone(), &s.title);
        }
    });
    crate::a11y::name(&r.response, "Permission scheme");
    match &st.schemes.data {
        Some(Ok(s)) if s.is_empty() => {
            ui.label(RichText::new("No team override schemes (creating them needs a licence).").color(pal().muted));
        }
        Some(Err(e)) => {
            ui.colored_label(pal().danger, format!("Team override schemes: {e}"));
        }
        None => {
            ui.label(RichText::new("Loading team override schemes…").color(pal().muted));
        }
        _ => {}
    }
    if (matches!(st.schemes.data, Some(Err(_))) || matches!(st.roles.data, Some(Err(_)))) && ui.button("Try again").clicked() {
        st.roles = Slot::default(); // asked again on the next frame
        st.changes.clear(); // ticked against what may no longer be there
        ui.ctx().request_repaint();
        return Some(st.schemes.ask(&mut st.count, Req::Schemes));
    }
    if pick != st.pick {
        st.pick = pick;
        st.roles = Slot::default();
        st.changes.clear();
        st.team = team::State::default();
    }
    let mut out = None;
    if st.roles.seq == 0 {
        let s = overrides.iter().find(|s| s.id == st.pick).unwrap_or(&system).clone();
        out = Some(st.roles.ask(&mut st.count, Req::Roles(Box::new(s))));
    }
    let shown = overrides.iter().find(|s| s.id == st.pick).unwrap_or(&system);
    let saving = st.saving();
    let can_edit = can.edit && (st.pick.is_empty() || can.edit_override);
    if let Some((perms, teams, roles)) = list::loaded(ui, &st.roles.data) {
        if can.edit {
            // one kind of change at a time: a new scheme or a move reads the roles again, which would drop the ticks
            let free = !saving && st.changes.is_empty();
            let act = ui.add_enabled_ui(free, |ui| team::view(ui, &mut st.team, overrides, shown, teams, server)).inner;
            if !st.changes.is_empty() {
                ui.label(RichText::new("Save or undo the changed permissions to change the schemes themselves.").color(pal().muted));
            }
            match act {
                Some(team::Act::Find(term)) if out.is_none() => out = Some(st.team.found.ask(&mut st.count, Req::Teams(term))),
                Some(team::Act::Ask(c, w)) => st.confirm = Some((*c, Req::Team(w))),
                _ => {}
            }
        } else if !st.pick.is_empty() {
            ui.add(egui::Label::new(team::teams_line(teams)).wrap());
        }
        ui.horizontal_wrapped(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut st.filter).hint_text("Filter permissions").char_limit(60).desired_width(220.0));
            crate::a11y::name(&r, "Filter permissions");
            if can_edit {
                ui.toggle_value(&mut st.editing, "Edit permissions");
            }
        });
        if perms.len() >= PERMS_MAX {
            ui.label(RichText::new(format!("Only {PERMS_MAX} permissions are listed; there may be more.")).color(pal().muted));
        }
        let want = st.filter.trim().to_lowercase();
        ui.label(RichText::new("Channel, Team, Playbook (runs included) and System are those administrators.").color(pal().muted));
        if can.edit && !can_edit {
            ui.label(RichText::new("Changing an override scheme also needs the System Roles write permission.").color(pal().muted));
        }
        if can_edit && st.editing {
            ui.add_enabled_ui(!saving, |ui| editor(ui, shown, roles, &mut st.column, &mut st.changes, &want));
            let ready = !st.changes.is_empty() && !saving;
            if review_bar(ui, &mut st.changes, ready) {
                let writes = edit::plan(shown, roles, &st.changes);
                if writes.is_empty() {
                    st.changes.clear(); // the server already has it all
                } else {
                    st.confirm = Some((role_question(server, shown, &st.changes), Req::SaveRoles(writes)));
                }
            }
        } else {
            perm_table(ui, perms, if st.pick.is_empty() { COLUMNS } else { COLUMNS - 1 }, &want);
        }
    }
    if can.channels {
        let asked = moderation_section(ui, st, can, server, out.is_none());
        out = out.or(asked);
    }
    out
}

/// How the last save went.
fn save_line(ui: &mut egui::Ui, st: &State) {
    if st.saving() {
        ui.label(RichText::new("Saving…").color(pal().muted));
    } else if let Some(r) = &st.save.data {
        match r {
            Ok(()) => drop(ui.label("Saved.")),
            Err(e) => drop(ui.add(egui::Label::new(RichText::new(format!("Save failed: {e}")).color(pal().danger)).wrap())),
        }
    }
}

/// Who has what, read-only: the first `columns` of `WHO`.
fn perm_table(ui: &mut egui::Ui, perms: &[Perm], columns: usize, want: &str) {
    let rows: Vec<&Perm> = perms.iter().filter(|p| want.is_empty() || p.name.to_lowercase().contains(want)).collect();
    let row = |p: &&Perm| {
        let who: Vec<&str> = (0..columns).filter(|&i| p.has[i]).map(|i| WHO[i]).collect();
        let marks = p.has[..columns].iter().map(|&h| if h { "Yes".to_string() } else { "-".into() });
        let label = format!("{}: {}", p.name, if who.is_empty() { "nobody".into() } else { who.join(", ") });
        Line { cells: std::iter::once(p.name.clone()).chain(marks).collect(), dim: false, hover: label.clone(), label }
    };
    let cols: Vec<Col> = HEADS[..=columns].iter().enumerate().map(|(i, h)| if i == 0 { col(h, 220.0, 1.0, 0) } else { col(h, 70.0, 0.0, 0) }).collect();
    read_table(ui, "admin_perm_rows", &cols, &rows, row);
}

/// "Review changes…" (true when clicked) and "Undo all".
fn review_bar<K: Ord>(ui: &mut egui::Ui, changes: &mut std::collections::BTreeMap<K, bool>, ready: bool) -> bool {
    let n = changes.len();
    if n > edit::CHANGES_MAX {
        ui.colored_label(pal().danger, format!("At most {} changes at a time: undo some.", edit::CHANGES_MAX));
    }
    ui.horizontal_wrapped(|ui| {
        let review = ui.add_enabled(ready && n <= edit::CHANGES_MAX, egui::Button::new("Review changes…")).clicked();
        if ui.add_enabled(n > 0, egui::Button::new("Undo all")).clicked() {
            changes.clear();
        }
        ui.label(RichText::new(format!("{n} changed")).color(pal().muted));
        review
    })
    .inner
}

/// Tick boxes for one column of a scheme.
fn editor(ui: &mut egui::Ui, s: &Scheme, roles: &[Role], column: &mut usize, changes: &mut Changes, want: &str) {
    ui.horizontal_wrapped(|ui| {
        for (i, name) in edit::COLUMNS.iter().enumerate() {
            ui.selectable_value(column, i, *name);
        }
    });
    let c = *column;
    if !edit::loaded(s, roles, c) {
        ui.colored_label(pal().danger, "The server did not give all the roles of this column, so it cannot be changed here.");
        return;
    }
    ui.label(RichText::new("Administrators also have what members have.").color(pal().muted));
    let (defaults, withheld) = edit::reset(s, roles, c);
    let hint = "Ticks what a new server gives them. Nothing is sent until you review it. Permissions that are not in this list stay as they are.";
    if ui.add_enabled(!defaults.is_empty(), egui::Button::new(format!("Reset {} to defaults", edit::COLUMNS[c].to_lowercase()))).on_hover_text(hint).on_disabled_hover_text("Everything in this list is at its default. Permissions not listed here are not checked.").clicked() {
        changes.retain(|k, _| k.0 != c);
        changes.extend(defaults);
    }
    let admin = edit::admin_rights(s, roles, c);
    if !admin.is_empty() {
        let more = if admin.len() > 10 { ", …" } else { "" };
        ui.colored_label(pal().warn_text, format!("Also held, not by default, and not changed here or by a reset: {}{more}.", admin.iter().take(10).map(String::as_str).collect::<Vec<_>>().join(", ")));
    }
    if !withheld.is_empty() {
        let names: Vec<String> = withheld.iter().map(|p| words(p)).collect();
        ui.label(RichText::new(format!("Defaults that cannot be given to guests here, so a reset leaves them off: {}.", names.join(", "))).color(pal().muted));
    }
    egui::ScrollArea::vertical().id_salt("admin_perm_edit").max_height(320.0).show(ui, |ui| {
        for &(perm, level) in edit::EDITABLE {
            let name = words(perm);
            if edit::holder(s, c, level).is_none() || !edit::known(roles, perm) || !(want.is_empty() || name.to_lowercase().contains(want)) {
                continue;
            }
            let now = edit::has(s, roles, c, perm);
            if !now && !edit::may_grant(c, perm) {
                continue;
            }
            let mut on = changes.get(&(c, perm)).copied().unwrap_or(now);
            let label = if on == now { name } else { format!("{name} (changed)") };
            if ui.checkbox(&mut on, label).changed() {
                if on == now { changes.remove(&(c, perm)) } else { changes.insert((c, perm), on) };
            }
        }
        crate::a11y::reveal(ui);
    });
}

/// How a confirmation words a switched right.
pub fn change(on: bool) -> &'static str {
    if on { "No -> Yes" } else { "Yes -> No" }
}

/// The confirmation of a role change: every difference, and what taking rights away means.
fn role_question(server: &str, s: &Scheme, changes: &Changes) -> Confirm {
    let effect = if s.id.is_empty() { "Takes effect at once on the whole server, wherever no override scheme applies." } else { "Takes effect at once in every team that uses this scheme." };
    // what is given first: it must not be lost among a reset's many lines
    let lines = [true, false].iter().flat_map(|want| changes.iter().filter(move |c| c.1 == want)).map(|(&(c, perm), &on)| format!("{}: {} {}", edit::COLUMNS[c], words(perm), change(on))).collect();
    let c = Confirm::new(server, "Change", &format!("permissions of the {}", s.title), effect).button("Change permissions").details(lines);
    let given = |perm: &str| changes.iter().any(|(&(column, p), &on)| on && column == 1 && p == perm);
    let roles = edit::ROLE_GRANTS.iter().any(|p| given(p)).then_some("manage other people's roles");
    let power: Vec<&str> = roles.into_iter().chain(edit::REACH_GRANTS.iter().filter(|g| given(g.0)).map(|g| g.1)).collect();
    let (gives, takes) = (changes.values().any(|&on| on), changes.values().any(|&on| !on));
    let lost = "people lose them at once. System administrators are not affected and can put them back.";
    let mut risk = match (gives, takes) {
        (true, true) => format!("You are giving people more rights and also taking rights away: {lost}"),
        (false, true) => format!("You are taking rights away: {lost}"),
        _ => "You are giving people more rights.".into(),
    };
    if !power.is_empty() {
        risk.push_str(&format!(" Every member will be able to {}.", power.join(", ")));
        c.risk(&risk).typed("GRANT")
    } else if changes.iter().any(|(&(column, _), &on)| !on && column <= 1) {
        c.risk(&risk).typed("REMOVE")
    } else {
        c.risk(&risk)
    }
}

/// `free`: no request is going out this frame yet.
fn moderation_section(ui: &mut egui::Ui, st: &mut State, can: Can, server: &str, free: bool) -> Option<(u64, Req)> {
    ui.add_space(12.0);
    ui.label(RichText::new("Channel moderation").strong());
    ui.label(RichText::new("What members and guests may do in one channel. Needs a licensed server.").color(pal().muted));
    let mut out = None;
    ui.horizontal_wrapped(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut st.term).hint_text("Find a channel").char_limit(100).desired_width(220.0));
        crate::a11y::name(&r, "Find a channel");
        if (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.button("Find").clicked() {
            (st.channel, st.channel_id, st.moderation) = (String::new(), String::new(), Slot::default());
            st.mod_changes.clear();
            out = Some(st.found.ask(&mut st.count, Req::Channels(st.term.trim().to_string())));
        }
    });
    let mut picked = None;
    if st.found.seq != 0
        && st.channel.is_empty()
        && let Some(found) = list::loaded(ui, &st.found.data)
    {
        if found.is_empty() {
            ui.label("No channels match.");
        }
        egui::ScrollArea::vertical().id_salt("admin_mod_channels").max_height(160.0).show(ui, |ui| {
            for c in found {
                let name = format!("{} ({}, {})", title(&c.display_name, &c.name), c.team, c.kind.to_lowercase());
                if ui.selectable_label(false, &name).clicked() {
                    picked = Some((c.id.clone(), name));
                }
            }
            crate::a11y::reveal(ui);
        });
    }
    if let Some((id, name)) = picked {
        (st.channel, st.channel_id, st.moderation) = (name, id, Slot::default());
    }
    if !st.channel.is_empty() {
        // also read again after a save, a frame after the roles if both are due
        if st.moderation.seq == 0 && free && out.is_none() {
            out = Some(st.moderation.ask(&mut st.count, Req::Moderations(st.channel_id.clone())));
        }
        ui.label(&st.channel);
        let saving = st.saving();
        if let Some(rows) = list::loaded(ui, &st.moderation.data) {
            if !can.moderate {
                let row = |m: &Moderation| {
                    let (name, members, guests) = (words(&m.key), m.members.text(), m.guests.text());
                    let label = format!("{name}: members {members}, guests {guests}");
                    Line { cells: vec![name.clone(), members, guests], dim: false, hover: name, label }
                };
                read_table(ui, "admin_mod_rows", &[col("Permission", 220.0, 2.0, 0), col("Members", 90.0, 1.0, 0), col("Guests", 90.0, 1.0, 0)], rows, row);
                return out;
            }
            for m in rows.iter().filter(|m| MODERATED.contains(&m.key.as_str())) {
                ui.horizontal_wrapped(|ui| {
                    ui.label(words(&m.key));
                    for (guests, who) in [(false, "Members"), (true, "Guests")] {
                        let cell = m.cell(guests);
                        let Some(now) = cell.changeable() else {
                            ui.label(RichText::new(format!("{who}: {}", cell.text())).color(pal().muted));
                            continue;
                        };
                        let key = (m.key.clone(), guests);
                        let mut on = st.mod_changes.get(&key).copied().unwrap_or(now);
                        let label = if on == now { who.to_string() } else { format!("{who} (changed)") };
                        if ui.add_enabled(!saving, egui::Checkbox::new(&mut on, label)).changed() {
                            if on == now { st.mod_changes.remove(&key) } else { st.mod_changes.insert(key, on) };
                        }
                    }
                });
            }
            let patch = edit::moderation_patch(rows, &st.mod_changes);
            let lines = edit::moderation_lines(&patch);
            if review_bar(ui, &mut st.mod_changes, !lines.is_empty() && !saving) {
                let effect = "Takes effect at once for this channel's members and guests.";
                let c = Confirm::new(server, "Change", &format!("moderation of channel {}", st.channel), effect).button("Change moderation").details(lines);
                st.confirm = Some((c, Req::SaveModerations(st.channel_id.clone(), rows.clone(), patch)));
            }
        }
    }
    out
}

const DEMO_PERMS: [&str; 5] = ["create_post", "add_reaction", "create_public_channel", "manage_team", "manage_system"];

fn demo_teams(scheme: &str) -> Vec<teams::Row> {
    teams::row(&json!({"id": "t1", "display_name": "Design", "scheme_id": scheme})).into_iter().collect()
}

/// What demo mode (which sends no requests) answers.
pub fn demo_answer(req: &Req) -> Result<Ans, String> {
    Ok(match req {
        Req::Schemes => Ans::Schemes(scheme(&json!({"id": "s1", "display_name": "Restricted teams", "default_team_user_role": "team_user", "default_channel_user_role": "channel_user", "default_team_admin_role": "team_admin", "description": "For guests and contractors"})).into_iter().collect()),
        Req::Roles(s) => {
            let mut answer: Vec<Value> = s.roles[..COLUMNS - 1].iter().enumerate().flat_map(|(i, names)| names.iter().filter(|n| !n.is_empty()).map(move |n| json!({"id": n, "name": n, "permissions": &DEMO_PERMS[..=i.min(3)]}))).collect();
            let all: Vec<&str> = edit::EDITABLE.iter().map(|e| e.0).chain(["manage_system"]).collect();
            answer.push(json!({"id": ADMIN, "name": ADMIN, "permissions": all}));
            let answer = json!(answer);
            Ans::Roles(matrix(s, &answer).unwrap_or_default(), Ok(if s.id.is_empty() { Vec::new() } else { demo_teams("s1") }), edit::roles(&answer))
        }
        Req::Channels(_) => Ans::Channels(channels::row(&json!({"id": "c1", "display_name": "Town Square", "type": "O", "team_display_name": "Engineering"})).into_iter().collect()),
        Req::Moderations(_) => Ans::Moderations(moderations(&json!([{"name": "create_post", "roles": {"members": {"value": true, "enabled": true}, "guests": {"value": false, "enabled": false}}}])).unwrap_or_default()),
        Req::Teams(_) => Ans::Teams(demo_teams("")),
        Req::SaveRoles(_) | Req::SaveModerations(..) | Req::Team(_) => return Err("Demo mode: nothing was sent.".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_matrix_puts_each_role_in_its_column() {
        let s = system_scheme();
        let t = matrix(&s, &json!([
            {"name": "team_user", "permissions": ["create_post", "sysconsole_read_about", "Bad Name", 3]},
            {"name": "channel_admin", "permissions": ["create_post", "manage_channel_roles"]},
            {"name": "stranger", "permissions": ["delete_post"]},
        ]))
        .unwrap();
        let names: Vec<&str> = t.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Create post", "Delete post", "Manage channel roles"]);
        assert_eq!(t[0].has, [false, true, true, false, false, false]);
        assert_eq!(t[1].has, [false; COLUMNS]);
        assert!(matrix(&s, &Value::Null).is_err());
    }

    #[test]
    fn an_override_scheme_is_read_with_the_administrator_role_but_lists_only_its_own() {
        let s = Scheme { id: "s1".into(), roles: [["", "tg", "", "", ""], ["", "tu", "", "", ""], [""; LEVELS], [""; LEVELS], [""; LEVELS], [""; LEVELS]].map(|r| r.map(String::from)), ..system_scheme() };
        let answer = r#"[{"id":"u","name":"tu","permissions":["view_team"]},{"id":"a","name":"system_admin","permissions":["view_team","create_post"]}]"#;
        let (c, asked) = super::super::crud::serve(vec![(200, answer), (200, "[]")]);
        let Ok(Ans::Roles(table, _, roles)) = fetch(&c, Req::Roles(Box::new(s))) else { panic!("no roles") };
        assert_eq!(asked.lock().unwrap()[0], r#"POST /roles/names ["tg","tu","system_admin"]"#);
        assert_eq!(table.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["View team"]);
        assert!(edit::known(&roles, "create_post") && !edit::known(&roles, "edit_file_attachment"));
    }

    #[test]
    fn team_schemes_are_read_with_checked_ids_and_role_names() {
        assert!(scheme(&json!({"id": "../x"})).is_none() && scheme(&json!({})).is_none());
        let s = scheme(&json!({"id": "abc", "name": "n", "default_team_user_role": "r1 r2", "default_channel_user_role": "Bad-Name", "default_channel_admin_role": "r3", "default_playbook_member_role": "r4", "default_run_member_role": "r5", "default_playbook_admin_role": "r6", "default_run_admin_role": "r7"})).unwrap();
        assert_eq!((s.title.as_str(), s.roles[1].clone(), s.roles[2][2].as_str(), s.roles[5].concat().len()), ("n", ["", "r1", "", "r4", "r5"].map(String::from), "r3", 0));
        assert_eq!(s.roles[4], ["", "", "", "r6", "r7"]);
    }

    #[test]
    fn moderations_say_what_is_locked_and_what_is_not_offered() {
        let m = moderations(&json!([{"name": "manage_members", "roles": {"members": {"value": false, "enabled": false}}}])).unwrap();
        assert_eq!((m[0].key.as_str(), m[0].members.text().as_str(), m[0].guests.text().as_str()), ("manage_members", "No (locked)", "-"));
        assert!(moderations(&json!({})).is_err());
    }

    #[test]
    fn the_page_asks_once_for_each_thing() {
        let ctx = egui::Context::default();
        let mut s = State::default();
        let run = |s: &mut State| {
            let mut asked = None;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| asked = view(ui, s, Can { channels: true, edit: true, edit_override: true, moderate: true }, "s"));
            out.textures_delta.clear();
            asked
        };
        for _ in 0..2 {
            let (n, req) = run(&mut s).expect("a request");
            s.apply(n, demo_answer(&req));
        }
        assert!(run(&mut s).is_none());
        s.pick = "s1".into();
        s.roles = Slot::default();
        assert!(matches!(run(&mut s), Some((_, Req::Roles(x))) if x.id == "s1"));
        assert!(run(&mut s).is_none());
    }

    #[test]
    fn a_save_forgets_the_ticks_and_reads_again() {
        let mut s = State::default();
        s.changes.insert((1, "create_post"), false);
        assert!(s.drafts());
        let (n, _) = s.save.ask(&mut s.count, Req::SaveRoles(Vec::new()));
        assert!(s.saving());
        assert!(s.apply(n, Err("403 Forbidden: no".into())), "a refusal reads my permissions again");
        assert!(!s.drafts() && !s.saving() && s.roles.seq == 0);
    }

    #[test]
    fn after_a_scheme_change_the_list_is_read_again_and_that_scheme_shown() {
        let ctx = egui::Context::default();
        let mut s = State { mod_changes: [(("create_post".into(), false), false)].into(), ..Default::default() };
        let run = |s: &mut State| {
            let mut asked = None;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| asked = view(ui, s, Can { edit: true, ..Default::default() }, "s"));
            out.textures_delta.clear();
            asked
        };
        let write = || Req::Team(team::Write::Create(["A".into(), String::new()]));
        let (n, _) = s.send(write());
        s.apply(n, Ok(Ans::Team("s1".into())));
        assert!(s.pick == "s1" && s.mod_changes.len() == 1);
        let (list, req) = run(&mut s).unwrap();
        assert!(matches!(req, Req::Schemes));
        assert!(run(&mut s).is_none() && s.pick == "s1", "the pick waits for the list");
        s.apply(list, demo_answer(&req));
        assert!(matches!(run(&mut s), Some((_, Req::Roles(x))) if x.id == "s1"));
        // refused: the reason is kept and the server is asked again
        let (n, _) = s.send(write());
        s.apply(n, Err("Nothing was changed. No licence".into()));
        assert!(matches!(&s.save.data, Some(Err(e)) if e.contains("licence")) && s.schemes.seq == 0);
        // deleted: back to the system scheme
        s.apply(list, demo_answer(&Req::Schemes));
        let (n, _) = s.send(write());
        s.apply(n, Ok(Ans::Team(String::new())));
        assert!(!s.on_override());
    }

    #[test]
    fn a_save_keeps_the_other_sections_ticks() {
        let mut s = State::default();
        s.changes.insert((1, "create_post"), false);
        s.mod_changes.insert(("create_post".into(), false), false);
        let (n, _) = s.send(Req::SaveModerations("c1".into(), Vec::new(), Value::Null));
        s.apply(n, Ok(Ans::Saved));
        assert!(s.mod_changes.is_empty() && s.changes.len() == 1);
        s.mod_changes.insert(("create_post".into(), false), false);
        let (n, _) = s.send(Req::SaveRoles(Vec::new()));
        s.apply(n, Ok(Ans::Saved));
        assert!(s.changes.is_empty() && s.mod_changes.len() == 1);
        // the reloaded moderation drops a tick it already has
        let (n, req) = s.moderation.ask(&mut s.count, Req::Moderations("c1".into()));
        s.mod_changes.insert(("create_post".into(), true), true);
        s.apply(n, demo_answer(&req));
        assert_eq!(s.mod_changes.keys().collect::<Vec<_>>(), [&("create_post".to_string(), false)]);
    }

    #[test]
    fn taking_rights_from_members_needs_the_word_typed_and_the_editor_draws() {
        let ask = |c: usize, on| role_question("s", &system_scheme(), &Changes::from([((c, "create_post"), on)]));
        assert!(!ask(1, false).ready() && !ask(0, false).ready());
        assert!(ask(1, true).ready() && ask(3, false).ready());
        assert!(!role_question("s", &system_scheme(), &Changes::from([((1, "manage_team_roles"), true)])).ready());
        let grant = [
            "manage_team", "manage_team_roles", "manage_channel_roles", "promote_guest", "demote_to_guest", "playbook_public_manage_roles",
            "playbook_private_manage_roles", "manage_secure_connections", "manage_shared_channels", "manage_others_agent",
        ];
        for &(p, _) in edit::EDITABLE {
            let word = role_question("s", &system_scheme(), &Changes::from([((1, p), true)])).prompt();
            assert_eq!(word.as_deref(), grant.contains(&p).then_some("Type GRANT to confirm"), "{p}");
        }
        let all = role_question("s", &system_scheme(), &grant.map(|p| ((1, p), true)).into_iter().chain([((1, "create_post"), false)]).collect());
        let end = "manage other people's roles, connect to outside servers, share channels with outside servers, change others' agents.";
        assert!(all.risk_text().ends_with(end), "not cut: {}", all.risk_text());
        let ctx = egui::Context::default();
        let mut s = State { editing: true, column: 1, ..Default::default() };
        for _ in 0..3 {
            let mut req = None;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| req = view(ui, &mut s, Can { channels: false, edit: true, edit_override: false, moderate: false }, "s"));
            out.textures_delta.clear();
            if let Some((n, req)) = req {
                s.apply(n, demo_answer(&req));
            }
        }
        assert!(!s.drafts(), "drawing the ticks changes nothing");
    }

    #[test]
    fn a_mixed_save_says_both_lists_what_is_given_first_and_asks_for_the_stricter_word() {
        let ask = |list: &[((usize, &'static str), bool)]| role_question("s", &system_scheme(), &list.iter().copied().collect());
        let c = ask(&[((0, "create_post"), false), ((1, "manage_team"), true)]);
        assert_eq!(c.details, ["Members: Manage team No -> Yes", "Guests: Create post Yes -> No"]);
        assert_eq!(c.prompt().as_deref(), Some("Type GRANT to confirm"));
        assert!(c.risk_text().contains("giving people more rights") && c.risk_text().contains("taking rights away") && c.risk_text().ends_with("other people's roles."));
        assert_eq!(ask(&[((1, "create_post"), false), ((1, "create_team"), true)]).prompt().as_deref(), Some("Type REMOVE to confirm"));
        let most: Vec<_> = (0..edit::COLUMNS.len()).flat_map(|c| edit::EDITABLE.iter().map(move |e| ((c, e.0), true))).take(edit::CHANGES_MAX).collect();
        assert_eq!(ask(&most).details.len(), edit::CHANGES_MAX, "every change is listed");
    }

    #[test]
    fn schemes_cannot_be_changed_while_ticks_are_unsaved() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut s = State::default();
        let disabled = |s: &mut State| {
            let mut found = None;
            for _ in 0..4 {
                let mut req = None;
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| req = view(ui, s, Can { edit: true, ..Default::default() }, "s"));
                out.textures_delta.clear();
                let tree = out.platform_output.accesskit_update.unwrap();
                found = tree.nodes.iter().find(|(_, n)| n.label() == Some("New team override scheme…")).map(|(_, n)| n.is_disabled());
                if let Some((n, req)) = req {
                    s.apply(n, demo_answer(&req));
                }
            }
            found.expect("the button is drawn")
        };
        assert!(!disabled(&mut s));
        s.changes.insert((1, "create_post"), false);
        assert!(disabled(&mut s));
    }

    #[test]
    fn after_a_save_the_roles_and_the_moderation_are_both_asked_for_again() {
        let ctx = egui::Context::default();
        let mut s = State { channel: "Town Square".into(), channel_id: "c1".into(), ..Default::default() };
        let mut asked = Vec::new();
        for _ in 0..6 {
            let mut req = None;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| req = view(ui, &mut s, Can { channels: true, edit: true, edit_override: true, moderate: true }, "s"));
            out.textures_delta.clear();
            if let Some((n, req)) = req {
                asked.push(match req { Req::Schemes => "schemes", Req::Roles(_) => "roles", Req::Moderations(_) => "moderation", _ => "other" });
                s.apply(n, demo_answer(&req));
            }
        }
        assert_eq!(asked, ["schemes", "roles", "moderation"]);
    }
}
