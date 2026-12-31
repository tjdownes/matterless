// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Teams like the Mattermost desktop client (spec 053): order, per-team unread badges, browse and join, leave, live team events. The pure
//! rules are at the top, with tests; the dialogs are `impl App` blocks (a child of the crate root, so it can reach `App`'s private fields).

use super::*;
use serde_json::{Value, json};

/// Most teams kept from the server, and most rows in the "Join a team" list.
pub const MAX_TEAMS: usize = 200;
/// Teams per page when browsing (the server's own limit is 200; the list is read in pages of this size).
pub const PAGE_SIZE: usize = 50;
/// Longest team name drawn in the header, and the room kept at its right (About and the + menu).
const NAME_SHOWN: usize = 40;
const NAME_RIGHT: f32 = 120.0;
/// Longest preference value or event payload that is looked at.
const MAX_TEXT: usize = 16 * 1024;

/// My teams in display order: the ids of the `teams_order` preference first (in that order), everything else alphabetical after them.
/// Unusable ids, deleted teams and repeats are dropped; at most `MAX_TEAMS` are kept.
pub fn order(mut teams: Vec<Team>, pref: &str) -> Vec<Team> {
    let mut seen = HashSet::new();
    teams.retain(|t| safe_id(&t.id).is_ok() && t.delete_at == 0 && seen.insert(t.id.clone()));
    let mut at: HashMap<&str, usize> = HashMap::new();
    for (n, id) in pref.split(',').map(str::trim).filter(|s| !s.is_empty()).enumerate() {
        at.entry(id).or_insert(n);
    }
    teams.sort_by_cached_key(|t| (at.get(t.id.as_str()).copied().unwrap_or(usize::MAX), t.display_name.to_lowercase(), t.id.clone()));
    teams.truncate(MAX_TEAMS);
    teams
}

/// Move team `id` in front of the team now at `slot` (the list length: to the end). False when nothing moves.
pub fn place(teams: &mut Vec<Team>, id: &str, slot: usize) -> bool {
    let Some(from) = teams.iter().position(|t| t.id == id) else { return false };
    let to = slot.min(teams.len()) - usize::from(from < slot);
    if to == from {
        return false;
    }
    let t = teams.remove(from);
    teams.insert(to, t);
    true
}

/// What a drag on the team rail carries.
pub struct DraggedTeam(pub String);

/// The `teams_order` preference (category `teams_order`, name "") out of the server's answer for that category: comma-separated ids.
/// Read only: the app never writes it.
pub fn order_value(prefs: &Value) -> String {
    prefs
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["category"] == "teams_order" && p["name"].as_str().is_some_and(str::is_empty))
        .find_map(|p| p["value"].as_str())
        .filter(|v| v.len() <= MAX_TEXT)
        .unwrap_or_default()
        .to_string()
}

/// (unread messages, mentions) per team from `GET /users/me/teams/unread`; only teams with something unread, ids that are safe, at most
/// `MAX_TEAMS`, counts never negative. With collapsed reply threads (`crt`) the unread threads and their mentions are counted in; without
/// them a reply counts as a message of its channel.
pub fn parse_unread(v: &Value, crt: bool) -> HashMap<String, (i64, i64)> {
    let mut out = HashMap::new();
    for e in v.as_array().into_iter().flatten().take(MAX_TEAMS * 2) {
        let Some(id) = e["team_id"].as_str().filter(|id| safe_id(id).is_ok()) else { continue };
        // the `_root` numbers leave replies out
        let count = |root: &str, all: &str| e[root].as_i64().filter(|_| crt).or_else(|| e[all].as_i64()).unwrap_or(0).max(0);
        let (mut m, mut n) = (count("msg_count_root", "msg_count"), count("mention_count_root", "mention_count"));
        if crt {
            let threads = |k: &str| e[k].as_i64().unwrap_or(0).max(0);
            (m, n) = (m.saturating_add(threads("thread_count")), n.saturating_add(threads("thread_mention_count")));
        }
        if (m > 0 || n > 0) && out.len() < MAX_TEAMS {
            out.insert(id.to_string(), (m, n));
        }
    }
    out
}

/// What the counts of a team need of a new message.
#[derive(Clone, Debug, PartialEq)]
pub struct TeamPost {
    /// "" when the event does not say.
    team: String,
    channel: String,
    user: String,
    /// A reply: with collapsed reply threads the server counts it by its thread.
    reply: bool,
    /// The event's own data (who is named).
    data: Value,
}

/// From a `posted` event: `data.team_id` (the envelope's `broadcast.team_id` is always empty) and, for a channel message the server counts,
/// the rest. `None` for a direct or group message (in no team) and for what the server leaves out of its counts: join and leave notices and
/// silent posts of integrations.
pub fn team_post(p: &api::Post, kind: &str, data: Value) -> Option<TeamPost> {
    let team = data["team_id"].as_str().filter(|t| safe_id(t).is_ok()).unwrap_or("").to_string();
    (!matches!(kind, "D" | "G") && !p.is_join_leave() && !p.props.silent).then(|| TeamPost { team, channel: p.channel_id.clone(), user: p.user_id.clone(), reply: !p.root_id.is_empty(), data: json!({"mentions": data["mentions"]}) })
}

/// How long after a join the new team is opened when the list that holds it arrives.
pub const OPEN_AFTER_SECS: f64 = 10.0;
/// The status line when no team is left.
const NO_TEAMS: &str = "You are not in any team. Use + beside the teams to join one.";

/// The team to open after a join: its id, if the deadline has not passed.
pub fn pending(after: Option<(String, f64)>, now: f64) -> Option<String> {
    after.filter(|(_, deadline)| now <= *deadline).map(|(id, _)| id)
}

/// Ctrl/Cmd+N (1 to 9): the position to switch to, if there is such a team and it is not the open one.
pub fn shortcut_target(n: usize, len: usize, open: usize) -> Option<usize> {
    (n < len && n != open).then_some(n)
}

/// The icons to fetch: `(team id, stamp)` for each team that has an icon (`last_team_icon_update` > 0) which `have` does not hold at that
/// stamp (`have`: the stamp an icon was asked for). Teams without an icon are never asked (the server answers 404 for them).
pub fn icons_to_ask(teams: &[Team], have: impl Fn(&str) -> Option<i64>) -> Vec<(String, i64)> {
    teams.iter().filter(|t| t.last_team_icon_update > 0 && have(&t.id) != Some(t.last_team_icon_update)).map(|t| (t.id.clone(), t.last_team_icon_update)).collect()
}

/// What a team icon shows besides its initials.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Badge {
    None,
    /// Unread messages, nobody mentioned me.
    Dot,
    Mentions(i64),
}

pub fn badge(counts: Option<&(i64, i64)>) -> Badge {
    match counts {
        Some(&(_, n)) if n > 0 => Badge::Mentions(n),
        Some(&(m, _)) if m > 0 => Badge::Dot,
        _ => Badge::None,
    }
}

/// The number on a mention badge: `99+` past 99.
pub fn badge_text(n: i64) -> String {
    if n > 99 { "99+".into() } else { n.to_string() }
}

/// The hover text of a team icon.
pub fn tip(name: &str, b: Badge) -> String {
    match b {
        Badge::None => name.to_string(),
        Badge::Dot => format!("{name} (unread messages)"),
        Badge::Mentions(1) => format!("{name} (1 mention)"),
        Badge::Mentions(n) => format!("{name} ({} mentions)", badge_text(n)),
    }
}

/// One open team in the "Join a team" list, text already cleaned.
#[derive(Clone, Debug, PartialEq)]
pub struct JoinRow {
    pub id: String,
    pub title: String,
    pub about: String,
}

/// `GET /teams` path for a page (from 0).
pub fn list_path(page: u32) -> String {
    format!("/teams?page={page}&per_page={PAGE_SIZE}")
}

/// The teams anyone may join, from the pages the server sent: open-invite and not deleted, a safe id, each once, sorted by name, at most `MAX_TEAMS`.
pub fn join_rows(pages: &[Value]) -> Vec<JoinRow> {
    let mut seen = HashSet::new();
    let mut rows: Vec<JoinRow> = pages
        .iter()
        .flat_map(|p| p.as_array().into_iter().flatten().take(PAGE_SIZE * 4))
        .filter(|t| t["allow_open_invite"] == true && t["delete_at"].as_i64().unwrap_or(0) == 0)
        .filter_map(|t| {
            let id = t["id"].as_str().filter(|id| safe_id(id).is_ok())?;
            let name = t["display_name"].as_str().filter(|n| !n.trim().is_empty()).or_else(|| t["name"].as_str())?;
            seen.insert(id.to_string()).then(|| JoinRow { id: id.to_string(), title: clean_to(name, 64), about: crate::text::one_line(t["description"].as_str().unwrap_or(""), 120) })
        })
        .collect();
    rows.sort_by_key(|r| (r.title.to_lowercase(), r.id.clone()));
    rows.truncate(MAX_TEAMS);
    rows
}

/// The body of `POST /teams/{id}/members`.
pub fn join_body(team: &str, user: &str) -> Result<Value, String> {
    Ok(json!({"team_id": safe_id(team).map_err(|e| e.to_string())?, "user_id": safe_id(user).map_err(|e| e.to_string())?}))
}

/// `DELETE /teams/{id}/members/{user}`.
pub fn member_path(team: &str, user: &str) -> Result<String, String> {
    Ok(format!("/teams/{}/members/{}", safe_id(team).map_err(|e| e.to_string())?, safe_id(user).map_err(|e| e.to_string())?))
}

/// What to tell the user when joining failed: a refusal means the team needs an invitation.
pub fn join_error(e: &str) -> String {
    let l = e.to_lowercase();
    if crate::api::status(e) == Some(403) || l.contains("permission") || l.contains("invite") || l.contains("invitation") {
        "This team needs an invitation. Ask a team admin to add you or to send you an invite link.".into()
    } else {
        clean_to(&format!("Could not join the team: {e}"), 240)
    }
}

/// Longest invite text read (an emailed link with a long team name is several hundred characters).
pub const INVITE_MAX: usize = 1000;

/// What an invite link or code holds: the team's invite id, or the token of an emailed invitation.
#[derive(Clone, Debug, PartialEq)]
pub enum InviteCode {
    Id(String),
    Token(String),
}

/// Reads what was typed or pasted: a bare code, or `{server}/signup_user_complete/?id=..` (a team's link) or `?..&t=..` (an emailed one).
/// A link must be for the connected server (scheme, host, port, no login, the server's own path); anything else is `None`, so no other
/// address is ever read, let alone opened. In a link `id` is an invite id and `t` a token; a bare code is a token when it has 64
/// characters, else an invite id.
pub fn parse_invite(server: &str, text: &str) -> Option<InviteCode> {
    let text = text.trim();
    let code = |c: &str| (c.len() <= 64 && !c.is_empty() && c.bytes().all(|b| b.is_ascii_alphanumeric())).then(|| c.to_string());
    if !text.contains(['/', ':', '?']) {
        return code(text).map(|c| if c.len() == 64 { InviteCode::Token(c) } else { InviteCode::Id(c) });
    }
    // an emailed link carries the team name as escaped JSON before the token: long, but never cut (a cut token would be a wrong code)
    if text.len() > INVITE_MAX {
        return None;
    }
    let (s, u) = (url::Url::parse(server).ok()?, url::Url::parse(text).ok()?);
    let ok = matches!(s.scheme(), "http" | "https")
        && u.scheme() == s.scheme()
        && u.host().is_some()
        && u.host() == s.host()
        && u.port_or_known_default() == s.port_or_known_default()
        && u.username().is_empty()
        && u.password().is_none()
        && u.path().trim_end_matches('/') == format!("{}/signup_user_complete", s.path().trim_end_matches('/'));
    let find = |k: &str| u.query_pairs().find(|(n, _)| n == k).and_then(|(_, v)| code(&v));
    ok.then(|| find("id").map(InviteCode::Id).or_else(|| find("t").map(InviteCode::Token))).flatten()
}

/// The path (with its one query parameter) that joins a team by invite.
pub fn invite_path(c: &InviteCode) -> String {
    match c {
        InviteCode::Id(i) => format!("/teams/members/invite?invite_id={i}"),
        InviteCode::Token(t) => format!("/teams/members/invite?token={t}"),
    }
}

/// What to tell when an invite did not work.
pub fn invite_join_error(e: &str) -> String {
    // the server answers 400 for several reasons (bad or expired link, email domain, wrong invitation, member limit): only its own words tell them apart
    let l = e.to_lowercase();
    match crate::api::status(e) {
        Some(404) => "That invite link or code is not valid. Ask for a new one.".into(),
        Some(400) if l.contains("invalid") || l.contains("expired") => "That invite link or code is not valid, or it has expired. Ask for a new one.".into(),
        Some(403) => "The server does not let you join this team with that link (for example the team is managed by a group, guests cannot use team links, or an access policy denies you).".into(),
        _ => clean_to(&format!("Could not join the team: {e}"), 240),
    }
}

/// A live team event (the ones the server sends to me or to a team I am in).
#[derive(Clone, Debug, PartialEq)]
pub enum TeamEvent {
    Added { team: String, user: String },
    Left { team: String, user: String },
    Deleted(String),
    Restored(String),
    Updated(Team),
}

/// `added_to_team`, `leave_team`, `update_team`, `delete_team`, `restore_team`; anything unreadable or with an unsafe id is `None`.
pub fn event(v: &Value) -> Option<TeamEvent> {
    let name = v["event"].as_str()?;
    let d = &v["data"];
    let ids = |d: &Value| Some((safe_id(d["team_id"].as_str()?).ok()?.to_string(), safe_id(d["user_id"].as_str()?).ok()?.to_string()));
    let team = |d: &Value| -> Option<Team> {
        let s = d["team"].as_str().filter(|s| s.len() <= MAX_TEXT)?;
        serde_json::from_str::<Team>(s).ok().filter(|t| safe_id(&t.id).is_ok())
    };
    Some(match name {
        "added_to_team" => ids(d).map(|(team, user)| TeamEvent::Added { team, user })?,
        "leave_team" => ids(d).map(|(team, user)| TeamEvent::Left { team, user })?,
        "update_team" => TeamEvent::Updated(team(d)?),
        "delete_team" => TeamEvent::Deleted(team(d)?.id),
        "restore_team" => TeamEvent::Restored(team(d)?.id),
        _ => return None,
    })
}

/// What an event asks of the app.
#[derive(Debug, PartialEq)]
pub enum Effect {
    /// Nothing to do (not about me, or already known).
    None,
    /// The list changed (a team left, was deleted or renamed): show it.
    Changed,
    /// A team may have appeared: read the list again.
    Refresh,
}

/// Apply an event to my list of teams (`me` is my user id).
pub fn apply(teams: &mut Vec<Team>, ev: &TeamEvent, me: &str) -> Effect {
    let has = |teams: &[Team], id: &str| teams.iter().any(|t| t.id == id);
    match ev {
        TeamEvent::Added { team, user } if user == me && !has(teams, team) => Effect::Refresh,
        TeamEvent::Restored(team) if !has(teams, team) => Effect::Refresh,
        TeamEvent::Left { team, user } if user == me && has(teams, team) => {
            teams.retain(|t| t.id != *team);
            Effect::Changed
        }
        TeamEvent::Deleted(team) if has(teams, team) => {
            teams.retain(|t| t.id != *team);
            Effect::Changed
        }
        TeamEvent::Updated(new) => match teams.iter_mut().find(|t| t.id == new.id) {
            Some(t) => {
                (t.display_name, t.name, t.last_team_icon_update) = (new.display_name.clone(), new.name.clone(), new.last_team_icon_update);
                Effect::Changed
            }
            None => Effect::None,
        },
        _ => Effect::None,
    }
}

/// Where the open team stands in a new list.
#[derive(Debug, PartialEq)]
pub enum Located {
    /// Still there, at this position.
    Same(usize),
    /// Not open, or gone: open another one.
    Switch,
    /// No teams at all.
    Empty,
}

pub fn locate(open: Option<&str>, teams: &[Team]) -> Located {
    match open.and_then(|id| teams.iter().position(|t| t.id == id)) {
        Some(i) => Located::Same(i),
        None if teams.is_empty() => Located::Empty,
        None => Located::Switch,
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TeamAct {
    Join,
    /// Joined with an invite link or code: the team is the one the server names.
    JoinInvite,
    Leave,
}

/// An entry of the team menu (the team name, the rail's right-click menu and its +).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MenuAct {
    Invite,
    Settings,
    Members,
    Create,
    Join,
    Leave,
}

/// The team menu's entries. `admin`: I manage the team (Settings and Manage members are hidden otherwise; the server still decides);
/// `full`: the header menu, with Invite, Manage members and Create/Join (the rail's right-click menu has Settings and Leave only).
pub fn team_menu(ui: &mut egui::Ui, admin: bool, full: bool) -> Option<MenuAct> {
    let mut entries = vec![];
    if full {
        entries.push(("Invite people", MenuAct::Invite, true));
    }
    entries.push(("Team settings", MenuAct::Settings, admin));
    if full {
        entries.push(("Manage members", MenuAct::Members, admin));
        entries.push(("", MenuAct::Create, true)); // a separator
        entries.push(("Create a team", MenuAct::Create, true));
        entries.push(("Join another team", MenuAct::Join, true));
        entries.push(("", MenuAct::Leave, true));
    }
    entries.push(("Leave team", MenuAct::Leave, true));
    let mut picked = None;
    crate::kit::menu(ui);
    for (label, act, show) in entries {
        if label.is_empty() {
            crate::kit::menu_separator(ui);
            continue;
        }
        let pick = match act {
            _ if !show => false,
            MenuAct::Leave => crate::kit::menu_danger(ui, label),
            _ => crate::kit::menu_item(ui, label),
        };
        if pick {
            picked = Some(act);
        }
    }
    picked
}

/// The "+" menu at the foot of the rail.
pub fn plus_menu(ui: &mut egui::Ui) -> Option<MenuAct> {
    let mut picked = None;
    crate::kit::menu(ui);
    for (label, act) in [("Create a team", MenuAct::Create), ("Join another team", MenuAct::Join)] {
        if crate::kit::menu_item(ui, label) {
            picked = Some(act);
        }
    }
    picked
}

/// The "Join a team" window.
#[derive(Default)]
pub struct TeamsDlg {
    busy: bool,
    error: String,
    list: Option<Result<Vec<JoinRow>, String>>,
    /// The invite link or code being typed.
    code: String,
}

/// The leave-team confirmation.
pub struct TeamConfirm {
    id: String,
    /// Cleaned display name.
    name: String,
    busy: bool,
    error: String,
}

/// The windows of teams, and what is known of the teams that are not open.
#[derive(Default)]
pub struct State {
    /// The "Join a team" window (spec 053), and the leave confirmation.
    pub browse: Option<TeamsDlg>,
    pub confirm: Option<TeamConfirm>,
    /// The open team window (Create, Invite, Settings, Manage members), its counter, and which teams I manage (by id).
    pub dlg: Option<teamdlg::TeamDlg>,
    pub seq: u64,
    pub admin: HashMap<String, bool>,
    /// The other teams' (unread, mentions), and when they were asked for.
    pub unread: HashMap<String, (i64, i64)>,
    pub unread_asked: f64,
    /// Read the counts again within 5 seconds (else 60): something happened that this app cannot count itself.
    pub unread_soon: bool,
    /// A message was counted here while (or since) the counts were asked for: that answer may lack it.
    pub unread_moved: bool,
    /// Channels read (maybe on another device) since the last member list was asked for: when, and up to which post (at most `FLAGS_MAX`).
    pub read_there: HashMap<String, (std::time::Instant, i64)>,
    /// The muted channels of the other teams, once read; `None`: asked for.
    pub muted: HashMap<String, Option<HashSet<String>>>,
    /// The team order the server is known to have (None: not read, so a move must not overwrite it), and how many saves are in flight.
    pub order: Option<String>,
    pub order_pending: u32,
    /// The team to open once the list that holds it arrives (after a join), and since when.
    pub open_after: Option<(String, f64)>,
}

impl App {
    /// Ctrl/Cmd+1..9: the index of the Nth team, when that key was pressed.
    pub fn team_shortcut(&self, ui: &egui::Ui) -> Option<usize> {
        use egui::Key::*;
        let keys = [Num1, Num2, Num3, Num4, Num5, Num6, Num7, Num8, Num9];
        let n = ui.input_mut(|i| keys.iter().position(|k| i.consume_key(egui::Modifiers::COMMAND, *k)))?;
        shortcut_target(n, self.teams.len(), self.team)
    }

    /// A message in another team: counted here as the server does (`State::unread_soon` where that is not possible). A muted channel only counts
    /// its mentions. shortcut: a message the server had already counted in an answer that arrived just before its event is counted twice until
    /// the next read (60 s at most); the answer would have to say up to which post it counts.
    pub fn on_team_post(&mut self, p: TeamPost) {
        if self.teams.len() < 2 || p.user == self.my_id() || self.team_id() == Some(p.team.as_str()) {
            return;
        }
        if (p.reply && self.caps.crt) || !self.teams.iter().any(|t| t.id == p.team) {
            self.team_state.unread_soon = true;
            return;
        }
        let Some(Some(muted)) = self.team_state.muted.get(&p.team) else {
            self.team_state.unread_soon = true;
            if !self.team_state.muted.contains_key(&p.team) {
                self.team_state.muted.insert(p.team.clone(), None);
                self.cmd(Cmd::TeamMuted(p.team));
            }
            return;
        };
        let add = (i64::from(!muted.contains(&p.channel)), i64::from(crate::servers_live::lists_me(&p.data, "mentions", self.my_id())));
        if add != (0, 0) {
            let e = self.team_state.unread.entry(p.team).or_default();
            *e = (e.0.saturating_add(add.0), e.1.saturating_add(add.1));
            self.team_state.unread_moved = true;
        }
    }

    pub fn on_team_muted(&mut self, team: String, muted: HashSet<String>) {
        if let Some(e) = self.team_state.muted.get_mut(&team) {
            *e = Some(muted);
        }
    }

    /// The server's counts replace mine. A message counted here after the question may be missing in them, so they are read once more.
    pub fn on_team_unread(&mut self, counts: HashMap<String, (i64, i64)>) {
        self.team_state.unread = counts;
        self.team_state.unread_soon |= self.team_state.unread_moved;
    }

    /// Ask for the other teams' unread counts at sign-in, every 60 seconds (what I read on another device shows then), and soon after a
    /// message `on_team_post` could not count.
    pub fn teams_tick(&mut self) {
        if !self.logged_in || self.teams.len() < 2 {
            return;
        }
        if self.team_state.open_after.as_ref().is_some_and(|(_, d)| self.now > *d) {
            self.team_state.open_after = None; // the list never came: a later refresh must not move me
        }
        let wait = if self.team_state.unread_soon { 5.0 } else { 60.0 };
        if self.now - self.team_state.unread_asked > wait {
            (self.team_state.unread_asked, self.team_state.unread_soon, self.team_state.unread_moved) = (self.now, false, false);
            self.cmd(Cmd::TeamUnread);
        }
    }

    /// A new list of my teams (read again, or after a live event): keep the open team if it is still there, else open another and say so.
    pub fn set_teams(&mut self, list: Vec<Team>) {
        let open = self.team_id().map(String::from);
        let was = self.teams.get(self.team).map(|t| t.display_name.clone());
        self.team_state.unread.retain(|id, _| list.iter().any(|t| t.id == *id));
        match locate(open.as_deref(), &list) {
            Located::Same(i) => {
                self.teams = list;
                self.team = i;
            }
            Located::Switch => {
                self.teams = list;
                let i = pick_team(&self.last.team, &self.teams);
                self.select_team(i);
                if let Some(was) = was {
                    self.status = format!("You are no longer in {was}: opened {}.", clean_to(&self.teams[i].display_name, 64));
                }
            }
            Located::Empty => {
                self.drop_team_view();
                self.teams = list;
                self.team = 0;
                self.threads_switch();
                self.status = NO_TEAMS.into();
            }
        }
        self.keep_team_copies();
        self.team_dlg_check();
        if self.status == NO_TEAMS && !self.teams.is_empty() {
            self.status.clear();
        }
    }

    /// The server's fresh list of my teams.
    pub fn on_teams_now(&mut self, list: Vec<Team>, note: Option<String>) {
        self.set_teams(list);
        if let Some(note) = note {
            self.status = clean_to(&note, 240); // a failed order read is told, not hidden
        }
        if let Some(id) = pending(self.team_state.open_after.take(), self.now)
            && let Some(i) = self.teams.iter().position(|t| t.id == id)
            && i != self.team
        {
            self.select_team(i);
        }
        self.team_state.unread_soon = true;
    }

    /// Move a team on the rail, show it at once and save the order for my other devices. The open team stays open.
    pub fn move_team(&mut self, id: &str, slot: usize) {
        let me = self.my_id().to_string();
        let open = self.team_id().map(String::from);
        if me.is_empty() {
            return;
        }
        if self.team_state.order.is_none() {
            self.status = "Your saved team order could not be read, so it is not changed. Reading it again; then try once more.".into();
            self.cmd(Cmd::TeamsRefresh);
            return;
        }
        if !place(&mut self.teams, id, slot) {
            return;
        }
        self.team = self.teams.iter().position(|t| Some(&t.id) == open.as_ref()).unwrap_or(0);
        let order = self.teams.iter().map(|t| t.id.as_str()).collect::<Vec<_>>().join(",");
        self.team_state.order_pending += 1;
        self.cmd(Cmd::TeamsOrder { me, order });
    }

    /// A save of the order ended. Once none is left in flight the rail shows what the server has (after a failure: the old order).
    pub fn on_team_order_saved(&mut self, order: String, error: Option<String>) {
        self.team_state.order_pending = self.team_state.order_pending.saturating_sub(1);
        match error {
            Some(e) => self.status = clean_to(&format!("Could not save the team order: {e}"), 240),
            None => self.team_state.order = Some(order),
        }
        self.show_team_order();
    }

    /// The `teams_order` preference changed (another device, or the echo of my own save).
    pub fn team_order_changed(&mut self, order: String) {
        self.team_state.order = Some(order);
        self.show_team_order();
    }

    fn show_team_order(&mut self) {
        let Some(saved) = self.team_state.order.as_deref().filter(|_| self.team_state.order_pending == 0) else { return };
        let list = order(self.teams.clone(), saved);
        self.set_teams(list);
    }

    /// Reading my teams again failed (after a join or leave, a resync or an event).
    pub fn on_teams_failed(&mut self, e: String) {
        self.team_state.open_after = None;
        self.status = clean_to(&format!("Could not read your teams again: {e}. Reconnect or switch team to retry."), 240);
    }

    pub fn on_team_event(&mut self, ev: TeamEvent) {
        let mut list = self.teams.clone();
        match apply(&mut list, &ev, self.my_id()) {
            Effect::None => {}
            Effect::Changed => self.set_teams(list),
            Effect::Refresh => self.cmd(Cmd::TeamsRefresh),
        }
    }

    pub fn on_team_browse(&mut self, result: Result<Vec<JoinRow>, String>) {
        if let Some(d) = self.team_state.browse.as_mut() {
            d.list = Some(result.map_err(|e| clean_to(&e, 200)));
        }
    }

    /// A join or leave finished.
    pub fn on_team_done(&mut self, act: TeamAct, team: String, result: Result<(), String>) {
        match (act, result) {
            (TeamAct::Join | TeamAct::JoinInvite, Ok(())) => {
                self.team_state.browse = None;
                self.team_state.open_after = Some((team, self.now + OPEN_AFTER_SECS));
                self.cmd(Cmd::TeamsRefresh);
            }
            (TeamAct::Join, Err(e)) => {
                if let Some(d) = self.team_state.browse.as_mut() {
                    (d.busy, d.error) = (false, join_error(&e));
                }
            }
            (TeamAct::JoinInvite, Err(e)) => {
                if let Some(d) = self.team_state.browse.as_mut() {
                    (d.busy, d.error) = (false, invite_join_error(&e));
                }
            }
            (TeamAct::Leave, Ok(())) => {
                self.team_state.confirm = None;
                self.cmd(Cmd::TeamsRefresh);
            }
            (TeamAct::Leave, Err(e)) => {
                if let Some(c) = self.team_state.confirm.as_mut().filter(|c| c.id == team) {
                    (c.busy, c.error) = (false, clean_to(&format!("Could not leave the team: {e}"), 240));
                }
            }
        }
    }

    /// The team name in the sidebar header: a button that opens the team menu.
    pub fn team_name_menu(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let name = clean_to(self.teams.get(self.team).map_or("", |t| t.display_name.as_str()), NAME_SHOWN);
        let area = egui::Rect::from_min_max(rect.left_top() + vec2(8.0, 8.0), egui::pos2(rect.right() - NAME_RIGHT, rect.bottom() - 8.0));
        let resp = ui.interact(area, egui::Id::NULL.with("team_name"), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{name}, team menu")));
        let g = ui.painter().layout_no_wrap(name, FontId::proportional(15.0), pal().text);
        let (w, left) = (g.size().x.min(area.width() - 28.0), area.left() + 8.0);
        #[cfg(test)]
        crate::icons::SEEN.with(|s| s.borrow_mut().push(("team name".into(), egui::Rect::from_min_size(egui::pos2(left, area.center().y - g.size().y / 2.0), vec2(w, g.size().y)))));
        let clip = ui.painter().with_clip_rect(egui::Rect::from_min_max(area.min, egui::pos2(left + w, area.max.y)));
        if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(area.intersect(egui::Rect::from_min_max(area.min, egui::pos2(left + w + 28.0, area.max.y))), 6, pal().strong.gamma_multiply(0.06));
        }
        clip.galley(egui::pos2(left, area.center().y - g.size().y / 2.0), g, pal().text);
        let c = egui::pos2(left + w + 12.0, area.center().y);
        let line = Stroke::new(1.5, pal().muted);
        ui.painter().line_segment([c + vec2(-4.0, -2.0), c + vec2(0.0, 2.0)], line);
        ui.painter().line_segment([c + vec2(0.0, 2.0), c + vec2(4.0, -2.0)], line);
        let resp = resp.on_hover_text("Team menu");
        if resp.clicked() {
            self.team_role_ask(self.team);
        }
        let admin = self.teams.get(self.team).is_some_and(|t| self.team_state.admin.get(&t.id) == Some(&true));
        let mut act = None;
        if !self.menus_blocked() {
            egui::Popup::menu(&resp).id(egui::Id::NULL.with("team_menu")).show(|ui| act = team_menu(ui, admin, true));
        }
        if self.demo_opens("teammenu") {
            egui::Popup::open_id(ui.ctx(), egui::Id::NULL.with("team_menu")); // (a screenshot scene)
        }
        if let Some(a) = act {
            self.team_act(self.team, a);
        }
    }

    pub fn open_join_team(&mut self) {
        self.team_state.browse = Some(TeamsDlg::default());
        self.cmd(Cmd::BrowseTeams);
    }

    pub fn ask_leave_team(&mut self, i: usize) {
        if let Some(t) = self.teams.get(i) {
            self.team_state.confirm = Some(TeamConfirm { id: t.id.clone(), name: clean_to(&t.display_name, 64), busy: false, error: String::new() });
        }
    }

    /// "Join a team": the open teams I am not in.
    pub fn teams_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut d) = self.team_state.browse.take() else { return };
        let me = self.my_id().to_string();
        let mut join: Option<String> = None;
        let mut invite = None;
        let resp = crate::dialog::Dialog::new("join_team", "Join a team").subtitle("Open teams are listed. For any other team, paste its invite link or code.").size(crate::dialog::Size::Medium).show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| {
                match &d.list {
                    None => drop(ui.label(crate::kit::muted("Loading…"))),
                    Some(Err(e)) => crate::kit::banner(ui, crate::kit::Tone::Error, &format!("Could not list teams: {e}")),
                    Some(Ok(rows)) => {
                        let rows: Vec<&JoinRow> = rows.iter().filter(|r| !self.teams.iter().any(|t| t.id == r.id)).collect();
                        if rows.is_empty() {
                            crate::kit::empty_state(ui, crate::icons::Icon::People, "No other team you can join");
                        }
                        for r in rows {
                            crate::kit::list_row(ui, &r.title, 44.0, false, false, |ui, row| {
                                row.actions(ui, |ui| {
                                    if crate::kit::primary(ui, "Join", !d.busy) {
                                        join = Some(r.id.clone());
                                    }
                                });
                                row.text(ui, |ui| {
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 0.0;
                                        ui.add(egui::Label::new(RichText::new(&r.title).strong().color(pal().text)).truncate());
                                        if !r.about.is_empty() {
                                            ui.add(egui::Label::new(crate::kit::caption(&r.about)).truncate());
                                        }
                                    });
                                });
                            });
                        }
                    }
                }
                let r = crate::kit::Field::new("Invite link or code", &mut d.code).max(INVITE_MAX).hint("Paste an invite link or code").enabled(!d.busy).show(ui);
                let parsed = parse_invite(&self.server, &d.code);
                if !d.code.trim().is_empty() && parsed.is_none() {
                    crate::kit::banner(ui, crate::kit::Tone::Warn, "That is not an invite link for this server, or not a valid code.");
                }
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (crate::kit::secondary(ui, "Join with invite", !d.busy && parsed.is_some()) || enter) && !d.busy {
                    invite = parsed;
                }
                if !d.error.is_empty() {
                    crate::kit::banner(ui, crate::kit::Tone::Error, &d.error);
                }
            });
        });
        if let Some(code) = invite {
            (d.busy, d.error) = (true, String::new());
            self.cmd(Cmd::JoinInvite { code });
        }
        if let Some(team) = join {
            (d.busy, d.error) = (true, String::new());
            self.cmd(Cmd::JoinTeam { team, user: me });
        }
        if !resp.close {
            self.team_state.browse = Some(d);
        }
    }

    /// Confirm leaving a team.
    pub fn team_confirm_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut c) = self.team_state.confirm.take() else { return };
        let answer = kit::confirm(ui, dialog::Dialog::new("confirm_team", &format!("Leave the team {}?", c.name)).target(crate::tether::key("team", &c.id)), "Leave team", true, |ui| {
            ui.label(kit::muted("You lose access to all of its channels and their messages, and leave every channel in it. Your messages stay. You can come back only if the team is open or someone invites you."));
            if !c.error.is_empty() {
                kit::banner(ui, kit::Tone::Error, &c.error);
            }
            !c.busy
        });
        if answer == Some(true) {
            (c.busy, c.error) = (true, String::new());
            let user = self.my_id().to_string();
            self.cmd(Cmd::LeaveTeam { team: c.id.clone(), user });
        }
        if answer != Some(false) {
            self.team_state.confirm = Some(c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn team(id: &str, name: &str) -> Team {
        Team { id: id.into(), display_name: name.into(), name: name.to_lowercase(), delete_at: 0, last_team_icon_update: 0 }
    }

    #[test]
    fn a_message_in_another_team_is_counted_as_the_server_does() {
        let mut a = App::new(egui::Context::default(), Default::default(), None);
        a.me = Some(Me { id: "me".into(), ..Default::default() });
        a.teams = vec![team("t1", "One"), team("t2", "Two")];
        let post = |channel: &str, user: &str, root: &str, kind: &str| -> api::Post { serde_json::from_value(json!({"id": "p", "channel_id": channel, "user_id": user, "root_id": root, "type": kind, "message": "x", "create_at": 1})).unwrap() };
        let data = |team: &str, named: bool| if named { json!({"team_id": team, "mentions": "[\"me\"]"}) } else { json!({"team_id": team}) };
        let event = |channel: &str, user: &str, root: &str, team: &str, named: bool| team_post(&post(channel, user, root, ""), "O", data(team, named)).unwrap();
        assert_eq!(team_post(&post("c", "u", "", ""), "D", data("", true)), None, "in no team");
        assert_eq!(team_post(&post("c", "u", "", "system_join_channel"), "O", data("t2", false)), None);
        for (props, counted) in [(json!({"silent_notification": true}), false), (json!({"silent_notification": true, "force_notification": "x"}), true), (json!({"silent_notification": "true"}), true)] {
            let p = api::Post { props: crate::priority::PostProps::from_json(&props), ..post("c", "u", "", "") };
            assert_eq!(team_post(&p, "O", data("t2", false)).is_some(), counted, "{props}");
        }

        a.on_team_post(event("c", "u", "", "t2", false));
        assert!(a.team_state.unread_soon && a.team_state.unread.is_empty() && a.team_state.muted.get("t2") == Some(&None), "the muted channels are asked for first");
        a.on_team_muted("t2".into(), HashSet::from(["quiet".to_string()]));
        a.team_state.unread_soon = false;
        a.on_team_post(event("c", "u", "", "t2", false));
        a.on_team_post(event("c", "u", "", "t2", true));
        a.on_team_post(event("quiet", "u", "", "t2", false));
        a.on_team_post(event("quiet", "u", "", "t2", true));
        a.on_team_post(event("c", "me", "", "t2", false));
        a.on_team_post(event("c", "u", "", "t1", true)); // the open team shows no count
        assert_eq!((a.team_state.unread.clone(), a.team_state.unread_soon), (HashMap::from([("t2".into(), (2, 2))]), false), "no request needed");

        // replies with collapsed threads, and an event that names no team of mine, are read from the server
        a.on_team_post(event("c", "u", "root", "t2", false));
        assert_eq!((a.team_state.unread["t2"], a.team_state.unread_soon), ((3, 2), false), "without collapsed threads a reply is a message");
        a.caps.crt = true;
        a.on_team_post(event("c", "u", "root", "t2", false));
        assert!(std::mem::take(&mut a.team_state.unread_soon) && a.team_state.unread["t2"] == (3, 2));
        for unknown in ["", "../x", "t9"] {
            a.on_team_post(event("c", "u", "", unknown, false));
            assert!(std::mem::take(&mut a.team_state.unread_soon), "{unknown:?}");
        }
        assert_eq!(a.team_state.unread.len(), 1);

        // a channel was muted or unmuted: the list is read again before anything is counted
        a.on_member_props("c", "me", Default::default());
        assert!(a.team_state.muted.is_empty());
        a.on_team_muted("t2".into(), HashSet::new());
        assert!(a.team_state.muted.is_empty(), "an answer from before the change is not used");
        a.on_team_post(event("c", "u", "", "t2", false));
        assert!(a.team_state.unread_soon && a.team_state.unread["t2"] == (3, 2));
    }

    #[test]
    fn a_count_that_may_lack_a_new_message_is_read_once_more() {
        let mut a = App::new(egui::Context::default(), Default::default(), None);
        (a.logged_in, a.teams, a.now) = (true, vec![team("t1", "One"), team("t2", "Two")], 100.0);
        a.team_state.muted.insert("t2".into(), Some(HashSet::new()));
        a.teams_tick();
        assert!(!a.team_state.unread_moved);
        a.on_team_unread(HashMap::from([("t2".into(), (4, 1))]));
        assert!(!a.team_state.unread_soon, "nothing came in between");
        a.on_team_post(TeamPost { team: "t2".into(), channel: "c".into(), user: "u".into(), reply: false, data: Value::Null });
        assert_eq!(a.team_state.unread["t2"], (5, 1));
        a.on_team_unread(HashMap::from([("t2".into(), (4, 1))]));
        assert!(a.team_state.unread_soon);
        a.now += 6.0;
        a.teams_tick();
        assert!(!a.team_state.unread_soon && !a.team_state.unread_moved);
    }

    fn ids(t: &[Team]) -> Vec<&str> {
        t.iter().map(|t| t.id.as_str()).collect()
    }

    #[test]
    fn order_follows_the_preference_then_alphabetical() {
        let t = vec![team("c", "Carrot"), team("a", "apple"), team("b", "Banana"), team("d", "Date")];
        assert_eq!(ids(&order(t.clone(), "")), ["a", "b", "c", "d"]);
        assert_eq!(ids(&order(t.clone(), "d,c")), ["d", "c", "a", "b"]);
        assert_eq!(ids(&order(t.clone(), "zzz, c ,,d,c,a")), ["c", "d", "a", "b"], "unknown ids, blanks and repeats are harmless");
    }

    #[test]
    fn a_dropped_team_lands_in_front_of_the_slot() {
        let t = order(vec![team("a", "A"), team("b", "B"), team("c", "C")], "");
        for (id, slot, want) in [("a", 3, "bca"), ("a", 2, "bac"), ("c", 0, "cab"), ("b", 99, "acb")] {
            let mut l = t.clone();
            assert!(place(&mut l, id, slot));
            assert_eq!(ids(&l).concat(), want, "{id} to {slot}");
        }
        let mut l = t.clone();
        assert!(!place(&mut l, "a", 0) && !place(&mut l, "a", 1) && !place(&mut l, "zz", 0));
        assert_eq!(ids(&l).concat(), "abc");
    }

    #[test]
    fn order_drops_bad_deleted_and_repeated_teams_and_caps_the_count() {
        let mut gone = team("g", "Gone");
        gone.delete_at = 5;
        let t = vec![team("a", "A"), team("a", "A again"), team("bad/..", "X"), team("", "Y"), gone];
        assert_eq!(ids(&order(t, "")), ["a"]);
        let many: Vec<Team> = (0..500).map(|n| team(&format!("t{n}"), &format!("T{n}"))).collect();
        assert_eq!(order(many, "").len(), MAX_TEAMS);
    }

    #[test]
    fn the_order_preference_is_read_by_category_and_empty_name() {
        let v = json!([{"category": "teams_order", "name": "x", "value": "no"}, {"category": "teams_order", "name": "", "value": "a,b"}]);
        assert_eq!(order_value(&v), "a,b");
        assert_eq!(order_value(&json!([])), "");
        assert_eq!(order_value(&json!({"message": "nope"})), "");
        assert_eq!(order_value(&json!([{"category": "other", "name": "", "value": "a"}])), "");
        assert_eq!(order_value(&json!([{"category": "teams_order", "name": "", "value": "a".repeat(MAX_TEXT + 1)}])), "", "an enormous value is ignored");
    }

    #[test]
    fn unread_counts_are_bounded_safe_and_never_negative() {
        let v = json!([
            {"team_id": "t1", "msg_count": 4, "mention_count": 0},
            {"team_id": "t2", "msg_count": 0, "mention_count": 2},
            {"team_id": "t3", "msg_count": 0, "mention_count": 0},
            {"team_id": "../x", "msg_count": 9, "mention_count": 9},
            {"team_id": "t4", "msg_count": -5, "mention_count": -1},
            {"msg_count": 1},
            "junk"
        ]);
        let m = parse_unread(&v, false);
        assert_eq!(m.len(), 2);
        assert_eq!(m["t1"], (4, 0));
        assert_eq!(m["t2"], (0, 2));
        assert!(parse_unread(&json!({"a": 1}), false).is_empty());
        let many: Vec<Value> = (0..1000).map(|n| json!({"team_id": format!("t{n}"), "msg_count": 1, "mention_count": 0})).collect();
        assert_eq!(parse_unread(&Value::Array(many), false).len(), MAX_TEAMS);
    }

    #[test]
    fn collapsed_thread_counts_use_the_root_numbers_when_present() {
        let threads = json!([{"team_id": "t9", "msg_count_root": 0, "mention_count_root": 0, "thread_count": 2, "thread_mention_count": 1}]);
        assert_eq!(parse_unread(&threads, true).get("t9"), Some(&(2, 1)));
        assert!(parse_unread(&threads, false).is_empty(), "without collapsed threads the channel counts already hold replies");
        let both = json!([{"team_id": "t1", "msg_count": 9, "mention_count": 4, "msg_count_root": 2, "mention_count_root": 0}, {"team_id": "t2", "msg_count": 9, "mention_count": 0, "msg_count_root": 0, "mention_count_root": 0}]);
        assert_eq!(parse_unread(&both, true), HashMap::from([("t1".into(), (2, 0))]));
        assert_eq!(parse_unread(&both, false), HashMap::from([("t1".into(), (9, 4)), ("t2".into(), (9, 0))]), "a mention in a reply counts");
    }

    #[test]
    fn the_team_to_open_after_a_join_expires() {
        assert_eq!(pending(Some(("t1".into(), 20.0)), 15.0).as_deref(), Some("t1"));
        assert_eq!(pending(Some(("t1".into(), 20.0)), 20.0).as_deref(), Some("t1"));
        assert_eq!(pending(Some(("t1".into(), 20.0)), 20.5), None);
        assert_eq!(pending(None, 0.0), None);
    }

    #[test]
    fn number_keys_pick_an_existing_other_team() {
        assert_eq!(shortcut_target(1, 3, 0), Some(1));
        assert_eq!(shortcut_target(2, 3, 2), None, "already open");
        assert_eq!(shortcut_target(4, 3, 0), None, "no such team");
        assert_eq!(shortcut_target(0, 0, 0), None);
    }

    #[test]
    fn badges_prefer_mentions_and_cap_the_number() {
        assert_eq!(badge(None), Badge::None);
        assert_eq!(badge(Some(&(0, 0))), Badge::None);
        assert_eq!(badge(Some(&(3, 0))), Badge::Dot);
        assert_eq!(badge(Some(&(3, 2))), Badge::Mentions(2));
        assert_eq!(badge_text(7), "7");
        assert_eq!(badge_text(100), "99+");
        assert_eq!(tip("Ops", Badge::None), "Ops");
        assert_eq!(tip("Ops", Badge::Dot), "Ops (unread messages)");
        assert_eq!(tip("Ops", Badge::Mentions(1)), "Ops (1 mention)");
        assert_eq!(tip("Ops", Badge::Mentions(120)), "Ops (99+ mentions)");
    }

    #[test]
    fn only_open_live_safe_teams_are_offered_once_sorted_and_clean() {
        let p1 = json!([
            {"id": "b1", "display_name": "Beta", "description": "second\n team", "allow_open_invite": true, "delete_at": 0},
            {"id": "a1", "display_name": "alpha\u{202E}", "name": "alpha", "allow_open_invite": true},
            {"id": "c1", "display_name": "Closed", "allow_open_invite": false},
            {"id": "d1", "display_name": "Deleted", "allow_open_invite": true, "delete_at": 9},
            {"id": "x/..", "display_name": "Evil", "allow_open_invite": true},
            {"id": "n1", "display_name": "  ", "name": "fallback", "allow_open_invite": true},
            {"display_name": "No id", "allow_open_invite": true}
        ]);
        let p2 = json!([{"id": "b1", "display_name": "Beta again", "allow_open_invite": true}, 5, null]);
        let rows = join_rows(&[p1, p2, json!("junk")]);
        assert_eq!(rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["a1", "b1", "n1"]);
        assert_eq!(rows[0].title, "alpha");
        assert_eq!(rows[1].about, "second team");
        assert_eq!(rows[2].title, "fallback");
        assert!(join_rows(&[]).is_empty());
        let big = Value::Array((0..PAGE_SIZE * 4).map(|n| json!({"id": format!("t{n}"), "display_name": "x", "allow_open_invite": true})).collect());
        assert_eq!(join_rows(&[big.clone(), big.clone(), big.clone(), big.clone(), big]).len(), PAGE_SIZE * 4);
    }

    #[test]
    fn requests_are_built_from_checked_ids() {
        assert_eq!(list_path(2), "/teams?page=2&per_page=50");
        assert_eq!(join_body("t1", "u1").unwrap(), json!({"team_id": "t1", "user_id": "u1"}));
        assert_eq!(member_path("t1", "u1").unwrap(), "/teams/t1/members/u1");
        assert!(join_body("../x", "u1").is_err() && join_body("t1", "").is_err());
        assert!(member_path("t1", "u/1").is_err() && member_path("", "u1").is_err());
    }

    const SRV: &str = "https://chat.example.com";
    const TOK: &str = "abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyzabcdefghijkl";

    #[test]
    fn invite_links_and_codes_are_read_strictly() {
        let id = |s: &str| Some(InviteCode::Id(s.into()));
        assert_eq!(parse_invite(SRV, " abc123XYZ "), id("abc123XYZ"));
        assert_eq!(parse_invite(SRV, TOK), Some(InviteCode::Token(TOK.into())));
        assert_eq!(parse_invite(SRV, "https://chat.example.com/signup_user_complete/?id=abc123"), id("abc123"));
        assert_eq!(parse_invite(SRV, "https://CHAT.example.com:443/signup_user_complete?id=abc123"), id("abc123"));
        assert_eq!(parse_invite(SRV, &format!("https://chat.example.com/signup_user_complete/?d=x&t={TOK}")), Some(InviteCode::Token(TOK.into())));
        assert_eq!(parse_invite("https://h.example/chat", "https://h.example/chat/signup_user_complete/?id=a1"), id("a1"));
        for bad in ["", "  ", "a b", "a-b", "https://evil.example/signup_user_complete/?id=abc", "http://chat.example.com/signup_user_complete/?id=abc", "https://chat.example.com:8443/signup_user_complete/?id=abc", "https://u:p@chat.example.com/signup_user_complete/?id=abc", "https://chat.example.com.evil.example/signup_user_complete/?id=abc", "https://chat.example.com/other/?id=abc", "https://chat.example.com/signup_user_complete/", "https://chat.example.com/signup_user_complete/?id=a/b", "mattermost://chat.example.com/signup_user_complete/?id=abc", "javascript:alert(1)"] {
            assert_eq!(parse_invite(SRV, bad), None, "{bad}");
        }
        assert_eq!(parse_invite(SRV, &"a".repeat(65)), None);
        assert_eq!(parse_invite(SRV, &format!("https://chat.example.com/signup_user_complete/?id={}", "a".repeat(INVITE_MAX))), None);
        let long = format!("https://chat.example.com/signup_user_complete/?d=%7B%22name%22%3A%22{}%22%7D&t={TOK}", "x".repeat(600));
        assert_eq!(parse_invite(SRV, &long), Some(InviteCode::Token(TOK.into())));
        assert_eq!(parse_invite(SRV, &format!("https://chat.example.com/signup_user_complete/?id={TOK}")), id(TOK));
        assert_eq!(parse_invite(SRV, "https://chat.example.com/signup_user_complete/?t=abc"), Some(InviteCode::Token("abc".into())));
    }

    #[test]
    fn an_invite_goes_in_one_checked_query_parameter() {
        assert_eq!(invite_path(&InviteCode::Id("abc".into())), "/teams/members/invite?invite_id=abc");
        assert_eq!(invite_path(&InviteCode::Token("tok".into())), "/teams/members/invite?token=tok");
    }

    #[test]
    fn a_failed_invite_says_why() {
        assert!(invite_join_error("400 Bad Request: invalid or expired token").contains("expired"));
        assert!(invite_join_error("400 Bad Request: email domain not allowed").starts_with("Could not join the team: 400"));
        assert!(invite_join_error("404 Not Found: x").contains("not valid"));
        assert!(invite_join_error("403 Forbidden: domain").contains("does not let you"));
        assert!(invite_join_error("500: boom\n").starts_with("Could not join the team: 500"));
    }

    #[test]
    fn a_refused_join_says_an_invitation_is_needed() {
        assert!(join_error("403 Forbidden: you do not have the appropriate permissions").contains("invitation"));
        assert!(join_error("400: Unable to join, team is invite only").contains("invitation"));
        let other = join_error("500: boom\u{202E}\n");
        assert!(other.starts_with("Could not join the team: 500: boom") && !other.contains('\n') && !other.contains('\u{202E}'));
    }

    fn ev(name: &str, data: Value) -> Value {
        json!({"event": name, "data": data})
    }

    #[test]
    fn live_team_events_are_read_and_hostile_ones_refused() {
        assert_eq!(event(&ev("added_to_team", json!({"team_id": "t1", "user_id": "u1"}))), Some(TeamEvent::Added { team: "t1".into(), user: "u1".into() }));
        assert_eq!(event(&ev("leave_team", json!({"team_id": "t1", "user_id": "u1"}))), Some(TeamEvent::Left { team: "t1".into(), user: "u1".into() }));
        let s = r#"{"id":"t1","display_name":"New\u202E name","name":"n"}"#;
        match event(&ev("update_team", json!({"team": s}))) {
            Some(TeamEvent::Updated(t)) => assert_eq!((t.id.as_str(), t.display_name.as_str()), ("t1", "New name")),
            e => panic!("{e:?}"),
        }
        assert_eq!(event(&ev("delete_team", json!({"team": s}))), Some(TeamEvent::Deleted("t1".into())));
        assert_eq!(event(&ev("restore_team", json!({"team": s}))), Some(TeamEvent::Restored("t1".into())));
        assert!(event(&ev("added_to_team", json!({"team_id": "../", "user_id": "u1"}))).is_none());
        assert!(event(&ev("leave_team", json!({"team_id": "t1"}))).is_none());
        assert!(event(&ev("update_team", json!({"team": "not json"}))).is_none());
        assert!(event(&ev("update_team", json!({"team": r#"{"id":"a/b","display_name":"x"}"#}))).is_none());
        assert!(event(&ev("update_team", json!({"team": "x".repeat(MAX_TEXT + 1)}))).is_none());
        assert!(event(&ev("posted", json!({}))).is_none());
        assert!(event(&json!({"data": {}})).is_none());
    }

    #[test]
    fn team_icons_are_asked_once_per_stamp_and_never_for_a_team_without_one() {
        let mut t = vec![team("a", "A"), team("b", "B"), team("c", "C")];
        (t[0].last_team_icon_update, t[1].last_team_icon_update) = (5, 7);
        let none = |_: &str| None;
        assert_eq!(icons_to_ask(&t, none), [("a".to_string(), 5), ("b".to_string(), 7)], "c has no icon: no request (the server would answer 404)");
        let have = |id: &str| match id {
            "a" => Some(5),
            "b" => Some(6),
            _ => None,
        };
        assert_eq!(icons_to_ask(&t, have), [("b".to_string(), 7)], "a changed icon is asked again, a held one is not");
        assert!(icons_to_ask(&[], none).is_empty());
    }

    #[test]
    fn an_update_event_carries_the_new_icon_stamp_and_the_team_json_reads_it() {
        let mut t = vec![team("t1", "One")];
        let s = r#"{"id":"t1","display_name":"One","name":"one","last_team_icon_update":1700000000000}"#;
        let Some(ev) = event(&ev("update_team", json!({"team": s}))) else { panic!("not read") };
        assert_eq!(apply(&mut t, &ev, "me"), Effect::Changed);
        assert_eq!(t[0].last_team_icon_update, 1_700_000_000_000);
        assert_eq!(serde_json::from_str::<Team>(r#"{"id":"x","display_name":"X"}"#).unwrap().last_team_icon_update, 0, "absent means no icon");
        assert_ne!(crate::proto::Key::TeamIcon("t1".into(), 1), crate::proto::Key::TeamIcon("t1".into(), 2), "a changed icon is a different key");
    }

    #[test]
    fn events_change_the_list_only_when_they_concern_me() {
        let mut t = vec![team("a", "A"), team("b", "B")];
        let left = |team: &str, user: &str| TeamEvent::Left { team: team.into(), user: user.into() };
        assert_eq!(apply(&mut t, &left("a", "other"), "me"), Effect::None, "someone else left");
        assert_eq!(ids(&t), ["a", "b"]);
        assert_eq!(apply(&mut t, &left("zz", "me"), "me"), Effect::None);
        assert_eq!(apply(&mut t, &left("a", "me"), "me"), Effect::Changed);
        assert_eq!(ids(&t), ["b"]);
        assert_eq!(apply(&mut t, &TeamEvent::Deleted("b".into()), "me"), Effect::Changed);
        assert!(t.is_empty());
        assert_eq!(apply(&mut t, &TeamEvent::Deleted("b".into()), "me"), Effect::None);
    }

    #[test]
    fn added_and_restored_teams_ask_for_a_fresh_list_and_updates_rename_in_place() {
        let mut t = vec![team("a", "A")];
        let added = |team: &str, user: &str| TeamEvent::Added { team: team.into(), user: user.into() };
        assert_eq!(apply(&mut t, &added("n", "me"), "me"), Effect::Refresh);
        assert_eq!(apply(&mut t, &added("n", "other"), "me"), Effect::None);
        assert_eq!(apply(&mut t, &added("a", "me"), "me"), Effect::None, "already listed");
        assert_eq!(apply(&mut t, &TeamEvent::Restored("n".into()), "me"), Effect::Refresh);
        assert_eq!(apply(&mut t, &TeamEvent::Restored("a".into()), "me"), Effect::None);
        assert_eq!(apply(&mut t, &TeamEvent::Updated(team("a", "Renamed")), "me"), Effect::Changed);
        assert_eq!(t[0].display_name, "Renamed");
        assert_eq!(apply(&mut t, &TeamEvent::Updated(team("q", "Other")), "me"), Effect::None);
        assert_eq!(t.len(), 1);
    }

    #[test]
    fn the_open_team_is_found_or_another_is_chosen() {
        let t = vec![team("a", "A"), team("b", "B")];
        assert_eq!(locate(Some("b"), &t), Located::Same(1));
        assert_eq!(locate(Some("gone"), &t), Located::Switch);
        assert_eq!(locate(None, &t), Located::Switch);
        assert_eq!(locate(Some("a"), &[]), Located::Empty);
        assert_eq!(locate(None, &[]), Located::Empty);
    }
}
