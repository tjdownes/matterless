// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The "Channel details" window (spec 032): name, type, header, purpose, members; edit header and purpose, add and remove people in public
//! and private channels, make channel admins, rename, change public/private, and turn a group message into a channel (spec 061). The pure rules are at the top, with tests; the window is an `impl App` block.

use super::*;
use crate::text::one_line;
use std::time::Duration;

/// How long the people box must be still before the server is asked.
const DEBOUNCE: f64 = 0.35;
/// While people come and go the list is asked for again at most this often (seconds) for each page loaded.
const RELOAD_EVERY: f64 = 3.0;
/// After a failed question what I may do in the channel (seconds).
const RIGHTS_RETRY: f64 = 15.0;
/// Members asked for at once (the server's largest page). "Load more" asks for another page.
pub const MEMBERS_PAGE: usize = 200;
/// shortcut: 5000 listed at most and every reload asks for all loaded pages again; page incrementally if anyone needs more.
const PAGES_MAX: usize = 25;
pub const HEADER_MAX: usize = 1024;
pub const PURPOSE_MAX: usize = 250;

/// A header for the edit box: line breaks kept, every line cleaned, at most `HEADER_MAX` characters.
fn clean_header(s: &str) -> String {
    let t = s.lines().map(|l| clean_to(l, HEADER_MAX)).collect::<Vec<_>>().join("\n");
    t.trim().chars().take(HEADER_MAX).collect()
}

/// What the top bar shows after the channel name, in words: the header if there is one (true: it is Markdown, and `post_view::markdown_line`
/// draws it), else the purpose; one line, cleaned.
pub fn top_text(c: &Channel) -> (String, bool) {
    let h = one_line(&crate::markdown::text_of(&c.header), 300);
    if h.is_empty() { (one_line(&c.purpose, 300), false) } else { (h, true) }
}

/// The body of the patch request: only what changed (compared trimmed), `None` when nothing did.
pub fn patch_body(old_header: &str, old_purpose: &str, header: &str, purpose: &str) -> Option<serde_json::Value> {
    let mut m = serde_json::Map::new();
    if header.trim() != old_header.trim() {
        m.insert("header".into(), header.trim().into());
    }
    if purpose.trim() != old_purpose.trim() {
        m.insert("purpose".into(), purpose.trim().into());
    }
    (!m.is_empty()).then_some(serde_json::Value::Object(m))
}

/// A purpose for the edit box: one line, at most `PURPOSE_MAX` characters (no ellipsis).
fn clean_purpose(s: &str) -> String {
    one_line(s, PURPOSE_MAX).chars().take(PURPOSE_MAX).collect()
}

fn kind_text(kind: &str) -> &'static str {
    match kind {
        "O" => "Public channel",
        "P" => "Private channel",
        "D" => "Direct message",
        "G" => "Group message",
        _ => "Channel",
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    pub id: String,
    /// Cleaned user name.
    pub name: String,
    pub admin: bool,
    pub guest: bool,
    /// A deactivated account (the server's member count leaves those out).
    pub deleted: bool,
}

/// A change of one member.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MemberAct {
    Add,
    Remove,
    /// Make them a channel admin (`true`) or an ordinary member.
    Admin(bool),
}

fn person(id: String, username: &str) -> Person {
    let name = clean_name(username);
    Person { id, name: if name.trim().is_empty() { "(no name)".into() } else { name }, admin: false, guest: false, deleted: false }
}

/// The people of a channel as listed: sorted by name, the loaded pages of them, and how many there are in all.
#[derive(Default, Debug, PartialEq)]
pub struct Roster {
    pub rows: Vec<Person>,
    pub count: i64,
    /// The last page asked for was full: there may be more to load.
    pub more: bool,
}

impl Roster {
    /// `ids` are the members the server listed, `users` the answer for their names (users that are not in `ids`, unsafe ids and repeats are
    /// dropped), `count` the member count the server gave (0 = unknown).
    pub fn new(ids: &[String], users: Vec<Me>, count: i64, cap: usize) -> Self {
        let want: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut seen = HashSet::new();
        let mut rows: Vec<Person> = users.into_iter().filter(|u| want.contains(u.id.as_str()) && safe_id(&u.id).is_ok() && seen.insert(u.id.clone())).map(|u| Person { deleted: u.delete_at > 0, ..person(u.id.clone(), &u.username) }).collect();
        rows.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
        rows.truncate(cap);
        Self { rows, count: count.max(want.len() as i64), more: false }
    }

    /// Mark the admins and guests (`members`: user id, admin, guest).
    fn set_roles(&mut self, members: &[(String, bool, bool)]) {
        let by_id: HashMap<&str, (bool, bool)> = members.iter().map(|(id, a, g)| (id.as_str(), (*a, *g))).collect();
        for r in &mut self.rows {
            (r.admin, r.guest) = by_id.get(r.id.as_str()).copied().unwrap_or_default();
        }
    }

    pub fn hidden(&self) -> i64 {
        (self.count - self.rows.len() as i64).max(0)
    }

    /// Someone was added: listed in order unless already there (a member hidden by the cap is corrected by the reload that follows).
    pub fn add(&mut self, p: Person) {
        if self.rows.iter().any(|r| r.id == p.id) {
            return;
        }
        self.rows.push(p);
        self.rows.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
        self.count += 1;
    }

    pub fn remove(&mut self, id: &str) {
        let n = self.rows.len();
        self.rows.retain(|r| r.id != id);
        if self.rows.len() < n {
            self.count = (self.count - 1).max(0);
        }
    }
}

/// What one load of the window brings (all on one thread).
pub struct Loaded {
    channel: Channel,
    roster: Roster,
    /// For a group message: the teams it can move to (id, cleaned name).
    teams: Option<Result<Vec<(String, String)>, String>>,
}

/// "Load more" after a full last page, unless everyone the server counts is listed (a channel of exactly one page).
fn may_have_more(full: bool, count: i64, active: usize) -> bool {
    full && (count == 0 || (active as i64) < count)
}

/// The answer of `common_teams`: usable ids only, at most 50.
fn team_choices(v: &serde_json::Value) -> Vec<(String, String)> {
    let teams = v.as_array().into_iter().flatten().filter_map(|t| {
        let id = t["id"].as_str().filter(|id| safe_id(id).is_ok())?;
        let name = one_line(t["display_name"].as_str().unwrap_or(""), 64);
        Some((id.to_string(), if name.is_empty() { one_line(t["name"].as_str().unwrap_or(""), 64) } else { name }))
    });
    teams.take(50).collect()
}

/// Channel, members and their names. Runs on its own thread.
/// `known`: people already listed, whose names are not asked for again.
pub fn load(c: &Client, id: &str, pages: usize, known: Vec<Me>) -> Result<Loaded, String> {
    let run = || -> Result<Loaded, Box<dyn std::error::Error>> {
        let channel = c.channel(id)?;
        let pages = pages.clamp(1, PAGES_MAX);
        let (mut members, mut count, mut more) = (vec![], 0, false);
        for page in 0..pages {
            let (rows, n) = c.channel_members(id, page, MEMBERS_PAGE)?;
            count = count.max(n);
            more = rows.len() >= MEMBERS_PAGE && page + 1 < PAGES_MAX;
            let last = rows.len() < MEMBERS_PAGE;
            members.extend(rows);
            if last {
                break;
            }
        }
        members.retain(|m| safe_id(&m.0).is_ok());
        let ids: Vec<String> = members.iter().map(|m| m.0.clone()).collect();
        let mut users = known;
        let have: HashSet<&str> = users.iter().map(|u| u.id.as_str()).collect();
        let new: Vec<String> = ids.iter().filter(|i| !have.contains(i.as_str())).cloned().collect();
        for chunk in new.chunks(100) {
            users.extend(c.users_by_ids(chunk)?);
        }
        let mut roster = Roster::new(&ids, users, count, pages * MEMBERS_PAGE);
        roster.more = may_have_more(more, count, roster.rows.iter().filter(|p| !p.deleted).count());
        roster.set_roles(&members);
        let teams = (channel.kind == "G").then(|| c.common_teams(id).map(|v| team_choices(&v)).map_err(|e| e.to_string()));
        Ok(Loaded { channel, roster, teams })
    };
    run().map_err(|e| e.to_string())
}

/// A change waiting for the user's "Confirm" (shown inline in the window).
enum Manage {
    /// The patch body, and the confirmation text.
    Rename(serde_json::Value, String),
    /// Make the channel private (`true`) or public.
    Convert(bool),
    /// Turn the group message into a channel: exactly what the confirmation names, whatever is typed or picked after it was shown.
    Group { team: String, name: String, display: String, text: String },
}

/// The conversion to confirm, taken from the form as it is now.
fn group_manage(g: &GroupForm, team: &(String, String)) -> Manage {
    let (name, display) = (g.url.trim().to_string(), g.name.trim().to_string());
    let text = format!("Convert this group message into the private channel # {display} (web name {name}) in the team {}? This cannot be undone. Everyone in it stays a member, and people added later can read the whole history.", team.1);
    Manage::Group { team: team.0.clone(), name, display, text }
}

fn manage_question(m: &Manage, ch: &Channel) -> (String, &'static str) {
    match m {
        Manage::Rename(_, t) => (t.clone(), "Rename channel"),
        Manage::Group { text, .. } => (text.clone(), "Convert to channel"),
        Manage::Convert(true) => (format!("Make {} private? It leaves the channel browser and only people in it can find it. Members stay members.", ch_name(ch)), "Make private"),
        Manage::Convert(false) => (format!("Make {} public? Anyone on the team can then find it, join it and read its history.", ch_name(ch)), "Make public"),
    }
}

fn member_question(p: &Person, act: MemberAct, ch: &Channel) -> (String, &'static str) {
    match act {
        MemberAct::Admin(true) => (format!("Make {} an admin of {}? They can then manage the channel and its members.", p.name, ch_name(ch)), "Make admin"),
        MemberAct::Admin(false) => (format!("Remove {} as an admin of {}? They stay a member.", p.name, ch_name(ch)), "Remove admin"),
        _ => (format!("Remove {} from {}? {}", p.name, ch_name(ch), if ch.kind == "P" { "It is private: they can only come back if someone adds them again." } else { "They can join again, since it is public." }), "Remove"),
    }
}

/// A question in the window, with the button that says yes (`free`: it can be pressed) and Cancel; returns which was clicked.
fn question(ui: &mut egui::Ui, (text, label): (String, &str), free: bool) -> (bool, bool) {
    crate::kit::banner(ui, crate::kit::Tone::Warn, &text);
    ui.horizontal(|ui| (crate::kit::danger(ui, label, free), crate::kit::secondary(ui, "Cancel", true))).inner
}

/// The "turn this group message into a channel" form.
#[derive(Default)]
struct GroupForm {
    teams: Option<Result<Vec<(String, String)>, String>>,
    team: usize,
    name: String,
    url: String,
    /// The web name was typed: it no longer follows the name.
    url_edited: bool,
}

pub struct Details {
    id: String,
    /// Number of this window: answers of a save or member change started in an earlier window are dropped.
    win: u64,
    /// Answers of older loads (this window or an earlier one) carry another number and are dropped.
    seq: u64,
    pub(crate) roster: Option<Result<Roster, String>>,
    /// Pages of members wanted, and whether one is being loaded after "Load more".
    pages: usize,
    loading_more: bool,
    /// Someone came, went or changed: the list is asked for again (`details_ui`). When it was last asked for, and whether that is still out.
    stale: bool,
    asked_at: f64,
    loading: bool,
    /// My role may have changed: what I may do is asked for again, not before `rights_due`.
    rights_stale: bool,
    rights_due: f64,
    /// Header and purpose as the server last said (cleaned), and the edit boxes (filled once, then the user's).
    orig_header: String,
    orig_purpose: String,
    header: String,
    purpose: String,
    edit_ready: bool,
    /// Names as the server last said (cleaned), and their edit boxes.
    orig_display: String,
    orig_name: String,
    display: String,
    name: String,
    manage: Option<Manage>,
    /// The request in flight changes the names (not header and purpose): the answer fills the boxes of that group only.
    pending_names: bool,
    /// A save, rename or conversion is in flight.
    saving: bool,
    /// The outcome of a rename or conversion, shown by their buttons.
    manage_note: Result<String, String>,
    edit_note: Result<String, String>,
    add_q: String,
    add_asked: String,
    found: Vec<Me>,
    changed_at: f64,
    /// An add or remove is in flight.
    member_busy: bool,
    member_error: String,
    /// A removal or role change waiting for "Confirm".
    confirm: Option<(Person, MemberAct)>,
    /// Someone to add, waiting for a yes.
    adding: Option<Me>,
    group: GroupForm,
}

impl App {
    pub fn open_details(&mut self) {
        let Some(id) = self.current.clone().filter(|id| self.channels.iter().any(|c| &c.id == id)) else { return };
        let ch = self.channels.iter().find(|c| c.id == id).cloned();
        let (dn, un) = ch.as_ref().map_or_else(Default::default, |c| (one_line(&c.display_name, 64), c.name.clone()));
        let (h, p) = ch.map_or_else(Default::default, |c| (clean_header(&c.header), clean_purpose(&c.purpose)));
        self.details = Some(Details {
            id,
            win: self.details_seq + 1, // above every earlier load number: unique per window
            seq: 0,
            roster: None,
            pages: 1,
            loading_more: false,
            stale: false,
            asked_at: self.now,
            loading: false,
            rights_stale: false,
            rights_due: self.now + RELOAD_EVERY,
            orig_header: h.clone(),
            orig_purpose: p.clone(),
            header: h,
            purpose: p,
            edit_ready: false,
            orig_display: dn.clone(),
            orig_name: un.clone(),
            display: dn,
            name: un,
            manage: None,
            pending_names: false,
            saving: false,
            manage_note: Ok(String::new()),
            edit_note: Ok(String::new()),
            add_q: String::new(),
            add_asked: String::new(),
            found: vec![],
            changed_at: 0.0,
            member_busy: false,
            member_error: String::new(),
            confirm: None,
            adding: None,
            group: GroupForm::default(),
        });
        if let Some(id) = self.current.clone() {
            self.load_rights_for(&id); // asked again when it failed or is old; the buttons follow it
        }
        self.load_details();
    }

    /// Screenshot scenes: the window as if the server had answered.
    #[cfg(any(test, feature = "demo"))]
    pub(crate) fn demo_details(&mut self, users: Vec<Me>) {
        let Some(d) = self.details.as_mut() else { return };
        let ids: Vec<String> = users.iter().map(|u| u.id.clone()).collect();
        self.history.rights.insert(d.id.clone(), (self.now, crate::history::Rights { known: true, rename_public: true, to_private: true, member_roles: true, ..Default::default() }));
        d.roster = Some(Ok(Roster::new(&ids, users, 0, MEMBERS_PAGE)));
        d.edit_ready = true;
    }

    fn load_details(&mut self) {
        self.details_seq += 1;
        let seq = self.details_seq;
        if let Some(d) = self.details.as_mut() {
            (d.seq, d.stale, d.loading, d.asked_at) = (seq, false, true, self.now);
            let (id, pages) = (d.id.clone(), d.pages);
            let known = match &d.roster {
                Some(Ok(r)) => r.rows.iter().map(|p| Me { id: p.id.clone(), username: p.name.clone(), delete_at: i64::from(p.deleted), ..Default::default() }).collect(),
                _ => vec![],
            };
            self.cmd(Cmd::Details { id, seq, pages, known });
        }
    }

    /// The members of a channel, or the channel itself, changed.
    pub(crate) fn details_stale(&mut self, channel: &str) {
        if let Some(d) = self.details.as_mut().filter(|d| d.id == channel) {
            d.stale = true;
        }
    }

    /// My membership of a channel changed, or may have: what I may do there is old, with the window closed too; an open one asks again
    /// (`details_tick`). (The server tells nobody else of a role.)
    pub(crate) fn details_role(&mut self, id: &str) {
        if let Some(r) = self.history.rights.get_mut(id) {
            r.0 = f64::NEG_INFINITY;
        }
        if let Some(d) = self.details.as_mut().filter(|d| d.id == id) {
            (d.stale, d.rights_stale) = (true, true);
        }
    }

    /// The connection was gone: people, and my role, may have changed unheard.
    pub(crate) fn details_resync(&mut self) {
        if let Some(id) = self.details.as_ref().map(|d| d.id.clone()) {
            self.details_role(&id);
        }
    }

    /// The question what I may do there got no answer: what is shown may be more than I still may, so it is asked again.
    pub(crate) fn details_rights_failed(&mut self, id: &str) {
        if let Some(d) = self.details.as_mut().filter(|d| d.id == id) {
            (d.rights_stale, d.rights_due) = (true, self.now + RIGHTS_RETRY);
        }
    }

    /// Ask again for the members once someone came or went, and for my rights once my role changed: each not while an answer is due, nor more
    /// than every `RELOAD_EVERY` (the list: that for each page).
    fn details_tick(&mut self) {
        let Some(d) = self.details.as_ref() else { return };
        let (id, now) = (d.id.clone(), self.now);
        let rights = (d.rights_stale && !self.rights_on_the_way(&id)).then_some(d.rights_due - now);
        // a reload is one request after the other for every page loaded, so more pages wait longer
        let list = (d.stale && !d.loading).then_some(d.asked_at + RELOAD_EVERY * d.pages as f64 - now);
        if list.is_some_and(|wait| wait <= 0.0) {
            self.load_details();
        }
        if rights.is_some_and(|wait| wait <= 0.0) {
            if let Some(d) = self.details.as_mut() {
                (d.rights_stale, d.rights_due) = (false, now + RELOAD_EVERY);
            }
            self.load_rights_for(&id);
        }
        if let Some(wait) = [rights, list].into_iter().flatten().filter(|w| *w > 0.0).reduce(f64::min) {
            self.ctx.request_repaint_after(Duration::from_secs_f64(wait));
        }
    }

    pub fn on_details(&mut self, id: String, seq: u64, result: Result<Loaded, String>) {
        let Some(d) = self.details.as_mut().filter(|d| d.id == id && d.seq == seq) else { return };
        d.loading = false;
        let loading_more = std::mem::take(&mut d.loading_more);
        match result {
            Err(e) => {
                if loading_more {
                    d.member_error = clean_to(&format!("Could not load more members: {e}"), 240);
                }
                if !matches!(d.roster, Some(Ok(_))) {
                    d.roster = Some(Err(clean_to(&e, 200))); // a failed reload keeps the list that is shown
                }
            }
            Ok(l) => {
                let (h, p) = (clean_header(&l.channel.header), clean_purpose(&l.channel.purpose));
                if !d.edit_ready || (d.header == d.orig_header && d.purpose == d.orig_purpose) {
                    (d.header, d.purpose) = (h.clone(), p.clone()); // untouched boxes follow the server
                }
                (d.orig_header, d.orig_purpose, d.edit_ready) = (h, p, true);
                let dn = one_line(&l.channel.display_name, 64);
                if d.display == d.orig_display && d.name == d.orig_name {
                    (d.display, d.name) = (dn.clone(), l.channel.name.clone());
                }
                (d.orig_display, d.orig_name) = (dn, l.channel.name.clone());
                if let Some(teams) = l.teams {
                    // only teams I can switch to
                    d.group.teams = Some(teams.map(|t| t.into_iter().filter(|(id, _)| self.teams.iter().any(|m| &m.id == id)).collect()));
                }
                // presence of the people not listed before (the others' was asked then)
                let had: HashSet<&str> = d.roster.iter().flatten().flat_map(|r| &r.rows).map(|p| p.id.as_str()).collect();
                let ids: Vec<String> = l.roster.rows.iter().filter(|p| !had.contains(p.id.as_str())).map(|p| p.id.clone()).collect();
                let count = l.roster.count;
                d.roster = Some(Ok(l.roster));
                self.apply_channel(&l.channel);
                self.on_burn_info(id, count, None); // the header's member count follows
                if !ids.is_empty() {
                    self.cmd(Cmd::MemberStatuses(ids));
                }
            }
        }
    }

    pub fn on_patched(&mut self, id: String, win: u64, result: Result<Channel, String>) {
        if !self.logged_in {
            return;
        }
        let shown = self.details.as_ref().is_some_and(|d| d.id == id && d.win == win);
        match result {
            Err(e) => {
                let e = clean_to(&format!("Could not save: {e}"), 240);
                match self.details.as_mut().filter(|_| shown) {
                    Some(d) if d.pending_names => (d.saving, d.pending_names, d.manage_note) = (false, false, Err(e)),
                    Some(d) => (d.saving, d.edit_note) = (false, Err(e)),
                    None => self.status = e,
                }
            }
            Ok(ch) => {
                self.apply_channel(&ch);
                if let Some(d) = self.details.as_mut().filter(|_| shown) {
                    let (h, p) = (clean_header(&ch.header), clean_purpose(&ch.purpose));
                    let dn = one_line(&ch.display_name, 64);
                    if d.pending_names {
                        (d.display, d.name) = (dn.clone(), ch.name.clone());
                    } else {
                        (d.header, d.purpose) = (h.clone(), p.clone());
                    }
                    (d.orig_header, d.orig_purpose, d.orig_display, d.orig_name) = (h, p, dn, ch.name.clone());
                    d.saving = false;
                    if d.pending_names {
                        d.manage_note = Ok("Renamed.".into());
                    } else {
                        d.edit_note = Ok("Saved.".into());
                    }
                    d.pending_names = false;
                    // a load that started before the save must not bring the old text back: ask again (its number replaces the old one)
                    self.load_details();
                }
            }
        }
    }

    /// The server's version of a channel replaces the sidebar's copy (names, type, header, purpose).
    fn apply_channel(&mut self, ch: &Channel) {
        if let Some(c) = self.channels.iter_mut().find(|c| c.id == ch.id) {
            (c.header, c.purpose, c.display_name, c.name, c.kind) = (ch.header.clone(), ch.purpose.clone(), ch.display_name.clone(), ch.name.clone(), ch.kind.clone());
            self.channels_changed();
        }
    }

    /// A public/private conversion finished.
    pub fn on_converted(&mut self, id: String, win: u64, result: Result<Channel, String>) {
        if !self.logged_in {
            return;
        }
        let shown = self.details.as_ref().is_some_and(|d| d.id == id && d.win == win);
        match result {
            Err(e) => {
                let e = clean_to(&format!("Could not change the channel type: {e}"), 240);
                match self.details.as_mut().filter(|_| shown) {
                    Some(d) => (d.saving, d.manage_note) = (false, Err(e)),
                    None => self.status = e,
                }
            }
            Ok(ch) => {
                self.apply_channel(&ch);
                let note = if ch.kind == "P" { "The channel is now private." } else { "The channel is now public." };
                match self.details.as_mut().filter(|_| shown) {
                    Some(d) => {
                        (d.saving, d.manage_note) = (false, Ok(note.into()));
                        self.load_details(); // as after a save
                    }
                    None => self.notice(note),
                }
                self.chan.owed = true; // the sidebar's grouping may change; the refetch is coalesced with the server's event
            }
        }
    }

    /// A group message became a channel of `team`.
    pub fn on_group_converted(&mut self, id: String, win: u64, team: String, result: Result<Channel, String>) {
        if !self.logged_in {
            return;
        }
        let shown = self.details.as_ref().is_some_and(|d| d.id == id && d.win == win);
        let ch = match result {
            Err(e) => {
                self.chan.converting.remove(&id);
                let e = clean_to(&format!("Could not convert the group message: {e}"), 240);
                match self.details.as_mut().filter(|_| shown) {
                    Some(d) => (d.saving, d.manage_note) = (false, Err(e)),
                    None => self.status = e,
                }
                self.chan.owed = true; // it was taken out of the server's list while the request ran
                return;
            }
            Ok(ch) => ch,
        };
        self.chan.converting.insert(id.clone(), true);
        self.apply_channel(&ch);
        self.history.rights.remove(&id); // they were asked for a group message, without a team
        if shown {
            self.details = None;
        }
        self.notice(format!("The group message is now the private channel {}.", ch_name(&ch)));
        if self.team_id() == Some(team.as_str()) {
            self.chan.owed = true;
            if self.current.as_deref() == Some(id.as_str()) {
                self.load_rights_for(&id);
            }
        } else if self.current.as_deref() == Some(id.as_str())
            && let Some(i) = self.teams.iter().position(|t| t.id == team)
        {
            // follow it: the team switch keeps the unsent text and reopens this channel
            self.last.channels.insert(team, id);
            self.select_team(i);
        } else {
            // it left this team: forget the row, but not the unsent text
            self.channels.retain(|c| c.id != id);
            self.unread.remove(&id);
        }
    }

    /// An add, remove or role change finished.
    pub fn on_member_done(&mut self, channel: String, win: u64, user: Me, act: MemberAct, error: Option<String>) {
        if !self.logged_in {
            return;
        }
        let add = act == MemberAct::Add;
        let verb = match act {
            MemberAct::Add => "add",
            MemberAct::Remove => "remove",
            MemberAct::Admin(_) => "change the role of",
        };
        let who = clean_name(&user.username);
        let Some(d) = self.details.as_mut().filter(|d| d.id == channel && d.win == win) else {
            let chan = self.channels.iter().find(|c| c.id == channel).map_or_else(|| "the channel".to_string(), ch_name);
            match error {
                Some(e) if add => self.status = crate::profile::add_note(&who, &chan, Some(&e)),
                Some(e) => self.status = clean_to(&format!("Could not {verb} {who}: {e}"), 240),
                None if add => self.notice(crate::profile::add_note(&who, &chan, None)),
                None => {}
            }
            return;
        };
        d.member_busy = false;
        match error {
            Some(e) => d.member_error = clean_to(&format!("Could not {verb} {who}: {e}"), 240),
            None => {
                d.member_error.clear();
                if let Some(Ok(r)) = d.roster.as_mut() {
                    match act {
                        MemberAct::Add => r.add(person(user.id, &user.username)),
                        MemberAct::Remove => r.remove(&user.id),
                        MemberAct::Admin(admin) => r.rows.iter_mut().filter(|p| p.id == user.id).for_each(|p| p.admin = admin),
                    }
                }
                self.load_details(); // the server's list decides
            }
        }
    }

    pub fn on_details_people(&mut self, q: &str, users: Vec<Me>) {
        if let Some(d) = self.details.as_mut().filter(|d| d.add_asked == q) {
            d.found = users;
        }
    }

    /// The "Details" window of the open channel.
    pub fn details_ui(&mut self, ui: &mut egui::Ui) {
        self.details_tick();
        let Some(mut d) = self.details.take() else { return };
        let Some(ch) = self.channels.iter().find(|c| c.id == d.id).cloned() else { return }; // the channel is gone (archived, left): close
        let (me, now) = (self.my_id().to_string(), self.now);
        let editable = ch.kind == "O" || ch.kind == "P";
        // what my roles allow here
        let rights = self.history.rights.get(&d.id).map_or_else(Default::default, |(_, r)| *r);
        // rename and type: unknown roles (not answered, or the request failed) count as allowed, the server decides; admin roles need a yes
        let may_rename = !rights.known || if ch.kind == "P" { rights.rename_private } else { rights.rename_public };
        let may_convert = ch.name != "town-square" && (!rights.known || if ch.kind == "P" { rights.to_public } else { rights.to_private });
        let may_group = ch.kind == "G" && self.may_create_channel(true);
        let title = format!("{} {}", if ch.kind == "D" { "@" } else { "#" }, clean_name(&self.label(&ch)));
        self.search_people(ui, &mut d);
        let v = View { ch: &ch, me: &me, now, presence: &self.who.presence, editable, may_rename, may_convert, member_roles: rights.member_roles };
        let mut a = Acts::default();
        let count = match &d.roster {
            Some(Ok(r)) => format!(" · {} members", r.count),
            _ => String::new(),
        };
        let sub = format!("{}{count}", kind_text(&ch.kind));
        let dirty = editable && (patch_body(&d.orig_header, &d.orig_purpose, &d.header, &d.purpose).is_some() || matches!(crate::channels::rename_body(&d.orig_display, &d.orig_name, &d.display, &d.name), Ok(Some(_))));
        let dirty = dirty || !d.group.name.trim().is_empty();
        let mut frame = crate::dialog::Dialog::new("details", &title).keep_on_backdrop().dirty(dirty).subtitle(&sub).size(crate::dialog::Size::Large).grow(true);
        if editable {
            // Save is in the footer: not the answer to an Enter in a field, and not focused on opening
            frame = frame.actions().no_default();
        }
        let resp = frame.show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| {
                header_part(ui, &mut d, &v);
                members_part(ui, &d, &v, &mut a);
                if may_group {
                    group_part(ui, &mut d, &mut a);
                }
                names_part(ui, &mut d, &v, &mut a);
                match &d.manage_note {
                    Ok(t) if !t.is_empty() => crate::kit::banner(ui, crate::kit::Tone::Success, t),
                    Err(e) => crate::kit::banner(ui, crate::kit::Tone::Error, e),
                    _ => {}
                }
                if let Some(m) = &d.manage {
                    (a.confirm_manage, a.cancel_manage) = question(ui, manage_question(m, &ch), !d.saving);
                }
                add_part(ui, &mut d, &v, &mut a);
                if !d.member_error.is_empty() {
                    crate::kit::banner(ui, crate::kit::Tone::Error, &d.member_error);
                }
                ui.label(crate::kit::caption(if v.editable { "Editing, adding and removing people need permission in this channel; if the server refuses, its reason is shown." } else { "The people of a direct or group message cannot be changed here." }));
            });
            if editable {
                dlg.footer(ui, |ui| save_part(ui, &d, &mut a));
            }
        });
        self.details_acts(ui, d, a, &ch, resp.close);
    }

    /// Ask the server for the people typed in the box, once the typing pauses.
    fn search_people(&self, ui: &egui::Ui, d: &mut Details) {
        let q = d.add_q.trim().to_string();
        if q.chars().count() < 2 {
            d.add_asked.clear();
            d.found.clear();
        } else if q != d.add_asked && self.now - d.changed_at >= DEBOUNCE {
            d.add_asked = q.clone();
            self.cmd(Cmd::Search(q.clone()));
        }
        if q != d.add_asked && q.chars().count() >= 2 {
            ui.ctx().request_repaint_after(Duration::from_millis(400));
        }
    }

    /// What was clicked in the window; `close`: it was closed.
    fn details_acts(&mut self, ui: &mut egui::Ui, mut d: Details, a: Acts, ch: &Channel, close: bool) {
        if a.save && let Some(body) = patch_body(&d.orig_header, &d.orig_purpose, &d.header, &d.purpose) {
            (d.saving, d.edit_note, d.pending_names) = (true, Ok(String::new()), false);
            d.manage_note = Ok(String::new());
            self.cmd(Cmd::Patch { id: d.id.clone(), win: d.win, body });
        }
        if a.ask_manage.is_some() {
            d.manage = a.ask_manage;
        }
        if a.cancel_manage {
            d.manage = None;
        }
        if a.confirm_manage && !d.saving && let Some(m) = d.manage.take() {
            (d.saving, d.manage_note) = (true, Ok(String::new()));
            match m {
                Manage::Rename(body, _) => {
                    d.pending_names = true;
                    self.cmd(Cmd::Patch { id: d.id.clone(), win: d.win, body });
                }
                Manage::Convert(private) => self.cmd(Cmd::Privacy { id: d.id.clone(), win: d.win, private }),
                Manage::Group { team, name, display, .. } => {
                    self.chan.converting.insert(d.id.clone(), false);
                    self.cmd(Cmd::ConvertGroup { id: d.id.clone(), win: d.win, team, name, display });
                }
            }
        }
        if a.load_more {
            (d.loading_more, d.pages) = (true, d.pages + 1);
        }
        if a.retry || a.load_more {
            if a.retry {
                d.roster = None;
            }
            self.details = Some(d);
            self.load_details();
            return;
        }
        if let Some(id) = a.view_profile {
            self.open_profile(id);
        }
        if a.ask_member.is_some() {
            d.confirm = a.ask_member;
        }
        if a.cancel_remove {
            d.confirm = None;
        }
        if let Some((p, act)) = a.do_member {
            (d.member_busy, d.member_error, d.confirm) = (true, String::new(), None);
            let (channel, win, user) = (d.id.clone(), d.win, Me { id: p.id, username: p.name, ..Default::default() });
            self.cmd(match act {
                MemberAct::Admin(admin) => Cmd::MemberRole { channel, win, user, admin },
                _ => Cmd::RemoveMember { channel, win, user },
            });
        }
        d.adding = a.add.or(d.adding);
        if let Some(u) = d.adding.take() {
            let team = self.teams.get(self.team).map_or("", |t| t.display_name.as_str());
            let mut ask = Some(crate::profile::Target::of(ch));
            if crate::profile::confirm_add(ui, &mut ask, &clean_name(&u.username), &crate::dm::title(&u), &clean_to(team, 64)).is_some() {
                (d.member_busy, d.member_error) = (true, String::new());
                self.cmd(Cmd::AddMember { channel: d.id.clone(), win: d.win, user: u });
            } else if ask.is_some() {
                d.adding = Some(u);
            }
        }
        if !close {
            self.details = Some(d);
        }
    }
}

/// What the window shows besides its own state: the channel, me, and what my roles allow here.
struct View<'a> {
    ch: &'a Channel,
    me: &'a str,
    now: f64,
    presence: &'a HashMap<String, Presence>,
    editable: bool,
    may_rename: bool,
    may_convert: bool,
    member_roles: bool,
}

/// What was clicked in one frame of the window, applied after it is drawn.
#[derive(Default)]
struct Acts {
    save: bool,
    retry: bool,
    load_more: bool,
    ask_member: Option<(Person, MemberAct)>,
    cancel_remove: bool,
    do_member: Option<(Person, MemberAct)>,
    view_profile: Option<String>,
    add: Option<Me>,
    ask_manage: Option<Manage>,
    cancel_manage: bool,
    confirm_manage: bool,
}

/// The footer: Save for the header and purpose, and how the last save went.
fn save_part(ui: &mut egui::Ui, d: &Details, a: &mut Acts) {
    let changed = patch_body(&d.orig_header, &d.orig_purpose, &d.header, &d.purpose).is_some();
    a.save = crate::kit::primary(ui, if d.saving { "Working…" } else { "Save" }, changed && !d.saving);
    let (note, color) = match &d.edit_note {
        Ok(t) => (t, pal().muted),
        Err(e) => (e, pal().error),
    };
    ui.add(egui::Label::new(RichText::new(note).size(crate::kit::CAPTION).color(color)).truncate()); // one line in the fixed footer; all of it on hover
}

/// Header and purpose.
fn header_part(ui: &mut egui::Ui, d: &mut Details, v: &View) {
    if v.editable {
        let can_edit = d.edit_ready && !d.saving;
        crate::kit::Field::new("Header", &mut d.header).max(HEADER_MAX).rows(3).hint("No header").enabled(can_edit).show(ui);
        crate::kit::Field::new("Purpose", &mut d.purpose).max(PURPOSE_MAX).hint("No purpose").enabled(can_edit).show(ui);
    } else {
        let h = one_line(&v.ch.header, 400);
        ui.label(RichText::new(if h.is_empty() { "No header".to_string() } else { h }).color(pal().body));
    }
}

/// The members and the question before one is removed or changes role.
fn members_part(ui: &mut egui::Ui, d: &Details, v: &View, a: &mut Acts) {
    crate::kit::section_header(ui, "Members");
    match &d.roster {
        None => drop(ui.label(crate::kit::muted("Loading…"))),
        Some(Err(e)) => {
            crate::kit::banner(ui, crate::kit::Tone::Error, &format!("Could not load the members: {e}"));
            a.retry = crate::kit::secondary(ui, "Try again", true);
        }
        Some(Ok(r)) => {
            egui::ScrollArea::vertical().id_salt("details-members").max_height(220.0).auto_shrink([false, true]).show_rows(ui, 36.0, r.rows.len(), |ui, shown| {
                for p in &r.rows[shown] {
                    ui.push_id(&p.id, |ui| member_row(ui, d, p, v, a)); // (the focus stays on it as the list moves)
                }
                crate::a11y::reveal(ui);
            });
            if r.hidden() > 0 {
                ui.label(RichText::new(format!("Showing {} of {} members.", r.rows.len(), r.count)).size(12.0).color(pal().faint));
            }
            if r.more {
                a.load_more = crate::kit::secondary(ui, if d.loading_more { "Loading…" } else { "Load more members" }, !d.loading_more);
            }
        }
    }
    if let Some((p, act)) = &d.confirm {
        let (yes, no) = question(ui, member_question(p, *act, v.ch), !d.member_busy);
        a.do_member = yes.then(|| (p.clone(), *act));
        a.cancel_remove = no;
    }
}

fn member_row(ui: &mut egui::Ui, d: &Details, p: &Person, v: &View, a: &mut Acts) {
    crate::kit::list_row(ui, &p.name, 36.0, false, false, |ui, row| {
        row.actions(ui, |ui| {
            if p.id == v.me {
                ui.label(RichText::new("(you)").size(12.0).color(pal().faint));
            } else if v.editable {
                if crate::kit::secondary(ui, "Remove", !d.member_busy) {
                    a.ask_member = Some((p.clone(), MemberAct::Remove));
                }
                if v.member_roles && !p.guest && crate::kit::secondary(ui, if p.admin { "Remove admin…" } else { "Make admin…" }, !d.member_busy) {
                    a.ask_member = Some((p.clone(), MemberAct::Admin(!p.admin)));
                }
            }
            if p.admin || p.guest {
                ui.label(RichText::new(if p.admin { "Admin" } else { "Guest" }).size(12.0).color(pal().faint));
            }
        });
        row.text(ui, |ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
        let (c, dot) = (rect.center(), ui.painter());
        match v.presence.get(&p.id) {
            Some(Presence::Online) => drop(dot.circle_filled(c, 4.5, pal().online)),
            Some(Presence::Away) => drop(dot.circle_filled(c, 4.5, pal().away)),
            Some(Presence::Dnd) => drop(dot.circle_filled(c, 4.5, pal().busy)),
            Some(Presence::Offline) => drop(dot.circle_stroke(c, 4.0, Stroke::new(1.5, pal().faint))),
            None => {}
        }
        let who = ui.add(egui::Label::new(RichText::new(&p.name).color(pal().text)).truncate().sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("View profile");
        who.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("View profile of {}", p.name)));
        if who.clicked() {
            a.view_profile = Some(p.id.clone());
        }
        });
    });
}

/// The form that turns a group message into a channel.
fn group_part(ui: &mut egui::Ui, d: &mut Details, a: &mut Acts) {
    let g = &mut d.group;
    if let Some(teams) = &g.teams {
        match teams {
            // a guest is refused (403): nothing to offer
            Err(e) if crate::api::status(e) == Some(403) => {}
            Err(e) => crate::kit::banner(ui, crate::kit::Tone::Error, &format!("Could not list the teams for a channel: {}", clean_to(e, 160))),
            Ok(teams) if teams.is_empty() => drop(ui.label(crate::kit::caption("No team has everyone in this group, so it cannot become a channel."))),
            Ok(teams) => {
                crate::kit::section_header(ui, "Convert to a private channel");
                if crate::kit::Field::new("Channel name", &mut g.name).max(64).enabled(!d.saving).show(ui).changed() && !g.url_edited {
                    g.url = crate::channels::slug(g.name.trim()).unwrap_or_default();
                }
                if crate::kit::Field::new("Web name (in the channel's address)", &mut g.url).max(64).enabled(!d.saving).show(ui).changed() {
                    g.url.make_ascii_lowercase();
                    g.url_edited = !g.url.is_empty();
                }
                g.team = g.team.min(teams.len() - 1);
                if teams.len() > 1 {
                    for (i, (_, name)) in teams.iter().enumerate() {
                        if crate::kit::radio_row(ui, g.team == i, name, "Team of the new channel").clicked() {
                            g.team = i;
                        }
                    }
                }
                let problem = crate::channels::check_display_name(&g.name).err().or_else(|| crate::channels::url_problem(&g.url, &[]));
                if crate::kit::secondary(ui, "Convert to channel…", problem.is_none() && !d.saving) {
                    a.ask_manage = Some(group_manage(g, &teams[g.team]));
                }
                if let Some(e) = problem.filter(|_| !g.name.is_empty() || !g.url.is_empty()) {
                    ui.label(RichText::new(e).size(crate::kit::CAPTION).color(pal().error));
                }
            }
        }
    }
}

/// Rename, and public or private.
fn names_part(ui: &mut egui::Ui, d: &mut Details, v: &View, a: &mut Acts) {
    if v.editable && (v.may_rename || v.may_convert) {
        crate::kit::section_header(ui, "Name and type");
        let can_edit = v.may_rename && d.edit_ready && !d.saving;
        crate::kit::Field::new("Display name", &mut d.display).max(64).enabled(can_edit).show(ui);
        crate::kit::Field::new("Web name (in the channel's address)", &mut d.name).max(64).enabled(can_edit && v.ch.name != "town-square").show(ui);
        let rename = crate::channels::rename_body(&d.orig_display, &d.orig_name, &d.display, &d.name);
        ui.horizontal(|ui| {
            if v.may_rename
                && crate::kit::secondary(ui, "Rename…", matches!(rename, Ok(Some(_))) && !d.saving)
                && let Ok(Some(body)) = &rename
            {
                let mut t = format!("Rename # {} to # {}?", d.orig_display, d.display.trim());
                if body.get("name").is_some() {
                    t += &format!(" Its web name changes from {} to {}, so old links to it stop working.", d.orig_name, d.name.trim());
                }
                a.ask_manage = Some(Manage::Rename(body.clone(), t));
            }
            if v.may_convert {
                let to_private = v.ch.kind == "O";
                if crate::kit::secondary(ui, if to_private { "Make private…" } else { "Make public…" }, !d.saving) {
                    a.ask_manage = Some(Manage::Convert(to_private));
                }
            }
        });
        if let Err(e) = &rename
            && (d.display != d.orig_display || d.name != d.orig_name)
        {
            ui.label(RichText::new(e).size(crate::kit::CAPTION).color(pal().error));
        }
    }
}

fn add_part(ui: &mut egui::Ui, d: &mut Details, v: &View, a: &mut Acts) {
    if v.editable {
        crate::kit::section_header(ui, "Add people");
        let r = crate::kit::search_field(ui, ui.make_persistent_id("details-add"), &mut d.add_q, "Search people by name", 64);
        if r.changed() {
            d.changed_at = v.now;
            d.found.clear(); // results for older words must not be clickable
        }
        let listed: HashSet<&str> = match &d.roster {
            Some(Ok(r)) => r.rows.iter().map(|p| p.id.as_str()).collect(),
            _ => HashSet::new(),
        };
        for u in d.found.iter().filter(|u| u.id != v.me && !listed.contains(u.id.as_str()) && safe_id(&u.id).is_ok()).take(6) {
            crate::kit::list_row(ui, &u.username, 36.0, false, false, |ui, row| {
                row.actions(ui, |ui| {
                    if crate::kit::secondary(ui, "Add…", !d.member_busy) {
                        a.add = Some(u.clone());
                    }
                });
                row.text(ui, |ui| drop(ui.add(egui::Label::new(RichText::new(clean_name(&u.username)).color(pal().text)).truncate())));
            });
        }
    }
}

fn ch_name(c: &Channel) -> String {
    let n = clean_name(if c.display_name.is_empty() { &c.name } else { &c.display_name });
    format!("# {n}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window of a channel with all the members it lists, and a reload of them (at most every `RELOAD_EVERY`).
    #[test]
    fn opening_the_window_focuses_nothing_and_enter_in_a_field_does_not_save() {
        let ctx = egui::Context::default();
        let mut app = crate::demo::app(&ctx, "details");
        let mut time = 0.0;
        let mut frame = |app: &mut App, events| {
            crate::icons::SEEN.with(|s| s.borrow_mut().clear());
            time += 0.2; // past the window's rise
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0)));
            ctx.run_ui(egui::RawInput { events, time: Some(time), screen_rect, ..Default::default() }, |ui| app.main_ui(ui)).textures_delta.clear();
            app.demo_tick(&ctx);
            crate::icons::SEEN.with(|s| s.borrow().clone())
        };
        (0..8).for_each(|_| drop(frame(&mut app, vec![])));
        let seen = frame(&mut app, vec![]);
        assert_eq!(ctx.memory(|m| m.focused()), None);
        let at = |seen: &[(String, egui::Rect)], what: &str| seen.iter().find(|(l, _)| l == what).unwrap_or_else(|| panic!("no {what}")).1.center();
        let click = |pos| {
            let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            [vec![egui::Event::PointerMoved(pos)], vec![button(true)], vec![button(false)]]
        };
        for events in click(at(&seen, "field Purpose")) {
            frame(&mut app, events);
        }
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        frame(&mut app, vec![egui::Event::Text("more".into())]);
        let key = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        frame(&mut app, vec![key(true), key(false)]);
        let seen = frame(&mut app, vec![]);
        assert!(!rx.try_iter().any(|c| matches!(c, Cmd::Patch { .. })));
        for events in click(at(&seen, "button Save")) {
            frame(&mut app, events);
        }
        assert!(rx.try_iter().any(|c| matches!(c, Cmd::Patch { .. })), "the footer's Save still saves");
    }

    #[test]
    fn a_long_save_error_stays_on_one_line_in_the_footer() {
        let ctx = egui::Context::default();
        let mut app = crate::demo::app(&ctx, "details");
        let error = "the server said no ".repeat(13);
        let (mut time, mut rows) = (0.0, vec![]);
        for n in 0..16 {
            if n == 12 {
                app.details.as_mut().unwrap().edit_note = Err(error.clone());
            }
            time += 0.2;
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(460.0, 600.0)));
            let mut out = ctx.run_ui(egui::RawInput { time: Some(time), screen_rect, ..Default::default() }, |ui| app.main_ui(ui));
            out.textures_delta.clear();
            app.demo_tick(&ctx);
            rows = out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { (t.galley.text() == error).then(|| t.galley.rows.len()) } else { None }).collect();
        }
        assert_eq!(rows, [1]);
    }

    #[test]
    #[ignore = "measurement, run by hand (see docs/audits/README.md)"]
    fn perf_details() {
        use crate::perfbench::{app_with, id, median, steady};
        for reader in [false, true] {
            let ctx = egui::Context::default();
            if reader {
                ctx.enable_accesskit();
            }
            let mut app = app_with(&ctx, 10);
            let (tx, rx) = std::sync::mpsc::channel();
            app.tx = tx;
            app.open_details();
            let users: Vec<Me> = (0..5000).map(|n| Me { id: id("u", n), username: format!("user{n}"), ..Default::default() }).collect();
            let ids: Vec<String> = users.iter().map(|u| u.id.clone()).collect();
            let channel = app.channels.iter().find(|c| Some(&c.id) == app.current.as_ref()).unwrap().clone();
            let (mut ask, mut answer) = (vec![], vec![]);
            for _ in 0..9 {
                let t0 = std::time::Instant::now();
                app.load_details();
                ask.push(t0.elapsed().as_secs_f64() * 1e3);
                let l = Loaded { channel: channel.clone(), roster: Roster::new(&ids, users.clone(), 0, 5000), teams: None };
                let (id, seq, t0) = (channel.id.clone(), app.details_seq, std::time::Instant::now());
                app.on_details(id, seq, Ok(l));
                answer.push(t0.elapsed().as_secs_f64() * 1e3);
            }
            rx.try_iter().count();
            let mut t = 1.0;
            println!("details, 5000 members, screen reader {reader}: window {:.2} ms/frame, reload asked {:.2} ms, answered {:.2} ms", steady(&ctx, &mut app, &mut t, 60), median(ask), median(answer));
        }
    }

    fn me(id: &str, name: &str) -> Me {
        Me { id: id.into(), username: name.into(), ..Default::default() }
    }

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn roster_is_sorted_clean_unique_and_only_listed_members() {
        let users = vec![me("b1", "bob"), me("a1", "Alice"), me("e1", "ev\u{202E}il\nname"), me("b1", "bob"), me("x1", "stranger"), me("bad/id", "slash"), me("n1", "")];
        let r = Roster::new(&ids(&["a1", "b1", "e1", "bad/id", "n1"]), users, 0, 10);
        assert_eq!(r.rows.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["(no name)", "Alice", "bob", "evilname"]);
        assert_eq!(r.count, 5); // never fewer than the ids listed
        assert_eq!(r.hidden(), 1); // the unsafe id is counted but not shown
    }

    #[test]
    fn roster_is_capped_and_says_how_many_are_hidden() {
        let users: Vec<Me> = (0..30).map(|i| me(&format!("u{i:02}"), &format!("n{i:02}"))).collect();
        let list: Vec<String> = users.iter().map(|u| u.id.clone()).collect();
        let r = Roster::new(&list, users, 500, 20);
        assert_eq!((r.rows.len(), r.count, r.hidden()), (20, 500, 480));
        assert_eq!(r.rows[0].name, "n00");
        assert_eq!(Roster::new(&[], vec![], 0, 20), Roster::default());
    }

    #[test]
    fn add_and_remove_update_rows_and_count_once() {
        let mut r = Roster::new(&ids(&["a1", "c1"]), vec![me("a1", "alice"), me("c1", "carol")], 2, 10);
        r.add(person("b1".into(), "bob"));
        r.add(person("b1".into(), "bob")); // again: nothing
        assert_eq!((r.rows.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), r.count), (vec!["alice", "bob", "carol"], 3));
        r.remove("a1");
        r.remove("a1");
        r.remove("zz"); // not listed (maybe hidden by the cap): the count is left to the reload
        assert_eq!((r.rows.len(), r.count), (2, 2));
        let mut e = Roster::default();
        e.remove("a1");
        assert_eq!(e.count, 0);
    }

    #[test]
    fn patch_sends_only_what_changed_trimmed() {
        assert_eq!(patch_body("h", "p", "h", "p"), None);
        assert_eq!(patch_body("h", "p", " h \n", "p "), None);
        assert_eq!(patch_body("h", "p", "new\nheader", "p"), Some(serde_json::json!({"header": "new\nheader"})));
        assert_eq!(patch_body("h", "p", "h", ""), Some(serde_json::json!({"purpose": ""}))); // clearing is a change
        assert_eq!(patch_body("", "", " a ", "b"), Some(serde_json::json!({"header": "a", "purpose": "b"})));
    }

    #[test]
    fn server_text_is_cleaned() {
        assert_eq!(one_line("a\u{202E}b\n\n  c\td", 50), "ab c d");
        assert_eq!(one_line(&"x".repeat(500), 10).chars().count(), 11);
        assert_eq!(clean_header("  line one\u{200B}\r\n\nline\u{202E} three \n"), "line one\n\nline three");
        assert_eq!(clean_header(&"y".repeat(5000)).chars().count(), HEADER_MAX);
        let mut c: Channel = serde_json::from_value(serde_json::json!({"id": "1", "display_name": "x", "name": "x", "type": "O"})).unwrap();
        assert_eq!(top_text(&c), (String::new(), false)); // a server without header or purpose
        c.purpose = "the purpose".into();
        assert_eq!(top_text(&c), ("the purpose".into(), false));
        c.header = "  the\nheader ".into();
        assert_eq!(top_text(&c), ("the header".into(), true));
    }

    #[test]
    fn roles_are_marked_and_team_choices_are_checked() {
        let mut r = Roster::new(&ids(&["a1", "b1"]), vec![me("a1", "alice"), me("b1", "bob")], 2, 10);
        r.set_roles(&[("a1".into(), true, false), ("b1".into(), false, true)]);
        assert_eq!(r.rows.iter().map(|p| (p.admin, p.guest)).collect::<Vec<_>>(), [(true, false), (false, true)]);
        let v = serde_json::json!([{"id": "t1", "display_name": "One\u{202E}\n team"}, {"id": "../x", "display_name": "bad"}, {"id": "t2", "name": "two"}, 7]);
        assert_eq!(team_choices(&v), [("t1".to_string(), "One team".to_string()), ("t2".to_string(), "two".to_string())]);
        assert!(team_choices(&serde_json::json!("x")).is_empty());
    }

    #[test]
    fn a_group_converted_into_another_team_keeps_its_unsent_text() {
        let mut app = crate::demo::app(&egui::Context::default(), "main");
        (app.me, *app.channels, app.logged_in) = (Some(crate::demo::me()), crate::demo::channels(), true);
        let group: Channel = serde_json::from_value(serde_json::json!({"id": "g1", "display_name": "a, b", "name": "x", "type": "G"})).unwrap();
        app.channels.push(group.clone());
        app.drafts.others.insert("g1".into(), "unsent".into());
        app.on_group_converted("g1".into(), 1, "other-team".into(), Ok(Channel { kind: "P".into(), ..group }));
        assert!(!app.channels.iter().any(|c| c.id == "g1"));
        assert_eq!(app.drafts.others.get("g1").map(String::as_str), Some("unsent"));
    }

    #[test]
    fn adding_someone_asks_first_and_names_them_and_the_channel() {
        let mut app = demo::app(&egui::Context::default(), "main");
        (app.me, *app.channels) = (Some(demo::me()), demo::channels());
        let c = app.channels.iter().find(|c| c.kind == "O").cloned().unwrap();
        app.current = Some(c.id.clone());
        app.open_details();
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        app.details.as_mut().unwrap().adding = Some(me("u9", "zed"));
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 800.0));
        let frame = |app: &mut App, events: Vec<egui::Event>| ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ui| app.details_ui(ui)).textures_delta.clear();
        let click = |app: &mut App, button: &str| {
            crate::icons::SEEN.with(|s| s.borrow_mut().clear());
            frame(app, vec![]);
            frame(app, vec![]);
            let at = crate::icons::SEEN.with(|s| s.borrow().iter().rev().find(|(n, _)| n == &format!("button {button}")).map(|(_, r)| r.center())).expect("the question is drawn");
            let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            frame(app, vec![egui::Event::PointerMoved(at), press(true)]);
            frame(app, vec![press(false)]);
        };
        let added = |sent: &std::sync::mpsc::Receiver<Cmd>| sent.try_iter().filter_map(|m| if let Cmd::AddMember { channel, user, .. } = m { Some((channel, user.id)) } else { None }).collect::<Vec<_>>();
        click(&mut app, "Cancel");
        assert!(added(&sent).is_empty() && app.details.as_ref().is_some_and(|d| d.adding.is_none()), "no: nothing is sent and the window stays");
        app.details.as_mut().unwrap().adding = Some(me("u9", "zed"));
        click(&mut app, "Add to channel");
        assert_eq!(added(&sent), [(c.id, "u9".to_string())]);
        assert!(app.details.as_ref().is_some_and(|d| d.member_busy && d.adding.is_none()));
    }

    #[test]
    fn the_confirmed_conversion_is_not_changed_by_later_typing() {
        let mut g = GroupForm { name: " Plans ".into(), url: "plans".into(), ..Default::default() };
        let m = group_manage(&g, &("t1".into(), "One".into()));
        (g.name, g.url, g.team) = ("Other".into(), "other".into(), 1);
        let Manage::Group { team, name, display, text } = m else { panic!("not a group conversion") };
        assert_eq!((team.as_str(), name.as_str(), display.as_str()), ("t1", "plans", "Plans"));
        assert!(text.contains("# Plans (web name plans) in the team One?"));
    }

    #[test]
    fn a_list_refresh_during_a_conversion_keeps_the_group_and_its_draft() {
        let mut app = crate::demo::app(&egui::Context::default(), "main");
        (app.me, *app.channels, app.logged_in) = (Some(crate::demo::me()), crate::demo::channels(), true);
        let group: Channel = serde_json::from_value(serde_json::json!({"id": "g1", "display_name": "a, b", "name": "x", "type": "G"})).unwrap();
        let rest = app.channels.clone();
        let with: Vec<Channel> = rest.iter().cloned().chain([group.clone()]).collect();
        app.drafts.others.insert("g1".into(), "unsent".into());
        app.chan.converting.insert("g1".into(), false);
        app.on_channels(with.clone()); // an older answer
        app.on_channels(rest.clone()); // the server has moved it
        assert!(app.channels.iter().any(|c| c.id == "g1"), "kept while the request runs");
        app.on_group_converted("g1".into(), 1, "other-team".into(), Ok(Channel { kind: "P".into(), ..group.clone() }));
        app.on_channels(with); // a late answer from before the conversion
        app.on_channels(rest);
        assert!(!app.channels.iter().any(|c| c.id == "g1"));
        assert_eq!(app.drafts.others.get("g1").map(String::as_str), Some("unsent"));
        app.on_channels(vec![Channel { kind: "P".into(), ..group }]); // its new team lists it
        assert!(app.chan.converting.is_empty());
    }

    #[test]
    fn kinds_have_names() {
        assert_eq!([kind_text("O"), kind_text("P"), kind_text("D"), kind_text("G"), kind_text("?")], ["Public channel", "Private channel", "Direct message", "Group message", "Channel"]);
    }

    #[test]
    fn load_more_is_not_offered_when_everyone_is_listed() {
        assert!(!may_have_more(false, 0, 10));
        assert!(may_have_more(true, 0, 200), "no count: ask and see");
        assert!(may_have_more(true, 201, 200));
        assert!(!may_have_more(true, 200, 200));
        assert!(may_have_more(true, 200, 190), "deactivated members fill the page but are not counted");
    }

    #[test]
    fn people_who_come_and_go_are_read_again_now_and_then() {
        let mut app = crate::demo::app(&egui::Context::default(), "main");
        (app.me, *app.channels, app.logged_in, app.now) = (Some(crate::demo::me()), crate::demo::channels(), true, 100.0);
        let ch = app.channels.iter().find(|c| c.kind == "O").cloned().unwrap();
        app.current = Some(ch.id.clone());
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        app.open_details();
        let asked = || sent.try_iter().filter(|c| matches!(c, Cmd::Details { .. })).count();
        let answer = |app: &mut App, names: &[&str]| {
            let users: Vec<Me> = names.iter().map(|n| me(n, n)).collect();
            let roster = Roster::new(&ids(names), users, names.len() as i64, MEMBERS_PAGE);
            let seq = app.details.as_ref().unwrap().seq;
            app.on_details(ch.id.clone(), seq, Ok(Loaded { channel: ch.clone(), roster, teams: None }));
        };
        assert_eq!(asked(), 1);
        app.details_stale(&ch.id);
        app.now += 10.0;
        app.details_tick();
        assert_eq!(asked(), 0, "an answer is due");
        answer(&mut app, &["ann"]);
        app.details.as_mut().unwrap().header = "half typed".into();
        app.details_stale("another channel");
        app.details_tick();
        assert_eq!(asked(), 1, "it may be older than the event");
        answer(&mut app, &["ann", "bob"]);
        for _ in 0..50 {
            app.details_stale(&ch.id);
            app.details_tick();
        }
        assert_eq!(asked(), 0, "many at once");
        app.now += RELOAD_EVERY;
        app.details_tick();
        app.details_tick();
        assert_eq!(asked(), 1);
        answer(&mut app, &["bob"]);
        let d = app.details.as_ref().unwrap();
        assert_eq!((d.header.as_str(), d.roster.as_ref().unwrap().as_ref().unwrap().rows.len()), ("half typed", 1));
        app.now += RELOAD_EVERY;
        app.details_stale("another channel");
        app.details_tick();
        assert_eq!(asked(), 0);
        // five pages are five requests, so five times the wait
        app.details.as_mut().unwrap().pages = 5;
        app.now += RELOAD_EVERY * 3.0; // 12 s after the last question: under 15
        app.details_stale(&ch.id);
        app.details_tick();
        assert_eq!(asked(), 0);
        app.now += RELOAD_EVERY;
        app.details_tick();
        assert_eq!(asked(), 1);
        answer(&mut app, &["bob"]);
        app.details.as_mut().unwrap().pages = 1;
        app.now += RELOAD_EVERY;
        // the server's events: only the ones about this channel
        for (channel, want) in [(Some("another"), 0), (None, 0), (Some(ch.id.as_str()), 1)] {
            app.on_window_event(Evt::ChannelsStale(None, None, channel.map(String::from), false));
            app.details_tick();
            assert_eq!(asked(), want, "{channel:?}");
        }
    }

    #[test]
    fn my_role_in_the_open_window_is_asked_for_now_and_then_until_it_is_known() {
        let mut app = crate::demo::app(&egui::Context::default(), "main");
        (app.me, *app.channels, app.logged_in, app.now) = (Some(crate::demo::me()), crate::demo::channels(), true, 100.0);
        let id = app.channels.iter().find(|c| c.kind == "O").unwrap().id.clone();
        app.current = Some(id.clone());
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        let asked = || sent.try_iter().filter_map(|c| if let Cmd::Rights { seq, .. } = c { Some(seq) } else { None }).collect::<Vec<_>>();
        let admin = crate::history::Rights { known: true, member_roles: true, ..Default::default() };
        let answer = |app: &mut App, seq, r| app.on_rights(seq, app.my_id().to_string(), id.clone(), r);
        app.open_details();
        let first = asked();
        assert_eq!(first.len(), 1);
        for _ in 0..200 {
            app.now += 0.1;
            app.details_role(&id);
            app.details_tick();
        }
        assert!(asked().is_empty(), "an answer is due");
        answer(&mut app, first[0], Ok(admin));
        app.details_tick();
        let again = asked();
        assert_eq!(again.len(), 1, "that one may be older than the last event");
        answer(&mut app, again[0], Ok(admin));
        // 200 events in 20 seconds, each question answered at once
        let mut n = 0;
        for _ in 0..200 {
            app.now += 0.1;
            app.details_role(&id);
            app.details_tick();
            for seq in asked() {
                n += 1;
                answer(&mut app, seq, Ok(admin));
            }
        }
        assert!((5..=7).contains(&n), "{n}");
        // no longer an admin, and the question fails: asked until it is answered
        app.now += RELOAD_EVERY;
        app.details_tick();
        let failed = asked();
        answer(&mut app, failed[0], Err("500".into()));
        app.details_tick();
        assert!(asked().is_empty(), "not at once");
        app.now += RIGHTS_RETRY;
        app.details_tick();
        let retried = asked();
        answer(&mut app, retried[0], Ok(Default::default()));
        app.now += 60.0;
        app.details_tick();
        assert!(asked().is_empty() && !app.history.rights[&id].1.member_roles);
        // with the window closed nothing is asked, but the next opening does
        app.details = None;
        app.details_role(&id);
        app.details_tick();
        assert!(asked().is_empty());
        app.open_details();
        assert_eq!(asked().len(), 1);
    }

    #[test]
    fn a_save_asks_for_the_details_again() {
        let mut app = crate::demo::app(&egui::Context::default(), "main");
        let ctx = app.ctx.clone();
        for _ in 0..8 {
            ctx.run_ui(Default::default(), |ui| app.main_ui(ui)).textures_delta.clear();
        }
        app.open_details();
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        let (id, win, first) = app.details.as_ref().map(|d| (d.id.clone(), d.win, d.seq)).unwrap();
        let ch = app.channels.iter().find(|c| c.id == id).cloned().unwrap();
        for converted in [false, true] {
            if converted {
                app.on_converted(id.clone(), win, Ok(ch.clone()));
            } else {
                app.on_patched(id.clone(), win, Ok(ch.clone()));
            }
            let now = app.details.as_ref().unwrap().seq;
            assert!(now > first, "not a number no answer carries");
            assert!(sent.try_iter().any(|c| matches!(c, Cmd::Details { seq, .. } if seq == now)));
        }
    }
}
