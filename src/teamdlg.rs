// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The team menu's windows (spec 069 rows `.10` `.11` `.12`, mtl-wbm): Create a team, Invite people, Team settings (Info and Access) and Manage
//! members. One dialog at a time (`App::team_dlg`), one request type (`TeamReq`) and one answer event; every answer carries the dialog's number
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
        let (mut yes, mut no) = (false, false);
        let n = parsed.ok.len();
        let o = Dialog::new("confirm_invite", &format!("Send {n} invitations to {team}?")).no_default().actions().show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| drop(ui.label(kit::muted("Each address gets an email with a link to join. You cannot call them back."))));
            dlg.footer(ui, |ui| {
                yes = kit::primary(ui, &format!("Send {n} invitations"), true);
                no = kit::secondary(ui, "Cancel", true);
            });
        });
        if yes || no || o.close {
            d.confirm = false;
        }
        if yes {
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
        let (mut yes, mut no) = (false, false);
        let c = Dialog::new("confirm_regen", &format!("Regenerate the invite link for {team}?")).actions().show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| drop(ui.label(kit::muted("The current invite link stops working at once. Anyone who has only that link can no longer join. Share the new link with the people you still want."))));
            dlg.footer(ui, |ui| {
                yes = kit::danger(ui, "Regenerate", true);
                no = kit::secondary(ui, "Cancel", true);
            });
        });
        if yes || no || c.close {
            d.regen = false;
        }
        out.regen = yes;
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
                    kit::list_row(ui, &r.user, 44.0, false, |ui, row| {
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
                    });
                }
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
        let (mut yes, mut no) = (false, false);
        let who = &row.user;
        let (title, body, label) = match act {
            MemAct::Remove => (format!("Remove {who} from {team}?"), "They lose access to the team's channels and leave every channel in it. Their messages stay. They can come back only if the team is open or someone invites them again.", "Remove from team"),
            MemAct::MakeAdmin => (format!("Make {who} an admin of {team}?"), "They will be able to change the team's settings and invite, remove and promote members.", "Make admin"),
            MemAct::DropAdmin => (format!("Remove {who} as admin of {team}?"), "They stay in the team as an ordinary member and can no longer manage it.", "Remove admin"),
        };
        let guard = last_admin(&d.rows, &row, act, !d.more && d.want.1.is_empty());
        let c = Dialog::new("confirm_member", &title).no_default().actions().show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| {
                ui.label(kit::muted(body));
                match guard {
                    Guard::Refuse => kit::banner(ui, Tone::Error, "This is the team's only admin. Make someone else an admin first."),
                    Guard::Warn => kit::banner(ui, Tone::Warn, "Only part of the member list is loaded, so this may be the team's last admin. The team would be left with no admin."),
                    Guard::Ok => {}
                }
            });
            dlg.footer(ui, |ui| {
                let on = !d.busy && guard != Guard::Refuse && !me.is_empty();
                yes = if act == MemAct::Remove { kit::danger(ui, label, on) } else { kit::primary(ui, label, on) };
                no = kit::secondary(ui, "Cancel", true);
            });
        });
        if yes {
            out.act = Some((act, row));
        }
        if yes || no || c.close {
            d.confirm = None;
        }
    }
    out
}

impl App {
    fn open_team_dlg(&mut self, team: String, name: String, kind: Kind, req: Option<TeamReq>) {
        self.team_seq += 1;
        let seq = self.team_seq;
        self.team_dlg = Some(TeamDlg { seq, team: team.clone(), name, kind });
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
                self.cmd(Cmd::TeamReq { seq: self.team_seq, team: id, req: TeamReq::MayAdd });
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
                self.cmd(Cmd::TeamReq { seq: self.team_epoch, team, req: TeamReq::MyRole { me } });
            }
        }
    }

    /// A team the open window is about is gone from my list: close the window.
    pub fn team_dlg_check(&mut self) {
        if self.team_dlg.as_ref().is_some_and(|d| !d.team.is_empty() && !self.teams.iter().any(|t| t.id == d.team)) {
            self.team_dlg = None;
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
            // `seq` is the sign-in's number: an answer from an earlier session says nothing about this one. A failed read hides the entries.
            if seq == self.team_epoch && self.teams.iter().any(|t| t.id == team) {
                match result {
                    Ok(v) => drop(self.team_admin.insert(team, v["admin"] == true)),
                    Err(_) => drop(self.team_admin.remove(&team)),
                }
            }
            return;
        }
        if let (TeamReq::Create(_), Ok(v)) = (&req, &result)
            && !self.team_dlg.as_ref().is_some_and(|t| t.seq == seq)
            && v["id"].as_str().is_some_and(|i| safe_id(i).is_ok())
        {
            // the window was closed while the request ran: the team exists all the same
            self.notice(format!("Team {} was created.", clean_to(v["display_name"].as_str().unwrap_or(""), NAME_MAX)));
            self.cmd(Cmd::TeamsRefresh);
            return;
        }
        let Some(t) = self.team_dlg.as_mut().filter(|t| t.seq == seq && t.team == team) else {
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
            self.team_admin.insert(id.clone(), true); // the server makes the creator its admin
            self.open_team_after = Some((id, self.now + crate::teams::OPEN_AFTER_SECS));
            close = true;
            refresh = true;
        }
        if close {
            self.team_dlg = None;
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
        let Some(TeamDlg { seq, kind: Kind::Settings(d), .. }) = self.team_dlg.as_mut().filter(|t| t.team == team) else { return };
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
        let Some(mut t) = self.team_dlg.take() else { return };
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
                let icon = match self.team_icons.get(&t.team) {
                    Some((_, PicState::Ready(tex))) => Some(tex),
                    _ => None,
                };
                let has_icon = self.teams.iter().any(|x| x.id == t.team && x.last_team_icon_update > 0);
                let o = settings_ui(ui, d, &name, has_icon, icon);
                if o.pick_icon && self.pickers == 0 {
                    self.pickers += 1;
                    attach::pick(ui.ctx(), &self.attach_tx, attach::Dest::TeamIcon(t.team.clone()), self.attach_gen);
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
            self.team_dlg = Some(t);
        }
    }

    /// The team window scenes of the screenshot harness: stage 0 opens (Create filled in), stage 1 answers with fixtures.
    pub(crate) fn demo_team(&mut self, scene: &str, answer: bool) {
        use serde_json::json;
        let team = self.teams.get(self.team).map(|t| t.id.clone()).unwrap_or_default();
        if !answer {
            match scene {
                "createteam" => {
                    self.open_create_team();
                    if let Some(TeamDlg { kind: Kind::Create(d), .. }) = self.team_dlg.as_mut() {
                        (d.name, d.slug, d.open) = ("Research Lab".into(), "research-lab".into(), true);
                    }
                }
                "inviteteam" | "addpeople" => {
                    self.team_act(self.team, crate::teams::MenuAct::Invite);
                    if let Some(TeamDlg { kind: Kind::Invite(d), .. }) = self.team_dlg.as_mut() {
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
        let seq = self.team_seq;
        let info = json!({"display_name": "Team America", "description": "Everything we build", "allow_open_invite": true, "allowed_domains": "example.com, example.org", "invite_id": "demoinvite"});
        match scene {
            "inviteteam" | "addpeople" | "teamsettings" | "teamaccess" => {
                self.on_team_ans(seq, team, TeamReq::Info, Ok(info));
                if let Some(TeamDlg { kind: Kind::Settings(d), .. }) = self.team_dlg.as_mut().filter(|_| scene == "teamaccess") {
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
        self.team_dlg.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_team_window_counts_as_another_window() {
        let mut app = App::new(egui::Context::default(), Default::default(), Some(crate::demo::Run::for_scene("main")));
        assert!(!app.any_modal());
        app.open_team_dlg(String::new(), String::new(), Kind::Create(Create::default()), None);
        assert!(app.any_modal() && app.other_windows(), "or another window could open over it");
    }

    #[test]
    fn slugs_are_lowercase_ascii_with_single_hyphens() {
        assert_eq!(slugify("My Team!"), "my-team");
        assert_eq!(slugify("  --Rock & Roll--  "), "rock-roll");
        assert_eq!(slugify("Équipe_42"), "equipe-42");
        assert_eq!(slugify("日本"), "");
        assert_eq!(slugify(&"a".repeat(100)).len(), 64);
    }

    #[test]
    fn url_names_are_checked_and_reserved_ones_refused() {
        assert_eq!(slug_error("my-team"), None);
        assert!(slug_error("a").is_some());
        assert!(slug_error(&"a".repeat(65)).is_some());
        assert!(slug_error("My-Team").is_some());
        assert!(slug_error("a_b").is_some());
        assert!(slug_error("-ab").is_some());
        assert!(slug_error("ab-").is_some());
        assert!(slug_error("admin").is_some());
        assert!(slug_error("api").is_some());
    }

    #[test]
    fn creating_a_team_builds_the_body_or_says_why_not() {
        assert_eq!(create_body(" Lab ", "lab", true).unwrap(), json!({"display_name": "Lab", "name": "lab", "type": "O"}));
        assert_eq!(create_body("Lab", "lab", false).unwrap()["type"], "I");
        assert!(create_body("  ", "lab", true).is_err());
        assert!(create_body(&"x".repeat(65), "lab", true).is_err());
        assert!(create_body("Lab", "login", true).is_err());
    }

    #[test]
    fn addresses_are_split_checked_deduped_and_capped() {
        let p = parse_emails("a@b.co, A@B.co;c@d.org\n e@f.io");
        assert_eq!(p.ok, ["a@b.co", "c@d.org", "e@f.io"]);
        assert!(p.bad.is_empty() && !p.over);
        let p = parse_emails("nope, x@y, @z.com, ok@ok.com, a b@c.com");
        assert_eq!(p.ok, ["ok@ok.com", "b@c.com"], "a space splits \"a b@c.com\" into a bad piece and a good one");
        assert_eq!(p.bad.len(), 3, "only the first few bad pieces are kept for the message");
        let many: String = (0..30).map(|i| format!("u{i}@x.com ")).collect();
        let p = parse_emails(&many);
        assert_eq!((p.ok.len(), p.over), (MAX_INVITES, true));
        assert!(emails_problem(&p).contains("at most 20"));
        assert!(emails_problem(&Emails::default()).contains("at least one"));
        assert_eq!(emails_problem(&parse_emails("a@b.co")), "");
    }

    #[test]
    fn hostile_addresses_are_refused() {
        for bad in ["a@b", "a@@b.co", "a@b..co", "a..b@c.co", ".a@c.co", "a@-b.co", "a@b.c", "a@b.co>", "<a@b.co>", "a\u{0}@b.co", "a@b.co\r\nBcc: x@y.co", "ä@b.co"] {
            assert!(!email_ok(bad), "{bad:?}");
        }
        assert!(!email_ok(&format!("{}@b.co", "a".repeat(65))));
        assert!(!email_ok(&format!("a@{}.co", "b".repeat(64))));
        assert!(email_ok("first.last+tag@sub.example.co.uk"));
        assert_eq!(parse_emails(&"x".repeat(5000)).bad[0].len(), 40, "a huge piece is cut for the message");
    }

    #[test]
    fn invite_errors_name_missing_mail_set_up() {
        assert!(invite_error("500 SMTP connection failed").contains("Copy the invite link"));
        assert!(invite_error("Email invitations are disabled").contains("cannot send email"));
        assert!(invite_error("403 no permission").starts_with("Could not send"));
    }

    #[test]
    fn the_invite_link_is_built_from_a_checked_id() {
        assert_eq!(invite_link("https://chat.example.com/", "abc123").unwrap(), "https://chat.example.com/signup_user_complete/?id=abc123");
        assert_eq!(invite_link("https://x", ""), None);
        assert_eq!(invite_link("https://x", "a/../b"), None);
        assert_eq!(invite_link("", "abc"), None);
    }

    #[test]
    fn domains_are_normalized_or_refused() {
        assert_eq!(parse_domains("Example.com, @example.org example.com").unwrap(), "example.com,example.org");
        assert_eq!(parse_domains("").unwrap(), "");
        assert!(parse_domains("localhost").is_err());
        assert!(parse_domains("a.com, b c@d.com").is_err());
        assert!(parse_domains(&(0..21).map(|i| format!("d{i}.com ")).collect::<String>()).is_err());
    }

    #[test]
    fn a_patch_holds_only_what_changed_and_is_checked() {
        let a = Fields { name: "Lab".into(), desc: "x".into(), open: false, domains: String::new() };
        assert!(patch_body(&a, &a).is_err());
        let mut b = a.clone();
        b.name = " New ".into();
        b.open = true;
        b.domains = "A.com b.org".into();
        assert_eq!(patch_body(&a, &b).unwrap(), json!({"display_name": "New", "allow_open_invite": true, "allowed_domains": "a.com,b.org"}));
        b = a.clone();
        b.desc = "y".repeat(51);
        assert!(patch_body(&a, &b).is_err());
        b = a.clone();
        b.name = " ".into();
        assert!(patch_body(&a, &b).is_err());
        b = a.clone();
        b.domains = "nonsense".into();
        assert!(patch_body(&a, &b).is_err());
        let old = Fields { desc: "z".repeat(80), ..a.clone() };
        let mut c = old.clone();
        c.open = true;
        assert_eq!(patch_body(&old, &c).unwrap(), json!({"allow_open_invite": true}), "an old long description is not rewritten");
    }

    #[test]
    fn admin_entries_are_for_team_admins_and_system_admins() {
        let member = |roles: &str, scheme: bool| json!({"roles": roles, "scheme_admin": scheme});
        assert!(is_admin(&member("team_user team_admin", false), &Value::Null));
        assert!(is_admin(&member("team_user", true), &Value::Null));
        assert!(!is_admin(&member("team_user", false), &json!({"roles": "system_user"})));
        assert!(is_admin(&member("team_user", false), &json!({"roles": "system_user system_admin"})));
        assert!(!is_admin(&member("team_admin_not", false), &Value::Null), "whole words only");
    }

    #[test]
    fn requests_are_built_from_checked_ids() {
        let (m, p, b) = http("t1", &TeamReq::Invite(vec!["a@b.co".into()])).unwrap();
        assert_eq!((m, p.as_str(), b), ("POST", "/teams/t1/invite/email", Some(json!(["a@b.co"]))));
        assert_eq!(http("t1", &TeamReq::Regenerate).unwrap().1, "/teams/t1/regenerate_invite_id");
        let (m, p, b) = http("t1", &TeamReq::SetAdmin { user: "u1".into(), admin: true }).unwrap();
        assert_eq!((m, p.as_str(), b), ("PUT", "/teams/t1/members/u1/schemeRoles", Some(json!({"scheme_admin": true, "scheme_user": true}))));
        assert_eq!(http("t1", &TeamReq::Remove { user: "u1".into() }).unwrap(), ("DELETE", "/teams/t1/members/u1".into(), None));
        let (m, p, b) = http("t1", &TeamReq::AddPeople(vec!["u1".into(), "u2".into()])).unwrap();
        assert_eq!((m, p.as_str(), b), ("POST", "/teams/t1/members/batch?graceful=true", Some(json!([{"team_id": "t1", "user_id": "u1"}, {"team_id": "t1", "user_id": "u2"}]))));
        assert!(http("t1", &TeamReq::AddPeople(vec!["../u".into()])).is_err());
        assert_eq!(http("t1", &TeamReq::FindPeople { term: "ann".into() }).unwrap().2.unwrap()["not_in_team_id"], "t1");
        assert_eq!(http("", &TeamReq::Create(json!({"name": "x"}))).unwrap().1, "/teams");
        assert_eq!(http("t1", &TeamReq::RemoveIcon).unwrap(), ("DELETE", "/teams/t1/image".into(), None));
        assert!(http("../x", &TeamReq::Info).is_err());
        assert!(http("t1", &TeamReq::Remove { user: "u/../1".into() }).is_err());
        assert!(http("t1", &TeamReq::SetAdmin { user: "".into(), admin: false }).is_err());
    }

    #[test]
    fn member_rows_are_clean_safe_sorted_and_marked() {
        let v = json!({
            "members": [{"user_id": "u1", "roles": "team_user team_admin"}, {"user_id": "u2", "roles": "team_user"}],
            "users": [
                {"id": "u2", "username": "zed", "first_name": "Zed", "last_name": ""},
                {"id": "u1", "username": "ann\u{202e}x", "first_name": "Ann", "last_name": "Lee"},
                {"id": "u1", "username": "dup"},
                {"id": "../bad", "username": "bad"},
                {"id": "u3"}
            ]
        });
        let rows = member_rows(&v);
        assert_eq!(rows.len(), 2);
        assert!(rows[0].user.starts_with("ann") && !rows[0].user.contains('\u{202e}') && rows[0].admin && rows[0].full == "Ann Lee");
        assert_eq!((rows[1].user.as_str(), rows[1].admin), ("zed", false));
    }

    #[test]
    fn a_system_admin_who_is_not_a_member_still_manages_the_team() {
        let sys = json!({"roles": "system_user system_admin"});
        let usr = json!({"roles": "system_user"});
        assert_eq!(role_answer(Err("404".into()), &sys), Ok(true));
        assert!(role_answer(Err("404".into()), &usr).is_err());
        assert_eq!(role_answer(Ok(json!({"roles": "team_user"})), &usr), Ok(false));
        assert_eq!(role_answer(Ok(json!({"roles": "team_admin"})), &usr), Ok(true));
    }

    fn row(id: &str, admin: bool) -> MemberRow {
        MemberRow { id: id.into(), user: id.into(), full: String::new(), admin }
    }

    #[test]
    fn the_last_team_admin_cannot_be_demoted_or_removed() {
        let rows = vec![row("a", true), row("b", false)];
        assert_eq!(last_admin(&rows, &rows[0], MemAct::DropAdmin, true), Guard::Refuse);
        assert_eq!(last_admin(&rows, &rows[0], MemAct::Remove, true), Guard::Refuse);
        assert_eq!(last_admin(&rows, &rows[0], MemAct::DropAdmin, false), Guard::Warn, "an incomplete list only warns");
        assert_eq!(last_admin(&rows, &rows[1], MemAct::Remove, true), Guard::Ok);
        assert_eq!(last_admin(&rows, &rows[1], MemAct::MakeAdmin, true), Guard::Ok);
        let two = vec![row("a", true), row("b", true)];
        assert_eq!(last_admin(&two, &two[0], MemAct::DropAdmin, true), Guard::Ok);
    }

    fn app() -> App {
        let mut a = App::new(egui::Context::default(), Default::default(), None);
        a.teams = vec![Team { id: "t1".into(), name: "t1".into(), display_name: "One".into(), delete_at: 0, last_team_icon_update: 0 }];
        a
    }

    fn members_dlg(a: &mut App, rows: Vec<MemberRow>) {
        a.open_team_dlg("t1".into(), "One".into(), Kind::Members(Members { rows, loaded: true, ..Default::default() }), None);
    }

    fn members(a: &App) -> &Members {
        match &a.team_dlg.as_ref().expect("window").kind {
            Kind::Members(m) => m,
            _ => panic!("not the members window"),
        }
    }

    fn page(users: &[&str]) -> Value {
        json!({"members": [], "users": users.iter().map(|u| json!({"id": u, "username": u})).collect::<Vec<_>>(), "more": false})
    }

    #[test]
    fn answers_for_another_window_team_or_page_are_dropped() {
        let mut a = app();
        members_dlg(&mut a, vec![row("u1", false)]);
        let seq = a.team_seq;
        let ask = |p, t: &str| TeamReq::Members { page: p, term: t.into() };
        a.on_team_ans(seq + 1, "t1".into(), ask(0, ""), Ok(page(&["x"])));
        a.on_team_ans(seq, "t2".into(), ask(0, ""), Ok(page(&["x"])));
        a.on_team_ans(seq, "t1".into(), ask(3, ""), Ok(page(&["x"])));
        a.on_team_ans(seq, "t1".into(), ask(0, "old search"), Ok(page(&["x"])));
        assert_eq!(members(&a).rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["u1"], "none of the four stale answers changed the list");
        a.on_team_ans(seq, "t1".into(), ask(0, ""), Ok(page(&["x", "y"])));
        assert_eq!(members(&a).rows.len(), 2);
        a.team_dlg = None;
        a.on_team_ans(seq, "t1".into(), ask(0, ""), Ok(page(&["x"]))); // no window: nothing to do, no panic
    }

    #[test]
    fn removing_a_member_drops_the_row_and_reads_the_first_page_again() {
        let mut a = app();
        members_dlg(&mut a, vec![row("u1", false), row("u2", false)]);
        let seq = a.team_seq;
        a.on_team_ans(seq, "t1".into(), TeamReq::Remove { user: "u1".into() }, Ok(Value::Null));
        let m = members(&a);
        assert_eq!(m.rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["u2"]);
        assert!(m.busy && m.want == (0, String::new()), "the page is asked for again");
        a.on_team_ans(seq, "t1".into(), TeamReq::Remove { user: "u2".into() }, Err("403 no".into()));
        assert!(members(&a).error.contains("Could not remove"));
    }

    #[test]
    fn a_search_asked_while_busy_is_sent_when_the_answer_arrives() {
        let mut a = app();
        members_dlg(&mut a, vec![]);
        let seq = a.team_seq;
        if let Some(TeamDlg { kind: Kind::Members(m), .. }) = a.team_dlg.as_mut() {
            (m.busy, m.queued) = (true, Some((0, "ann".into())));
        }
        a.on_team_ans(seq, "t1".into(), TeamReq::Members { page: 0, term: String::new() }, Ok(page(&["x"])));
        assert_eq!(members(&a).want, (0, "ann".into()));
        assert!(members(&a).busy && members(&a).queued.is_none());
    }

    #[test]
    fn the_member_list_is_capped() {
        let mut a = app();
        members_dlg(&mut a, (0..MEMBERS_MAX - 10).map(|i| row(&format!("r{i}"), false)).collect());
        let seq = a.team_seq;
        if let Some(TeamDlg { kind: Kind::Members(m), .. }) = a.team_dlg.as_mut() {
            m.want = (5, String::new());
        }
        let ids: Vec<String> = (0..50).map(|i| format!("u{i}")).collect();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        a.on_team_ans(seq, "t1".into(), TeamReq::Members { page: 5, term: String::new() }, Ok(page(&refs)));
        assert_eq!(members(&a).rows.len(), MEMBERS_MAX);
    }

    #[test]
    fn role_answers_belong_to_the_sign_in_and_a_failure_hides_the_entries() {
        let mut a = app();
        let role = |me: &str| TeamReq::MyRole { me: me.into() };
        a.on_team_ans(a.team_epoch, "t1".into(), role("m"), Ok(json!({"admin": true})));
        assert_eq!(a.team_admin.get("t1"), Some(&true));
        a.on_team_ans(a.team_epoch + 1, "t1".into(), role("m"), Ok(json!({"admin": false})));
        assert_eq!(a.team_admin.get("t1"), Some(&true), "an answer from another sign-in is ignored");
        a.on_team_ans(a.team_epoch, "gone".into(), role("m"), Ok(json!({"admin": true})));
        assert!(!a.team_admin.contains_key("gone"), "only my teams are remembered");
        a.on_team_ans(a.team_epoch, "t1".into(), role("m"), Err("500".into()));
        assert!(!a.team_admin.contains_key("t1"), "a failed read clears a stale yes");
    }

    #[test]
    fn a_team_created_after_its_window_was_closed_is_told() {
        let mut a = app();
        a.on_team_ans(7, String::new(), TeamReq::Create(json!({})), Ok(json!({"id": "t9", "display_name": "Lab"})));
        assert_eq!(a.status, "Team Lab was created.");
        a.status.clear();
        a.on_team_ans(7, String::new(), TeamReq::Create(json!({})), Ok(json!({"id": "../x"})));
        assert!(a.status.is_empty(), "an unusable id says nothing");
    }

    #[test]
    fn settings_text_from_the_server_is_cleaned_on_load() {
        let mut a = app();
        let s = Settings { tab: Tab::Info, orig: Fields::default(), cur: Fields::default(), loaded: false, busy: false, regen: false, ask_icon: None, error: String::new(), note: String::new() };
        a.open_team_dlg("t1".into(), "One".into(), Kind::Settings(s), None);
        let seq = a.team_seq;
        a.on_team_ans(seq, "t1".into(), TeamReq::Info, Ok(json!({"display_name": "L\u{202e}ab", "description": "d\u{202e}x\n".to_string() + &"y".repeat(100), "allowed_domains": "A.com, evil\u{202e}.com,<b>", "allow_open_invite": true})));
        let Kind::Settings(d) = &a.team_dlg.as_ref().unwrap().kind else { panic!() };
        assert!(!d.cur.name.contains('\u{202e}') && !d.cur.desc.contains('\u{202e}') && d.cur.desc.chars().count() == DESC_MAX);
        assert_eq!(d.cur.domains, "", "a list with a bad entry is not shown (and so not rewritten)");
        assert!(d.cur.open && d.loaded);
    }

    #[test]
    fn a_picked_icon_goes_to_its_team_once_and_a_refusal_is_shown() {
        let mut a = app();
        a.open_team_dlg("t1".into(), "One".into(), Kind::Settings(Settings { loaded: true, ..access_settings() }), None);
        let (seq, busy) = (a.team_seq, |a: &App| matches!(&a.team_dlg.as_ref().unwrap().kind, Kind::Settings(d) if d.busy));
        a.team_icon_picked("t2", "x.png".into());
        assert!(!busy(&a), "picked for another team");
        a.team_icon_picked("t1", "x.png".into());
        assert!(busy(&a));
        a.on_team_ans(seq, "t1".into(), TeamReq::SetIcon("x.png".into()), Err("403 no".into()));
        let Kind::Settings(d) = &a.team_dlg.as_ref().unwrap().kind else { panic!() };
        assert!(!d.busy && d.note.is_empty() && d.error == "Could not change the icon: 403 no");
    }

    #[test]
    fn another_icon_asks_first_and_none_is_taken_while_one_is_on_its_way() {
        let mut a = app();
        a.teams[0].last_team_icon_update = 5;
        let (tx, rx) = std::sync::mpsc::channel();
        a.tx = tx;
        a.open_team_dlg("t1".into(), "One".into(), Kind::Settings(Settings { loaded: true, ..access_settings() }), None);
        let asks = |a: &App| match &a.team_dlg.as_ref().unwrap().kind {
            Kind::Settings(d) => d.ask_icon.is_some(),
            _ => panic!(),
        };
        a.team_icon_picked("t1", "x.png".into());
        assert!(asks(&a) && rx.try_iter().count() == 0, "nothing is sent before the yes");
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0));
        let frame = |a: &mut App, events: Vec<egui::Event>| ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ui| a.team_dlg_ui(ui)).textures_delta.clear();
        for _ in 0..3 {
            crate::icons::SEEN.with(|s| s.borrow_mut().clear()); // the last frame's places: the window finds its size first
            frame(&mut a, vec![]);
        }
        let at = seen("button Replace icon").expect("the question").center();
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        frame(&mut a, vec![egui::Event::PointerMoved(at), press(true)]);
        frame(&mut a, vec![press(false)]);
        let sent = |c: Cmd| matches!(c, Cmd::TeamReq { req: TeamReq::SetIcon(p), .. } if p == std::path::Path::new("x.png"));
        assert_eq!((rx.try_iter().map(sent).collect::<Vec<_>>(), asks(&a)), (vec![true], false));
        a.team_icon_picked("t1", "y.png".into());
        assert!(!asks(&a) && rx.try_iter().count() == 0, "a second pick while the first is on its way");
    }

    #[test]
    fn answers_after_the_window_was_closed_are_told() {
        let mut a = app();
        a.names.extend([("u1".to_string(), "ann".to_string()), ("u2".to_string(), "fay".to_string())]);
        let ids = || TeamReq::AddPeople(vec!["u1".into(), "u2".into()]);
        a.on_team_ans(7, "t1".into(), ids(), Ok(json!([{"user_id": "u1", "error": null}, {"user_id": "u2", "error": {"message": "too many"}}])));
        assert_eq!(a.status, "One: Not added: @fay: too many Added @ann.");
        a.on_team_ans(7, "t1".into(), ids(), Ok(json!([{"user_id": "u1"}, {"user_id": "u2"}])));
        assert_eq!(a.status, "One: Added @ann, @fay.");
        for req in [TeamReq::SetIcon("x.png".into()), TeamReq::RemoveIcon] {
            a.status.clear();
            a.on_team_ans(7, "t1".into(), req, Err("403 no".into()));
            assert_eq!(a.status, "Could not change the icon of One: 403 no");
        }
        let (tx, rx) = std::sync::mpsc::channel();
        a.tx = tx;
        a.on_team_ans(7, "t1".into(), TeamReq::RemoveIcon, Ok(Value::Null));
        assert!(matches!(rx.try_iter().next(), Some(Cmd::TeamsRefresh)), "the rail shows the change");
    }

    // ---- real window geometry ----

    /// Draws `f` three times in a window of `screen` points; returns the dialog's rect.
    fn draw(screen: egui::Vec2, mut f: impl FnMut(&egui::Ui) -> egui::Rect) -> egui::Rect {
        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)), ..Default::default() };
        let mut rect = egui::Rect::NOTHING;
        for _ in 0..3 {
            let mut out = ctx.run_ui(input.clone(), |ui| rect = f(ui));
            out.textures_delta.clear();
        }
        rect
    }

    fn dummy_rows(n: usize) -> Vec<MemberRow> {
        (0..n).map(|i| MemberRow { id: format!("u{i}"), user: format!("user{i}"), full: "A Very Long Full Name Indeed".into(), admin: i % 3 == 0 }).collect()
    }

    #[test]
    fn every_team_window_fits_the_window_it_opens_in() {
        for screen in [egui::vec2(1400.0, 900.0), egui::vec2(520.0, 420.0)] {
            let fits = |r: egui::Rect, what: &str| assert!(r.width() <= screen.x && r.height() <= screen.y && r.min.x >= -0.5 && r.min.y >= -0.5, "{what} fits {screen:?}: {r:?}");
            let mut c = Create { name: "Research Lab".into(), slug: "research-lab".into(), error: "Could not create the team: the name is taken. ".repeat(3), ..Default::default() };
            fits(draw(screen, |ui| create_ui_rect(ui, &mut c)), "create");
            let mut i = Invite { tab: InvTab::Email, text: "a@b.co\n".repeat(8), error: "This server cannot send email (it is not set up for it).".into(), loaded: true, link: "abc".into(), ..Default::default() };
            let email = draw(screen, |ui| invite_ui_rect(ui, &mut i));
            fits(email, "invite");
            let mut a = Invite { add: crate::teamadd::Add::demo(), ..Default::default() };
            assert_eq!(draw(screen, |ui| invite_ui_rect(ui, &mut a)).size(), email.size(), "both tabs of the invite window");
            let mut s = Settings { tab: Tab::Access, orig: Fields::default(), cur: Fields { name: "Lab".into(), desc: "d".into(), open: true, domains: "a.com, b.org".into() }, loaded: true, busy: false, regen: false, ask_icon: None, error: "Could not save: refused".into(), note: String::new() };
            fits(draw(screen, |ui| settings_ui_rect(ui, &mut s)), "settings");
            let mut m = Members { rows: dummy_rows(120), more: true, loaded: true, error: "Could not list members: refused".into(), ..Default::default() };
            let one = draw(screen, |ui| members_ui_rect(ui, &mut m));
            fits(one, "members");
            let mut few = Members { rows: dummy_rows(1), loaded: true, ..Default::default() };
            assert_eq!(draw(screen, |ui| members_ui_rect(ui, &mut few)).size(), one.size(), "a fixed-size window never resizes with its rows");
        }
    }

    /// Draws `f` in `screen` and the theme; returns the visible shapes (not the frame or the rule) that straddle the footer's top edge or
    /// whose text is clipped by it: a body widget drawn over the footer.
    fn over_footer(screen: egui::Vec2, light: bool, mut f: impl FnMut(&egui::Ui) -> egui::Rect) -> Vec<egui::Rect> {
        crate::settings::set_light(light);
        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)), ..Default::default() };
        let (mut dlg, mut shapes) = (egui::Rect::NOTHING, vec![]);
        for _ in 0..3 {
            let mut out = ctx.run_ui(input.clone(), |ui| dlg = f(ui));
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        let top = dlg.bottom() - 56.0 - 1.0; // the footer is 56 high under its rule
        shapes
            .iter()
            .map(|c| c.shape.visual_bounding_rect().intersect(c.clip_rect))
            .filter(|r| r.is_positive() && r.width() < dlg.width() - 2.0 && dlg.contains_rect(*r) && r.min.y < top - 0.5 && r.max.y > top + 0.5)
            .collect()
    }

    #[test]
    fn nothing_in_a_team_window_is_drawn_over_its_footer() {
        for screen in [egui::vec2(1400.0, 900.0), egui::vec2(520.0, 420.0)] {
            for light in [false, true] {
                let at = format!("{screen:?} light={light}");
                let mut c = Create { name: "Research Lab".into(), slug: "research-lab".into(), error: "Could not create the team: the name is taken. ".repeat(3), ..Default::default() };
                assert_eq!(over_footer(screen, light, |ui| create_ui_rect(ui, &mut c)), vec![], "create {at}");
                let mut i = Invite { tab: InvTab::Email, text: "a@b.co\n".repeat(8), error: "This server cannot send email (it is not set up for it).".into(), loaded: true, link: "abc".into(), note: "Copied".into(), ..Default::default() };
                assert_eq!(over_footer(screen, light, |ui| invite_ui_rect(ui, &mut i)), vec![], "invite {at}");
                let mut a = Invite { add: crate::teamadd::Add::demo(), ..Default::default() };
                assert_eq!(over_footer(screen, light, |ui| invite_ui_rect(ui, &mut a)), vec![], "add people {at}");
                for tab in [Tab::Info, Tab::Access] {
                    let mut s = Settings { tab, orig: Fields::default(), cur: Fields { name: "Lab".into(), desc: "d".into(), open: true, domains: "a.com, b.org".into() }, loaded: true, busy: false, regen: false, ask_icon: None, error: "Could not save: refused".into(), note: "The invite link was regenerated.".into() };
                    assert_eq!(over_footer(screen, light, |ui| settings_ui_rect(ui, &mut s)), vec![], "settings {tab:?} {at}");
                }
                let mut m = Members { rows: dummy_rows(120), more: true, loaded: true, error: "Could not list members: refused".into(), ..Default::default() };
                assert_eq!(over_footer(screen, light, |ui| members_ui_rect(ui, &mut m)), vec![], "members {at}");
            }
        }
        crate::settings::set_light(false);
    }

    fn access_settings() -> Settings {
        Settings { tab: Tab::Access, orig: Fields::default(), cur: Fields { name: "Lab".into(), desc: "d".into(), open: true, domains: "a.com, b.org".into() }, loaded: true, busy: false, regen: false, ask_icon: None, error: String::new(), note: "The invite link was regenerated.".into() }
    }

    fn seen(name: &str) -> Option<egui::Rect> {
        crate::icons::SEEN.with(|v| v.borrow().iter().find(|(n, _)| n == name).map(|(_, r)| *r))
    }

    #[test]
    fn the_invite_link_group_is_aligned_with_the_field_column_and_clear_of_the_footer() {
        for light in [false, true] {
            crate::settings::set_light(light);
            for tab in [Tab::Access, Tab::Info] {
                let mut s = Settings { tab, ..access_settings() };
                crate::icons::SEEN.with(|v| v.borrow_mut().clear());
                let dlg = draw(egui::vec2(1400.0, 900.0), |ui| {
                    crate::icons::SEEN.with(|v| v.borrow_mut().clear());
                    settings_ui_rect(ui, &mut s)
                });
                let foot = dlg.bottom() - 57.0;
                if tab == Tab::Access {
                    let button = seen("button Regenerate invite link").unwrap();
                    assert!(button.bottom() + 8.0 <= foot, "button {button:?} needs 8 pt above the footer line at {foot}");
                    let (label, field) = (seen("label Invite link").unwrap(), seen("field Allowed email domains").unwrap());
                    assert!((label.left() - field.left()).abs() <= 0.5 && (button.left() - label.left()).abs() <= 0.5, "left edges: label {label:?}, button {button:?}, field {field:?}");
                    assert!(label.bottom() <= button.top(), "button {button:?} under its label {label:?}");
                }
                let group = seen(if tab == Tab::Access { "group Invite link" } else { "group icon row" }).expect("the last group was drawn");
                assert!(group.bottom() + 8.0 <= foot, "{tab:?}: the group {group:?} needs 8 pt above the footer line at {foot}");
            }
        }
        crate::settings::set_light(false);
    }

    /// Tab into the button of a small window (the body scrolls): it ends up inside the visible body, not under the footer or out of sight.
    #[test]
    fn tab_into_the_regenerate_button_scrolls_it_into_view() {
        let ctx = egui::Context::default();
        let mut s = access_settings();
        let mut dlg = egui::Rect::NOTHING;
        let mut t = 0.0;
        let tab = |pressed| egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        let mut found = None;
        for n in 0..100 {
            t += 0.1;
            let events = if found.is_none() && n >= 3 && n % 4 == 3 { vec![tab(true), tab(false)] } else { vec![] };
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(520.0, 420.0))), time: Some(t), events, ..Default::default() };
            crate::icons::SEEN.with(|v| v.borrow_mut().clear());
            let mut out = ctx.run_ui(input, |ui| dlg = settings_ui_rect(ui, &mut s));
            out.textures_delta.clear();
            if found.is_none() {
                found = seen("focused button Regenerate invite link").map(|_| n);
            }
        }
        assert!(found.is_some(), "Tab never reached the button");
        let b = seen("button Regenerate invite link").unwrap();
        assert!(seen("focused button Regenerate invite link").is_some(), "still focused");
        assert!(b.bottom() <= dlg.bottom() - 57.0 && b.top() >= dlg.top() + 60.0, "the focused button {b:?} is outside the visible body of {dlg:?}");
    }

    fn create_ui_rect(ui: &egui::Ui, d: &mut Create) -> egui::Rect {
        create_ui(ui, d).rect
    }
    fn invite_ui_rect(ui: &egui::Ui, d: &mut Invite) -> egui::Rect {
        invite_ui(ui, d, "Team", "https://x.example", &mut None).1
    }
    fn settings_ui_rect(ui: &egui::Ui, d: &mut Settings) -> egui::Rect {
        settings_ui(ui, d, "Team", true, None).rect
    }
    fn members_ui_rect(ui: &egui::Ui, d: &mut Members) -> egui::Rect {
        members_ui(ui, d, "Team", "me").rect
    }
}
