// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Changing a team or channel from the Admin console (spec 060, User Story 3; beads mtl-b37.6 and mtl-b37.7): the member list, what may be
//! offered, the confirmation for each change and the one request each confirmed change sends. Nothing is sent without that confirmation;
//! nothing is retried. Just before writing, the worker reads the target again: if it changed since it was shown, nothing is sent. Archiving is
//! always the server's soft delete (never `permanent=true`).
//! Routes and permissions were read in the server source (`channels/api4/team.go`, `channel.go`); the server has the last word.
//! shortcut: a member is added by typing the exact username (the search box is for the members only); offer people by name (`/users/search`, as `teamadd` does) if asked.
use super::confirm::Confirm;
use super::list::{self, PER_PAGE, cl, friendly, title};
use super::{channels, teams};
use crate::api::{Client, safe_id};
use crate::settings::pal;
use eframe::egui::{self, RichText};
use serde_json::{Value, json};

const USERNAME_MAX: usize = 64;
/// Longest server string kept in a stamp (the server's own limits are shorter).
const STAMP_MAX: usize = 1024;
const DOMAINS_MAX: usize = 500;
/// The channel every team has: the server will not archive it, make it private or let people leave it.
const DEFAULT_CHANNEL: &str = "town-square";
const STALE: &str = "This changed on the server after you opened it. Nothing was changed: check the details and try again.";
const FORBIDDEN: &str = "You do not have permission to see these members.";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Space {
    Team,
    Channel,
}

impl Space {
    fn base(self) -> &'static str {
        match self {
            Space::Team => "teams",
            Space::Channel => "channels",
        }
    }

    fn what(self) -> &'static str {
        match self {
            Space::Team => "team",
            Space::Channel => "channel",
        }
    }
}

/// Where the fields are in a `stamp`.
const NAME: usize = 1;
const TYPE: usize = 2;
const OPEN_INVITE: usize = 3;
const DOMAINS: usize = 4;
const DELETED: usize = 5;
const SYNCED: usize = 6;

/// What a team or channel on the server looked like, raw: title, web name, type, open invite, allowed domains, whether archived,
/// whether its members come from linked groups.
pub fn stamp(v: &Value) -> Vec<String> {
    let s = |k: &str| v[k].as_str().unwrap_or("").chars().take(STAMP_MAX).collect::<String>();
    vec![s("display_name"), s("name"), s("type"), (v["allow_open_invite"].as_bool() == Some(true)).to_string(), s("allowed_domains"), (list::ms(&v["delete_at"]) > 0).to_string(), (v["group_constrained"].as_bool() == Some(true)).to_string()]
}

/// The team or channel on screen.
pub struct Target<'a> {
    pub space: Space,
    pub id: &'a str,
    pub stamp: &'a [String],
    /// The channel's team, to name it; empty for a team.
    pub team: &'a str,
}

impl Target<'_> {
    fn archived(&self) -> bool {
        self.stamp[DELETED] == "true"
    }

    /// Its members come from linked groups: the server refuses to remove one (a bot excepted) and to add anyone outside those groups.
    fn synced(&self) -> bool {
        self.stamp[SYNCED] == "true"
    }

    /// Anyone may join (team) or it is public (channel); `None` when the server's type is not one of the two.
    fn open(&self) -> Option<bool> {
        match (self.space, self.stamp[TYPE].as_str()) {
            (Space::Team, t @ ("O" | "I")) => Some(t == "O" && self.stamp[OPEN_INVITE] == "true"),
            (Space::Channel, t @ ("O" | "P")) => Some(t == "O"),
            _ => None,
        }
    }

    /// A direct or group message: not managed here.
    fn is_direct(&self) -> bool {
        self.space == Space::Channel && matches!(self.stamp[TYPE].as_str(), "D" | "G")
    }

    fn is_default(&self) -> bool {
        self.space == Space::Channel && self.stamp[NAME] == DEFAULT_CHANNEL
    }

    /// "team Engineering (~engineering)".
    fn object(&self) -> String {
        let (shown, name) = (cl(&json!(self.stamp[0]), 64), cl(&json!(self.stamp[NAME]), 64));
        let of = if self.team.is_empty() { String::new() } else { format!(" in {}", self.team) };
        format!("{} {} (~{name}){of}", self.space.what(), title(&shown, &name))
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Member {
    pub id: String,
    /// Cleaned for display.
    pub username: String,
    /// As the server sent it, for `Confirm::typed_or`.
    raw_username: String,
    pub name: String,
    pub admin: bool,
    pub guest: bool,
    pub bot: bool,
}

/// One change to one team or channel.
#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    Archive,
    Restore,
    /// Open/public (`true`) or invite-only/private.
    Privacy(bool),
    /// A team's allowed email domains.
    Domains(String),
    /// Add the user with this username.
    Add(String),
    Remove(Member),
    /// Give (`true`) or take the team or channel admin role.
    Role(Member, bool),
}

/// A confirmed change on its way to the worker.
pub struct Write {
    pub space: Space,
    pub id: String,
    stamp: Vec<String>,
    pub act: Act,
}

/// May this change be offered (and, at the click, still be sent)? The page's write permission is checked by the caller.
fn allowed(t: &Target, me: &str, act: &Act) -> bool {
    if me.is_empty() {
        return false;
    }
    if t.archived() {
        return *act == Act::Restore;
    }
    if t.is_direct() && matches!(act, Act::Archive | Act::Add(_) | Act::Remove(_) | Act::Role(..)) {
        return false;
    }
    match act {
        Act::Restore => false,
        Act::Archive => !t.is_default(),
        Act::Privacy(open) => t.open() == Some(!open) && (*open || !t.is_default()),
        Act::Domains(_) => t.space == Space::Team,
        Act::Add(u) => username(u).is_some_and(|x| x == *u),
        Act::Remove(m) => m.id != me && !t.is_default() && (!t.synced() || m.bot),
        Act::Role(m, admin) => m.id != me && !m.guest && m.admin != *admin,
    }
}

/// A typed username in the server's form, if it could be one (it goes into a path: it cannot start with a dot, so never `.` or `..`).
fn username(typed: &str) -> Option<String> {
    let u = typed.trim().trim_start_matches('@').to_ascii_lowercase();
    let ok = u.len() <= USERNAME_MAX && u.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') && u.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b));
    ok.then_some(u)
}

/// The user with this (typed) name, as the server has them; the answer has a valid id.
pub(super) fn user_named(c: &Client, typed: &str) -> Result<Value, String> {
    let name = username(typed).ok_or("That is not a username. Nothing was changed.")?;
    let u = c.get_value(&format!("/users/username/{name}")).map_err(|x| if crate::api::status(&x.to_string()) == Some(404) { format!("There is no user @{name}. Nothing was changed.") } else { x.to_string() })?;
    let ok = u["username"].as_str() == Some(name.as_str()) && u["id"].as_str().is_some_and(|i| safe_id(i).is_ok());
    if ok { Ok(u) } else { Err("unexpected answer".into()) }
}

/// The one request of a change. `user` is the id of the person it is about, empty when it is about nobody.
fn request(space: Space, id: &str, act: &Act, user: &str) -> Result<(&'static str, String, Option<Value>), String> {
    let at = format!("/{}/{id}", space.base());
    let member = format!("{at}/members/{user}");
    Ok(match act {
        Act::Archive => ("DELETE", at, None),
        Act::Restore => ("POST", format!("{at}/restore"), None),
        Act::Privacy(open) => {
            let p = if *open { "O" } else if space == Space::Team { "I" } else { "P" };
            ("PUT", format!("{at}/privacy"), Some(json!({"privacy": p})))
        }
        Act::Domains(d) => ("PUT", format!("{at}/patch"), Some(json!({"allowed_domains": d}))),
        Act::Add(_) => {
            let body = match space {
                Space::Team => crate::teams::join_body(id, user)?,
                Space::Channel => json!({"user_id": user}),
            };
            ("POST", format!("{at}/members"), Some(body))
        }
        Act::Remove(_) => ("DELETE", member, None),
        Act::Role(_, admin) => ("PUT", format!("{member}/schemeRoles"), Some(json!({"scheme_admin": admin, "scheme_user": true}))),
    })
}

fn done(act: &Act) -> &'static str {
    match act {
        Act::Archive => "Archived.",
        Act::Restore => "Restored.",
        Act::Privacy(_) => "Access changed.",
        Act::Domains(_) => "Allowed domains saved.",
        Act::Add(_) => "Member added.",
        Act::Remove(_) => "Member removed.",
        Act::Role(..) => "Role changed.",
    }
}

fn send(c: &Client, w: &Write) -> Result<String, String> {
    let e = |x: Box<dyn std::error::Error>| x.to_string();
    let id = safe_id(&w.id).map_err(e)?;
    let fresh = c.get_value(&format!("/{}/{id}", w.space.base())).map_err(e)?;
    if fresh["id"].as_str() != Some(id) || stamp(&fresh) != w.stamp {
        return Err(STALE.into());
    }
    let user = match &w.act {
        Act::Add(name) => {
            user_named(c, name)?["id"].as_str().unwrap_or_default().to_string()
        }
        Act::Remove(m) | Act::Role(m, _) => {
            if c.me().map_err(e)?.id == m.id {
                return Err("You cannot do this to your own account here. Nothing was changed.".into());
            }
            m.id.clone()
        }
        _ => String::new(),
    };
    if !user.is_empty() {
        safe_id(&user).map_err(e)?;
    }
    let (method, path, body) = request(w.space, id, &w.act, &user)?;
    c.raw(method, &path, body).map_err(|x| list::uncertain(x.to_string()))?;
    Ok(done(&w.act).to_string())
}

/// The target as read after a change.
pub enum Fresh {
    Team(Box<teams::Detail>),
    /// The row and its member count.
    Channel(Box<channels::Row>, Result<i64, String>),
}

fn reread(c: &Client, space: Space, id: &str) -> Option<Fresh> {
    let id = safe_id(id).ok()?;
    match space {
        Space::Team => match teams::fetch(c, teams::Req::Detail(id.into())) {
            Ok(teams::Ans::Detail(d)) => Some(Fresh::Team(d)),
            _ => None,
        },
        Space::Channel => {
            let row = channels::row(&c.get_value(&format!("/channels/{id}")).ok()?)?;
            let count = match channels::fetch(c, channels::Req::Members(id.into())) {
                Ok(channels::Ans::Members(_, n)) => n,
                _ => Err("not read".into()),
            };
            Some(Fresh::Channel(Box::new(row), count))
        }
    }
}

/// Runs on a worker thread: the change (sent at most once), then the target read again, whatever happened.
pub fn write(c: &Client, w: Write) -> (Result<String, String>, Option<Fresh>) {
    let r = send(c, &w);
    (r, reread(c, w.space, &w.id))
}

/// One page of the members of a team or channel, or (with a `term`) the first ones it finds.
pub struct Req {
    pub space: Space,
    pub id: String,
    pub page: u32,
    pub term: String,
}

pub struct Ans {
    pub(super) rows: Vec<Member>,
    more: bool,
}

/// The members of the server's page (`members`), named from the users of the same ids (`users`).
fn members_of(members: &Value, users: &Value) -> Vec<Member> {
    let by_id = |id: &str| users.as_array().into_iter().flatten().find(|u| u["id"].as_str() == Some(id));
    let one = |m: &Value| {
        let id = safe_id(m["user_id"].as_str()?).ok()?.to_string();
        if list::ms(&m["delete_at"]) > 0 {
            return None; // a removed team member
        }
        let u = by_id(&id);
        let text = |k: &str| u.map_or_else(String::new, |u| cl(&u[k], 64));
        let name = [text("first_name"), text("last_name")].join(" ").trim().to_string();
        let username = Some(text("username")).filter(|n| !n.is_empty()).unwrap_or_else(|| id.clone());
        let raw_username = u.and_then(|u| u["username"].as_str()).filter(|n| !n.is_empty()).unwrap_or(&id).to_string();
        Some(Member { username, raw_username, name, admin: m["scheme_admin"].as_bool() == Some(true), guest: m["scheme_guest"].as_bool() == Some(true), bot: u.is_some_and(|u| u["is_bot"].as_bool() == Some(true)), id })
    };
    members.as_array().into_iter().flatten().take(PER_PAGE).filter_map(one).collect()
}

/// The search among the members; deactivated ones are found too, as the list shows them.
fn search_body(space: Space, id: &str, term: &str) -> Value {
    let within = if space == Space::Team { "team_id" } else { "in_channel_id" };
    json!({"term": term, within: id, "allow_inactive": true, "limit": PER_PAGE})
}

/// Runs on a worker thread.
pub fn fetch(c: &Client, q: Req) -> Result<Ans, String> {
    let err = |e: Box<dyn std::error::Error>| friendly(&e.to_string(), FORBIDDEN);
    let id = safe_id(&q.id).map_err(|e| e.to_string())?;
    let ids_in = |v: &Value, key: &str| -> Vec<String> {
        let ids = v.as_array().into_iter().flatten().take(PER_PAGE).filter_map(|m| m[key].as_str());
        ids.filter(|i| safe_id(i).is_ok()).map(String::from).collect()
    };
    let at = format!("/{}/{id}/members", q.space.base());
    if !q.term.is_empty() {
        let users = c.post_value("/users/search", search_body(q.space, id, &q.term)).map_err(err)?;
        let ids = ids_in(&users, "id");
        let members = if ids.is_empty() { json!([]) } else { c.post_value(&format!("{at}/ids"), json!(ids)).map_err(err)? };
        return Ok(Ans { rows: members_of(&members, &users), more: users.as_array().is_some_and(|a| a.len() >= PER_PAGE) });
    }
    let v = c.get_value(&format!("{at}?page={}&per_page={PER_PAGE}", q.page)).map_err(err)?;
    let ids = ids_in(&v, "user_id");
    let users = if ids.is_empty() { json!([]) } else { c.post_value("/users/ids", json!(ids)).map_err(err)? };
    Ok(Ans { rows: members_of(&v, &users), more: v.as_array().is_some_and(|a| a.len() >= PER_PAGE) })
}

/// The member list and what has been typed on the open team or channel. Memory only.
#[derive(Default)]
pub struct State {
    for_id: String,
    page: u32,
    /// Counts member requests: only the newest answer is used.
    seq: u64,
    members: Option<Result<Ans, String>>,
    add: String,
    /// The search box, and what the list was last searched for ("": all members, by page).
    find: String,
    term: String,
    domains: String,
    /// A change is on its way: no second one until it has been answered.
    pub busy: bool,
    /// (target id, how the last change ended).
    notice: Option<(String, Result<String, String>)>,
}

impl State {
    /// Something typed for the open team or channel `t` that is not sent.
    pub fn drafts(&self, t: Option<Target>) -> bool {
        t.is_some_and(|t| t.id == self.for_id && (!self.add.trim().is_empty() || self.domains.trim() != cl(&json!(t.stamp.get(DOMAINS)), DOMAINS_MAX)))
    }

    #[cfg(test)]
    pub fn lengthen_names(&mut self) {
        if let Some(Ok(a)) = &mut self.members {
            a.rows.iter_mut().for_each(|m| m.name = "A very long display name ".repeat(3));
        }
    }

    /// The console closed: drop everything but `busy` and the request count.
    pub fn reset(&mut self) {
        *self = State { busy: self.busy, seq: self.seq + 1, ..Default::default() };
    }

    /// No team or channel is open: the list is read afresh next time. The last answer stays.
    pub fn forget(&mut self) {
        if !self.for_id.is_empty() {
            let notice = self.notice.take();
            self.reset();
            self.notice = notice;
        }
    }

    pub fn members(&mut self, seq: u64, r: Result<Ans, String>) {
        if seq == self.seq {
            self.members = Some(r);
        }
    }

    /// A change was answered: the members are read again.
    pub fn wrote(&mut self, id: String, r: Result<String, String>) {
        self.busy = false;
        self.for_id.clear();
        let r = r.map_err(|e| friendly(&e, &format!("You do not have permission to do that. ({})", cl(&json!(e), 200))));
        self.notice = Some((id, r));
    }

    /// Fixture members for the screenshot harness.
    pub fn demo(&mut self, t: &Target) {
        let rows = [("tj", "TJ Downes", true), ("ivy", "Ivy Chen", false), ("bob", "Bob Marsh", false)];
        let rows = rows.iter().enumerate().map(|(i, (u, n, a))| Member { id: format!("u{i}"), username: u.to_string(), raw_username: u.to_string(), name: n.to_string(), admin: *a, guest: false, bot: false }).collect();
        (self.for_id, self.domains, self.members) = (t.id.to_string(), t.stamp[DOMAINS].clone(), Some(Ok(Ans { rows, more: false })));
    }
}

/// The confirmation of a change (FR-020) and the change itself.
pub fn ask(server: &str, t: &Target, act: Act) -> (Confirm, Write) {
    let (object, what) = (t.object(), t.space.what());
    let web = t.stamp[NAME].as_str();
    let new = |verb: &str, object: &str, effect: &str| Confirm::new(server, verb, object, effect);
    let of = |m: &Member| format!("@{} from {object}", m.username);
    let c = match &act {
        Act::Archive => new("Archive", &object, &format!("Members can no longer use this {what} until it is restored. Nothing is deleted.")).typed(web),
        Act::Restore => new("Restore", &object, &format!("The {what} can be used again.")),
        Act::Privacy(true) if t.space == Space::Team => new("Open", &object, "Anyone with an account on this server can find and join this team.").button("Make open"),
        Act::Privacy(false) if t.space == Space::Team => new("Make invite-only", &object, "People can join only by invitation, and existing invite links stop working. Members stay."),
        Act::Privacy(true) => new("Make public", &object, "Anyone in the team can find, join and read it.").risk("Everything already written in this private channel becomes readable.").typed(web),
        Act::Privacy(false) => new("Make private", &object, "Only members can see it, and people join only when added. Members stay."),
        Act::Domains(d) => {
            let lines = vec![format!("Now: {}", list::dash(&t.stamp[DOMAINS])), format!("New: {}", list::dash(d))];
            new("Change the allowed domains of", &object, "Who may join by email domain changes as listed below.").button("Save domains").details(lines)
        }
        Act::Add(u) => new("Add", &format!("@{u} to {object}"), &format!("They become a member of this {what}.")),
        Act::Remove(m) => new("Remove", &of(m), &format!("They lose access to this {what}. Their messages stay.")),
        Act::Role(m, true) => new("Make admin:", &format!("@{} of {object}", m.username), &format!("They can manage this {what} and its members.")).button("Make admin").typed_or(&m.raw_username, super::confirm::GRANT_WORD),
        Act::Role(m, false) => new("Remove admin:", &format!("@{} of {object}", m.username), &format!("They stay a member but can no longer manage this {what}.")).button("Remove admin"),
    };
    (c, Write { space: t.space, id: t.id.to_string(), stamp: t.stamp.to_vec(), act })
}

/// May this confirmed change still be sent? Asked again at the click.
pub fn still_allowed(st: &State, can_write: bool, me: &str, shown: Option<&Target>, w: &Write) -> bool {
    !st.busy && can_write && shown.is_some_and(|t| t.space == w.space && t.id == w.id && t.stamp == w.stamp.as_slice() && allowed(t, me, &w.act))
}

/// What the section wants done.
pub enum Out {
    /// Read a page of members (with the request number to answer with).
    Members(u64, Req),
    /// Ask before making this change.
    Ask(Act),
}

/// The actions and the members under the details of a team or channel.
pub fn section(ui: &mut egui::Ui, st: &mut State, can_write: bool, me: &str, t: &Target) -> Option<Out> {
    let mut out = None;
    let fresh = st.for_id != t.id;
    if fresh {
        st.for_id = t.id.to_string();
        (st.page, st.add, st.find, st.term, st.members) = (0, String::new(), String::new(), String::new(), None);
        st.domains = cl(&json!(t.stamp[DOMAINS]), DOMAINS_MAX);
    }
    let mut read = fresh;
    ui.add_space(12.0);
    if let Some((_, r)) = st.notice.as_ref().filter(|n| n.0 == t.id) {
        match r {
            Ok(m) => ui.colored_label(pal().accent, m),
            Err(m) => ui.colored_label(pal().danger, m),
        };
        ui.add_space(6.0);
    }
    if st.busy {
        ui.label(RichText::new("Working…").color(pal().muted));
    }
    let on = !st.busy;
    let may = |a: &Act| can_write && allowed(t, me, a);
    let button = |ui: &mut egui::Ui, label: &str| crate::kit::secondary(ui, label, on);
    let mut act = None;
    if can_write {
        ui.label(RichText::new("Actions").strong());
        ui.horizontal_wrapped(|ui| {
            let (to_open, to_closed) = if t.space == Space::Team { ("Make open…", "Make invite-only…") } else { ("Make public…", "Make private…") };
            for (a, label) in [(Act::Restore, "Restore…"), (Act::Privacy(true), to_open), (Act::Privacy(false), to_closed), (Act::Archive, "Archive…")] {
                if may(&a) && button(ui, label) {
                    act = Some(a);
                }
            }
        });
        if may(&Act::Domains(String::new())) {
            ui.horizontal_wrapped(|ui| {
                let l = ui.label("Allowed email domains").id;
                ui.add(egui::TextEdit::singleline(&mut st.domains).hint_text("example.com").char_limit(DOMAINS_MAX).desired_width(180.0)).labelled_by(l);
                let typed = st.domains.trim();
                if crate::kit::secondary(ui, "Save domains…", on && typed != cl(&json!(t.stamp[DOMAINS]), DOMAINS_MAX)) {
                    act = Some(Act::Domains(typed.to_string()));
                }
            });
        }
    } else {
        ui.label(RichText::new("Read-only: you may view this but not change it.").color(pal().muted));
    }
    ui.add_space(12.0);
    ui.label(RichText::new("Members").strong());
    ui.spacing_mut().interact_size.y = crate::kit::CONTROL_H; // rows as tall as their buttons, so that the names line up with them
    if can_write && !t.archived() {
        ui.horizontal_wrapped(|ui| {
            let l = ui.label("Username").id;
            ui.add(egui::TextEdit::singleline(&mut st.add).hint_text("username").char_limit(USERNAME_MAX + 1).desired_width(180.0).margin(egui::Margin::symmetric(4, 8))).labelled_by(l);
            let who = username(&st.add);
            if crate::kit::secondary(ui, "Add member…", on && who.is_some()) {
                act = who.map(Act::Add);
            }
        });
    }
    if t.synced() {
        let what = t.space.what();
        ui.label(RichText::new(format!("Members of this {what} come from its linked groups. Only people in those groups can be added, and only bots can be removed by hand.")).color(pal().muted));
    }
    ui.horizontal_wrapped(|ui| {
        let box_size = egui::vec2(240.0, crate::kit::CONTROL_H);
        let r = ui.allocate_ui(box_size, |ui| crate::kit::search_field(ui, egui::Id::unique("space-members"), &mut st.find, "Find a member", USERNAME_MAX)).inner;
        let find = crate::kit::entered_keep(ui, &r) | crate::kit::secondary(ui, "Find", !st.find.trim().is_empty());
        let all = !st.term.is_empty() && crate::kit::secondary(ui, "Show all", true);
        if all {
            st.find.clear();
        }
        if (find || all) && st.find.trim() != st.term {
            (st.term, st.page, read) = (st.find.trim().to_string(), 0, true);
        }
    });
    let mut to = None;
    match &st.members {
        None => {
            ui.label(RichText::new("Loading…").color(pal().muted));
        }
        Some(Err(e)) => {
            ui.colored_label(pal().danger, e);
            read |= ui.button("Try again").clicked();
        }
        Some(Ok(a)) => {
            if a.rows.is_empty() {
                ui.label(RichText::new(if st.term.is_empty() { "No members on this page." } else { "No member matches." }).color(pal().muted));
            }
            for m in &a.rows {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("@{}", m.username));
                    let tag = if m.guest { "Guest" } else if m.admin { "Admin" } else { "" };
                    ui.label(RichText::new(format!("{} {tag}", m.name)).color(pal().muted));
                    crate::kit::in_row(ui, &format!("@{}", m.username), |ui| {
                        let role = Act::Role(m.clone(), !m.admin);
                        if may(&role) && button(ui, if m.admin { "Remove admin…" } else { "Make admin…" }) {
                            act = Some(role);
                        }
                        let remove = Act::Remove(m.clone());
                        if may(&remove) && button(ui, "Remove…") {
                            act = Some(remove);
                        }
                    });
                });
            }
            if !st.term.is_empty() {
                if a.more {
                    ui.label(RichText::new(format!("Only the first {PER_PAGE} matches are shown: type more of the name.")).color(pal().muted));
                }
            } else if st.page > 0 || a.more {
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(st.page > 0, egui::Button::new("‹ Previous members")).clicked() {
                        to = Some(st.page - 1);
                    }
                    ui.label(format!("Page {}", st.page + 1));
                    if ui.add_enabled(a.more, egui::Button::new("Next members ›")).clicked() {
                        to = Some(st.page + 1);
                    }
                });
            }
        }
    }
    if let Some(p) = to {
        (st.page, read) = (p, true);
    }
    if let Some(a) = act {
        st.notice = None;
        out = Some(Out::Ask(a));
    } else if read {
        st.seq += 1;
        st.members = None;
        out = Some(Out::Members(st.seq, Req { space: t.space, id: t.id.to_string(), page: st.page, term: st.term.clone() }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(space: Space, extra: Value) -> Target<'static> {
        let mut v = json!({"display_name": "Ops", "name": "ops", "type": "O", "allow_open_invite": true});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        Target { space, id: "x1", stamp: stamp(&v).leak(), team: "" }
    }

    fn member(id: &str, admin: bool) -> Member {
        Member { id: id.into(), username: "bob".into(), raw_username: "bob".into(), name: String::new(), admin, guest: false, bot: false }
    }

    #[test]
    fn only_what_fits_the_state_is_offered() {
        let team = target(Space::Team, json!({}));
        assert!(allowed(&team, "me", &Act::Archive) && allowed(&team, "me", &Act::Privacy(false)) && !allowed(&team, "me", &Act::Privacy(true)));
        assert!(!allowed(&team, "me", &Act::Restore) && !allowed(&team, "", &Act::Archive), "unknown self: nothing");
        let gone = target(Space::Channel, json!({"delete_at": 4}));
        assert!(allowed(&gone, "me", &Act::Restore));
        for a in [Act::Archive, Act::Privacy(false), Act::Add("bob".into()), Act::Remove(member("u1", false))] {
            assert!(!allowed(&gone, "me", &a), "{a:?}");
        }
        let square = target(Space::Channel, json!({"name": "town-square"}));
        assert!(!allowed(&square, "me", &Act::Archive) && !allowed(&square, "me", &Act::Privacy(false)) && !allowed(&square, "me", &Act::Remove(member("u1", false))));
        let private = target(Space::Channel, json!({"type": "P"}));
        assert!(allowed(&private, "me", &Act::Privacy(true)) && !allowed(&private, "me", &Act::Domains("a.io".into())));
        for kind in ["D", "G"] {
            let dm = target(Space::Channel, json!({"type": kind}));
            for a in [Act::Archive, Act::Privacy(true), Act::Add("bob".into()), Act::Remove(member("u1", false)), Act::Role(member("u1", false), true)] {
                assert!(!allowed(&dm, "me", &a), "{kind} {a:?}");
            }
        }
        assert!(allowed(&team, "me", &Act::Role(member("u1", false), true)) && !allowed(&team, "me", &Act::Role(member("u1", true), true)));
        assert!(!allowed(&team, "me", &Act::Remove(member("me", false))) && !allowed(&team, "me", &Act::Role(member("me", true), false)), "never myself");
        assert!(!allowed(&team, "me", &Act::Role(Member { guest: true, ..member("u1", false) }, true)));
    }

    #[test]
    fn a_synced_team_or_channel_keeps_its_people() {
        for space in [Space::Team, Space::Channel] {
            let t = target(space, json!({"group_constrained": true}));
            assert!(!allowed(&t, "me", &Act::Remove(member("u1", false))));
            assert!(allowed(&t, "me", &Act::Remove(Member { bot: true, ..member("u1", false) })), "bots are in no group");
            assert!(allowed(&t, "me", &Act::Role(member("u1", false), true)) && allowed(&t, "me", &Act::Add("bob".into())));
        }
    }

    #[test]
    fn a_search_stays_in_its_team_or_channel() {
        assert_eq!(search_body(Space::Team, "x1", "bo"), json!({"term": "bo", "team_id": "x1", "allow_inactive": true, "limit": PER_PAGE}));
        assert_eq!(search_body(Space::Channel, "x1", "bo")["in_channel_id"], "x1");
        let ctx = egui::Context::default();
        let t = target(Space::Team, json!({}));
        let mut st = State { for_id: "x1".into(), page: 3, find: " bo ".into(), ..Default::default() };
        let enter = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        let mut asked = Vec::new();
        ctx.memory_mut(|m| m.request_focus(egui::Id::unique("space-members")));
        for events in [vec![], vec![enter(true)], vec![enter(false)], vec![enter(true)]] {
            ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                if let Some(Out::Members(_, q)) = section(ui, &mut st, true, "me", &t) {
                    asked.push((q.page, q.term));
                }
            })
            .textures_delta
            .clear();
        }
        assert_eq!(asked, [(0, "bo".to_string())], "from the first page, and once for the same words");
    }

    #[test]
    fn usernames_cannot_leave_the_path() {
        assert_eq!(username(" @Bob.M_2 ").as_deref(), Some("bob.m_2"));
        assert!(username("1abc").is_some() && username("_bot").is_some());
        for bad in ["", ".", "..", "../me", "a/b", "a?b", "a b"] {
            assert!(username(bad).is_none(), "{bad}");
        }
        assert!(username(&"a".repeat(65)).is_none());
    }

    #[test]
    fn the_requests_match_the_server_and_never_delete_for_good() {
        let r = |s, a: Act| {
            let (m, p, b) = request(s, "x1", &a, "u1").unwrap();
            format!("{m} {p} {}", b.map_or_else(String::new, |b| b.to_string()))
        };
        assert_eq!(r(Space::Team, Act::Archive), "DELETE /teams/x1 ");
        assert_eq!(r(Space::Channel, Act::Restore), "POST /channels/x1/restore ");
        assert_eq!(r(Space::Team, Act::Privacy(false)), r#"PUT /teams/x1/privacy {"privacy":"I"}"#);
        assert_eq!(r(Space::Channel, Act::Privacy(false)), r#"PUT /channels/x1/privacy {"privacy":"P"}"#);
        assert_eq!(r(Space::Team, Act::Domains("a.io".into())), r#"PUT /teams/x1/patch {"allowed_domains":"a.io"}"#);
        assert_eq!(r(Space::Team, Act::Add("bob".into())), r#"POST /teams/x1/members {"team_id":"x1","user_id":"u1"}"#);
        assert_eq!(r(Space::Channel, Act::Add("bob".into())), r#"POST /channels/x1/members {"user_id":"u1"}"#);
        assert_eq!(r(Space::Channel, Act::Remove(member("u1", false))), "DELETE /channels/x1/members/u1 ");
        assert_eq!(r(Space::Team, Act::Role(member("u1", false), true)), r#"PUT /teams/x1/members/u1/schemeRoles {"scheme_admin":true,"scheme_user":true}"#);
    }

    #[test]
    fn confirmations_name_the_target_and_the_change_is_rechecked_at_the_click() {
        let t = target(Space::Team, json!({}));
        let (c, w) = ask("chat.example.com", &t, Act::Archive);
        assert_eq!(c.title(), "Archive team Ops (~ops)?");
        assert_eq!(c.prompt().as_deref(), Some("Type ops to confirm"));
        let (c, _) = ask("s", &t, Act::Remove(member("u1", false)));
        assert_eq!(c.title(), "Remove @bob from team Ops (~ops)?");
        let role = |admin: bool| ask("s", &t, Act::Role(member("u1", !admin), admin)).0.prompt();
        assert!(role(true).as_deref() == Some("Type bob to confirm") && role(false).is_none(), "giving power asks for the name");
        for name in ["al\u{202E}ice", "al\u{200B}ice"] {
            let m = members_of(&json!([{"user_id": "u1"}]), &json!([{"id": "u1", "username": name}])).remove(0);
            assert_eq!(m.username, "alice");
            assert_eq!(ask("s", &t, Act::Role(m, true)).0.prompt().as_deref(), Some("Type GRANT to confirm"), "a name that looks like another");
        }
        let st = State::default();
        assert!(still_allowed(&st, true, "me", Some(&t), &w));
        assert!(!still_allowed(&st, false, "me", Some(&t), &w) && !still_allowed(&st, true, "me", None, &w));
        assert!(!still_allowed(&st, true, "me", Some(&target(Space::Team, json!({"display_name": "Other"}))), &w));
        assert!(!still_allowed(&State { busy: true, ..Default::default() }, true, "me", Some(&t), &w), "one at a time");
    }

    #[test]
    fn a_lost_answer_says_the_change_may_have_been_made() {
        for e in ["502 Bad Gateway: x", "503 Service Unavailable: x", "504 Gateway Timeout: x", "timeout: global", "io: connection reset"] {
            assert!(list::uncertain(e.into()).contains("may have been made"), "{e}");
        }
        for e in ["403 Forbidden: x", "400 Bad Request: x", "429 Too Many Requests: busy", "501 Not Implemented: x"] {
            assert_eq!(list::uncertain(e.into()), e);
        }
    }

    #[test]
    fn members_are_cleaned_named_and_capped() {
        let m = json!([{"user_id": "u1", "scheme_admin": true}, {"user_id": "../x"}, {"user_id": "u2", "delete_at": 3}, {"user_id": "u3"}]);
        let u = json!([{"id": "u1", "username": "bo\u{202e}b", "first_name": "Bo"}]);
        let got = members_of(&m, &u);
        assert_eq!(got.iter().map(|m| m.username.as_str()).collect::<Vec<_>>(), ["bob", "u3"]);
        assert_eq!((got[0].name.as_str(), got[0].admin), ("Bo", true));
        let many = json!((0..80).map(|i| json!({"user_id": format!("u{i}")})).collect::<Vec<_>>());
        assert_eq!(members_of(&many, &Value::Null).len(), PER_PAGE);
    }

    #[test]
    fn the_section_asks_for_members_once_and_ignores_old_answers() {
        let ctx = egui::Context::default();
        let mut st = State::default();
        let t = target(Space::Team, json!({}));
        let run = |st: &mut State| {
            let mut got = None;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| got = section(ui, st, true, "me", &t));
            out.textures_delta.clear();
            match got {
                Some(Out::Members(n, _)) => Some(n),
                Some(Out::Ask(_)) => panic!("nothing was clicked"),
                None => None,
            }
        };
        let n = run(&mut st).unwrap();
        assert!(run(&mut st).is_none());
        st.wrote(t.id.to_string(), Ok("Archived.".into()));
        let again = run(&mut st).expect("a change reads the list again");
        st.members(n, Err("old".into()));
        assert!(st.members.is_none());
        st.members(again, Ok(Ans { rows: vec![member("u1", false)], more: true }));
        assert!(run(&mut st).is_none() && st.members.is_some());
        st.forget();
        assert!(st.members.is_none() && st.notice.is_some() && st.seq > again);
    }
}
