// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Profile card and my own profile (spec 034). The pure rules are at the top, with tests; the windows and handlers are `impl App` blocks
//! (this module is a child of the crate root, so it can reach `App`'s private fields).

use jiff::{Timestamp, tz::TimeZone};
use super::*;
use serde_json::Value;

/// Longest first name, last name and nickname, and longest position, that I may send (the server's own limits).
const NAME_MAX: usize = 64;
const POSITION_MAX: usize = 128;
/// Largest picture file I upload.
const PICTURE_MAX: u64 = 10 << 20;
/// Channels listed under "Add to channel".
const ADDABLE_MAX: usize = 50;
/// How long the answer about where I may add members is good for (seconds).
const MAY_ADD_FRESH: f64 = 300.0;

/// Most pixels of a picture I upload: what a server takes unless it was set up otherwise (`MaxImageResolution`, 7680 x 4320).
const PIXELS_MAX: u64 = 7680 * 4320;

/// The bytes of a file to upload as my picture or a team's icon: a PNG or JPEG of at most `PICTURE_MAX` bytes and `PIXELS_MAX` pixels. The
/// size is checked before reading, and only the header is decoded. Runs off the UI thread.
pub fn read_picture(path: &std::path::Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let too_big = || format!("The picture is bigger than {}.", media::human_size(PICTURE_MAX as i64));
    let (file, len) = attach::open_file(path)?;
    if len > PICTURE_MAX {
        return Err(too_big());
    }
    let mut bytes = Vec::with_capacity(len as usize + 1); // (growing step by step would copy it, too)
    file.take(PICTURE_MAX + 1).read_to_end(&mut bytes).map_err(|e| format!("The file could not be read: {e}"))?;
    if bytes.len() as u64 > PICTURE_MAX {
        return Err(too_big()); // it grew meanwhile
    }
    let Ok(format @ (image::ImageFormat::Png | image::ImageFormat::Jpeg)) = image::guess_format(&bytes) else { return Err("Choose a PNG or JPEG picture.".into()) };
    match image::ImageReader::with_format(std::io::Cursor::new(&bytes), format).into_dimensions() {
        Ok((w, h)) if too_many_pixels(w, h) => Err(format!("The picture has too many pixels ({w} x {h}). Make it smaller first.")),
        Ok(_) => Ok(bytes),
        Err(_) => Err("That file is not a readable picture.".into()),
    }
}

fn too_many_pixels(w: u32, h: u32) -> bool {
    u64::from(w) * u64::from(h) > PIXELS_MAX
}

/// Text from the server or from a text box, made safe to show and to send: control and invisible characters dropped, trimmed, cut to `max`.
fn field(s: &str, max: usize) -> String {
    clean_to(s, usize::MAX).trim().chars().take(max).collect()
}

/// Text in my own edit boxes and what they save: like `field`, but keeping what a person may type in their name (see `text::Mode`).
fn edit_field(s: &str, max: usize) -> String {
    crate::text::clean(s).chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(max).collect()
}

/// What the profile card shows, cleaned once when the answer arrives. Empty text means "not shown" (the server hides what its privacy
/// settings do not let me see, and people leave fields empty).
#[derive(Debug, PartialEq)]
struct Details {
    /// Full name, else nickname, else username.
    title: String,
    username: String,
    /// Only when it is not already the title.
    nickname: String,
    position: String,
    email: String,
    zone: Option<TimeZone>,
    admin: bool,
}

/// The time zone in a user's `timezone` object (automatic, else manual). The name comes from the server, so it is capped and must be one the
/// zone database knows: anything else is no zone.
pub fn zone_of(v: &Value) -> Option<TimeZone> {
    let auto = matches!(v["useAutomaticTimezone"].as_str(), Some("true")) || v["useAutomaticTimezone"] == true;
    let (first, second) = if auto { ("automaticTimezone", "manualTimezone") } else { ("manualTimezone", "automaticTimezone") };
    [first, second].iter().filter_map(|k| v[k].as_str()).filter(|n| n.len() <= 64).find_map(crate::dates::zone)
}

/// Their clock, "3:04 PM CET" or "15:04 CET".
fn local_time(zone: TimeZone, now: Timestamp, h12: bool) -> String {
    now.to_zoned_datetime(zone).strftime(if h12 { "%-I:%M %p %Z" } else { "%H:%M %Z" }).to_string()
}

/// "3 hours ago" for someone who is not active now (the server gives 0 when it does not know).
fn last_online(p: Option<Presence>, seen_ms: i64, now_s: i64) -> Option<String> {
    (matches!(p, Some(Presence::Offline | Presence::Away)) && seen_ms > 0).then(|| crate::update::age(seen_ms / 1000, now_s))
}

/// May I add members to a channel while it is public, and while it is private: each has its own permission.
pub type MayAdd = (bool, bool);

/// For each of my channels in a team, on a worker thread: what my system, team and channel roles allow. Three to five requests.
pub fn load_may_add(c: &Client, team: &str) -> Result<HashMap<String, MayAdd>, String> {
    let (_, base) = crate::history::my_permissions(c, team, &[])?;
    let mine = c.get_value(&format!("/users/me/teams/{}/channels/members", safe_id(team).map_err(|e| e.to_string())?)).map_err(|e| e.to_string())?;
    let mut names: Vec<String> = mine.as_array().into_iter().flatten().flat_map(channel_roles).collect();
    names.sort();
    names.dedup();
    names.truncate(100); // shortcut: the most one request may name; with more channel schemes than that some channels are not offered here
    let roles = if names.is_empty() { Value::Null } else { c.post_value("/roles/names", serde_json::json!(names)).map_err(|e| e.to_string())? };
    Ok(may_add(&base, &roles, &mine))
}

fn channel_roles(member: &Value) -> Vec<String> {
    crate::admin::role_names(member["roles"].as_str().unwrap_or(""))
}

/// `base` and `roles`: the answers of `POST /roles/names` for my system and team roles and for the roles in `mine`, my channel memberships.
fn may_add(base: &Value, roles: &Value, mine: &Value) -> HashMap<String, MayAdd> {
    let may = |roles: &Value| (crate::history::allows(roles, "manage_public_channel_members"), crate::history::allows(roles, "manage_private_channel_members"));
    let base = may(base);
    let by_role: HashMap<&str, MayAdd> = roles.as_array().into_iter().flatten().filter_map(|r| Some((r["name"].as_str()?, may(&Value::Array(vec![r.clone()]))))).collect();
    let add = |a: MayAdd, name: &String| by_role.get(name.as_str()).map_or(a, |b| (a.0 || b.0, a.1 || b.1));
    mine.as_array().into_iter().flatten().filter_map(|m| Some((m["channel_id"].as_str()?.to_string(), channel_roles(m).iter().fold(base, add)))).collect()
}

/// An open or private channel that is not archived, where `may` says I may add members.
fn can_add(c: &Channel, may: &HashMap<String, MayAdd>) -> bool {
    c.delete_at == 0 && safe_id(&c.id).is_ok() && may.get(&c.id).is_some_and(|m| (c.kind == "O" && m.0) || (c.kind == "P" && m.1))
}

/// A channel in the list of "Add to channel". The handle is the part no other channel of the team has: two may share a name.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Target {
    id: String,
    name: String,
    handle: String,
    private: bool,
}

impl Target {
    pub(crate) fn of(c: &Channel) -> Target {
        Target { id: c.id.clone(), name: clean_to(if c.display_name.is_empty() { &c.name } else { &c.display_name }, 64), handle: clean_to(&c.name, 64), private: c.kind == "P" }
    }
}

/// The channels a person can be added to (`can_add`), by name, at most `max`, and how many
/// more there are. shortcut: no filter box, so channels past `max` cannot be picked here (use the channel's Details window).
fn addable(channels: &[Channel], may: &HashMap<String, MayAdd>, max: usize) -> (Vec<Target>, usize) {
    let mut v: Vec<_> = channels.iter().filter(|c| can_add(c, may)).map(Target::of).collect();
    v.sort_by_cached_key(|t| (t.name.to_lowercase(), t.handle.clone()));
    let more = v.len().saturating_sub(max);
    v.truncate(max);
    (v, more)
}

/// The question before someone is added: names them, the channel and the team. Returns the channel once it is answered with yes.
pub(crate) fn confirm_add(ui: &egui::Ui, ask: &mut Option<Target>, user: &str, title: &str, team: &str) -> Option<Target> {
    let t = ask.as_ref()?;
    let (mut yes, mut no) = (false, false);
    let who = if title.is_empty() || title == user { format!("@{user}") } else { format!("@{user} ({title})") };
    let o = crate::dialog::Dialog::new("confirm_channel_add", &format!("Add @{user} to {}?", t.name)).no_default().actions().show(ui, |ui, dlg| {
        dlg.body(ui, |ui, _| drop(ui.label(crate::kit::muted(&format!("{who} joins the {} channel {} (~{}) of the team {team} at once, without being asked, and can read what was written there before.", if t.private { "private" } else { "public" }, t.name, t.handle)))));
        dlg.footer(ui, |ui| {
            yes = crate::kit::primary(ui, "Add to channel", true);
            no = crate::kit::secondary(ui, "Cancel", true);
        });
    });
    if yes { ask.take() } else {
        if no || o.close {
            *ask = None;
        }
        None
    }
}

/// The status line after "Add to channel": names the person and the channel (`who` is never empty: the card falls back to the id).
pub fn add_note(who: &str, channel: &str, error: Option<&str>) -> String {
    match error {
        Some(e) => clean_to(&format!("Could not add {who} to {channel}: {e}"), 240),
        None => clean_to(&format!("Added {who} to {channel}."), 240),
    }
}

fn details(u: &Me) -> Details {
    let username = field(&u.username, 64);
    let full = field(&format!("{} {}", field(&u.first_name, NAME_MAX), field(&u.last_name, NAME_MAX)), 2 * NAME_MAX + 1);
    let nick = field(&u.nickname, NAME_MAX);
    let title = [full, nick.clone(), username.clone()].into_iter().find(|s| !s.is_empty()).unwrap_or_default();
    Details { nickname: if nick == title { String::new() } else { nick }, title, username, position: field(&u.position, POSITION_MAX), email: field(&u.email, 128), zone: u.timezone.clone(), admin: u.admin }
}

/// A username that is safe to put after "@" in a message or on the clipboard (what the server allows: letters, digits, `.`, `-`, `_`).
fn mentionable(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// The message box text after "Mention": `@name ` added at the end, with a space before it unless the text is empty or ends in one.
fn with_mention(draft: &str, username: &str) -> String {
    let gap = if draft.is_empty() || draft.ends_with(char::is_whitespace) { "" } else { " " };
    format!("{draft}{gap}@{username} ")
}

/// The body of `PUT /users/me/patch`: only the fields whose cleaned text differs from what I have now. None when nothing changed.
fn patch_body(old: &Me, first: &str, last: &str, nickname: &str, position: &str) -> Option<Value> {
    let mut body = serde_json::Map::new();
    for (key, new, old, max) in [("first_name", first, &old.first_name, NAME_MAX), ("last_name", last, &old.last_name, NAME_MAX), ("nickname", nickname, &old.nickname, NAME_MAX), ("position", position, &old.position, POSITION_MAX)] {
        let new = edit_field(new, max);
        if new != edit_field(old, max) {
            body.insert(key.to_string(), Value::String(new));
        }
    }
    (!body.is_empty()).then_some(Value::Object(body))
}

/// Colour and words for a presence (the words matter: colour alone is not enough).
pub(crate) fn presence_look(p: Presence) -> (Color32, &'static str) {
    match p {
        Presence::Online => (pal().online, "Online"),
        Presence::Away => (pal().away, "Away"),
        Presence::Dnd => (pal().busy, "Do not disturb"),
        Presence::Offline => (pal().faint, "Offline"),
    }
}

/// The card of someone else.
struct Card {
    id: String,
    /// None while the answer is on its way.
    shown: Option<Result<Details, String>>,
    /// "Message" was clicked and the direct channel is being opened.
    opening: bool,
    error: String,
    /// When they were last active (ms), 0 until known.
    seen: i64,
    /// The channel list for "Add to channel" is open.
    picking: bool,
    /// Asked before adding them to it.
    confirm: Option<Target>,
}

/// My own profile window: the text boxes, and whether a save is on its way.
struct MyDlg {
    first: String,
    last: String,
    nickname: String,
    position: String,
    saving: bool,
    error: String,
}

/// The profile windows that live for one session.
#[derive(Default)]
pub struct ProfileState {
    card: Option<Card>,
    mine: Option<MyDlg>,
    /// A picture is on its way to the server (kept when the window is closed and opened again, so there is only one at a time).
    uploading: bool,
    picture_error: String,
    /// Where in this team I may add members, and when that was asked.
    may_add: Option<(f64, HashMap<String, MayAdd>)>,
}

impl ProfileState {
    /// Close the windows (a team switch). The upload flag stays: the request is still running.
    pub fn close(&mut self) {
        *self = Self { uploading: self.uploading, ..Default::default() };
    }
}

impl App {
    pub fn profile_modal(&self) -> bool {
        self.profile.card.is_some() || self.profile.mine.is_some() || self.cstat_modal()
    }

    /// Open the card of a person (my own id opens my profile instead). Also what a members list would call.
    pub fn open_profile(&mut self, id: String) {
        if safe_id(&id).is_err() {
            return;
        }
        if id == self.my_id() {
            return self.open_my_profile();
        }
        self.profile.card = Some(Card { id: id.clone(), shown: None, opening: false, error: String::new(), seen: 0, picking: false, confirm: None });
        self.want_avatars.borrow_mut().push(id.clone());
        self.cmd(Cmd::Profile(id.clone()));
        if self.caps.last_active {
            self.cmd(Cmd::ProfileSeen(id.clone()));
        }
        self.ask_may_add();
        self.cmd(Cmd::Statuses(vec![id])); // fresh presence (the poll only covers my direct-message partners)
    }

    pub fn open_my_profile(&mut self) {
        if let Some(me) = &self.me {
            self.profile.picture_error.clear();
            self.profile.mine = Some(MyDlg { first: edit_field(&me.first_name, NAME_MAX), last: edit_field(&me.last_name, NAME_MAX), nickname: edit_field(&me.nickname, NAME_MAX), position: edit_field(&me.position, POSITION_MAX), saving: false, error: String::new() });
        }
    }

    /// The answer to a profile fetch; one for a card that is closed or for someone else is dropped.
    pub fn on_profile(&mut self, id: String, result: Result<Me, String>) {
        if id == self.my_id() {
            // my own fetch (after a refused custom status change): what the server has
            if let (Ok(u), Some(m)) = (result, self.me.as_mut()) {
                m.custom_status = u.custom_status;
            }
            return;
        }
        if let Some(c) = self.profile.card.as_mut().filter(|c| c.id == id) {
            c.shown = Some(match result {
                Ok(u) if u.id == id => {
                    self.cstat.note(&id, u.custom_status.clone());
                    Ok(details(&u))
                }
                Ok(_) => Err("The server answered for someone else.".to_string()),
                Err(e) => Err(clean_to(&e, 200)),
            });
        }
    }

    /// Asked when a card opens, unless the answer is still good. Until it is there "Add to channel" is not offered.
    fn ask_may_add(&mut self) {
        let team = self.team_id().map(String::from);
        if let Some(team) = team.filter(|_| self.profile.may_add.as_ref().is_none_or(|(at, _)| self.now - at > MAY_ADD_FRESH)) {
            let last = self.profile.may_add.take().map(|(_, m)| m).unwrap_or_default();
            self.profile.may_add = Some((self.now, last));
            self.cmd(Cmd::MayAddTo(team));
        }
    }

    /// The screenshot scene `cardadd`: the channel list and the question.
    #[cfg(any(test, feature = "demo"))]
    pub(crate) fn demo_card_add(&mut self) {
        let (Some(c), Some((_, may))) = (self.profile.card.as_mut(), &self.profile.may_add) else { return };
        c.picking = true;
        c.confirm = addable(&self.channels, may, 1).0.pop();
    }

    pub fn on_may_add_to(&mut self, team: &str, result: Result<HashMap<String, MayAdd>, String>) {
        if self.team_id() == Some(team) {
            self.profile.may_add = result.ok().map(|m| (self.now, m)); // not readable: asked again for the next card
        }
    }

    pub fn on_profile_seen(&mut self, id: String, at: i64) {
        if let Some(c) = self.profile.card.as_mut().filter(|c| c.id == id) {
            c.seen = at;
        }
    }

    /// "Message" failed: the reason goes on the card, nothing else is touched.
    pub fn on_profile_dm_failed(&mut self, id: String, error: String) {
        if id == self.my_id() {
            self.status = clean_to(&format!("Could not open your own conversation: {error}"), 240); // that window is closed already
        }
        if let Some(c) = self.profile.card.as_mut().filter(|c| c.id == id) {
            c.opening = false;
            c.error = clean_to(&error, 200);
        }
    }

    /// A direct channel is open: a card that asked for it has done its job (any other card, or none, is left alone).
    pub fn close_card(&mut self) {
        if self.profile.card.as_ref().is_some_and(|c| c.opening) {
            self.profile.card = None;
        }
    }

    /// The answer to my own save. A good one is the truth about my account, window open or not; a refusal only matters to an open window.
    pub fn on_my_profile(&mut self, result: Result<Me, String>) {
        match result {
            Ok(u) if u.id == self.my_id() => {
                self.names.insert(u.id.clone(), u.username.clone());
                self.notif.prefs = notify::Prefs::of(&u);
                self.me = Some(u);
                // only the window that is saving closes: one opened again after an Esc keeps its text
                if self.profile.mine.as_ref().is_some_and(|d| d.saving) {
                    self.profile.mine = None;
                    self.notice("Profile saved.");
                }
            }
            Ok(_) => {
                if let Some(d) = self.profile.mine.as_mut() {
                    d.saving = false;
                }
            }
            Err(e) => {
                if let Some(d) = self.profile.mine.as_mut() {
                    d.saving = false;
                    d.error = clean_to(&e, 200);
                }
            }
        }
    }

    /// The picker answered with a file.
    pub(crate) fn upload_picture(&mut self, path: std::path::PathBuf) {
        if !self.profile.uploading {
            self.profile.uploading = true;
            self.profile.picture_error.clear();
            self.cmd(Cmd::SetPicture(self.my_id().to_string(), path));
        }
    }

    pub(crate) fn on_picture_set(&mut self, result: Result<(), String>) {
        self.profile.uploading = false;
        match result {
            Ok(()) => {
                // the old picture stays on screen until the new one is here
                self.cmd(Cmd::Media(Key::Avatar(self.my_id().to_string())));
                self.notice("Picture changed.");
            }
            Err(e) => {
                let e = clean_to(&e, 200);
                if self.profile.mine.is_none() {
                    self.status = format!("Could not change your picture: {e}");
                }
                self.profile.picture_error = e;
            }
        }
    }

    fn row(ui: &mut egui::Ui, label: &str, value: &str) {
        if !value.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(crate::kit::caption(label));
                ui.label(RichText::new(value).color(pal().body));
            });
        }
    }

    pub fn profile_ui(&mut self, ui: &mut egui::Ui) {
        self.card_ui(ui);
        self.my_profile_ui(ui);
        self.cstat_ui(ui);
    }

    fn card_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut card) = self.profile.card.take() else { return };
        let known = self.names.get(&card.id).map(|n| clean_name(n));
        let presence = self.presence.get(&card.id).copied();
        let custom = self.custom_of(&card.id).map(custom_status::line).filter(|l| !l.is_empty());
        let (mut message, mut mention, mut copy, mut pick_toggle, mut pick) = (false, false, false, false, None);
        let none = HashMap::new();
        let may = self.profile.may_add.as_ref().map_or(&none, |(_, m)| m);
        let offer_add = self.channels.iter().any(|c| can_add(c, may));
        let (channels, more) = if card.picking { addable(&self.channels, may, ADDABLE_MAX) } else { Default::default() };
        let h12 = self.settings.is_12h(&self.lang);
        let d = card.shown.as_ref().and_then(|r| r.as_ref().ok());
        let name = d.map(|d| d.username.clone()).or(known).unwrap_or_default();
        let title = d.map_or_else(|| format!("@{name}"), |d| d.title.clone());
        let can_mention = !card.opening && d.is_some_and(|d| mentionable(&d.username));
        let resp = crate::dialog::Dialog::new("profile-card", &title).width(420.0).actions().show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| {
                ui.horizontal_top(|ui| {
                    avatar(ui, &card.id, &name, 72.0, avatar_texture(&self.avatars, &card.id));
                    ui.vertical(|ui| {
                        if let Some(d) = d.filter(|d| d.title != d.username) {
                            ui.label(RichText::new(format!("@{}", d.username)).color(pal().muted));
                        }
                        if let Some(p) = presence {
                            let (col, text) = presence_look(p);
                            ui.label(RichText::new(format!("{} {text}", if p == Presence::Offline { "○" } else { "●" })).size(12.5).color(col));
                        }
                        if let Some(l) = &custom {
                            ui.label(RichText::new(l).size(13.0).color(pal().body)).on_hover_text(l);
                        }
                    });
                });
                match &card.shown {
                    None => drop(ui.label(crate::kit::muted("Loading…"))),
                    Some(Err(e)) => crate::kit::banner(ui, crate::kit::Tone::Error, &format!("Could not load the profile: {e}")),
                    Some(Ok(d)) => {
                        if crate::text::mixed_letters(&d.title) || crate::text::mixed_letters(&d.nickname) {
                            crate::kit::banner(ui, crate::kit::Tone::Warn, "This name mixes letters of two alphabets that look alike. Go by the @username.");
                        }
                        Self::row(ui, "Nickname", &d.nickname);
                        Self::row(ui, "Position", &d.position);
                        Self::row(ui, "Email", &d.email);
                        Self::row(ui, "Role", if d.admin { "System admin" } else { "" });
                        if let Some(z) = d.zone.clone() {
                            Self::row(ui, "Local time", &local_time(z, Timestamp::now(), h12));
                            ui.ctx().request_repaint_after(std::time::Duration::from_secs(30)); // the minute moves on while the card is open
                        }
                    }
                }
                Self::row(ui, "Last online", &last_online(presence, card.seen, Timestamp::now().as_second()).unwrap_or_default());
                if card.picking {
                    egui::ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
                        for t in &channels {
                            let text = format!("{}  ~{}{}", t.name, t.handle, if t.private { " · private" } else { "" });
                            let r = crate::kit::list_row(ui, &text, 32.0, false, |ui, row| {
                                row.text(ui, |ui| {
                                    let mut job = egui::text::LayoutJob::default();
                                    job.append(&t.name, 0.0, egui::TextFormat::simple(FontId::proportional(14.0), pal().text));
                                    job.append(&text[t.name.len()..], 0.0, egui::TextFormat::simple(FontId::proportional(12.5), pal().muted));
                                    ui.add(egui::Label::new(job).truncate());
                                });
                            });
                            if r.on_hover_text(&text).clicked() {
                                pick = Some(t.clone());
                            }
                        }
                        if more > 0 {
                            ui.label(crate::kit::muted(&format!("{more} more not shown")));
                        }
                    });
                }
                if !card.error.is_empty() {
                    crate::kit::banner(ui, crate::kit::Tone::Error, &format!("Could not open the conversation: {}", card.error));
                }
            });
            dlg.footer(ui, |ui| {
                message = crate::kit::primary(ui, "Message", !card.opening);
                mention = crate::kit::secondary(ui, "Mention", can_mention);
                copy = crate::kit::secondary(ui, "Copy @username", can_mention);
                pick_toggle = offer_add && crate::kit::secondary_tip(ui, "Add to channel", true, "Add them to one of your channels");
            });
        });
        let username = card.shown.as_ref().and_then(|r| r.as_ref().ok()).map(|d| d.username.clone()).filter(|u| mentionable(u));
        let id = card.id.clone();
        let mut keep = !resp.close;
        if let Some(u) = &username {
            if copy {
                ui.ctx().copy_text(format!("@{u}"));
            }
            if mention {
                if self.current.as_deref().is_some_and(|ch| self.sched.holds(ch, "")) {
                    self.status = crate::scheduled::BUSY.into(); // the box is read-only while it is being scheduled
                } else {
                    self.draft = with_mention(&self.draft, u);
                }
                keep = false;
            }
        }
        if pick_toggle {
            card.picking = !card.picking;
        }
        card.confirm = pick.or(card.confirm.take());
        let team = self.teams.get(self.team).map_or("", |t| t.display_name.as_str());
        if let Some(ch) = confirm_add(ui, &mut card.confirm, &name, d.map_or("", |d| d.title.as_str()), &clean_to(team, 64)) {
            let user = Me { id: id.clone(), username: if name.is_empty() { id.clone() } else { name.clone() }, ..Default::default() };
            self.cmd(Cmd::AddMember { channel: ch.id, win: u64::MAX, user }); // no details window has that number: the answer goes to the status line
            keep = false;
        }
        if message && !card.opening {
            card.opening = true;
            card.error.clear();
            self.cmd(Cmd::Direct(id));
        }
        if keep {
            self.profile.card = Some(card);
        }
    }

    fn my_profile_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut d) = self.profile.mine.take() else { return };
        let Some(me) = self.me.clone() else { return };
        let (mut save, mut changed, mut cancel, mut choose, mut to_self) = (false, false, false, false, false);
        let email = field(&me.email, 128);
        let sub = format!("@{}{}", field(&me.username, 64), if email.is_empty() { String::new() } else { format!(" · {email}") });
        let mut enter = false;
        let dirty = patch_body(&me, &d.first, &d.last, &d.nickname, &d.position).is_some();
        let resp = crate::dialog::Dialog::new("my-profile", "Your profile").keep_on_backdrop().dirty(dirty).subtitle(&sub).actions().show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        avatar(ui, &me.id, &me.username, 56.0, avatar_texture(&self.avatars, &me.id));
                        let label = if self.profile.uploading { "Uploading…" } else { "Change picture…" };
                        choose = crate::kit::secondary_tip(ui, label, !self.profile.uploading && self.pickers == 0, "A PNG or JPEG of at most 10 MB; it changes at once, without Save");
                    });
                    ui.vertical(|ui| {
                        for (label, text, max) in [("First name", &mut d.first, NAME_MAX), ("Last name", &mut d.last, NAME_MAX), ("Nickname", &mut d.nickname, NAME_MAX), ("Position", &mut d.position, POSITION_MAX)] {
                            let r = crate::kit::Field::new(label, text).max(max).enabled(!d.saving).show(ui);
                            enter |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        }
                    });
                });
                if !d.error.is_empty() {
                    crate::kit::banner(ui, crate::kit::Tone::Error, &format!("Could not save: {}", d.error));
                }
                if !self.profile.picture_error.is_empty() {
                    crate::kit::banner(ui, crate::kit::Tone::Error, &format!("Could not change your picture: {}", self.profile.picture_error));
                }
                ui.label(crate::kit::caption("The server may lock some fields."));
            });
            changed = patch_body(&me, &d.first, &d.last, &d.nickname, &d.position).is_some();
            dlg.footer(ui, |ui| {
                if (crate::kit::primary(ui, if d.saving { "Saving…" } else { "Save" }, changed && !d.saving) || enter) && changed && !d.saving {
                    save = true;
                }
                if crate::kit::secondary(ui, "Cancel", !d.saving) {
                    cancel = true;
                }
                to_self = crate::kit::secondary_tip(ui, "Message yourself", !changed && !d.saving, "Open the direct message that only you can see");
            });
        });
        if to_self {
            self.cmd(Cmd::Direct(me.id.clone()));
        }
        if choose {
            self.pickers += 1;
            attach::pick(ui.ctx(), &self.attach_tx, Dest::Avatar, self.attach_gen);
        }
        if save && let Some(body) = patch_body(&me, &d.first, &d.last, &d.nickname, &d.position) {
            d.saving = true;
            d.error.clear();
            self.cmd(Cmd::PatchMe(body));
        }
        if !resp.close && !cancel && !to_self {
            self.profile.mine = Some(d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(first: &str, last: &str, nick: &str, pos: &str, email: &str) -> Me {
        Me { id: "u".into(), username: "jdoe".into(), first_name: first.into(), last_name: last.into(), nickname: nick.into(), position: pos.into(), email: email.into(), notify_props: None, custom_status: None, delete_at: 0, timezone: None, admin: false }
    }

    #[test]
    fn the_title_falls_back_from_full_name_to_nickname_to_username() {
        assert_eq!(details(&user("Jane", "Doe", "JD", "", "")).title, "Jane Doe");
        assert_eq!(details(&user("Jane", "", "", "", "")).title, "Jane");
        assert_eq!(details(&user("", "Doe", "", "", "")).title, "Doe");
        assert_eq!(details(&user("", "", "JD", "", "")).title, "JD");
        assert_eq!(details(&user("", "", "", "", "")).title, "jdoe");
        assert_eq!(details(&user(" ", "\u{200B}", "", "", "")).title, "jdoe");
    }

    #[test]
    fn missing_fields_are_empty_and_the_nickname_is_not_repeated() {
        let d = details(&user("", "", "JD", "", ""));
        assert_eq!((d.nickname.as_str(), d.position.as_str(), d.email.as_str()), ("", "", ""));
        assert_eq!(details(&user("Jane", "Doe", "JD", "Boss", "j@x.org")), Details { title: "Jane Doe".into(), username: "jdoe".into(), nickname: "JD".into(), position: "Boss".into(), email: "j@x.org".into(), zone: None, admin: false });
    }

    #[test]
    fn hostile_text_is_cleaned_and_capped() {
        let name = "\u{645}\u{6CC}\u{200C}\u{62E}"; // Persian with a zero-width non-joiner
        let old: Me = serde_json::from_value(serde_json::json!({"id": "u", "username": "u", "first_name": name})).unwrap();
        assert_eq!(old.first_name, name);
        assert_eq!(patch_body(&old, name, "", "", ""), None);
        assert_eq!(patch_body(&old, &format!("{name}a\u{202E}\u{7}"), "", "", ""), Some(serde_json::json!({"first_name": format!("{name}a")})));
        assert_eq!(field("a\u{202E}b\nc\u{0}d", 10), "abcd");
        assert_eq!(field("  x  ", 10), "x");
        let d = details(&user(&"f".repeat(500), &"l".repeat(500), "", &"p".repeat(500), &"e".repeat(500)));
        assert_eq!(d.position.chars().count(), POSITION_MAX);
        assert_eq!(d.email.chars().count(), 128);
        assert_eq!(d.title.chars().count(), 2 * NAME_MAX + 1);
        assert!(!field("# **bold** [x](http://y)", 50).is_empty()); // shown as it is: never rendered as markdown
    }

    #[test]
    fn only_plain_usernames_can_be_mentioned() {
        assert!(mentionable("j.doe-1_x"));
        for bad in ["", "a b", "a@b", "x\n", "é", &"a".repeat(65)] {
            assert!(!mentionable(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_mention_is_added_after_a_space() {
        assert_eq!(with_mention("", "jd"), "@jd ");
        assert_eq!(with_mention("hi", "jd"), "hi @jd ");
        assert_eq!(with_mention("hi ", "jd"), "hi @jd ");
        assert_eq!(with_mention("hi\n", "jd"), "hi\n@jd ");
    }

    #[test]
    fn the_patch_has_only_what_changed() {
        let me = user("Jane", "Doe", "JD", "Boss", "");
        assert_eq!(patch_body(&me, "Jane", "Doe", "JD", "Boss"), None);
        assert_eq!(patch_body(&me, " Jane ", "Doe", "JD", "Boss"), None); // trimming is not a change
        assert_eq!(patch_body(&me, "Jane", "Smith", "JD", "Boss"), Some(serde_json::json!({"last_name": "Smith"})));
        assert_eq!(patch_body(&me, "Jane", "Doe", "", "CEO"), Some(serde_json::json!({"nickname": "", "position": "CEO"}))); // emptying a field is a change
        assert_eq!(patch_body(&me, "Ja\u{0}ne", "Doe", "JD", "Boss"), None);
        let long = patch_body(&me, &"x".repeat(300), "Doe", "JD", "Boss").unwrap();
        assert_eq!(long["first_name"].as_str().unwrap().chars().count(), NAME_MAX);
    }

    #[test]
    fn the_zone_is_checked_and_automatic_wins_when_on() {
        use serde_json::json;
        let paris = crate::dates::zone("Europe/Paris");
        assert_eq!(zone_of(&json!({"useAutomaticTimezone": "true", "automaticTimezone": "Europe/Paris", "manualTimezone": "Asia/Tokyo"})), paris);
        assert_eq!(zone_of(&json!({"useAutomaticTimezone": "false", "automaticTimezone": "Asia/Tokyo", "manualTimezone": "Europe/Paris"})), paris);
        assert_eq!(zone_of(&json!({"useAutomaticTimezone": "true", "automaticTimezone": "", "manualTimezone": "Europe/Paris"})), paris);
        for bad in ["Not/AZone", "../../etc/passwd", "", &"A".repeat(500)] {
            assert_eq!(zone_of(&json!({"useAutomaticTimezone": "true", "automaticTimezone": bad, "manualTimezone": ""})), None, "{bad:?}");
        }
        assert_eq!(zone_of(&json!("x")), None);
        assert_eq!(zone_of(&json!(null)), None);
    }

    #[test]
    fn the_local_time_follows_the_zone_and_the_clock_style() {
        let now = Timestamp::from_second(1_800_000_000 + 13 * 3600).unwrap(); // 2027-01-15 21:00 UTC
        assert_eq!(local_time(crate::dates::zone("Asia/Tokyo").unwrap(), now, false), "06:00 JST");
        assert_eq!(local_time(crate::dates::zone("Asia/Tokyo").unwrap(), now, true), "6:00 AM JST");
        let summer = Timestamp::from_second(1_815_000_000).unwrap(); // 2027-07-07 22:40 UTC
        for (zone, t, want) in [("Europe/Paris", now, "22:00 CET"), ("Europe/Paris", summer, "00:40 CEST"), ("America/New_York", summer, "18:40 EDT"), ("Australia/Lord_Howe", now, "08:00 +11"), ("America/Sao_Paulo", now, "18:00 -03"), ("Asia/Calcutta", now, "02:30 IST"), ("UTC", now, "21:00 UTC"), ("Etc/GMT+5", now, "16:00 -05")] {
            assert_eq!(local_time(zone_of(&serde_json::json!({"manualTimezone": zone})).unwrap(), t, false), want, "{zone}");
        }
    }

    #[test]
    fn last_online_only_for_people_who_are_not_active() {
        assert_eq!(last_online(Some(Presence::Offline), 1_000_000 * 1000, 1_000_000 + 7200).as_deref(), Some("2 hours ago"));
        assert!(last_online(Some(Presence::Away), 1000, 5000).is_some());
        assert_eq!(last_online(Some(Presence::Online), 1000, 5000), None);
        assert_eq!(last_online(Some(Presence::Offline), 0, 5000), None);
        assert_eq!(last_online(None, 1000, 5000), None);
    }

    #[test]
    fn only_live_channels_can_be_added_to() {
        let ch = |id: &str, kind: &str, name: &str, gone: i64| Channel { id: id.repeat(26), kind: kind.into(), display_name: name.into(), name: name.into(), purpose: String::new(), header: String::new(), total_msg_count: 0, last_post_at: 0, delete_at: gone, team_id: String::new() };
        let all = |ids: &str, may| ids.chars().map(|c| (c.to_string().repeat(26), may)).collect::<HashMap<_, _>>();
        let (v, more) = addable(&[ch("a", "O", "Zed", 0), ch("b", "P", "alpha", 0), ch("c", "D", "dm", 0), ch("d", "O", "old", 5), ch("e", "G", "grp", 0), ch("f", "O", "not mine", 0)], &all("abcde", (true, true)), 10);
        assert_eq!(more, 0);
        assert_eq!(v.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["alpha", "Zed"]);
        assert_eq!(addable(&[ch("a", "O", "x", 0), ch("b", "O", "y", 0), ch("c", "O", "z", 0)], &all("abc", (true, false)), 1).1, 2);
        let twin = |id, handle: &str| Channel { name: handle.into(), ..ch(id, "O", "General", 0) };
        let (v, _) = addable(&[twin("b", "general-2"), twin("a", "general")], &all("ab", (true, false)), 9);
        assert_eq!(v.iter().map(|t| (t.name.as_str(), t.handle.as_str())).collect::<Vec<_>>(), [("General", "general"), ("General", "general-2")]);
        assert!(addable(&[ch("a", "O", "x", 0), ch("b", "P", "y", 0)], &[("a".repeat(26), (false, true)), ("b".repeat(26), (true, false))].into(), 9).0.is_empty(), "the permission for the other kind");
    }

    #[test]
    fn someone_is_added_only_after_a_yes_that_enter_does_not_give() {
        let target = Target { id: "c1".into(), name: "General".into(), handle: "general-2".into(), private: true };
        let mut ask = Some(target.clone());
        let ctx = egui::Context::default();
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let frame = |ask: &mut Option<Target>, events: Vec<egui::Event>| {
            crate::icons::SEEN.with(|s| s.borrow_mut().clear());
            let mut got = None;
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0))), events, ..Default::default() };
            ctx.run_ui(input, |ui| got = confirm_add(ui, ask, "ann", "Ann Archer", "One")).textures_delta.clear();
            got
        };
        for events in [vec![], vec![], vec![key(egui::Key::Enter)], vec![]] {
            assert_eq!(frame(&mut ask, events), None);
        }
        assert!(ask.is_some(), "Enter answers nothing");
        let at = crate::icons::SEEN.with(|s| s.borrow().iter().find(|(n, _)| n == "button Add to channel").map(|(_, r)| r.center())).expect("drawn");
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        frame(&mut ask, vec![egui::Event::PointerMoved(at), press(true)]);
        assert_eq!((frame(&mut ask, vec![press(false)]), &ask), (Some(target.clone()), &None));
        ask = Some(target);
        for events in [vec![], vec![key(egui::Key::Escape)]] {
            assert_eq!(frame(&mut ask, events), None);
        }
        assert!(ask.is_none(), "Esc says no");
    }

    #[test]
    fn where_i_may_add_members_comes_from_all_my_roles() {
        let role = |name: &str, p: &[&str]| serde_json::json!({"name": name, "permissions": p});
        let mine = serde_json::json!([{"channel_id": "c1", "roles": "channel_user"}, {"channel_id": "c2", "roles": "channel_user channel_admin"}, {"channel_id": "c3", "roles": null}, 5]);
        let roles = Value::Array(vec![role("channel_user", &["manage_public_channel_members"]), role("channel_admin", &["manage_private_channel_members"])]);
        let got = may_add(&Value::Null, &roles, &mine);
        assert_eq!((got["c1"], got["c2"], got["c3"], got.len()), ((true, false), (true, true), (false, false), 3));
        let admin = Value::Array(vec![role("system_admin", &["manage_public_channel_members", "manage_private_channel_members"])]);
        assert_eq!(may_add(&admin, &Value::Null, &mine)["c3"], (true, true));
    }

    #[test]
    fn add_to_channel_is_offered_only_for_an_answer_about_this_team() {
        let mut app = App::new(egui::Context::default(), Default::default(), None);
        app.teams = vec![Team { id: "t1".into(), name: "t1".into(), display_name: "One".into(), delete_at: 0, last_team_icon_update: 0 }];
        app.open_profile("a".repeat(26));
        let known = |app: &App| app.profile.may_add.as_ref().map(|(_, m)| m.len());
        assert_eq!(known(&app), Some(0), "asked, nothing offered yet");
        let answer = || Ok(HashMap::from([("x".to_string(), (true, true))]));
        app.on_may_add_to("t2", answer());
        assert_eq!(known(&app), Some(0));
        app.on_may_add_to("t1", answer());
        assert_eq!(known(&app), Some(1));
        app.on_may_add_to("t1", Err("500".into()));
        assert_eq!(known(&app), None, "asked again for the next card");
    }

    #[test]
    fn a_card_takes_only_answers_for_its_own_person() {
        let mut app = App::new(egui::Context::default(), Default::default(), Some(crate::demo::Run::for_scene("main")));
        let (a, b) = ("a".repeat(26), "b".repeat(26));
        app.open_profile(a.clone());
        app.on_profile_seen(b.clone(), 99);
        app.on_profile_seen(a.clone(), 42);
        assert_eq!(app.profile.card.as_ref().map(|c| c.seen), Some(42));
        app.open_profile(b.clone()); // a new card starts clean: nothing of the last person is left
        assert_eq!(app.profile.card.as_ref().map(|c| (c.id.as_str(), c.seen, c.picking)), Some((b.as_str(), 0, false)));
        app.on_profile_seen(a, 7);
        assert_eq!(app.profile.card.as_ref().map(|c| c.seen), Some(0));
    }

    fn frames(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
        let mut events = Some(events);
        for _ in 0..4 {
            crate::icons::SEEN.with(|s| s.borrow_mut().clear());
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))), events: events.take().unwrap_or_default(), ..Default::default() };
            ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
        }
        crate::icons::SEEN.with(|s| s.borrow().clone())
    }

    /// In a direct message the picture and the name in the header open the other person's card; in a channel the name does nothing.
    #[test]
    fn the_dm_header_picture_and_name_open_the_profile_card() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene("main")));
        frames(&mut app, &ctx, vec![]);
        app.demo_tick(&ctx);
        let click = |app: &mut App, what: &str| {
            let seen = frames(app, &ctx, vec![]);
            let at = seen.iter().find(|(l, _)| l == what)?.1.center();
            let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            frames(app, &ctx, vec![egui::Event::PointerMoved(at), press(true), press(false)]);
            Some(())
        };
        click(&mut app, "title").unwrap();
        assert!(app.profile.card.is_none(), "a channel title is not a button");
        assert!(click(&mut app, "title-avatar").is_none(), "a channel has no picture");
        let me = app.my_id().to_string();
        let (dm, other) = app.channels.iter().filter(|c| c.kind == "D").find_map(|c| dm_other(&c.name, &me).filter(|o| *o != me).map(|o| (c.id.clone(), o.to_string()))).expect("a demo direct message");
        app.current = Some(dm);
        for what in ["title", "title-avatar"] {
            click(&mut app, what).expect("drawn");
            assert_eq!(app.profile.card.as_ref().map(|c| c.id.as_str()), Some(other.as_str()), "{what}");
            app.profile.close();
        }
    }

    #[test]
    fn only_a_small_png_or_jpeg_file_is_read_for_upload() {
        let d = std::env::temp_dir().join(format!("matterless-picture-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let file = |name: &str, bytes: &[u8]| {
            std::fs::write(d.join(name), bytes).unwrap();
            read_picture(&d.join(name))
        };
        let encoded = |format| {
            let mut out = std::io::Cursor::new(vec![]);
            image::DynamicImage::new_rgb8(3, 2).write_to(&mut out, format).unwrap();
            out.into_inner()
        };
        let png = encoded(image::ImageFormat::Png);
        assert_eq!(file("a", &png).unwrap(), png);
        assert!(file("b", &encoded(image::ImageFormat::Jpeg)).is_ok());
        assert!(file("e", b"\x89PNG\r\n\x1a\nrest").unwrap_err().contains("not a readable picture"));
        assert!(!too_many_pixels(7680, 4320) && too_many_pixels(7681, 4320) && too_many_pixels(u32::MAX, u32::MAX));
        assert!(file("c.png", b"GIF89a").unwrap_err().contains("PNG or JPEG"), "the content decides, not the name");
        let mut big = png;
        big.resize(PICTURE_MAX as usize + 1, 0);
        assert!(file("d", &big).unwrap_err().contains("bigger"));
        assert!(read_picture(&d).is_err(), "a folder");
        assert!(read_picture(&d.join("missing")).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn one_upload_at_a_time_and_its_failure_is_shown() {
        let mut app = App::new(egui::Context::default(), Default::default(), Some(crate::demo::Run::for_scene("main")));
        app.upload_picture("x".into());
        app.drop_team_view();
        assert!(app.profile.uploading);
        app.on_picture_set(Err("locked\u{202E}".into()));
        assert!(!app.profile.uploading);
        assert_eq!(app.profile.picture_error, "locked");
        assert_eq!(app.status, "Could not change your picture: locked");
    }

    #[test]
    fn the_add_note_names_both_and_cleans_the_reason() {
        assert_eq!(add_note("ann", "# town-square", None), "Added ann to # town-square.");
        assert_eq!(add_note("ann", "# dev", Some("no\u{202E}pe")), "Could not add ann to # dev: nope");
    }

    #[test]
    fn look_alike_letters_are_pointed_out_on_a_card_and_before_a_link_opens() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(crate::demo::Run::for_scene("main")));
        let draw = |app: &mut App| {
            let mut seen = String::new();
            for _ in 0..4 {
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), egui::vec2(1280.0, 800.0))), ..Default::default() };
                let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
                out.textures_delta.clear();
                seen = out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect::<Vec<_>>().join("|");
            }
            seen
        };
        draw(&mut app); // the demo sets its scene up first
        for (first, warned) in [("Аnn", true), ("Анна", false)] {
            let id = "u".repeat(26);
            app.open_profile(id.clone());
            app.on_profile(id.clone(), Ok(Me { id, ..user(first, "Lee", "", "", "") }));
            let seen = draw(&mut app);
            assert_eq!(seen.contains("mixes letters of two alphabets"), warned, "{first}: {seen}");
        }
        app.profile.close();
        app.link_ask = Some(("https://pаypal.com".into(), "https://pаypal.com/x".into()));
        let seen = draw(&mut app);
        assert!(seen.contains("look-alike letters") && seen.contains("https://xn--pypal-4ve.com/x"), "{seen}");
    }
}
