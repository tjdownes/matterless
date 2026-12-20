// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Browse, create, join, leave and archive channels; start group messages (spec 023). The pure rules are at the top, with tests; the
//! windows are `impl App` blocks (this module is a child of the crate root, so it can reach `App`'s private fields).

use super::*;
use std::time::Duration;

/// How long the filter / people box must be still before the server is asked.
const DEBOUNCE: f64 = 0.35;
/// People in a group message besides me.
const GROUP_MAX: usize = 7;

/// The URL name (`name` in the API) for a display name: lowercase `a-z 0-9 _ -`, every other run of characters (spaces, punctuation,
/// accents, other scripts) becomes one `-`, no leading or trailing `-`/`_`, at most 64 characters, at least 2. `None` when nothing usable is left
/// (an all-symbol or non-Latin name): the caller then makes up a name, as the web client does.
fn slug(display: &str) -> Option<String> {
    let mut out = String::new();
    for c in display.trim().chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let cut = |s: &str| s.trim_matches(['-', '_']).to_string();
    let mut s = cut(&out);
    s.truncate(64); // all ASCII by now
    let s = cut(&s);
    (s.len() >= 2).then_some(s)
}

/// A made-up URL name for a display name `slug` cannot use. Collisions are possible only in the same nanosecond and the server refuses them.
fn made_up_name() -> String {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("channel-{n:x}")
}

/// One public channel in the browser, with server text already cleaned.
#[derive(Clone, Debug, PartialEq)]
pub struct ChanRow {
    pub id: String,
    pub title: String,
    pub purpose: String,
}

/// The server's answer as rows: public channels only, ids that are safe in a URL, each channel once, sorted by name, at most `BROWSE_MAX`.
fn browse_rows(list: Vec<Channel>) -> Vec<ChanRow> {
    let mut seen = HashSet::new();
    let mut rows: Vec<ChanRow> = list
        .into_iter()
        .filter(|c| c.kind == "O" && safe_id(&c.id).is_ok() && seen.insert(c.id.clone()))
        .map(|c| ChanRow { title: clean_to(if c.display_name.trim().is_empty() { &c.name } else { &c.display_name }, 64), purpose: clean_to(&c.purpose.split_whitespace().collect::<Vec<_>>().join(" "), 120), id: c.id })
        .take(BROWSE_MAX)
        .collect();
    rows.sort_by_key(|r| r.title.to_lowercase());
    rows
}

/// A number nobody used before, for telling windows and requests apart.
fn next_seq() -> u64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// A display name as the server accepts it: trimmed, 2 to 64 characters.
pub fn check_display_name(s: &str) -> Result<String, String> {
    let t = s.trim();
    match t.chars().count() {
        0..=1 => Err("The display name needs at least 2 characters.".into()),
        2..=64 => Ok(t.to_string()),
        _ => Err("The display name can have at most 64 characters.".into()),
    }
}

/// A URL name as the server accepts it: 2 to 64 of `a-z 0-9 _ -`, starting and ending with a letter or digit.
pub fn check_url_name(s: &str) -> Result<String, String> {
    let t = s.trim();
    let ok = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    if !(2..=64).contains(&t.len()) {
        return Err("The web name needs 2 to 64 characters.".into());
    }
    if !t.bytes().all(|b| ok(b) || b == b'-' || b == b'_') {
        return Err("The web name can only have lowercase letters, digits, - and _.".into());
    }
    if !ok(t.as_bytes()[0]) || !ok(t.as_bytes()[t.len() - 1]) {
        return Err("The web name must start and end with a letter or digit.".into());
    }
    Ok(t.to_string())
}

/// The body of a rename: only the names that changed, `None` when neither did, an error when one is not acceptable.
pub fn rename_body(old_display: &str, old_name: &str, display: &str, name: &str) -> Result<Option<serde_json::Value>, String> {
    let mut m = serde_json::Map::new();
    if display.trim() != old_display.trim() {
        m.insert("display_name".into(), check_display_name(display)?.into());
    }
    if name.trim() != old_name.trim() {
        m.insert("name".into(), check_url_name(name)?.into());
    }
    Ok((!m.is_empty()).then_some(serde_json::Value::Object(m)))
}

/// One archived channel in the browser, with server text already cleaned.
#[derive(Clone, Debug, PartialEq)]
pub struct ArchRow {
    pub id: String,
    pub title: String,
    /// Cleaned web name.
    pub name: String,
    pub private: bool,
}

/// The server's archived channels as rows: public and private ones, safe ids, each once, sorted by name, at most `BROWSE_MAX`.
fn archived_rows(list: Vec<Channel>) -> Vec<ArchRow> {
    let mut seen = HashSet::new();
    let mut rows: Vec<ArchRow> = list
        .into_iter()
        .filter(|c| (c.kind == "O" || c.kind == "P") && safe_id(&c.id).is_ok() && seen.insert(c.id.clone()))
        .map(|c| ArchRow { title: clean_to(if c.display_name.trim().is_empty() { &c.name } else { &c.display_name }, 64), name: clean_to(&c.name, 64), private: c.kind == "P", id: c.id })
        .take(BROWSE_MAX)
        .collect();
    rows.sort_by_key(|r| r.title.to_lowercase());
    rows
}

/// Where to go after leaving `leaving`: town square if it is there, else the first public channel, private channel, or anything else.
fn next_after_leave(channels: &[Channel], leaving: &str) -> Option<String> {
    let rank = |c: &Channel| match (c.name.as_str(), c.kind.as_str()) {
        ("town-square", _) => 0,
        (_, "O") => 1,
        (_, "P") => 2,
        _ => 3,
    };
    channels.iter().filter(|c| c.id != leaving).min_by_key(|c| (rank(c), c.display_name.to_lowercase())).map(|c| c.id.clone())
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ChanAct {
    Join,
    Create,
    Leave,
    Archive,
    Group,
    Restore,
}

impl ChanAct {
    fn verb(self) -> &'static str {
        match self {
            Self::Join => "join the channel",
            Self::Create => "create the channel",
            Self::Leave => "leave the channel",
            Self::Archive => "archive the channel",
            Self::Group => "start the group message",
            Self::Restore => "restore the channel",
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Mode {
    #[default]
    Browse,
    Create,
    Group,
    Archived,
}

/// The "Browse channels" window: three tabs sharing one state.
#[derive(Default)]
pub struct ChanDlg {
    mode: Mode,
    focus: bool,
    /// An action is in flight: its buttons are off until the answer (or error) arrives.
    busy: bool,
    error: String,
    /// When the filter or people box last changed (egui clock).
    changed_at: f64,
    query: String,
    /// (team, terms) of the browse request in flight or answered: an answer for anything else is dropped.
    asked: (String, String),
    list: Option<Result<Vec<ChanRow>, String>>,
    name: String,
    purpose: String,
    private: bool,
    people_q: String,
    people_asked: String,
    people: Vec<Me>,
    chosen: Vec<Me>,
    /// Archived channels of this team (asked once per visit to the tab) and the one waiting for "Restore" to be confirmed.
    arch: Option<Result<Vec<ArchRow>, String>>,
    arch_asked: String,
    /// Number of the archived-list request in flight (an older answer is dropped) and of this window (a restore answer for another is dropped).
    arch_seq: u64,
    win: u64,
    confirm_restore: Option<String>,
}

/// The leave / archive confirmation.
pub struct ChanConfirm {
    id: String,
    /// Cleaned display name.
    name: String,
    private: bool,
    archive: bool,
    /// Archiving asks for the name to be typed.
    typed: String,
    busy: bool,
    error: String,
}

impl App {
    pub fn chan_modal(&self) -> bool {
        // (the About window and the category name dialog count too: they are modal windows and every modal guard asks this)
        self.chans.is_some() || self.confirm_chan.is_some() || self.about || self.details.is_some() || self.cats_modal() || self.teams_dlg.is_some() || self.confirm_team.is_some()
    }

    pub fn open_chans(&mut self) {
        self.chans = Some(ChanDlg { focus: true, win: next_seq(), ..Default::default() });
    }

    pub fn ask_leave(&mut self, id: String, name: String, private: bool, archive: bool) {
        self.confirm_chan = Some(ChanConfirm { id, name, private, archive, typed: String::new(), busy: false, error: String::new() });
    }

    /// The answer to a browse request (dropped unless it is for what the window asks now).
    pub fn on_browse(&mut self, team: String, term: String, result: Result<Vec<Channel>, String>) {
        if let Some(d) = self.chans.as_mut().filter(|d| d.asked == (team.clone(), term.clone())) {
            d.list = Some(result.map(browse_rows).map_err(|e| clean_to(&e, 200)));
        }
    }

    /// A restore finished (dropped unless this window asked for it).
    pub fn on_restored(&mut self, team: String, id: String, win: u64, result: Result<Channel, String>) {
        if !self.logged_in {
            return;
        }
        let shown = self.chans.as_ref().is_some_and(|d| d.win == win);
        match result {
            Err(e) => {
                let e = clean_to(&format!("Could not restore the channel: {e}"), 240);
                match self.chans.as_mut().filter(|_| shown) {
                    Some(d) => (d.busy, d.error) = (false, e),
                    None => self.status = e,
                }
            }
            Ok(c) => {
                let name = clean_to(if c.display_name.is_empty() { &c.name } else { &c.display_name }, 64);
                if let Some(d) = self.chans.as_mut().filter(|_| shown) {
                    d.busy = false;
                    d.confirm_restore = None;
                    if let Some(Ok(rows)) = d.arch.as_mut() {
                        rows.retain(|r| r.id != id);
                    }
                    d.arch_asked.clear(); // an answer still on its way may list the channel: ask again
                }
                self.status = format!("Restored # {name}. It is back in the sidebar if you are a member.");
                if self.team_id() == Some(team.as_str()) {
                    self.chan_owed = true;
                }
            }
        }
    }

    /// At most one channel-list refetch a second, however many channel events arrive.
    pub fn chan_refetch_tick(&mut self, ctx: &egui::Context) {
        if !self.chan_owed {
            return;
        }
        if !self.logged_in {
            self.chan_owed = false;
        } else if self.now - self.chan_fetched_at >= 1.0 {
            self.chan_owed = false;
            self.chan_fetched_at = self.now;
            if let Some(t) = self.team_id().map(String::from) {
                self.cmd(Cmd::Channels(t));
            }
        } else {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    /// The answer to an archived-channels request (dropped unless the window is still asking for that team).
    pub fn on_archived(&mut self, team: String, seq: u64, result: Result<Vec<Channel>, String>) {
        if let Some(d) = self.chans.as_mut().filter(|d| d.arch_asked == team && d.arch_seq == seq) {
            d.arch = Some(result.map(archived_rows).map_err(|e| clean_to(&e, 200)));
        }
    }

    pub fn on_people(&mut self, q: &str, users: Vec<Me>) {
        if let Some(d) = self.chans.as_mut().filter(|d| d.people_asked == q) {
            d.people = users;
        }
    }

    /// A join, create, leave, archive or group request finished.
    pub fn on_chan_done(&mut self, team: String, act: ChanAct, id: String, result: Result<Option<Channel>, String>) {
        if !self.logged_in {
            return; // an answer from a session that has ended
        }
        let here = self.team_id() == Some(team.as_str());
        match result {
            Err(e) => {
                let e = clean_to(&format!("Could not {}: {e}", act.verb()), 240);
                // each failure goes to the window that made the request, and to the status line if that is closed
                let mut shown = false;
                match act {
                    ChanAct::Join | ChanAct::Create | ChanAct::Group | ChanAct::Restore => {
                        if let Some(d) = self.chans.as_mut() {
                            (d.busy, d.error, shown) = (false, e.clone(), true);
                        }
                    }
                    ChanAct::Leave | ChanAct::Archive => {
                        if let Some(c) = self.confirm_chan.as_mut().filter(|c| c.id == id) {
                            (c.busy, c.error, shown) = (false, e.clone(), true);
                        }
                    }
                }
                if !shown {
                    self.status = e;
                }
                if act == ChanAct::Join && let Some(t) = self.team_id().map(String::from) {
                    self.cmd(Cmd::Channels(t)); // the join may have worked even though the follow-up read failed
                }
            }
            Ok(Some(c)) if here || act == ChanAct::Group => {
                if safe_id(&c.id).is_err() {
                    self.status = "The server sent an unusable channel id.".into();
                    return;
                }
                if !self.channels.iter().any(|x| x.id == c.id) {
                    self.channels.push(c.clone());
                    self.chan_rev = self.chan_rev.wrapping_add(1);
                }
                // Only a window that is still open wants the channel opened (it was closed with Esc: do not pull the user away).
                if self.chans.take().is_some() {
                    self.open_channel(c.id);
                }
                if let Some(t) = self.team_id().map(String::from) {
                    self.cmd(Cmd::Channels(t)); // the server's list decides what the sidebar shows
                }
            }
            Ok(Some(_)) => self.chans = None, // the team was switched meanwhile: the new team's list is loaded by the switch
            Ok(None) => {
                if self.confirm_chan.as_ref().is_some_and(|c| c.id == id) {
                    self.confirm_chan = None;
                }
                if !here {
                    return;
                }
                self.channels.retain(|c| c.id != id);
                self.chan_rev = self.chan_rev.wrapping_add(1);
                self.unread.remove(&id);
                if self.current.as_deref() == Some(id.as_str()) {
                    match next_after_leave(&self.channels, &id) {
                        Some(n) => self.open_channel(n),
                        None => {
                            self.drop_editor();
                            self.close_thread();
                            (self.current, self.comp) = (None, None);
                            (self.details, self.jump) = (None, None);
                            self.fl.close();
                            self.unread_state.reset(false);
                            self.posts.clear();
                            self.draft.clear();
                            self.attachments.clear();
                        }
                    }
                }
                self.close_notif_dialog_for(Some(&id));
                self.drafts.remove(&id);
                self.attach_stash.remove(&id);
                self.cmd(Cmd::Channels(team));
            }
        }
    }

    /// Ctrl/Cmd+Shift+L: browse and join public channels, create one, or start a group message.
    pub fn chans_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut d) = self.chans.take() else { return };
        let Some(team) = self.team_id().map(str::to_string) else { return };
        let (me, now) = (self.my_id().to_string(), self.now);
        let settled = now - d.changed_at >= DEBOUNCE;
        match d.mode {
            Mode::Browse => {
                let terms = d.query.trim().to_string();
                if d.asked != (team.clone(), terms.clone()) && (terms.is_empty() || settled) {
                    d.asked = (team.clone(), terms.clone());
                    d.list = None;
                    self.cmd(Cmd::BrowseChannels { team: team.clone(), term: terms });
                }
            }
            Mode::Group => {
                let q = d.people_q.trim().to_string();
                if q.chars().count() < 2 {
                    d.people_asked.clear();
                    d.people.clear();
                } else if q != d.people_asked && settled {
                    d.people_asked = q.clone();
                    self.cmd(Cmd::Search(q));
                }
            }
            Mode::Archived => {
                if d.arch_asked != team {
                    d.arch_asked = team.clone();
                    d.arch_seq = next_seq();
                    self.cmd(Cmd::ArchivedChannels { team: team.clone(), seq: d.arch_seq });
                }
            }
            Mode::Create => {}
        }
        if d.query.trim() != d.asked.1 && d.mode == Mode::Browse || d.people_q.trim() != d.people_asked && d.people_q.trim().chars().count() >= 2 && d.mode == Mode::Group {
            ui.ctx().request_repaint_after(Duration::from_millis(400)); // wake up when the debounce has passed
        }
        let joined: HashSet<&str> = self.channels.iter().map(|c| c.id.as_str()).collect();
        let mut act: Option<ChanAct> = None;
        let mut join_id = String::new();
        let (mut ask_restore, mut cancel_restore) = (None::<String>, false);
        let resp = crate::motion::modal(ui.ctx(), ui.make_persistent_id("chans"))
            .frame(egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border_strong)).corner_radius(12).inner_margin(Margin::same(12)))
            .show(ui.ctx(), |ui| {
                ui.set_width(560.0);
                let before = d.mode;
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut d.mode, Mode::Browse, "Browse channels");
                    ui.selectable_value(&mut d.mode, Mode::Create, "Create a channel");
                    ui.selectable_value(&mut d.mode, Mode::Group, "New group message");
                    ui.selectable_value(&mut d.mode, Mode::Archived, "Archived channels");
                });
                if d.mode != before {
                    (d.focus, d.error) = (true, String::new());
                    if matches!(d.list, Some(Err(_))) {
                        d.asked = Default::default(); // a failed list is asked again when the tab is shown again
                    }
                    (d.arch_asked, d.arch) = (String::new(), None); // the archived list is asked again each time its tab is shown
                    d.confirm_restore = None;
                }
                ui.separator();
                let focus = std::mem::take(&mut d.focus);
                match d.mode {
                    Mode::Browse => {
                        let r = ui.add(egui::TextEdit::singleline(&mut d.query).char_limit(100).desired_width(f32::INFINITY).hint_text("Filter public channels you have not joined…"));
                        if r.changed() {
                            d.changed_at = now;
                        }
                        if focus {
                            r.request_focus();
                        }
                        ui.add_space(6.0);
                        match &d.list {
                            None => {
                                ui.label(RichText::new("Loading…").color(pal().faint));
                            }
                            Some(Err(e)) => {
                                ui.label(RichText::new(format!("Could not list channels: {e}")).color(pal().error_soft));
                            }
                            Some(Ok(rows)) => {
                                let rows: Vec<&ChanRow> = rows.iter().filter(|r| !joined.contains(r.id.as_str())).collect();
                                if rows.is_empty() {
                                    ui.label(RichText::new("No channels to join").color(pal().faint));
                                }
                                egui::ScrollArea::vertical().max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
                                    for r in rows {
                                        ui.horizontal(|ui| {
                                            ui.vertical(|ui| {
                                                ui.set_width(430.0);
                                                ui.label(RichText::new(format!("# {}", r.title)).strong().color(pal().text));
                                                if !r.purpose.is_empty() {
                                                    ui.label(RichText::new(&r.purpose).size(12.0).color(pal().faint));
                                                }
                                            });
                                            if ui.add_enabled(!d.busy, egui::Button::new("Join")).clicked() {
                                                (act, join_id) = (Some(ChanAct::Join), r.id.clone());
                                            }
                                        });
                                        ui.separator();
                                    }
                                });
                                if d.asked.1.is_empty() && d.list.as_ref().is_some_and(|l| l.as_ref().is_ok_and(|l| l.len() >= BROWSE_MAX)) {
                                    ui.label(RichText::new(format!("Only the first {BROWSE_MAX} channels are listed: use the filter to search them all.")).size(12.0).color(pal().faint));
                                }
                            }
                        }
                    }
                    Mode::Archived => {
                        ui.label(RichText::new("Archived channels you are allowed to see. Restoring one needs permission; if the server refuses, its reason is shown.").size(12.0).color(pal().faint));
                        match &d.arch {
                            None => drop(ui.label(RichText::new("Loading…").color(pal().faint))),
                            Some(Err(e)) => drop(ui.label(RichText::new(format!("Could not list archived channels: {e}")).color(pal().error_soft))),
                            Some(Ok(rows)) if rows.is_empty() => drop(ui.label(RichText::new("No archived channels").color(pal().faint))),
                            Some(Ok(rows)) => {
                                egui::ScrollArea::vertical().max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
                                    for r in rows {
                                        ui.horizontal(|ui| {
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                if d.confirm_restore.as_deref() == Some(r.id.as_str()) {
                                                    if ui.button("Cancel").clicked() {
                                                        cancel_restore = true;
                                                    }
                                                    if ui.add_enabled(!d.busy, egui::Button::new(RichText::new("Restore").color(pal().on_accent).strong()).fill(pal().accent)).clicked() {
                                                        (act, join_id) = (Some(ChanAct::Restore), r.id.clone());
                                                    }
                                                } else if ui.add_enabled(!d.busy, egui::Button::new("Restore…")).clicked() {
                                                    ask_restore = Some(r.id.clone());
                                                }
                                                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                                    ui.add(egui::Label::new(RichText::new(format!("{} {}", if r.private { "🔒" } else { "#" }, r.title)).strong().color(pal().text)).truncate());
                                                });
                                            });
                                        });
                                        if d.confirm_restore.as_deref() == Some(r.id.as_str()) {
                                            ui.label(RichText::new(format!("Restore the {} channel # {} (web name {})? It becomes active again for its members.", if r.private { "private" } else { "public" }, r.title, r.name)).size(12.5).color(pal().muted));
                                        }
                                        ui.separator();
                                    }
                                });
                            }
                        }
                    }
                    Mode::Create => {
                        let r = ui.add(egui::TextEdit::singleline(&mut d.name).char_limit(64).desired_width(f32::INFINITY).hint_text("Channel name"));
                        if focus {
                            r.request_focus();
                        }
                        ui.add(egui::TextEdit::multiline(&mut d.purpose).char_limit(250).desired_rows(2).desired_width(f32::INFINITY).hint_text("Purpose (optional)"));
                        ui.checkbox(&mut d.private, "Private: only people you add can find and join it");
                        let display = d.name.trim().to_string();
                        let web = match slug(&display) {
                            Some(s) => format!("Web name: {s}"),
                            None if display.is_empty() => String::new(),
                            None => "A web name is made up for this channel.".into(),
                        };
                        ui.label(RichText::new(web).size(12.0).color(pal().faint));
                        let go = egui::Button::new(RichText::new("Create channel").color(pal().on_accent).strong()).fill(pal().accent);
                        if ui.add_enabled(!display.is_empty() && !d.busy, go).clicked() {
                            act = Some(ChanAct::Create);
                        }
                    }
                    Mode::Group => {
                        ui.label(RichText::new(format!("Pick 2 to {GROUP_MAX} people. Opening the same group again finds the existing conversation.")).size(12.0).color(pal().faint));
                        let r = ui.add(egui::TextEdit::singleline(&mut d.people_q).char_limit(64).desired_width(f32::INFINITY).hint_text("Search people by name…"));
                        if r.changed() {
                            d.changed_at = now;
                        }
                        if focus {
                            r.request_focus();
                        }
                        let mut remove = None;
                        ui.horizontal_wrapped(|ui| {
                            for (n, u) in d.chosen.iter().enumerate() {
                                if ui.add(egui::Button::new(RichText::new(format!("{}  ✕", clean_name(&u.username))).size(12.5)).fill(pal().ground)).on_hover_text("Click to remove").clicked() {
                                    remove = Some(n);
                                }
                            }
                        });
                        if let Some(n) = remove {
                            d.chosen.remove(n);
                        }
                        let mut add = None;
                        for u in d.people.iter().filter(|u| u.id != me && !d.chosen.iter().any(|c| c.id == u.id)).take(6) {
                            if d.chosen.len() < GROUP_MAX && sidebar_row(ui, &clean_name(&u.username), Glyph::Dot, false, false, 0, RowFlags::default()).clicked() {
                                add = Some(u.clone());
                            }
                        }
                        if let Some(u) = add {
                            d.chosen.push(u);
                        }
                        let go = egui::Button::new(RichText::new("Start group message").color(pal().on_accent).strong()).fill(pal().accent);
                        if ui.add_enabled((2..=GROUP_MAX).contains(&d.chosen.len()) && !d.busy, go).clicked() {
                            act = Some(ChanAct::Group);
                        }
                    }
                }
                if !d.error.is_empty() {
                    ui.colored_label(pal().error, &d.error);
                }
                ui.add_space(4.0);
                ui.label(RichText::new("Esc to close").size(12.0).color(pal().faint));
            });
        if ask_restore.is_some() {
            d.confirm_restore = ask_restore;
        }
        if cancel_restore {
            d.confirm_restore = None;
        }
        match act {
            Some(ChanAct::Join) => self.cmd(Cmd::Join { team, id: join_id }),
            Some(ChanAct::Restore) => self.cmd(Cmd::Restore { team, id: join_id, win: d.win }),
            
            Some(ChanAct::Create) => {
                let display = d.name.trim().to_string();
                let name = slug(&display).unwrap_or_else(made_up_name);
                self.cmd(Cmd::CreateChannel { team, name, display, purpose: d.purpose.trim().to_string(), private: d.private });
            }
            Some(ChanAct::Group) => self.cmd(Cmd::Group(d.chosen.iter().map(|u| u.id.clone()).collect())),
            _ => {}
        }
        if act.is_some() {
            (d.busy, d.error) = (true, String::new());
        }
        if !resp.should_close() {
            self.chans = Some(d);
        }
    }

    /// Confirm leaving or archiving the open channel.
    pub fn chan_confirm_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut c) = self.confirm_chan.take() else { return };
        let team = self.team_id().map(str::to_string);
        let mut go = false;
        let mut cancel = false;
        let resp = crate::motion::modal(ui.ctx(), ui.make_persistent_id("confirm_chan"))
            .frame(egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border)).corner_radius(12).inner_margin(Margin::same(16)))
            .show(ui.ctx(), |ui| {
                ui.set_width(420.0);
                if c.archive {
                    ui.label(RichText::new(format!("Archive # {} for everyone?", c.name)).strong().size(16.0));
                    ui.label(RichText::new("Nobody can post in it any more and it leaves everyone's sidebar. This cannot be undone from here.").color(pal().muted));
                    ui.label(RichText::new(format!("Type the channel name ({}) to confirm:", c.name)).color(pal().body));
                    ui.add(egui::TextEdit::singleline(&mut c.typed).char_limit(130).desired_width(f32::INFINITY));
                } else {
                    ui.label(RichText::new(format!("Leave # {}?", c.name)).strong().size(16.0));
                    let how = if c.private { "It is private: you can only come back if someone adds you again." } else { "You can join it again from Browse channels." };
                    ui.label(RichText::new(format!("You stop getting its messages. {how}")).color(pal().muted));
                }
                if !c.error.is_empty() {
                    ui.colored_label(pal().error, &c.error);
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    cancel = ui.button("Cancel").clicked();
                    let ready = !c.busy && (!c.archive || c.typed.trim() == c.name.trim());
                    let label = if c.archive { "Archive channel" } else { "Leave channel" };
                    go = ui.add_enabled(ready, egui::Button::new(RichText::new(label).color(Color32::WHITE).strong()).fill(Color32::from_rgb(0xc0, 0x39, 0x2b))).clicked();
                });
            });
        if go && let Some(team) = team {
            c.busy = true;
            c.error.clear();
            self.cmd(if c.archive { Cmd::Archive { team, id: c.id.clone() } } else { Cmd::Leave { team, id: c.id.clone() } });
        }
        if !cancel && !resp.should_close() {
            self.confirm_chan = Some(c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chan(id: &str, name: &str, kind: &str) -> Channel {
        serde_json::from_value(serde_json::json!({"id": id, "display_name": name, "name": name, "type": kind})).unwrap()
    }

    #[test]
    fn url_names_come_from_display_names() {
        assert_eq!(slug("Design Review").as_deref(), Some("design-review"));
        assert_eq!(slug("  Q4 -- Plans!! ").as_deref(), Some("q4-plans"));
        assert_eq!(slug("snake_case ok").as_deref(), Some("snake_case-ok"));
        assert_eq!(slug("__x__y__").as_deref(), Some("x__y"));
        assert_eq!(slug("Café Ünï").as_deref(), Some("caf-n")); // accents are not transliterated: they split the name
        assert_eq!(slug("ÀB"), None); // only one ASCII letter is left: too short
    }

    #[test]
    fn unusable_names_give_none() {
        for s in ["", "   ", "日本語", "!!!", "a", "-a-", "😀😀"] {
            assert_eq!(slug(s), None, "{s:?}");
        }
        assert_eq!(slug("ab").as_deref(), Some("ab"));
    }

    #[test]
    fn long_names_are_cut_to_64_without_a_trailing_hyphen() {
        let s = slug(&"x".repeat(200)).unwrap();
        assert_eq!(s.len(), 64);
        let s = slug(&format!("{} {}", "a".repeat(63), "b".repeat(10))).unwrap(); // the cut lands on the hyphen
        assert_eq!(s, "a".repeat(63));
        assert!(slug(&format!("{}日", "a".repeat(100))).unwrap().len() == 64);
    }

    #[test]
    fn slug_output_is_always_a_valid_server_name() {
        for s in ["Hello, World", "ＡＢＣ ｄｅｆ", "a\u{202E}b c", "İstanbul", "x\u{0}y\nz", "UPPER lower 123", "_a_"] {
            if let Some(n) = slug(s) {
                assert!((2..=64).contains(&n.len()), "{n}");
                assert!(n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_'), "{n}");
                assert!(n.starts_with(|c: char| c.is_ascii_alphanumeric()) && n.ends_with(|c: char| c.is_ascii_alphanumeric()), "{n}");
            }
        }
        let m = made_up_name();
        assert!(slug(&m).as_deref() == Some(m.as_str()) && m.len() <= 64);
    }

    #[test]
    fn names_are_checked_like_the_server() {
        assert_eq!(check_display_name("  Ab ").as_deref(), Ok("Ab"));
        assert!(check_display_name("a").is_err() && check_display_name("   ").is_err() && check_display_name(&"x".repeat(65)).is_err());
        assert!(check_display_name(&"é".repeat(64)).is_ok()); // characters, not bytes
        for ok in ["ab", "a-b_c9", &"x".repeat(64)] {
            assert!(check_url_name(ok).is_ok(), "{ok}");
        }
        for bad in ["a", "Ab", "a b", "-ab", "ab_", "日本", "a/../b", &"x".repeat(65)] {
            assert!(check_url_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_rename_sends_only_what_changed() {
        assert_eq!(rename_body("Old", "old", " Old ", "old"), Ok(None));
        assert_eq!(rename_body("Old", "old", "New", "old").unwrap().unwrap(), serde_json::json!({"display_name": "New"}));
        assert_eq!(rename_body("Old", "old", "New", "new").unwrap().unwrap(), serde_json::json!({"display_name": "New", "name": "new"}));
        assert_eq!(rename_body("X", "old", "X", "old"), Ok(None)); // an unchanged short or odd old name is not an error
        assert!(rename_body("Old", "old", "N", "new").is_err() && rename_body("Old", "old", "New", "N e w").is_err());
    }

    #[test]
    fn archived_rows_keep_public_and_private_safe_unique_sorted_clean() {
        let mut evil = chan("e1", "x", "P");
        evil.display_name = "Zeta\u{202E}\nchan".into();
        let rows = archived_rows(vec![chan("b1", "beta", "O"), evil, chan("d1", "dm", "D"), chan("a1", "Alpha", "P"), chan("b1", "beta", "O"), chan("bad/id", "x", "O")]);
        assert_eq!(rows.iter().map(|r| (r.id.as_str(), r.private)).collect::<Vec<_>>(), [("a1", true), ("b1", false), ("e1", true)]);
        assert_eq!(rows[2].title, "Zetachan");
    }

    #[test]
    fn browse_rows_keep_public_safe_unique_channels_sorted_and_clean() {
        let mut evil = chan("e1", "x", "O");
        evil.display_name = "Zeta\u{202E}\nchan".into();
        evil.purpose = format!("line one\n  line two {}", "p".repeat(500));
        let list = vec![chan("b1", "beta", "O"), chan("p1", "secret", "P"), chan("a1", "Alpha", "O"), chan("b1", "beta", "O"), chan("bad id/..", "x", "O"), chan("d1", "dm", "D"), evil];
        let rows = browse_rows(list);
        assert_eq!(rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["a1", "b1", "e1"]);
        assert_eq!(rows[2].title, "Zetachan");
        assert!(rows[2].purpose.starts_with("line one line two p") && rows[2].purpose.chars().count() == 121);
        assert!(browse_rows(vec![]).is_empty());
    }

    #[test]
    fn after_leaving_prefer_town_square_then_public_then_private() {
        let cs = vec![chan("1", "zz", "O"), chan("2", "town-square", "O"), chan("3", "aa", "P"), chan("4", "dm", "D")];
        assert_eq!(next_after_leave(&cs, "1").as_deref(), Some("2"));
        assert_eq!(next_after_leave(&cs, "2").as_deref(), Some("1"));
        assert_eq!(next_after_leave(&cs[2..], "3").as_deref(), Some("4"));
        assert_eq!(next_after_leave(&cs[2..3], "3"), None);
        assert_eq!(next_after_leave(&[], "x"), None);
    }
}
