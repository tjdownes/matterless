// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The "Channel details" window (spec 032): name, type, header, purpose, members; edit header and purpose, add and remove people in public
//! and private channels. The pure rules are at the top, with tests; the window is an `impl App` block.

use super::*;
use std::time::Duration;

/// How long the people box must be still before the server is asked.
const DEBOUNCE: f64 = 0.35;
/// Members listed (and asked for) at most; the rest are only counted.
pub const MEMBERS_MAX: usize = 200;
pub const HEADER_MAX: usize = 1024;
pub const PURPOSE_MAX: usize = 250;

/// Text from the server on one line: whitespace runs become one space, control and invisible characters go, cut to `max` characters.
pub fn one_line(s: &str, max: usize) -> String {
    clean_to(&s.split_whitespace().collect::<Vec<_>>().join(" "), max)
}

/// A header for the edit box: line breaks kept, every line cleaned, at most `HEADER_MAX` characters.
fn clean_header(s: &str) -> String {
    let t = s.lines().map(|l| clean_to(l, HEADER_MAX)).collect::<Vec<_>>().join("\n");
    t.trim().chars().take(HEADER_MAX).collect()
}

/// What the top bar shows after the channel name: the header if there is one, else the purpose; one line, cleaned.
pub fn top_text(c: &Channel) -> String {
    let h = one_line(&c.header, 300);
    if h.is_empty() { one_line(&c.purpose, 300) } else { h }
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
}

fn person(id: String, username: &str) -> Person {
    let name = clean_name(username);
    Person { id, name: if name.trim().is_empty() { "(no name)".into() } else { name } }
}

/// The people of a channel as listed: sorted by name, at most `MEMBERS_MAX` shown, and how many there are in all.
#[derive(Default, Debug, PartialEq)]
pub struct Roster {
    pub rows: Vec<Person>,
    pub count: i64,
}

impl Roster {
    /// `ids` are the members the server listed, `users` the answer for their names (users that are not in `ids`, unsafe ids and repeats are
    /// dropped), `count` the member count the server gave (0 = unknown).
    pub fn new(ids: &[String], users: Vec<Me>, count: i64, cap: usize) -> Self {
        let want: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut seen = HashSet::new();
        let mut rows: Vec<Person> = users.into_iter().filter(|u| want.contains(u.id.as_str()) && safe_id(&u.id).is_ok() && seen.insert(u.id.clone())).map(|u| person(u.id.clone(), &u.username)).collect();
        rows.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
        rows.truncate(cap);
        Self { rows, count: count.max(want.len() as i64) }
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
}

/// Channel, members and their names. Runs on its own thread.
pub fn load(c: &Client, id: &str) -> Result<Loaded, String> {
    let run = || -> Result<Loaded, Box<dyn std::error::Error>> {
        let channel = c.channel(id)?;
        let (mut ids, count) = c.channel_members(id, MEMBERS_MAX)?;
        ids.retain(|i| safe_id(i).is_ok());
        let mut users = vec![];
        for chunk in ids.chunks(100) {
            users.extend(c.users_by_ids(chunk)?);
        }
        Ok(Loaded { channel, roster: Roster::new(&ids, users, count, MEMBERS_MAX) })
    };
    run().map_err(|e| e.to_string())
}

/// A change waiting for the user's "Confirm" (shown inline in the window).
enum Manage {
    /// The patch body, and the confirmation text.
    Rename(serde_json::Value, String),
    /// Make the channel private (`true`) or public.
    Convert(bool),
}

pub struct Details {
    id: String,
    /// Number of this window: answers of a save or member change started in an earlier window are dropped.
    win: u64,
    /// Answers of older loads (this window or an earlier one) carry another number and are dropped.
    seq: u64,
    roster: Option<Result<Roster, String>>,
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
    confirm_remove: Option<Person>,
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
            confirm_remove: None,
        });
        self.load_details();
    }

    /// Screenshot scenes: the window as if the server had answered.
    pub(crate) fn demo_details(&mut self, users: Vec<Me>) {
        let Some(d) = self.details.as_mut() else { return };
        let ids: Vec<String> = users.iter().map(|u| u.id.clone()).collect();
        d.roster = Some(Ok(Roster::new(&ids, users, 0, MEMBERS_MAX)));
        (d.header, d.purpose, d.edit_ready) = ("Sprint 42 board: https://example.com/board".into(), "Where engineering talks".into(), true);
    }

    fn load_details(&mut self) {
        self.details_seq += 1;
        let seq = self.details_seq;
        if let Some(d) = self.details.as_mut() {
            d.seq = seq;
            let id = d.id.clone();
            self.cmd(Cmd::Details { id, seq });
        }
    }

    pub fn on_details(&mut self, id: String, seq: u64, result: Result<Loaded, String>) {
        let Some(d) = self.details.as_mut().filter(|d| d.id == id && d.seq == seq) else { return };
        match result {
            Err(e) => {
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
                if let Some(c) = self.channels.iter_mut().find(|c| c.id == id) {
                    (c.header, c.purpose, c.display_name, c.name, c.kind) = (l.channel.header, l.channel.purpose, l.channel.display_name, l.channel.name, l.channel.kind);
                    self.chan_rev = self.chan_rev.wrapping_add(1);
                }
                let ids: Vec<String> = l.roster.rows.iter().map(|r| r.id.clone()).collect();
                d.roster = Some(Ok(l.roster));
                if !ids.is_empty() {
                    self.cmd(Cmd::Statuses(ids));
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
                    d.seq = 0; // a load that started before the save must not bring the old text back
                }
            }
        }
    }

    /// The server's version of a channel replaces the sidebar's copy (names, type, header, purpose).
    fn apply_channel(&mut self, ch: &Channel) {
        if let Some(c) = self.channels.iter_mut().find(|c| c.id == ch.id) {
            (c.header, c.purpose, c.display_name, c.name, c.kind) = (ch.header.clone(), ch.purpose.clone(), ch.display_name.clone(), ch.name.clone(), ch.kind.clone());
            self.chan_rev = self.chan_rev.wrapping_add(1);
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
                        d.seq = 0;
                    }
                    None => self.status = note.into(),
                }
                self.chan_owed = true; // the sidebar's grouping may change; the refetch is coalesced with the server's event
            }
        }
    }

    /// An add or remove finished.
    pub fn on_member_done(&mut self, channel: String, win: u64, user: Me, add: bool, error: Option<String>) {
        if !self.logged_in {
            return;
        }
        let verb = if add { "add" } else { "remove" };
        let who = clean_name(&user.username);
        let Some(d) = self.details.as_mut().filter(|d| d.id == channel && d.win == win) else {
            if let Some(e) = error {
                self.status = clean_to(&format!("Could not {verb} {who}: {e}"), 240);
            }
            return;
        };
        d.member_busy = false;
        match error {
            Some(e) => d.member_error = clean_to(&format!("Could not {verb} {who}: {e}"), 240),
            None => {
                d.member_error.clear();
                if let Some(Ok(r)) = d.roster.as_mut() {
                    if add { r.add(person(user.id, &user.username)) } else { r.remove(&user.id) }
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
        let Some(mut d) = self.details.take() else { return };
        let Some(ch) = self.channels.iter().find(|c| c.id == d.id).cloned() else { return }; // the channel is gone (archived, left): close
        let (me, now) = (self.my_id().to_string(), self.now);
        let editable = ch.kind == "O" || ch.kind == "P";
        let title = format!("{} {}", if ch.kind == "D" { "@" } else { "#" }, clean_name(&self.label(&ch)));
        let q = d.add_q.trim().to_string();
        if q.chars().count() < 2 {
            d.add_asked.clear();
            d.found.clear();
        } else if q != d.add_asked && now - d.changed_at >= DEBOUNCE {
            d.add_asked = q.clone();
            self.cmd(Cmd::Search(q.clone()));
        }
        if q != d.add_asked && q.chars().count() >= 2 {
            ui.ctx().request_repaint_after(Duration::from_millis(400));
        }
        let (mut save, mut retry, mut cancel_remove) = (false, false, false);
        let mut ask_remove: Option<Person> = None;
        let mut view_profile: Option<String> = None;
        let mut do_remove: Option<Person> = None;
        let mut add: Option<Me> = None;
        let (mut ask_manage, mut cancel_manage, mut confirm_manage) = (None::<Manage>, false, false);
        let presence = &self.presence;
        let resp = crate::motion::modal(ui.ctx(), ui.make_persistent_id("details"))
            .frame(egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border)).corner_radius(12).inner_margin(Margin::same(16)))
            .show(ui.ctx(), |ui| {
                ui.set_width(540.0);
                let room = (ui.ctx().content_rect().height() - 120.0).max(200.0);
                egui::ScrollArea::vertical().max_height(room).auto_shrink([false, true]).show(ui, |ui| {
                ui.label(RichText::new(title).strong().size(17.0).color(pal().text));
                let count = match &d.roster {
                    Some(Ok(r)) => format!(" · {} members", r.count),
                    _ => String::new(),
                };
                ui.label(RichText::new(format!("{}{count}", kind_text(&ch.kind))).size(12.5).color(pal().faint));
                ui.add_space(8.0);
                if editable {
                    ui.label(RichText::new("Header").color(pal().muted));
                    ui.add_enabled_ui(d.edit_ready && !d.saving, |ui| {
                        ui.add(egui::TextEdit::multiline(&mut d.header).char_limit(HEADER_MAX).desired_rows(3).desired_width(f32::INFINITY).hint_text("No header"));
                        ui.label(RichText::new("Purpose").color(pal().muted));
                        ui.add(egui::TextEdit::singleline(&mut d.purpose).char_limit(PURPOSE_MAX).desired_width(f32::INFINITY).hint_text("No purpose"));
                    });
                    ui.horizontal(|ui| {
                        let go = egui::Button::new(RichText::new(if d.saving { "Working…" } else { "Save" }).color(pal().on_accent).strong()).fill(pal().accent);
                        let changed = patch_body(&d.orig_header, &d.orig_purpose, &d.header, &d.purpose).is_some();
                        save = ui.add_enabled(changed && !d.saving, go).clicked();
                        match &d.edit_note {
                            Ok(t) => drop(ui.label(RichText::new(t).size(12.5).color(pal().muted))),
                            Err(e) => drop(ui.colored_label(pal().error, e)),
                        }
                    });
                } else {
                    let h = one_line(&ch.header, 400);
                    ui.label(RichText::new(if h.is_empty() { "No header".to_string() } else { h }).color(pal().body));
                }
                ui.add_space(8.0);
                ui.separator();
                ui.label(RichText::new("Members").strong().color(pal().text));
                match &d.roster {
                    None => drop(ui.label(RichText::new("Loading…").color(pal().faint))),
                    Some(Err(e)) => {
                        ui.colored_label(pal().error_soft, format!("Could not load the members: {e}"));
                        retry = ui.button("Try again").clicked();
                    }
                    Some(Ok(r)) => {
                        egui::ScrollArea::vertical().max_height(220.0).auto_shrink([false, true]).show(ui, |ui| {
                            for p in &r.rows {
                                ui.horizontal(|ui| {
                                    let (rect, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                                    let (c, dot) = (rect.center(), ui.painter());
                                    match presence.get(&p.id) {
                                        Some(Presence::Online) => drop(dot.circle_filled(c, 4.5, pal().online)),
                                        Some(Presence::Away) => drop(dot.circle_filled(c, 4.5, pal().away)),
                                        Some(Presence::Dnd) => drop(dot.circle_filled(c, 4.5, pal().busy)),
                                        Some(Presence::Offline) => drop(dot.circle_stroke(c, 4.0, Stroke::new(1.5, pal().faint))),
                                        None => {}
                                    }
                                    let who = ui.add(egui::Label::new(RichText::new(&p.name).color(pal().text)).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("View profile");
                                    who.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("View profile of {}", p.name)));
                                    if who.clicked() {
                                        view_profile = Some(p.id.clone());
                                    }
                                    if p.id == me {
                                        ui.label(RichText::new("(you)").size(12.0).color(pal().faint));
                                    } else if editable {
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            if ui.add_enabled(!d.member_busy, egui::Button::new("Remove")).clicked() {
                                                ask_remove = Some(p.clone());
                                            }
                                        });
                                    }
                                });
                            }
                        });
                        if r.hidden() > 0 {
                            ui.label(RichText::new(format!("Showing {} of {} members.", r.rows.len(), r.count)).size(12.0).color(pal().faint));
                        }
                    }
                }
                if let Some(p) = &d.confirm_remove {
                    ui.add_space(4.0);
                    ui.label(RichText::new(format!("Remove {} from {}?", p.name, ch_name(&ch))).strong().color(pal().text));
                    ui.label(RichText::new(if ch.kind == "P" { "It is private: they can only come back if someone adds them again." } else { "They can join again, since it is public." }).size(12.5).color(pal().muted));
                    ui.horizontal(|ui| {
                        cancel_remove = ui.button("Cancel").clicked();
                        let go = egui::Button::new(RichText::new("Remove").color(Color32::WHITE).strong()).fill(Color32::from_rgb(0xc0, 0x39, 0x2b));
                        if ui.add_enabled(!d.member_busy, go).clicked() {
                            do_remove = Some(p.clone());
                        }
                    });
                }
                if editable {
                    ui.add_space(6.0);
                    ui.separator();
                    ui.label(RichText::new("Name and type").strong().color(pal().text));
                    ui.add_enabled_ui(d.edit_ready && !d.saving, |ui| {
                        ui.label(RichText::new("Display name").color(pal().muted));
                        ui.add(egui::TextEdit::singleline(&mut d.display).char_limit(64).desired_width(f32::INFINITY));
                        ui.label(RichText::new("Web name (in the channel's address)").color(pal().muted));
                        ui.add_enabled(ch.name != "town-square", egui::TextEdit::singleline(&mut d.name).char_limit(64).desired_width(f32::INFINITY));
                    });
                    let rename = crate::channels::rename_body(&d.orig_display, &d.orig_name, &d.display, &d.name);
                    ui.horizontal(|ui| {
                        if ui.add_enabled(matches!(rename, Ok(Some(_))) && !d.saving, egui::Button::new("Rename…")).clicked()
                            && let Ok(Some(body)) = &rename
                        {
                            let mut t = format!("Rename # {} to # {}?", d.orig_display, d.display.trim());
                            if body.get("name").is_some() {
                                t += &format!(" Its web name changes from {} to {}, so old links to it stop working.", d.orig_name, d.name.trim());
                            }
                            ask_manage = Some(Manage::Rename(body.clone(), t));
                        }
                        if ch.name != "town-square" {
                            let to_private = ch.kind == "O";
                            if ui.add_enabled(!d.saving, egui::Button::new(if to_private { "Make private…" } else { "Make public…" })).clicked() {
                                ask_manage = Some(Manage::Convert(to_private));
                            }
                        }
                    });
                    if let Err(e) = &rename
                        && (d.display != d.orig_display || d.name != d.orig_name)
                    {
                        ui.label(RichText::new(e).size(12.0).color(pal().error_soft));
                    }
                    match &d.manage_note {
                        Ok(t) if !t.is_empty() => drop(ui.label(RichText::new(t).size(12.5).color(pal().muted))),
                        Err(e) => drop(ui.colored_label(pal().error, e)),
                        _ => {}
                    }
                    if let Some(m) = &d.manage {
                        ui.add_space(4.0);
                        let (text, label) = match m {
                            Manage::Rename(_, t) => (t.clone(), "Rename channel"),
                            Manage::Convert(true) => (format!("Make {} private? It leaves the channel browser and only people in it can find it. Members stay members.", ch_name(&ch)), "Make private"),
                            Manage::Convert(false) => (format!("Make {} public? Anyone on the team can then find it, join it and read its history.", ch_name(&ch)), "Make public"),
                        };
                        ui.label(RichText::new(text).strong().color(pal().text));
                        ui.horizontal(|ui| {
                            cancel_manage = ui.button("Cancel").clicked();
                            let go = egui::Button::new(RichText::new(label).color(Color32::WHITE).strong()).fill(Color32::from_rgb(0xc0, 0x39, 0x2b));
                            confirm_manage = ui.add_enabled(!d.saving, go).clicked();
                        });
                    }
                    ui.add_space(6.0);
                    ui.separator();
                    ui.label(RichText::new("Add people").strong().color(pal().text));
                    let r = ui.add(egui::TextEdit::singleline(&mut d.add_q).char_limit(64).desired_width(f32::INFINITY).hint_text("Search people by name…"));
                    if r.changed() {
                        d.changed_at = now;
                        d.found.clear(); // results for older words must not be clickable
                    }
                    let listed: HashSet<&str> = match &d.roster {
                        Some(Ok(r)) => r.rows.iter().map(|p| p.id.as_str()).collect(),
                        _ => HashSet::new(),
                    };
                    for u in d.found.iter().filter(|u| u.id != me && !listed.contains(u.id.as_str()) && safe_id(&u.id).is_ok()).take(6) {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(clean_name(&u.username)).color(pal().text));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.add_enabled(!d.member_busy, egui::Button::new("Add")).clicked() {
                                    add = Some(u.clone());
                                }
                            });
                        });
                    }
                }
                if !d.member_error.is_empty() {
                    ui.colored_label(pal().error, &d.member_error);
                }
                ui.add_space(6.0);
                if editable {
                    ui.label(RichText::new("Editing, adding and removing people need permission in this channel; if the server refuses, its reason is shown.").size(12.0).color(pal().faint));
                } else {
                    ui.label(RichText::new("The people of a direct or group message cannot be changed here.").size(12.0).color(pal().faint));
                }
                ui.label(RichText::new("Esc to close").size(12.0).color(pal().faint));
                });
            });
        if save && let Some(body) = patch_body(&d.orig_header, &d.orig_purpose, &d.header, &d.purpose) {
            (d.saving, d.edit_note, d.pending_names) = (true, Ok(String::new()), false);
            d.manage_note = Ok(String::new());
            self.cmd(Cmd::Patch { id: d.id.clone(), win: d.win, body });
        }
        if ask_manage.is_some() {
            d.manage = ask_manage;
        }
        if cancel_manage {
            d.manage = None;
        }
        if confirm_manage && !d.saving && let Some(m) = d.manage.take() {
            (d.saving, d.manage_note) = (true, Ok(String::new()));
            match m {
                Manage::Rename(body, _) => {
                    d.pending_names = true;
                    self.cmd(Cmd::Patch { id: d.id.clone(), win: d.win, body });
                }
                Manage::Convert(private) => self.cmd(Cmd::Privacy { id: d.id.clone(), win: d.win, private }),
            }
        }
        if retry {
            d.roster = None;
            self.details = Some(d);
            self.load_details();
            return;
        }
        if let Some(id) = view_profile {
            self.open_profile(id);
        }
        if ask_remove.is_some() {
            d.confirm_remove = ask_remove;
        }
        if cancel_remove {
            d.confirm_remove = None;
        }
        if let Some(p) = do_remove {
            (d.member_busy, d.member_error, d.confirm_remove) = (true, String::new(), None);
            self.cmd(Cmd::RemoveMember { channel: d.id.clone(), win: d.win, user: Me { id: p.id, username: p.name, ..Default::default() } });
        }
        if let Some(u) = add {
            (d.member_busy, d.member_error) = (true, String::new());
            self.cmd(Cmd::AddMember { channel: d.id.clone(), win: d.win, user: u });
        }
        if !resp.should_close() {
            self.details = Some(d);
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
        assert_eq!(top_text(&c), ""); // a server without header or purpose
        c.purpose = "the purpose".into();
        assert_eq!(top_text(&c), "the purpose");
        c.header = "  the\nheader ".into();
        assert_eq!(top_text(&c), "the header");
    }

    #[test]
    fn kinds_have_names() {
        assert_eq!([kind_text("O"), kind_text("P"), kind_text("D"), kind_text("G"), kind_text("?")], ["Public channel", "Private channel", "Direct message", "Group message", "Channel"]);
    }
}
