// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The team menu's windows (spec 069 rows `.10` `.11` `.12`, mtl-wbm): Create a team, Invite people, Team settings (Info and Access) and Manage
//! members. One dialog at a time (`teams::State::dlg`), one request type (`TeamReq`) and one answer event; every answer carries the dialog's number
//! (`seq`) and team, so a late one for a dialog that was closed or replaced is dropped. The pure rules (slugs, addresses, request bodies,
//! permissions) are at the top, with tests.

use super::*;
use crate::dialog::{Dialog, Size};
use crate::kit::{self, Field, Tone};
use serde_json::{Value, json};

pub const NAME_MAX: usize = 64;
pub const DESC_MAX: usize = 50;
/// Most addresses in one invitation, and the count above which the send is confirmed first.
pub const MAX_INVITES: usize = 20;
pub const CONFIRM_OVER: usize = 5;
const MAX_DOMAINS: usize = 20;
/// Members per page in "Manage members".
const MEMBERS_PAGE: usize = 50;
/// Words the server keeps for its own addresses (a team of that name would never open).
const RESERVED: [&str; 18] = ["admin", "api", "channel", "channels", "claim", "error", "files", "help", "landing", "login", "mfa", "oauth", "plugins", "post", "signup", "select_team", "static", "www"];

/// "My Team!" to `my-team`: the channel rule (`channels::slug`), but the server allows no `_` in a team's name. "" when nothing usable is left.
pub fn slugify(s: &str) -> String {
    crate::channels::slug(&s.replace('_', " ")).unwrap_or_default()
}

/// Why a URL name cannot be used, if it cannot.
pub fn slug_error(s: &str) -> Option<&'static str> {
    if s.len() < 2 {
        Some("Use at least 2 characters.")
    } else if s.len() > NAME_MAX {
        Some("Use at most 64 characters.")
    } else if !s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
        Some("Use lowercase letters, digits and hyphens only.")
    } else if s.starts_with('-') || s.ends_with('-') {
        Some("A hyphen cannot be first or last.")
    } else if RESERVED.contains(&s) {
        Some("This URL name is reserved. Choose another.")
    } else {
        None
    }
}

/// The body of `POST /teams`: `type` O lets anyone join, I is by invitation.
pub fn create_body(name: &str, slug: &str, open: bool) -> Result<Value, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX {
        return Err("Enter a team name of 1 to 64 characters.".into());
    }
    if let Some(e) = slug_error(slug) {
        return Err(e.into());
    }
    Ok(json!({"display_name": name, "name": slug, "type": if open { "O" } else { "I" }}))
}

/// What was typed in the "To" box, sorted out.
#[derive(Debug, Default, PartialEq)]
pub struct Emails {
    /// Valid addresses, each once (compared without case), at most `MAX_INVITES`.
    pub ok: Vec<String>,
    /// Pieces that are not an address (cut to 40 characters, for the message).
    pub bad: Vec<String>,
    /// More than `MAX_INVITES` valid addresses were typed.
    pub over: bool,
}

pub fn parse_emails(text: &str) -> Emails {
    let mut out = Emails::default();
    let mut seen = HashSet::new();
    for piece in text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()).filter(|p| !p.is_empty()).take(MAX_INVITES * 4) {
        if !email_ok(piece) {
            if out.bad.len() < 3 {
                out.bad.push(piece.chars().take(40).collect());
            }
        } else if seen.insert(piece.to_lowercase()) {
            if out.ok.len() < MAX_INVITES { out.ok.push(piece.to_string()) } else { out.over = true }
        }
    }
    out
}

/// A simple address check (not the full RFC): one `@`, a plain local part, a dotted host name.
pub fn email_ok(e: &str) -> bool {
    let Some((local, host)) = e.split_once('@') else { return false };
    let label = |l: &str| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    e.len() <= 254
        && !local.is_empty()
        && local.len() <= 64
        && !local.starts_with('.')
        && !local.ends_with('.')
        && !local.contains("..")
        && local.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+/=?^_`{|}~.-".contains(&b))
        && host.contains('.')
        && host.split('.').all(label)
        && host.rsplit('.').next().is_some_and(|tld| tld.len() >= 2)
}

/// The message under the box for what was typed (empty when it is fine).
pub fn emails_problem(p: &Emails) -> String {
    if !p.bad.is_empty() {
        format!("Not an email address: {}", p.bad.join(", "))
    } else if p.over {
        format!("Invite at most {MAX_INVITES} people at a time.")
    } else if p.ok.is_empty() {
        "Enter at least one email address.".into()
    } else {
        String::new()
    }
}

/// What to tell when the server refuses the invitations: mail not set up is the usual reason.
pub fn invite_error(e: &str) -> String {
    let l = e.to_lowercase();
    if l.contains("smtp") || (l.contains("email") && (l.contains("not configured") || l.contains("not enabled") || l.contains("disabled"))) {
        "This server cannot send email (it is not set up for it). Copy the invite link and share it yourself.".into()
    } else {
        clean_to(&format!("Could not send the invitations: {e}"), 240)
    }
}

/// The link a person follows to join a team (the team's `invite_id` is secret-equivalent: it is only ever copied, never shown or logged).
pub fn invite_link(server: &str, invite_id: &str) -> Option<String> {
    (safe_id(invite_id).is_ok() && !server.is_empty()).then(|| format!("{}/signup_user_complete/?id={invite_id}", server.trim_end_matches('/')))
}

/// Allowed email domains as typed (comma or space separated, `@` optional) to the server's form: lowercase, comma separated, each once.
pub fn parse_domains(text: &str) -> Result<String, String> {
    let mut seen = Vec::new();
    for d in text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()).filter(|d| !d.is_empty()) {
        let d = d.trim_start_matches('@').to_lowercase();
        let label = |l: &str| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if d.len() > 253 || !d.contains('.') || !d.split('.').all(label) {
            return Err(format!("Not a domain: {}", d.chars().take(40).collect::<String>()));
        }
        if !seen.contains(&d) {
            seen.push(d);
        }
        if seen.len() > MAX_DOMAINS {
            return Err(format!("At most {MAX_DOMAINS} domains."));
        }
    }
    Ok(seen.join(","))
}

/// The editable fields of the settings window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fields {
    pub name: String,
    pub desc: String,
    pub open: bool,
    pub domains: String,
}

/// The body of `PUT /teams/{id}/patch`: only what changed (so an old description longer than the limit is not rewritten by an unrelated edit).
pub fn patch_body(orig: &Fields, cur: &Fields) -> Result<Value, String> {
    let mut b = serde_json::Map::new();
    if cur.name != orig.name {
        let n = cur.name.trim();
        if n.is_empty() || n.chars().count() > NAME_MAX {
            return Err("The team name must be 1 to 64 characters.".into());
        }
        b.insert("display_name".into(), json!(n));
    }
    if cur.desc != orig.desc {
        if cur.desc.chars().count() > DESC_MAX {
            return Err("The description is at most 50 characters.".into());
        }
        b.insert("description".into(), json!(cur.desc.trim()));
    }
    if cur.open != orig.open {
        b.insert("allow_open_invite".into(), json!(cur.open));
    }
    if cur.domains != orig.domains {
        b.insert("allowed_domains".into(), json!(parse_domains(&cur.domains)?));
    }
    if b.is_empty() { Err("Nothing was changed.".into()) } else { Ok(Value::Object(b)) }
}

fn has_role(roles: &Value, role: &str) -> bool {
    roles.as_str().is_some_and(|r| r.split_whitespace().any(|x| x == role))
}

/// Am I allowed to manage this team: a team admin (by role or scheme), or a system admin. The server still decides; this only hides entries.
pub fn is_admin(member: &Value, user: &Value) -> bool {
    has_role(&member["roles"], "team_admin") || member["scheme_admin"] == true || has_role(&user["roles"], "system_admin")
}

/// My role in a team from the two answers: a system admin who is not a member (the server says 404) still manages it; anyone else without
/// a member record is an error (so the entries stay hidden).
pub fn role_answer(member: Result<Value, String>, user: &Value) -> Result<bool, String> {
    match member {
        Ok(m) => Ok(is_admin(&m, user)),
        Err(_) if has_role(&user["roles"], "system_admin") => Ok(true),
        Err(e) => Err(e),
    }
}

/// Most members kept in "Manage members" (search finds the others).
const MEMBERS_MAX: usize = 1000;

/// Whether an admin change or removal is safe: the last team admin may not go (when the whole list is loaded), and an incomplete list warns.
#[derive(Debug, PartialEq)]
pub enum Guard {
    Ok,
    Refuse,
    Warn,
}

pub fn last_admin(rows: &[MemberRow], row: &MemberRow, act: MemAct, complete: bool) -> Guard {
    if act == MemAct::MakeAdmin || !row.admin {
        Guard::Ok
    } else if !complete {
        Guard::Warn
    } else if rows.iter().filter(|r| r.admin).count() <= 1 {
        Guard::Refuse
    } else {
        Guard::Ok
    }
}

/// One row of "Manage members", text already cleaned.
#[derive(Clone, Debug, PartialEq)]
pub struct MemberRow {
    pub id: String,
    pub user: String,
    pub full: String,
    pub admin: bool,
}

/// The rows from `{"members": [...], "users": [...]}` (what the worker puts together): users with a safe id, each once, sorted by user name.
pub fn member_rows(v: &Value) -> Vec<MemberRow> {
    let admins: HashSet<&str> = v["members"].as_array().into_iter().flatten().filter(|m| is_admin(m, &Value::Null)).filter_map(|m| m["user_id"].as_str()).collect();
    let mut seen = HashSet::new();
    let mut rows: Vec<MemberRow> = v["users"]
        .as_array()
        .into_iter()
        .flatten()
        .take(MEMBERS_PAGE * 2)
        .filter_map(|u| {
            let id = u["id"].as_str().filter(|i| safe_id(i).is_ok())?;
            let full = format!("{} {}", u["first_name"].as_str().unwrap_or(""), u["last_name"].as_str().unwrap_or(""));
            let user = clean_to(u["username"].as_str()?, 64);
            seen.insert(id).then(|| MemberRow { id: id.into(), user, full: clean_to(full.trim(), 64), admin: admins.contains(id) })
        })
        .collect();
    rows.sort_by_key(|r| (r.user.to_lowercase(), r.id.clone()));
    rows
}

/// What a team window asks the server. The answer comes back with the same value.
#[derive(Clone, Debug, PartialEq)]
pub enum TeamReq {
    /// Am I an admin of the team (and so shown the admin entries); `me` is my id.
    MyRole { me: String },
    Create(Value),
    /// The team itself (name, description, access, invite id).
    Info,
    Invite(Vec<String>),
    /// May I add people to the team (`teamadd::load_may`).
    MayAdd,
    /// People of the server who are not in the team.
    FindPeople { term: String },
    AddPeople(Vec<String>),
    Patch(Value),
    Regenerate,
    /// Upload this file as the team's icon (read and checked on the worker thread).
    SetIcon(std::path::PathBuf),
    RemoveIcon,
    /// A page of members, or, with a term, the people matching it.
    Members { page: u32, term: String },
    SetAdmin { user: String, admin: bool },
    Remove { user: String },
}

/// (method, path, body) of the requests that are a single call.
pub fn http(team: &str, req: &TeamReq) -> Result<(&'static str, String, Option<Value>), String> {
    if let TeamReq::Create(b) = req {
        return Ok(("POST", "/teams".into(), Some(b.clone())));
    }
    let t = safe_id(team).map_err(|e| e.to_string())?;
    let user = |u: &str| safe_id(u).map(String::from).map_err(|e| e.to_string());
    Ok(match req {
        TeamReq::Info => ("GET", format!("/teams/{t}"), None),
        TeamReq::Invite(e) => ("POST", format!("/teams/{t}/invite/email"), Some(json!(e))),
        TeamReq::FindPeople { term } => ("POST", "/users/search".into(), Some(json!({"term": term, "not_in_team_id": t, "allow_inactive": false, "limit": crate::teamadd::FOUND_MAX}))),
        // graceful: one person the server refuses does not stop the others, and the answer says who
        TeamReq::AddPeople(ids) => {
            let members = ids.iter().map(|u| Ok(json!({"team_id": t, "user_id": user(u)?}))).collect::<Result<Vec<_>, String>>()?;
            ("POST", format!("/teams/{t}/members/batch?graceful=true"), Some(json!(members)))
        }
        TeamReq::Patch(b) => ("PUT", format!("/teams/{t}/patch"), Some(b.clone())),
        TeamReq::Regenerate => ("POST", format!("/teams/{t}/regenerate_invite_id"), None),
        TeamReq::RemoveIcon => ("DELETE", format!("/teams/{t}/image"), None),
        TeamReq::SetAdmin { user: u, admin } => ("PUT", format!("/teams/{t}/members/{}/schemeRoles", user(u)?), Some(json!({"scheme_admin": admin, "scheme_user": true}))),
        TeamReq::Remove { user: u } => ("DELETE", crate::teams::member_path(t, &user(u)?)?, None),
        TeamReq::MyRole { .. } | TeamReq::MayAdd | TeamReq::Members { .. } | TeamReq::SetIcon(_) | TeamReq::Create(_) => return Err("not a single call".into()),
    })
}

/// Runs a request on a worker thread.
pub fn run(c: &Client, team: &str, req: &TeamReq) -> Result<Value, String> {
    let call = |m: &str, p: &str, b: Option<Value>| c.raw(m, p, b).map_err(|e| e.to_string());
    match req {
        TeamReq::MyRole { me } => {
            let t = safe_id(team).map_err(|e| e.to_string())?;
            let user = call("GET", "/users/me", None)?;
            let member = call("GET", &format!("/teams/{t}/members/{}", safe_id(me).map_err(|e| e.to_string())?), None);
            role_answer(member, &user).map(|admin| json!({"admin": admin}))
        }
        TeamReq::MayAdd => crate::teamadd::load_may(c, team),
        TeamReq::SetIcon(path) => c.set_team_icon(team, &crate::profile::read_picture(path)?).map(|()| Value::Null).map_err(|e| e.to_string()),
        TeamReq::Members { page, term } => {
            let t = safe_id(team).map_err(|e| e.to_string())?;
            let ids = |v: &Value, key: &str| -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|m| m[key].as_str()).filter(|i| safe_id(i).is_ok()).take(MEMBERS_PAGE).map(String::from).collect() };
            if term.is_empty() {
                let members = call("GET", &format!("/teams/{t}/members?page={page}&per_page={MEMBERS_PAGE}"), None)?;
                let users = call("POST", "/users/ids", Some(json!(ids(&members, "user_id"))))?;
                Ok(json!({"members": members, "users": users, "more": members.as_array().is_some_and(|a| a.len() >= MEMBERS_PAGE)}))
            } else {
                let users = call("POST", "/users/search", Some(json!({"term": term, "team_id": t, "limit": MEMBERS_PAGE})))?;
                let members = call("POST", &format!("/teams/{t}/members/ids"), Some(json!(ids(&users, "id"))))?;
                Ok(json!({"members": members, "users": users, "more": false}))
            }
        }
        _ => {
            let (m, p, b) = http(team, req)?;
            call(m, &p, b)
        }
    }
}

// ---- the windows ----

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tab {
    Info,
    Access,
}

#[derive(Default)]
pub struct Create {
    name: String,
    slug: String,
    /// The URL name was edited by hand: it no longer follows the team name.
    touched: bool,
    open: bool,
    busy: bool,
    error: String,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum InvTab {
    #[default]
    People,
    Email,
}

#[derive(Default)]
pub struct Invite {
    tab: InvTab,
    add: crate::teamadd::Add,
    text: String,
    /// The team's invite id (secret-equivalent: copied, never shown).
    link: String,
    loaded: bool,
    busy: bool,
    confirm: bool,
    error: String,
    note: String,
}

pub struct Settings {
    tab: Tab,
    orig: Fields,
    cur: Fields,
    loaded: bool,
    busy: bool,
    regen: bool,
    /// "Remove the icon?" is asked.
    /// A change of the icon waiting for a yes: `SetIcon` or `RemoveIcon`.
    ask_icon: Option<TeamReq>,
    error: String,
    note: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MemAct {
    Remove,
    MakeAdmin,
    DropAdmin,
}

#[derive(Default)]
pub struct Members {
    term: String,
    /// A search or page asked for while another was in flight: sent when that answer arrives (only the newest is kept).
    queued: Option<(u32, String)>,
    /// The (page, term) the rows on screen answer; an older answer is dropped.
    want: (u32, String),
    rows: Vec<MemberRow>,
    more: bool,
    loaded: bool,
    busy: bool,
    confirm: Option<(MemAct, MemberRow)>,
    error: String,
}

pub enum Kind {
    Create(Create),
    Invite(Invite),
    Settings(Settings),
    Members(Members),
}

/// The open team window: its number, the team it is about (empty for Create) and that team's cleaned name.
pub struct TeamDlg {
    seq: u64,
    team: String,
    name: String,
    kind: Kind,
}

/// A pressed footer or row action of a window, after checks.
struct Out1 {
    close: bool,
    go: bool,
    /// Where the window was drawn (read by the geometry tests).
    #[cfg_attr(not(test), allow(dead_code))]
    rect: egui::Rect,
}

fn create_ui(ui: &egui::Ui, d: &mut Create) -> Out1 {
    let (mut go, mut cancel) = (false, false);
    let ready = !d.busy && create_body(&d.name, &d.slug, d.open).is_ok();
    let dirty = !d.name.is_empty();
    let (name, slug, open, err_msg) = (&mut d.name, &mut d.slug, &mut d.open, d.error.clone());
    let touched = &mut d.touched;
    let close = Dialog::new("create_team", "Create a team").subtitle("A team is a place for a group of people and their channels.").keep_on_backdrop().dirty(dirty).actions().show(ui, |ui, dlg| {
        dlg.body(ui, |ui, _| {
            let r = Field::new("Team name", name).max(NAME_MAX).hint("For example Research Lab").show(ui);
            kit::focus_open(ui, &r, dlg.first_frame);
            if r.changed() && !*touched {
                *slug = slugify(name);
            }
            let mut enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let problem = if slug.is_empty() { "" } else { slug_error(slug).unwrap_or("") };
            let r = Field::new("URL name", slug).max(NAME_MAX).error(problem).help("2 to 64 lowercase letters, digits or hyphens. It is part of the team's web address.").show(ui);
            if r.changed() {
                slug.make_ascii_lowercase();
                *touched = !slug.is_empty();
            }
            enter |= kit::entered_keep(ui, &r);
            go |= enter && ready;
            kit::switch_row(ui, "Public team", "Anyone with an account on this server can find and join it. Off: only people you invite can join.", open);
            if !err_msg.is_empty() {
                kit::banner(ui, Tone::Error, &err_msg);
            }
        });
        dlg.footer(ui, |ui| {
            go |= kit::primary(ui, "Create team", ready);
            cancel = kit::secondary(ui, "Cancel", true);
        });
    });
    Out1 { close: close.close || cancel, go, rect: close.rect }
}

/// The result of the invite window: nothing yet, closed, the addresses to send, or what "Add people" asks.
enum Inv {
    None,
    Close,
    Send(Vec<String>),
    People(crate::teamadd::Ask),
}

fn invite_ui(ui: &egui::Ui, d: &mut Invite, team: &str, server: &str, copy: &mut Option<String>) -> (Inv, egui::Rect) {
    let (mut send, mut cancel, mut copy_link, mut people) = (false, false, false, None);
    let can_link = invite_link(server, &d.link).is_some();
    let parsed = parse_emails(&d.text);
    let close = Dialog::new("invite_team", &format!("Invite people to {team}")).size(Size::Medium).height(480.0).keep_on_backdrop().dirty(!d.text.trim().is_empty() || d.add.dirty()).actions().show(ui, |ui, dlg| {
        dlg.body(ui, |ui, _| {
            let switched = kit::tabs(ui, &mut d.tab, &[(InvTab::People, "Add people"), (InvTab::Email, "Invite by email")]);
            if d.tab == InvTab::People {
                people = d.add.ui(ui, dlg.first_frame || switched);
                return;
            }
            egui::ScrollArea::vertical().id_salt("invite_email").max_height(kit::list_height(ui, 0.0)).auto_shrink([false, false]).show(ui, |ui| {
            let r = Field::new("To", &mut d.text).rows(4).hint("Enter email addresses").help("Separate addresses with a comma, a space or a new line. Up to 20.").enabled(!d.busy).show(ui);
            kit::focus_open(ui, &r, dlg.first_frame || switched);
            if r.changed() {
                (d.note, d.error) = Default::default();
            }
            ui.horizontal(|ui| {
                copy_link = kit::secondary_tip(ui, "Copy invite link", can_link, if d.loaded { "Anyone with this link can join the team. Share it only with people you want in." } else { "Loading the link…" });
                if !d.note.is_empty() {
                    ui.label(kit::caption(&d.note));
                }
            });
            if d.loaded && !can_link {
                ui.label(kit::caption("No link: the server gives it only to members who may invite people."));
            }
            if !d.error.is_empty() {
                kit::banner(ui, Tone::Error, &d.error);
            }
            crate::a11y::reveal(ui);
            });
        });
        dlg.footer(ui, |ui| {
            if d.tab == InvTab::People {
                if kit::primary(ui, if d.add.busy { "Adding…" } else { "Add to team…" }, d.add.can_send()) {
                    d.add.ask_confirm();
                }
            } else {
                send = kit::primary(ui, "Send invitations", !d.busy && !d.text.trim().is_empty());
            }
            cancel = kit::secondary(ui, "Close", true);
        });
    });
    if let Some(ask) = people.or_else(|| d.add.confirm_ui(ui, team)) {
        return (Inv::People(ask), close.rect);
    }
    if copy_link {
        *copy = invite_link(server, &d.link);
        d.note = "Link copied.".into();
    }
    if send {
        let problem = emails_problem(&parsed);
        if problem.is_empty() {
            if parsed.ok.len() > CONFIRM_OVER {
                d.confirm = true;
            } else {
                return (Inv::Send(parsed.ok), close.rect);
            }
        } else {
            d.error = problem;
        }
    }
    if d.confirm {
        let n = parsed.ok.len();
        let answer = kit::confirm(ui, Dialog::new("confirm_invite", &format!("Send {n} invitations to {team}?")).no_default(), &format!("Send {n} invitations"), false, |ui| {
            ui.label(kit::muted("Each address gets an email with a link to join. You cannot call them back."));
            true
        });
        d.confirm = answer.is_none();
        if answer == Some(true) {
            return (Inv::Send(parsed.ok), close.rect);
        }
    }
    (if close.close || cancel { Inv::Close } else { Inv::None }, close.rect)
}

struct SetOut {
    #[cfg_attr(not(test), allow(dead_code))]
    rect: egui::Rect,
    close: bool,
    save: bool,
    regen: bool,
    pick_icon: bool,
    icon: Option<TeamReq>,
}

/// `has_icon`: the team has a picture on the server; `icon`: it, once it is loaded.
fn settings_ui(ui: &egui::Ui, d: &mut Settings, team: &str, has_icon: bool, icon: Option<&egui::TextureHandle>) -> SetOut {
    let (mut save, mut cancel, mut ask_regen, mut pick_icon) = (false, false, false, false);
    let dirty = d.cur != d.orig;
    let ready = d.loaded && !d.busy && dirty;
    let off = !d.loaded || d.busy;
    let o = Dialog::new("team_settings", "Team settings").subtitle(team).size(Size::Medium).height(480.0).keep_on_backdrop().dirty(dirty).actions().show(ui, |ui, dlg| {
        dlg.body(ui, |ui, area| { egui::ScrollArea::vertical().id_salt("team_settings_body").max_height(area.y).auto_shrink([false, false]).show(ui, |ui| {
            kit::tabs(ui, &mut d.tab, &[(Tab::Info, "Info"), (Tab::Access, "Access")]);
            match d.tab {
                Tab::Info => {
                    let over = if d.cur.name.chars().count() > NAME_MAX { "At most 64 characters." } else { "" };
                    let r = Field::new("Team name", &mut d.cur.name).max(NAME_MAX).error(over).enabled(!off).show(ui);
                    kit::focus_open(ui, &r, dlg.first_frame);
                    Field::new("Description", &mut d.cur.desc).max(DESC_MAX).help("Helps people choose the right team. Maximum of 50 characters.").enabled(!off).show(ui);
                    ui.label(kit::caption("Team icon"));
                    #[cfg_attr(not(test), allow(unused_variables))]
                    let row = ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(40.0, 40.0), Sense::hover());
                        ui.painter().rect_filled(rect, CornerRadius::same(10), pal().raised);
                        match icon {
                            Some(t) => egui::Image::new((t.id(), rect.size())).corner_radius(10).paint_at(ui, rect),
                            None => {
                                ui.painter().text(rect.center(), Align2::CENTER_CENTER, initials(&d.cur.name), FontId::proportional(14.0), pal().text);
                            }
                        }
                        ui.painter().rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.0, pal().border), egui::StrokeKind::Inside);
                        pick_icon = kit::secondary_tip(ui, if has_icon { "Change icon…" } else { "Upload icon…" }, !off, "A PNG or JPEG of at most 10 MB");
                        if has_icon && kit::secondary(ui, "Remove icon…", !off) {
                            d.ask_icon = Some(TeamReq::RemoveIcon);
                        }
                        ui.add(egui::Label::new(kit::caption("Changed at once, for everyone in the team.")).wrap());
                    });
                    #[cfg(test)]
                    crate::icons::SEEN.with(|v| v.borrow_mut().push(("group icon row".into(), row.response.rect)));
                    if !d.note.is_empty() {
                        ui.label(kit::caption(&d.note));
                    }
                }
                Tab::Access => {
                    ui.add_enabled_ui(!off, |ui| kit::switch_row(ui, "Public team", "Anyone with an account on this server can find and join it. Making a public team private makes the server regenerate its invite link.", &mut d.cur.open));
                    let bad = parse_domains(&d.cur.domains).err().unwrap_or_default();
                    Field::new("Allowed email domains", &mut d.cur.domains).hint("example.com, example.org").help("Only people with an email address at these domains can join. Leave empty for no limit.").error(&bad).enabled(!off).show(ui);
                    ui.add_space(kit::sp::S2);
                    // one left-aligned group: label, button, result note
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = kit::sp::S1;
                        #[cfg_attr(not(test), allow(unused_variables))]
                        let l = ui.label(kit::caption("Invite link"));
                        #[cfg(test)]
                        crate::icons::SEEN.with(|v| v.borrow_mut().push(("label Invite link".into(), l.rect)));
                        ask_regen = kit::secondary_tip(ui, "Regenerate invite link", !off, "The old link stops working");
                        #[cfg(test)]
                        crate::icons::SEEN.with(|v| v.borrow_mut().push(("group Invite link".into(), ui.min_rect())));
                        if !d.note.is_empty() {
                            ui.label(kit::caption(&d.note));
                        }
                    });
                }
            }
            if !d.error.is_empty() {
                kit::banner(ui, Tone::Error, &d.error);
            }
            crate::a11y::reveal(ui);
        }); });
        dlg.footer(ui, |ui| {
            save = kit::primary(ui, "Save", ready);
            cancel = kit::secondary(ui, "Cancel", true);
        });
    });
    let mut out = SetOut { rect: o.rect, close: o.close || cancel, save, regen: false, pick_icon, icon: None };
    if ask_regen {
        d.regen = true;
    }
    if d.regen {
        let answer = kit::confirm(ui, Dialog::new("confirm_regen", &format!("Regenerate the invite link for {team}?")), "Regenerate", true, |ui| {
            ui.label(kit::muted("The current invite link stops working at once. Anyone who has only that link can no longer join. Share the new link with the people you still want."));
            true
        });
        d.regen = answer.is_none();
        out.regen = answer == Some(true);
    }
    if let Some(ask) = &d.ask_icon {
        let (mut yes, mut no) = (false, false);
        let (title, text, button) = match ask {
            TeamReq::SetIcon(path) => (format!("Replace the team icon for everyone in {team}?"), format!("{} is uploaded and takes the place of the picture on the server.", clean_to(&upload_name(path), 120)), "Replace icon"),
            _ => (format!("Remove the icon of {team}?"), "Everyone in the team sees its initials instead. The picture is deleted from the server.".into(), "Remove icon"),
        };
        let c = Dialog::new("confirm_icon", &title).actions().show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| drop(ui.label(kit::muted(&text))));
            dlg.footer(ui, |ui| {
                yes = kit::danger(ui, button, true);
                no = kit::secondary(ui, "Cancel", true);
            });
        });
        if yes || no || c.close {
            out.icon = d.ask_icon.take().filter(|_| yes);
        }
    }
    out
}

struct MemOut {
    rect: egui::Rect,
    close: bool,
    load: Option<(u32, String)>,
    act: Option<(MemAct, MemberRow)>,
}

fn members_ui(ui: &egui::Ui, d: &mut Members, team: &str, me: &str) -> MemOut {
    let mut out = MemOut { rect: egui::Rect::NOTHING, close: false, load: None, act: None };
    let mut ask = None;
    let o = Dialog::new("team_members", "Manage members").subtitle(team).size(Size::Large).actions().show(ui, |ui, dlg| {
        dlg.body(ui, |ui, _| {
            let r = kit::search_field(ui, egui::Id::NULL.with("team_members_search"), &mut d.term, "Search by name or username, then press Enter", 64);
            kit::focus_open(ui, &r, dlg.first_frame);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let cleared = d.term.is_empty() && !d.want.1.is_empty();
            if enter || cleared {
                out.load = Some((0, d.term.trim().to_string()));
            }
            let reserve = if d.error.is_empty() { 0.0 } else { kit::BANNER_H };
            let can = !d.busy && !me.is_empty();
            if !d.loaded {
                ui.label(kit::muted("Loading…"));
            } else if d.rows.is_empty() {
                kit::empty_state(ui, crate::icons::Icon::People, "No members found");
            }
            let capped = d.rows.len() >= MEMBERS_MAX;
            if capped {
                ui.label(kit::caption("Showing the first 1000 members. Search to find others."));
            }
            let n = d.rows.len() + usize::from(d.more && d.want.1.is_empty() && !capped);
            // only the rows in view are built (a team can have thousands of members)
            egui::ScrollArea::vertical().id_salt("team_members_list").max_height(kit::list_height(ui, reserve)).auto_shrink([false, false]).show_rows(ui, 44.0, n, |ui, range| {
                for i in range {
                    let Some(r) = d.rows.get(i) else {
                        if kit::secondary(ui, "Load more", can) {
                            out.load = Some((d.want.0 + 1, String::new()));
                        }
                        continue;
                    };
                    let drawn = ui.push_id(&r.id, |ui| kit::list_row(ui, &r.user, 44.0, false, false, |ui, row| {
                        row.actions(ui, |ui| {
                            let mine = r.id == me;
                            if kit::secondary(ui, "Remove", can && !mine) {
                                ask = Some((MemAct::Remove, r.clone()));
                            }
                            if r.admin {
                                if kit::secondary(ui, "Remove admin", can && !mine) {
                                    ask = Some((MemAct::DropAdmin, r.clone()));
                                }
                            } else if kit::secondary(ui, "Make admin", can) {
                                ask = Some((MemAct::MakeAdmin, r.clone()));
                            }
                        });
                        row.text(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                ui.add(egui::Label::new(RichText::new(&r.user).strong().color(pal().text)).truncate());
                                let sub = match (r.full.is_empty(), r.admin) {
                                    (true, true) => "Team admin".to_string(),
                                    (false, true) => format!("{} · Team admin", r.full),
                                    _ => r.full.clone(),
                                };
                                if !sub.is_empty() {
                                    ui.add(egui::Label::new(kit::caption(&sub)).truncate());
                                }
                            });
                        });
                    })); // (its own id: the focus stays on it as the list moves)
                    crate::tether::mark(ui, "member", &r.id, drawn.inner.rect);
                }
                crate::a11y::reveal(ui);
            });
            if !d.error.is_empty() {
                kit::banner(ui, Tone::Error, &d.error);
            }
        });
        dlg.footer(ui, |ui| out.close = kit::secondary(ui, "Close", true));
    });
    out.close |= o.close;
    out.rect = o.rect;
    d.confirm = ask.or(d.confirm.take());
    if let Some((act, row)) = d.confirm.clone() {
        let who = &row.user;
        let (title, body, label) = match act {
            MemAct::Remove => (format!("Remove {who} from {team}?"), "They lose access to the team's channels and leave every channel in it. Their messages stay. They can come back only if the team is open or someone invites them again.", "Remove from team"),
            MemAct::MakeAdmin => (format!("Make {who} an admin of {team}?"), "They will be able to change the team's settings and invite, remove and promote members.", "Make admin"),
            MemAct::DropAdmin => (format!("Remove {who} as admin of {team}?"), "They stay in the team as an ordinary member and can no longer manage it.", "Remove admin"),
        };
        let guard = last_admin(&d.rows, &row, act, !d.more && d.want.1.is_empty());
        let answer = kit::confirm(ui, Dialog::new("confirm_member", &title).no_default().target(crate::tether::key("member", &row.id)), label, act == MemAct::Remove, |ui| {
            ui.label(kit::muted(body));
            match guard {
                Guard::Refuse => kit::banner(ui, Tone::Error, "This is the team's only admin. Make someone else an admin first."),
                Guard::Warn => kit::banner(ui, Tone::Warn, "Only part of the member list is loaded, so this may be the team's last admin. The team would be left with no admin."),
                Guard::Ok => {}
            }
            !d.busy && guard != Guard::Refuse && !me.is_empty()
        });
        if answer == Some(true) {
            out.act = Some((act, row));
        }
        if answer.is_some() {
            d.confirm = None;
        }
    }
    out
}

impl App {
    fn open_team_dlg(&mut self, team: String, name: String, kind: Kind, req: Option<TeamReq>) {
        self.team_state.seq += 1;
        let seq = self.team_state.seq;
        self.team_state.dlg = Some(TeamDlg { seq, team: team.clone(), name, kind });
        if let Some(r) = req {
            self.cmd(Cmd::TeamReq { seq, team, req: r });
        }
    }

    pub fn open_create_team(&mut self) {
        self.open_team_dlg(String::new(), String::new(), Kind::Create(Create::default()), None);
    }

    /// An entry of the team menu on team `i`.
    pub fn team_act(&mut self, i: usize, act: crate::teams::MenuAct) {
        use crate::teams::MenuAct as A;
        match act {
            A::Create => return self.open_create_team(), // (no team needed: also from the rail's + when I am in none)
            A::Join => return self.open_join_team(),
            _ => {}
        }
        let Some(t) = self.teams.get(i) else { return };
        let (id, name) = (t.id.clone(), clean_to(&t.display_name, NAME_MAX));
        match act {
            A::Create | A::Join => {}
            A::Leave => self.ask_leave_team(i),
            A::Invite => {
                self.open_team_dlg(id.clone(), name, Kind::Invite(Invite::default()), Some(TeamReq::Info));
                self.cmd(Cmd::TeamReq { seq: self.team_state.seq, team: id, req: TeamReq::MayAdd });
            }
            A::Settings => {
                let s = Settings { tab: Tab::Info, orig: Fields::default(), cur: Fields::default(), loaded: false, busy: false, regen: false, ask_icon: None, error: String::new(), note: String::new() };
                self.open_team_dlg(id, name, Kind::Settings(s), Some(TeamReq::Info));
            }
            A::Members => self.open_team_dlg(id, name, Kind::Members(Members::default()), Some(TeamReq::Members { page: 0, term: String::new() })),
        }
    }

    /// Ask whether I manage team `i` (when its menu opens); the answer shows or hides the admin entries.
    pub fn team_role_ask(&mut self, i: usize) {
        if let Some(t) = self.teams.get(i) {
            let (team, me) = (t.id.clone(), self.my_id().to_string());
            if !me.is_empty() {
                self.cmd(Cmd::TeamReq { seq: 0, team, req: TeamReq::MyRole { me } });
            }
        }
    }

    /// A team the open window is about is gone from my list: close the window.
    pub fn team_dlg_check(&mut self) {
        if self.team_state.dlg.as_ref().is_some_and(|d| !d.team.is_empty() && !self.teams.iter().any(|t| t.id == d.team)) {
            self.team_state.dlg = None;
        }
    }

    /// An answer that came after its window was closed: what changed the team for others is told in the status line.
    fn team_ans_late(&mut self, team: &str, req: &TeamReq, result: Result<Value, String>) {
        let name = self.teams.iter().find(|t| t.id == team).map_or_else(|| "the team".into(), |t| clean_to(&t.display_name, NAME_MAX));
        match (req, result) {
            (TeamReq::AddPeople(ids), Ok(v)) => {
                let people: Vec<_> = ids.iter().map(|id| (id.clone(), self.names.get(id).map_or_else(|| id.clone(), |n| clean_name(n).to_string()))).collect();
                let (_, note, error) = crate::teamadd::outcome(&people, &v);
                let text = clean_to(&format!("{name}: {}", format!("{error} {note}").trim()), 600); // who was refused comes first: the line may be cut
                if error.is_empty() { self.notice(text) } else { self.status = text }
            }
            (TeamReq::AddPeople(_), Err(e)) => self.status = clean_to(&format!("Could not add people to {name}: {e}"), 240),
            (TeamReq::SetIcon(_) | TeamReq::RemoveIcon, Ok(_)) => self.cmd(Cmd::TeamsRefresh),
            (TeamReq::SetIcon(_) | TeamReq::RemoveIcon, Err(e)) => self.status = clean_to(&format!("Could not change the icon of {name}: {e}"), 240),
            _ => {}
        }
    }

    pub fn on_team_ans(&mut self, seq: u64, team: String, req: TeamReq, result: Result<Value, String>) {
        if matches!(req, TeamReq::MyRole { .. }) {
            // no window asked, so `seq` says nothing. A failed read hides the entries.
            if self.teams.iter().any(|t| t.id == team) {
                match result {
                    Ok(v) => drop(self.team_state.admin.insert(team, v["admin"] == true)),
                    Err(_) => drop(self.team_state.admin.remove(&team)),
                }
            }
            return;
        }
        if let (TeamReq::Create(_), Ok(v)) = (&req, &result)
            && !self.team_state.dlg.as_ref().is_some_and(|t| t.seq == seq)
            && v["id"].as_str().is_some_and(|i| safe_id(i).is_ok())
        {
            // the window was closed while the request ran: the team exists all the same
            self.notice(format!("Team {} was created.", clean_to(v["display_name"].as_str().unwrap_or(""), NAME_MAX)));
            self.cmd(Cmd::TeamsRefresh);
            return;
        }
        let Some(t) = self.team_state.dlg.as_mut().filter(|t| t.seq == seq && t.team == team) else {
            return self.team_ans_late(&team, &req, result);
        };
        let result = result.map_err(|e| clean_to(&e, 240));
        let (mut refresh, mut open_new, mut close, mut follow) = (false, None, false, None);
        match (&mut t.kind, req, result) {
            (Kind::Create(d), TeamReq::Create(_), Ok(v)) => match v["id"].as_str().filter(|i| safe_id(i).is_ok()) {
                Some(id) => open_new = Some(id.to_string()),
                None => (d.busy, d.error) = (false, "The server did not say which team it made. Check your teams list.".into()),
            },
            (Kind::Create(d), TeamReq::Create(_), Err(e)) => (d.busy, d.error) = (false, format!("Could not create the team: {e}")),
            (Kind::Invite(d), TeamReq::Info, r) => {
                d.loaded = true;
                if let Ok(v) = r {
                    d.add.on_team(&v);
                    d.link = v["invite_id"].as_str().filter(|i| safe_id(i).is_ok()).unwrap_or_default().to_string();
                }
            }
            (Kind::Invite(d), TeamReq::MayAdd, Ok(v)) => d.add.on_may(&v),
            (Kind::Invite(d), TeamReq::FindPeople { term }, r) => d.add.on_found(&term, r),
            (Kind::Invite(d), TeamReq::AddPeople(ids), r) => d.add.on_added(&ids, r),
            (Kind::Invite(d), TeamReq::Invite(list), r) => {
                d.busy = false;
                match r {
                    Ok(_) => (d.text, d.error, d.note) = (String::new(), String::new(), format!("Sent {} invitation{}.", list.len(), if list.len() == 1 { "" } else { "s" })),
                    Err(e) => d.error = invite_error(&e),
                }
            }
            (Kind::Settings(d), TeamReq::Info, Ok(v)) => {
                let f = Fields { name: clean_to(v["display_name"].as_str().unwrap_or(""), NAME_MAX), desc: clean_to(v["description"].as_str().unwrap_or(""), 4 * DESC_MAX).chars().take(DESC_MAX).collect(), open: v["allow_open_invite"] == true, domains: parse_domains(v["allowed_domains"].as_str().unwrap_or("")).unwrap_or_default().replace(',', ", ") };
                (d.orig, d.cur, d.loaded) = (f.clone(), f, true);
            }
            (Kind::Settings(d), TeamReq::Info, Err(e)) => d.error = format!("Could not read the team: {e}"),
            (Kind::Settings(d), TeamReq::Patch(_), r) => {
                d.busy = false;
                match r {
                    Ok(_) => {
                        refresh = d.cur.name != d.orig.name;
                        d.cur.domains = parse_domains(&d.cur.domains).unwrap_or_default().replace(',', ", ");
                        (d.orig, d.error, d.note) = (d.cur.clone(), String::new(), "Saved.".into());
                    }
                    Err(e) => d.error = format!("Could not save: {e}"),
                }
            }
            (Kind::Settings(d), TeamReq::Regenerate, r) => {
                d.busy = false;
                match r {
                    Ok(_) => (d.error, d.note) = (String::new(), "The invite link was regenerated. The old link no longer works.".into()),
                    Err(e) => d.error = format!("Could not regenerate the invite link: {e}"),
                }
            }
            (Kind::Settings(d), TeamReq::SetIcon(_) | TeamReq::RemoveIcon, r) => {
                d.busy = false;
                match r {
                    Ok(_) => (refresh, d.error, d.note) = (true, String::new(), "The icon was changed.".into()),
                    Err(e) => (d.error, d.note) = (format!("Could not change the icon: {e}"), String::new()),
                }
            }
            (Kind::Members(d), TeamReq::Members { page, term }, r) if d.want.0 == page && d.want.1 == term => {
                d.busy = false;
                match r {
                    Ok(v) => {
                        let rows = member_rows(&v);
                        if d.want.0 == 0 {
                            d.rows.clear();
                        }
                        let have: HashSet<String> = d.rows.iter().map(|r| r.id.clone()).collect();
                        d.rows.extend(rows.into_iter().filter(|r| !have.contains(&r.id)));
                        d.rows.truncate(MEMBERS_MAX);
                        (d.loaded, d.more, d.error) = (true, v["more"] == true, String::new());
                    }
                    Err(e) => (d.loaded, d.error) = (true, format!("Could not list members: {e}")),
                }
                if let Some((page, term)) = d.queued.take() {
                    (d.want, d.busy) = ((page, term.clone()), true);
                    follow = Some(TeamReq::Members { page, term });
                }
            }
            (Kind::Members(d), TeamReq::SetAdmin { user, admin }, r) => {
                d.busy = false;
                match r {
                    Ok(_) => d.rows.iter_mut().filter(|r| r.id == user).for_each(|r| r.admin = admin),
                    Err(e) => d.error = format!("Could not change the role: {e}"),
                }
            }
            (Kind::Members(d), TeamReq::Remove { user }, r) => {
                d.busy = false;
                match r {
                    Ok(_) => {
                        d.rows.retain(|r| r.id != user);
                        // read the first page again: paging by position would skip a person now that the rows moved up
                        let term = d.want.1.clone();
                        (d.want, d.busy) = ((0, term.clone()), true);
                        follow = Some(TeamReq::Members { page: 0, term });
                    }
                    Err(e) => d.error = format!("Could not remove the member: {e}"),
                }
            }
            _ => {}
        }
        if let Some(id) = open_new {
            self.team_state.admin.insert(id.clone(), true); // the server makes the creator its admin
            self.team_state.open_after = Some((id, self.now + crate::teams::OPEN_AFTER_SECS));
            close = true;
            refresh = true;
        }
        if close {
            self.team_state.dlg = None;
        }
        if let Some(req) = follow {
            self.cmd(Cmd::TeamReq { seq, team, req });
        }
        if refresh {
            self.cmd(Cmd::TeamsRefresh);
        }
    }

    /// The file picker's answer, if that team's settings are still open: a first icon is uploaded, another one asks first.
    pub(crate) fn team_icon_picked(&mut self, team: &str, path: std::path::PathBuf) {
        let has_icon = self.teams.iter().any(|t| t.id == team && t.last_team_icon_update > 0);
        let Some(TeamDlg { seq, kind: Kind::Settings(d), .. }) = self.team_state.dlg.as_mut().filter(|t| t.team == team) else { return };
        if d.busy {
            return;
        }
        if has_icon {
            d.ask_icon = Some(TeamReq::SetIcon(path));
        } else {
            (d.busy, d.error, d.note) = (true, String::new(), "Uploading the icon…".into());
            let seq = *seq;
            self.cmd(Cmd::TeamReq { seq, team: team.into(), req: TeamReq::SetIcon(path) });
        }
    }

    /// Draws the open team window and sends what it asks for.
    pub fn team_dlg_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut t) = self.team_state.dlg.take() else { return };
        let (mut send, mut close) = (None, false);
        let name = t.name.clone();
        match &mut t.kind {
            Kind::Create(d) => {
                let o = create_ui(ui, d);
                close = o.close;
                if o.go {
                    match create_body(&d.name, &d.slug, d.open) {
                        Ok(b) => (d.busy, d.error, send) = (true, String::new(), Some(TeamReq::Create(b))),
                        Err(e) => d.error = e,
                    }
                }
            }
            Kind::Invite(d) => {
                let mut copy = None;
                match invite_ui(ui, d, &name, &self.server, &mut copy).0 {
                    Inv::Close => close = true,
                    Inv::Send(list) => (d.busy, d.error, d.note, send) = (true, String::new(), String::new(), Some(TeamReq::Invite(list))),
                    Inv::People(crate::teamadd::Ask::Find(term)) => send = Some(TeamReq::FindPeople { term }),
                    Inv::People(crate::teamadd::Ask::Add(ids)) => {
                        for (id, user) in d.add.picked_names() {
                            self.names.entry(id).or_insert(user);
                        }
                        send = Some(TeamReq::AddPeople(ids));
                    }
                    Inv::None => {}
                }
                if let Some(link) = copy {
                    ui.ctx().copy_text(link);
                }
            }
            Kind::Settings(d) => {
                let icon = match self.pics.team_icons.get(&t.team) {
                    Some((_, PicState::Ready(tex))) => Some(tex),
                    _ => None,
                };
                let has_icon = self.teams.iter().any(|x| x.id == t.team && x.last_team_icon_update > 0);
                let o = settings_ui(ui, d, &name, has_icon, icon);
                if o.pick_icon && self.attach.pickers == 0 {
                    self.attach.pickers += 1;
                    attach::pick(ui.ctx(), &self.attach_tx, attach::Dest::TeamIcon(t.team.clone()));
                }
                if let Some(req) = o.icon.filter(|_| !d.busy) {
                    (d.busy, d.error, d.note, send) = (true, String::new(), "Changing the icon…".into(), Some(req));
                }
                close = o.close;
                if o.save {
                    match patch_body(&d.orig, &d.cur) {
                        Ok(b) => (d.busy, d.error, d.note, send) = (true, String::new(), String::new(), Some(TeamReq::Patch(b))),
                        Err(e) => d.error = e,
                    }
                }
                if o.regen {
                    (d.busy, d.error, d.note, send) = (true, String::new(), String::new(), Some(TeamReq::Regenerate));
                }
            }
            Kind::Members(d) => {
                let o = members_ui(ui, d, &name, self.me.as_ref().map_or("", |m| m.id.as_str()));
                close = o.close;
                if let Some((page, term)) = o.load {
                    if d.busy {
                        d.queued = Some((page, term));
                    } else {
                        d.want = (page, term.clone());
                        d.busy = true;
                        send = Some(TeamReq::Members { page, term });
                    }
                }
                if let Some((act, row)) = o.act {
                    d.busy = true;
                    d.error.clear();
                    send = Some(match act {
                        MemAct::Remove => TeamReq::Remove { user: row.id },
                        MemAct::MakeAdmin => TeamReq::SetAdmin { user: row.id, admin: true },
                        MemAct::DropAdmin => TeamReq::SetAdmin { user: row.id, admin: false },
                    });
                }
            }
        }
        if let Some(req) = send {
            self.cmd(Cmd::TeamReq { seq: t.seq, team: t.team.clone(), req });
        }
        if !close {
            self.team_state.dlg = Some(t);
        }
    }

    /// The team window scenes of the screenshot harness: stage 0 opens (Create filled in), stage 1 answers with fixtures.
    #[cfg(any(test, feature = "demo"))]
    pub(crate) fn demo_team(&mut self, scene: &str, answer: bool) {
        use serde_json::json;
        let team = self.teams.get(self.team).map(|t| t.id.clone()).unwrap_or_default();
        if !answer {
            match scene {
                "createteam" => {
                    self.open_create_team();
                    if let Some(TeamDlg { kind: Kind::Create(d), .. }) = self.team_state.dlg.as_mut() {
                        (d.name, d.slug, d.open) = ("Research Lab".into(), "research-lab".into(), true);
                    }
                }
                "inviteteam" | "addpeople" => {
                    self.team_act(self.team, crate::teams::MenuAct::Invite);
                    if let Some(TeamDlg { kind: Kind::Invite(d), .. }) = self.team_state.dlg.as_mut() {
                        if scene == "addpeople" {
                            d.add = crate::teamadd::Add::demo();
                            return;
                        }
                        d.tab = InvTab::Email;
                        d.text = "ann@example.com, bob@example.com\ncy@example.org".into();
                    }
                }
                "teamsettings" | "teamaccess" => self.team_act(self.team, crate::teams::MenuAct::Settings),
                _ => self.team_act(self.team, crate::teams::MenuAct::Members),
            }
            return;
        }
        let seq = self.team_state.seq;
        let info = json!({"display_name": "Team America", "description": "Everything we build", "allow_open_invite": true, "allowed_domains": "example.com, example.org", "invite_id": "demoinvite"});
        match scene {
            "inviteteam" | "addpeople" | "teamsettings" | "teamaccess" => {
                self.on_team_ans(seq, team, TeamReq::Info, Ok(info));
                if let Some(TeamDlg { kind: Kind::Settings(d), .. }) = self.team_state.dlg.as_mut().filter(|_| scene == "teamaccess") {
                    d.tab = Tab::Access;
                }
            }
            "teammembers" => {
                let users: Vec<Value> = [("ann", "Ann", "Archer"), ("bob", "Bob", "Baker"), ("cy", "Cy", "Cole"), ("dee", "Dee", "Dalton")].iter().map(|(u, f, l)| json!({"id": format!("u-{u}"), "username": u, "first_name": f, "last_name": l})).collect();
                let members = json!([{"user_id": "u-ann", "roles": "team_user team_admin"}, {"user_id": "u-bob", "roles": "team_user"}]);
                self.on_team_ans(seq, team, TeamReq::Members { page: 0, term: String::new() }, Ok(json!({"members": members, "users": users, "more": false})));
            }
            _ => {}
        }
    }

    /// Whether a team window is open (keys and clicks belong to it).
    pub fn team_modal(&self) -> bool {
        self.team_state.dlg.is_some()
    }
}

#[cfg(test)]
mod tests;
