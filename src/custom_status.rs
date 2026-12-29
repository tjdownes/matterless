// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Custom status and timed Do Not Disturb (spec 051). The pure rules come first, with tests: reading a user's `props.customStatus`, expiry,
//! "clear after" choices turned into an end time (in the local time zone), the request bodies, and when Do Not Disturb is still on.
//! The dialog and the handlers are `impl App` blocks at the end (this module is a child of the crate root, so it can reach `App`'s fields).

use super::*;
use jiff::civil::Weekday;
use jiff::{Timestamp, ToSpan, ZonedDateTime};
use serde_json::Value;

/// Longest custom status text (characters), the server's own limit.
pub const TEXT_MAX: usize = 100;
/// The emoji a status gets when only text was typed (what the official client does).
const DEFAULT_EMOJI: &str = "speech_balloon";
/// Longest `props.customStatus` string that is parsed at all.
const RAW_MAX: usize = 4096;
/// Longest list of recent statuses that is parsed at all.
const RECENT_RAW_MAX: usize = RAW_MAX * RECENT_MAX;
/// How many people's statuses are asked for again after a reconnect: one request.
const REREAD_MAX: usize = 100;
/// How many recent statuses are offered, and how many other people's statuses are remembered.
const RECENT_MAX: usize = 5;
const OTHERS_MAX: usize = 500;

/// A custom status as shown: cleaned and bounded when it is read.
#[derive(Clone, Debug, PartialEq)]
pub struct CustomStatus {
    /// An emoji name (valid for a URL path), possibly empty.
    pub emoji: String,
    pub text: String,
    /// Unix seconds when it stops showing; None when it does not expire.
    pub expires: Option<i64>,
    /// The server said it expires (a "clear after" other than "don't clear"): without a readable time it is not shown.
    timed: bool,
}

impl CustomStatus {
    /// Still to be shown at `now` (unix seconds). Nothing to show means not active either.
    pub fn active(&self, now: i64) -> bool {
        (!self.emoji.is_empty() || !self.text.is_empty()) && self.expires.map_or(!self.timed, |e| e > now)
    }
}

/// "Clear after" choices of a custom status.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Clear {
    Never,
    Minutes30,
    Hour1,
    Hours4,
    Today,
    ThisWeek,
    /// A time of one's own (unix seconds; 0: what is typed is not a time ahead).
    At(i64),
}

impl Clear {
    pub const ALL: [Clear; 6] = [Clear::Never, Clear::Minutes30, Clear::Hour1, Clear::Hours4, Clear::Today, Clear::ThisWeek];

    pub fn label(self) -> &'static str {
        match self {
            Clear::Never => "Don't clear",
            Clear::Minutes30 => "30 minutes",
            Clear::Hour1 => "1 hour",
            Clear::Hours4 => "4 hours",
            Clear::Today => "Today",
            Clear::ThisWeek => "This week",
            Clear::At(_) => "Date and time…",
        }
    }

    /// The server's name for it.
    fn api(self) -> &'static str {
        match self {
            Clear::Never => "", // (any other name is refused without an end time)
            Clear::Minutes30 => "thirty_minutes",
            Clear::Hour1 => "one_hour",
            Clear::Hours4 => "four_hours",
            Clear::Today => "today",
            Clear::ThisWeek => "this_week",
            Clear::At(_) => "date_and_time",
        }
    }

    /// When it ends, counted from `now`: "today" is the end of today's date, "this week" the end of the coming Sunday (both local time).
    pub fn ends(self, now: &ZonedDateTime) -> Option<ZonedDateTime> {
        match self {
            Clear::Never => None,
            Clear::Minutes30 => Some(now + 30.minutes()),
            Clear::Hour1 => Some(now + 1.hour()),
            Clear::Hours4 => Some(now + 4.hours()),
            Clear::Today => Some(end_of_day(now, 0)),
            Clear::ThisWeek => Some(end_of_day(now, now.weekday().until(Weekday::Sunday).into())),
            Clear::At(t) => Timestamp::from_second(t).ok().map(|t| t.to_zoned_datetime(now.time_zone().clone())),
        }
    }
}

/// 23:59:59 local, `days` days after today's date (a time that does not exist that day, in a clock change, moves to the next one that does).
fn end_of_day(now: &ZonedDateTime, days: i64) -> ZonedDateTime {
    let at = (now.date() + days.days()).at(23, 59, 59, 0);
    crate::dates::latest(now, at).unwrap_or_else(|| now + (24 * days.max(1)).hours())
}

/// The base name of an emoji name as the web client stores it: `name` or `name::skin-tone-N` (N 2 to 6); None when it is neither.
/// Each part is path-safe, so the base name is all that is ever looked up.
pub fn base_emoji(name: &str) -> Option<&str> {
    let (base, tone) = match name.split_once("::skin-tone-") {
        Some((b, t)) => (b, Some(t)),
        None => (name, None),
    };
    (valid_emoji_name(base) && tone.is_none_or(|t| matches!(t, "2" | "3" | "4" | "5" | "6"))).then_some(base)
}

/// Read `props.customStatus`: the server stores it as a JSON string (an object is accepted too). Odd, huge or empty input is None; the
/// emoji must be a real name, the text is cleaned and cut to `TEXT_MAX`.
pub fn parse(raw: &Value) -> Option<CustomStatus> {
    let parsed;
    let v = match raw {
        Value::String(s) if s.len() <= RAW_MAX => {
            parsed = serde_json::from_str::<Value>(s).ok()?;
            &parsed
        }
        Value::Object(_) => raw,
        _ => return None,
    };
    let emoji = v["emoji"].as_str().filter(|e| base_emoji(e).is_some()).unwrap_or_default().to_string();
    let text = crate::clean_to(v["text"].as_str().unwrap_or_default(), usize::MAX).trim().chars().take(TEXT_MAX).collect::<String>();
    // Go's zero time ("0001-01-01…", what a status that never expires carries) and anything unreadable count as "no time"
    let expires = v["expires_at"].as_str().and_then(|s| s.parse::<Timestamp>().ok()).map(|d| d.as_second()).filter(|t| *t > 0);
    let timed = !matches!(v["duration"].as_str().unwrap_or_default(), "" | "dont_clear");
    let c = CustomStatus { emoji, text, expires, timed };
    (!c.emoji.is_empty() || !c.text.is_empty()).then_some(c)
}

/// The custom status inside a user's `props` object (None: none set, or not readable).
pub fn from_props(props: &Value) -> Option<CustomStatus> {
    parse(props.get("customStatus")?)
}

/// The body of `PUT /users/me/status/custom`; None when there is neither emoji nor text, or the emoji name is not valid.
pub fn set_body(emoji: &str, text: &str, clear: Clear, now: &ZonedDateTime) -> Option<Value> {
    let text: String = crate::clean_to(text, usize::MAX).trim().chars().take(TEXT_MAX).collect();
    let emoji = emoji.trim();
    if text.is_empty() && emoji.is_empty() || !emoji.is_empty() && base_emoji(emoji).is_none() {
        return None;
    }
    let mut body = serde_json::json!({"emoji": if emoji.is_empty() { DEFAULT_EMOJI } else { emoji }, "text": text, "duration": clear.api()});
    if let Some(end) = clear.ends(now) {
        body["expires_at"] = Value::String(format!("{:.0}", end.timestamp()));
    }
    Some(body)
}

/// How long Do Not Disturb lasts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DndFor {
    DontClear,
    Minutes30,
    Hour1,
    Hours2,
    Tomorrow,
}

impl DndFor {
    pub const ALL: [DndFor; 5] = [DndFor::DontClear, DndFor::Minutes30, DndFor::Hour1, DndFor::Hours2, DndFor::Tomorrow];

    pub fn label(self) -> &'static str {
        match self {
            DndFor::DontClear => "Don't clear",
            DndFor::Minutes30 => "30 minutes",
            DndFor::Hour1 => "1 hour",
            DndFor::Hours2 => "2 hours",
            DndFor::Tomorrow => "Tomorrow",
        }
    }

    /// The end as unix seconds; "tomorrow" is 9:00 the next morning, local time (as in the official client).
    pub fn end(self, now: &ZonedDateTime) -> Option<i64> {
        let d = match self {
            DndFor::DontClear => return None,
            DndFor::Minutes30 => now + 30.minutes(),
            DndFor::Hour1 => now + 1.hour(),
            DndFor::Hours2 => now + 2.hours(),
            DndFor::Tomorrow => crate::dates::latest(now, (now.date() + 1.day()).at(9, 0, 0, 0)).unwrap_or_else(|| now + 24.hours()),
        };
        Some(d.timestamp().as_second())
    }
}

/// The body of `PUT /users/{me}/status` for Do Not Disturb (`end` in unix seconds; None: until I change it).
pub fn dnd_body(me: &str, end: Option<i64>) -> Value {
    let mut body = serde_json::json!({"user_id": me, "status": "dnd"});
    if let Some(e) = end {
        body["dnd_end_time"] = Value::from(e);
    }
    body
}

/// My Do Not Disturb end after the server said my status is `status` (with `dnd_end_time` `end`, unix seconds, when it has one): no end
/// unless it is Do Not Disturb with a real time. An unknown end means no expiry, and the presence itself keeps silencing popups.
pub fn dnd_end_after(status: &str, end: Option<i64>) -> Option<i64> {
    if status == "dnd" { end.filter(|e| *e > 0) } else { None }
}

/// Whether this status of mine silences notifications: Do Not Disturb, and out of office, as in the web app.
pub fn silences(status: &str) -> bool {
    matches!(status, "dnd" | "ooo")
}

/// The custom status I have after a set (`set` is its body) or clear (`None`) finished: the server's own answer when the re-read worked,
/// else what was sent (nothing for a clear); or the server's reason.
pub fn settled(my_id: &str, result: Result<Option<&Me>, &str>, set: Option<&Value>) -> Result<Option<CustomStatus>, String> {
    match result {
        Err(e) => Err(e.to_string()),
        Ok(Some(u)) if u.id == my_id => Ok(u.custom_status.clone()),
        Ok(_) => Ok(set.and_then(parse)),
    }
}

/// The "clear after" a dialog starts with: the status I already have keeps not expiring if it does not, a new one ends today.
pub fn default_clear(existing: Option<&CustomStatus>) -> Clear {
    match existing {
        Some(c) if c.expires.is_none() => Clear::Never,
        _ => Clear::Today,
    }
}

/// Whether Do Not Disturb holds now: the server says so, and the end time I know of (if any) has not passed.
pub fn dnd_active(server_says_dnd: bool, end: Option<i64>, now: i64) -> bool {
    server_says_dnd && end.is_none_or(|e| e > now)
}

/// "14:30" (or "2:30 PM") when `end` is today, else with the weekday ("Fri 09:00"), in the time zone of `now`.
pub fn until_label(end: i64, now: &ZonedDateTime, twelve: bool) -> String {
    let Ok(e) = Timestamp::from_second(end).map(|t| t.to_zoned_datetime(now.time_zone().clone())) else { return String::new() };
    let clock = if twelve { "%-I:%M %p" } else { "%H:%M" };
    e.strftime(&if e.date() == now.date() { clock.to_string() } else { format!("%a {clock}") }).to_string()
}

/// What lives for one session.
#[derive(Default)]
pub struct State {
    dialog: Option<Dialog>,
    /// Other people's statuses, from profile fetches and live updates (None: known to have none). Bounded.
    others: HashMap<String, Option<CustomStatus>>,
    /// When my Do Not Disturb ends, if I set it here with an end.
    pub dnd_until: Option<i64>,
    /// The server says I am out of office.
    pub away_office: bool,
    /// The statuses I set lately, newest first: my account's (`recent_custom_statuses`, kept by the server), and what was set here since.
    recent: Vec<(String, String)>,
}

struct Dialog {
    emoji: String,
    text: String,
    clear: Clear,
    /// The text of `Clear::At`.
    when: String,
    saving: bool,
    error: String,
}

impl State {
    /// Remember what the server says about someone (a full user object arrived).
    pub fn note(&mut self, id: &str, c: Option<CustomStatus>) {
        if self.others.len() >= OTHERS_MAX
            && !self.others.contains_key(id)
            && let Some(k) = self.others.keys().next().cloned()
        {
            self.others.remove(&k);
        }
        self.others.insert(id.to_string(), c);
    }

    /// Someone's status, as far as we know (expired ones do not show).
    pub fn of(&self, id: &str) -> Option<&CustomStatus> {
        self.others.get(id)?.as_ref().filter(|c| c.active(now_unix()))
    }

    /// My account's recent statuses, from the preferences at sign-in or live. A value that cannot be read changes nothing.
    pub fn note_recent(&mut self, p: &Value, deleted: bool) {
        if p["category"] != "custom_status" || p["name"] != "recent_custom_statuses" {
            return;
        }
        if deleted {
            self.recent.clear();
        } else if let Some(l) = p["value"].as_str().filter(|s| s.len() <= RECENT_RAW_MAX).and_then(|s| serde_json::from_str::<Vec<Value>>(s).ok()) {
            self.recent = l.iter().filter_map(parse).take(RECENT_MAX).map(|c| (c.emoji, c.text)).collect();
        }
    }

    /// Whose status to ask for after a reconnect: everyone known to have one, then the people of my direct messages.
    /// shortcut: someone else's first status set meanwhile shows with their next change; add everyone on screen to this request if that is missed.
    pub fn reread<'a>(&'a self, partners: impl Iterator<Item = &'a str>) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        let known = self.others.iter().filter(|o| o.1.is_some()).map(|o| o.0.as_str());
        known.chain(partners).filter(|id| crate::safe_id(id).is_ok() && seen.insert(*id)).take(REREAD_MAX).map(String::from).collect()
    }

    fn remember(&mut self, emoji: &str, text: &str) {
        self.recent.retain(|r| (r.0.as_str(), r.1.as_str()) != (emoji, text));
        self.recent.insert(0, (emoji.to_string(), text.to_string()));
        self.recent.truncate(RECENT_MAX);
    }
}

/// The emoji as a character, or nothing when the name is not a standard emoji (a custom one is a `picture`).
pub fn glyph(name: &str) -> &'static str {
    base_emoji(name).and_then(emoji::lookup).map_or("", |e| e.glyph.as_str())
}

/// The server's picture for an emoji that is no standard one, at most `size` points high, once it is loaded (it is asked for the first time).
pub fn picture(ui: &egui::Ui, name: &str, size: f32, custom: &custom_emoji::State) -> Option<egui::load::SizedTexture> {
    // (not being in view here only stops the animation: the caller may paint somewhere else, like the sidebar's footer)
    let visible = ui.is_rect_visible(egui::Rect::from_min_size(ui.cursor().min, vec2(size, size)));
    let name = base_emoji(name).filter(|n| emoji::lookup(n).is_none())?;
    Some(sized(custom.texture_at(name, ui.input(|i| i.time), visible)?, size))
}

/// Is any part of the sidebar row about to be allocated in view?
pub fn row_in_view(ui: &egui::Ui) -> bool {
    ui.is_rect_visible(egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), crate::sidebar::ROW_H)))
}

/// `picture` for a sidebar row: one out of view asks for nothing and shows only what is already here.
pub fn row_picture(ui: &egui::Ui, name: &str, size: f32, custom: &custom_emoji::State, in_view: bool) -> Option<egui::load::SizedTexture> {
    if in_view {
        return picture(ui, name, size, custom);
    }
    let name = base_emoji(name).filter(|n| emoji::lookup(n).is_none())?;
    Some(sized(custom.loaded(name)?, size))
}

fn sized(t: &egui::TextureHandle, size: f32) -> egui::load::SizedTexture {
    let [w, h] = t.resolution();
    let (w, h) = crate::media::fit_size(w as i64, h as i64, size * 1.5, size);
    egui::load::SizedTexture::new(t.id(), vec2(w, h))
}

/// The emoji as text: a character, or the name of a custom one.
fn emoji_text(name: &str) -> String {
    match glyph(name) {
        "" if !name.is_empty() => format!(":{name}:"),
        g => g.to_string(),
    }
}

/// "😀 In a meeting", or ":party_parrot: In a meeting" for a custom emoji: where only text fits (menus, names for screen readers).
pub fn line(c: &CustomStatus) -> String {
    in_words(&c.emoji, &c.text)
}

fn in_words(emoji: &str, text: &str) -> String {
    [emoji_text(emoji).as_str(), text].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ")
}

/// A status in a row: the picture of a custom emoji once it is there, and the text; everything else as `line`.
pub fn show_line(ui: &mut egui::Ui, emoji: &str, text: &str, font: f32, custom: &custom_emoji::State) {
    let label = |ui: &mut egui::Ui, t: &str| drop(ui.add(egui::Label::new(RichText::new(t).size(font).color(pal().body)).truncate()));
    match picture(ui, emoji, font * 1.3, custom) {
        Some(t) => drop(ui.horizontal(|ui| {
            ui.add(egui::Image::new(t).alt_text(emoji));
            label(ui, text);
        })),
        None => label(ui, &in_words(emoji, text)),
    }
    if custom.has_wants() {
        ui.ctx().request_repaint(); // the picture is fetched at the start of a frame
    }
}

pub fn now_unix() -> i64 {
    Timestamp::now().as_second()
}

/// `App::my_custom` for a caller that may only borrow `me`.
pub fn shown_of(me: Option<&Me>) -> Option<&CustomStatus> {
    me?.custom_status.as_ref().filter(|c| c.active(now_unix()))
}

impl App {
    pub fn cstat_modal(&self) -> bool {
        self.cstat.dialog.is_some()
    }

    /// My status as shown now (expired ones do not show).
    pub fn my_custom(&self) -> Option<&CustomStatus> {
        shown_of(self.me.as_ref())
    }

    /// Someone else's, as far as we know (expired ones do not show).
    pub fn custom_of(&self, id: &str) -> Option<&CustomStatus> {
        self.cstat.of(id)
    }

    pub fn dnd_now(&self) -> bool {
        self.cstat.away_office || dnd_active(self.who.presence.get(self.my_id()).copied() == Some(Presence::Dnd), self.cstat.dnd_until, now_unix())
    }

    /// When my Do Not Disturb ends ("until 14:30"), if it is on and the end is known.
    pub fn dnd_label(&self) -> Option<String> {
        let end = self.cstat.dnd_until.filter(|_| self.dnd_now())?;
        Some(until_label(end, &Timestamp::now().to_zoned_datetime(crate::dates::here()), self.settings.is_12h(&self.lang)))
    }

    pub fn open_cstat_dialog(&mut self) {
        if self.me.is_none() || self.other_windows() {
            return;
        }
        let (emoji, text) = self.my_custom().map(|c| (c.emoji.clone(), c.text.clone())).unwrap_or_default();
        let clear = default_clear(self.my_custom());
        self.cstat.dialog = Some(Dialog { emoji, text, clear, when: String::new(), saving: false, error: String::new() });
    }

    /// The emoji picker chose a name for the open dialog.
    pub fn cstat_emoji_picked(&mut self, name: String) {
        match self.cstat.dialog.as_mut() {
            Some(d) if base_emoji(&name).is_some() => d.emoji = name,
            Some(d) => d.error = "That emoji cannot be used in a status.".into(),
            None => {}
        }
    }

    /// Choose Do Not Disturb for `d`: shown at once, sent on its own thread (a refusal comes back as `StatusFailed`).
    pub fn set_dnd(&mut self, d: DndFor) {
        let me = self.my_id().to_string();
        let end = d.end(&crate::dates::now());
        self.who.my_status_set = Some(std::time::Instant::now());
        self.who.presence.insert(me.clone(), Presence::Dnd);
        self.cstat.dnd_until = end;
        self.cstat.away_office = false;
        self.cmd(Cmd::SetDnd(me, end));
    }

    /// I chose another presence: a Do Not Disturb end time no longer applies.
    pub fn dnd_cleared(&mut self) {
        self.cstat.dnd_until = None;
        self.cstat.away_office = false;
    }

    pub fn clear_custom(&mut self) {
        if let Some(m) = self.me.as_mut() {
            m.custom_status = None; // shown at once; a refusal asks for the user again
        }
        self.cmd(Cmd::ClearCustom);
    }

    /// The answer to a set or clear: the user as the server has it now, or the reason it said no.
    pub fn on_custom_result(&mut self, r: Result<Option<Me>, String>, set: Option<Value>) {
        match settled(self.my_id(), r.as_ref().map(Option::as_ref).map_err(String::as_str), set.as_ref()) {
            Ok(c) => {
                if let Some(m) = self.me.as_mut() {
                    m.custom_status = c.clone();
                }
                if let (Some(c), Some(_)) = (c, set) {
                    self.cstat.remember(&c.emoji, &c.text);
                    self.cstat.dialog = None;
                }
            }
            Err(e) => {
                let e = clean_to(&e, 200);
                match self.cstat.dialog.as_mut() {
                    Some(d) => {
                        d.saving = false;
                        d.error = e;
                    }
                    None => self.status = format!("Could not change your custom status: {e}"),
                }
                self.cmd(Cmd::Profile(self.my_id().to_string())); // what the server really has (also undoes a clear that was refused)
            }
        }
    }

    /// A live `user_updated`: my own status replaces mine, another person's is remembered. A trimmed user object without `props` does not get here.
    pub fn on_user_props(&mut self, id: String, c: Option<CustomStatus>) {
        if id == self.my_id() {
            if let Some(m) = self.me.as_mut() {
                m.custom_status = c;
            }
        } else {
            self.cstat.note(&id, c);
        }
    }

    pub fn cstat_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut d) = self.cstat.dialog.take() else { return };
        let recent = self.cstat.recent.clone();
        let (mut save, mut pick, mut cancel) = (false, false, false);
        let picking = self.picker.is_some();
        let (e0, t0) = self.my_custom().map(|c| (c.emoji.clone(), c.text.clone())).unwrap_or_default();
        let dirty = d.emoji != e0 || d.text.trim() != t0.trim();
        let resp = crate::dialog::Dialog::new("custom-status", "Set a custom status").keep_on_backdrop().dirty(dirty).actions().show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| {
                ui.label(crate::kit::caption("Status"));
                ui.horizontal(|ui| {
                    let button = match picture(ui, &d.emoji, 20.0, &self.custom) {
                        Some(t) => egui::Button::image(t),
                        None => egui::Button::new(RichText::new(if d.emoji.is_empty() { "🙂".to_string() } else { emoji_text(&d.emoji) }).size(18.0)),
                    };
                    let r = ui.add_enabled(!d.saving, button.min_size(vec2(32.0, 32.0))).on_hover_text("Choose an emoji");
                    crate::a11y::name(&r, if d.emoji.is_empty() { "Choose an emoji".to_string() } else { format!("Choose an emoji, now {}", d.emoji) }.as_str());
                    if r.clicked() {
                        pick = true;
                    }
                    let r = crate::kit::Field::new("", &mut d.text).hint("What's your status?").max(TEXT_MAX).enabled(!d.saving).show(ui);
                    crate::a11y::name(&r, "Status");
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !d.saving {
                        save = true;
                    }
                });
                ui.label(crate::kit::caption("Clear after"));
                let clear = egui::ComboBox::from_id_salt("custom-status-clear").selected_text(d.clear.label()).show_ui(ui, |ui| {
                    for c in Clear::ALL {
                        ui.selectable_value(&mut d.clear, c, c.label());
                    }
                    let own = matches!(d.clear, Clear::At(_));
                    if ui.selectable_label(own, Clear::At(0).label()).clicked() && !own {
                        (d.clear, d.when) = (Clear::At(0), crate::forward::tomorrow_morning());
                    }
                });
                crate::a11y::name(&clear.response, "Clear after");
                if let Clear::At(at) = &mut d.clear {
                    let t = crate::forward::reminder_time(&d.when, &crate::dates::now());
                    *at = t.unwrap_or(0);
                    save |= crate::forward::when_field(ui, &mut d.when, false, t) && !d.saving;
                }
                if !recent.is_empty() {
                    crate::kit::section_header(ui, "Recent");
                    for (e, t) in &recent {
                        if crate::kit::list_row(ui, &in_words(e, t), 36.0, false, true, |ui, row| row.text(ui, |ui| show_line(ui, e, t, 14.0, &self.custom))).clicked() && !d.saving {
                            d.emoji = e.clone();
                            d.text = t.clone();
                        }
                    }
                }
                if !d.error.is_empty() {
                    crate::kit::banner(ui, crate::kit::Tone::Error, &d.error);
                }
            });
            dlg.footer(ui, |ui| {
                let ok = !d.saving && d.clear != Clear::At(0) && (!d.text.trim().is_empty() || !d.emoji.is_empty());
                if crate::kit::primary(ui, if d.saving { "Saving…" } else { "Set status" }, ok) {
                    save = true;
                }
                if crate::kit::secondary(ui, "Cancel", !d.saving) {
                    cancel = true;
                }
            });
        });
        if pick {
            self.picker = Some((PickFor::Status, String::new(), true));
        }
        if save && !d.saving && d.clear != Clear::At(0) && (!d.text.trim().is_empty() || !d.emoji.is_empty()) {
            match set_body(&d.emoji, &d.text, d.clear, &crate::dates::now()) {
                Some(body) => {
                    d.saving = true;
                    d.error.clear();
                    self.cmd(Cmd::SetCustom(body));
                }
                None => d.error = "That status cannot be used.".into(),
            }
        }
        // Esc while the picker is open closes the picker only; a save in flight keeps the window until it answers
        if !cancel && (d.saving || picking || pick || !resp.close) {
            self.cstat.dialog = Some(d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(y: i16, mo: i8, d: i8, h: i8, mi: i8) -> ZonedDateTime {
        jiff::civil::date(y, mo, d).at(h, mi, 0, 0).to_zoned_datetime(jiff::tz::TimeZone::fixed(jiff::tz::offset(2))).unwrap()
    }

    fn raw(s: &str) -> Value {
        Value::String(s.to_string())
    }

    #[test]
    fn the_props_string_is_read() {
        let c = parse(&raw(r#"{"emoji":"calendar","text":"In a meeting","duration":"thirty_minutes","expires_at":"2026-12-19T10:00:00Z"}"#)).unwrap();
        assert_eq!((c.emoji.as_str(), c.text.as_str()), ("calendar", "In a meeting"));
        assert_eq!(c.expires, Some(1_797_674_400));
        assert!(c.timed);
        let p = json!({"customStatus": r#"{"emoji":"x","text":"t"}"#, "other": 1});
        assert_eq!(from_props(&p).unwrap().text, "t");
        assert!(from_props(&json!({})).is_none());
    }

    #[test]
    fn odd_input_is_none_or_cleaned() {
        for bad in [Value::Null, json!(7), json!([1]), raw(""), raw("not json"), raw("[]"), raw("{}"), raw(r#"{"emoji":"","text":"   "}"#), raw(&format!("{{\"text\":\"{}\"}}", "a".repeat(5000)))] {
            assert!(parse(&bad).is_none(), "{bad:?}");
        }
        let c = parse(&raw(r#"{"emoji":"../../x","text":"hi\u202Efdp\nthere","duration":7}"#)).unwrap();
        assert_eq!(c.emoji, "", "a path-like emoji name is dropped");
        assert_eq!(c.text, "hifdpthere", "reordering and line breaks are removed");
        let long = parse(&raw(&format!("{{\"text\":\"{}\"}}", "é".repeat(300)))).unwrap();
        assert_eq!(long.text.chars().count(), TEXT_MAX);
        assert!(parse(&json!({"emoji": "smile", "text": "obj"})).is_some(), "an object is accepted too");
    }

    #[test]
    fn expiry_is_checked_against_the_clock() {
        let s = |expires: Option<&str>, duration: &str| parse(&json!({"emoji": "x", "text": "t", "duration": duration, "expires_at": expires})).unwrap();
        let now = 1_797_674_400;
        assert!(s(Some("2026-12-19T10:00:01Z"), "one_hour").active(now));
        assert!(!s(Some("2026-12-19T10:00:00Z"), "one_hour").active(now), "the end second itself is over");
        assert!(!s(Some("2026-12-19T09:00:00Z"), "today").active(now));
        assert!(s(Some("0001-01-01T00:00:00Z"), "dont_clear").active(now), "Go's zero time means no expiry");
        assert!(s(None, "dont_clear").active(now));
        assert!(s(None, "").active(now));
        assert!(!s(None, "one_hour").active(now), "a timed status without a readable time is not shown");
        assert!(!s(Some("garbage"), "today").active(now));
        assert!(!s(Some("2026-12-19T09:00:00Z"), "").active(now), "a time in the past wins over a missing duration");
    }

    #[test]
    fn clear_after_choices_become_end_times() {
        let rfc = |t: &ZonedDateTime| t.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string();
        let now = at(2026, 12, 19, 10, 15); // a Saturday, +02:00
        let end = |c: Clear| c.ends(&now).map(|d| rfc(&d));
        assert_eq!(end(Clear::Never), None);
        assert_eq!(end(Clear::Minutes30).as_deref(), Some("2026-12-19T10:45:00+02:00"));
        assert_eq!(end(Clear::Hour1).as_deref(), Some("2026-12-19T11:15:00+02:00"));
        assert_eq!(end(Clear::Hours4).as_deref(), Some("2026-12-19T14:15:00+02:00"));
        assert_eq!(end(Clear::Today).as_deref(), Some("2026-12-19T23:59:59+02:00"));
        assert_eq!(end(Clear::ThisWeek).as_deref(), Some("2026-12-20T23:59:59+02:00"), "the coming Sunday");
        let sunday = at(2026, 12, 20, 8, 0);
        assert_eq!(Clear::ThisWeek.ends(&sunday).map(|d| rfc(&d)).unwrap(), "2026-12-20T23:59:59+02:00");
        let monday = at(2026, 12, 21, 8, 0);
        assert_eq!(Clear::ThisWeek.ends(&monday).map(|d| rfc(&d)).unwrap(), "2026-12-27T23:59:59+02:00");
        let own = Clear::At(1_798_000_000);
        assert_eq!(own.ends(&now).map(|d| d.timestamp().as_second()), Some(1_798_000_000));
        assert_eq!(set_body("x", "y", own, &now).unwrap()["duration"], "date_and_time");
        let new_year = at(2026, 12, 31, 23, 0);
        assert_eq!(Clear::Today.ends(&new_year).map(|d| rfc(&d)).unwrap(), "2026-12-31T23:59:59+02:00");
    }

    #[test]
    fn the_set_body_is_what_the_server_expects() {
        let now = at(2026, 12, 19, 10, 15);
        assert_eq!(set_body("calendar", "  In a meeting ", Clear::Hour1, &now).unwrap(), json!({"emoji": "calendar", "text": "In a meeting", "duration": "one_hour", "expires_at": "2026-12-19T09:15:00Z"}));
        assert_eq!(set_body("", "Out", Clear::Never, &now).unwrap(), json!({"emoji": "speech_balloon", "text": "Out", "duration": ""}));
        assert_eq!(set_body("palm_tree", "", Clear::Today, &now).unwrap()["text"], "");
        assert!(set_body("", "   ", Clear::Today, &now).is_none());
        assert!(set_body("a/b", "x", Clear::Today, &now).is_none(), "an emoji name that is not a path-safe name is refused");
        assert_eq!(set_body("x", &"y".repeat(500), Clear::Never, &now).unwrap()["text"].as_str().unwrap().chars().count(), TEXT_MAX);
        assert_eq!(set_body("x", "a\u{202E}b\nc", Clear::Never, &now).unwrap()["text"], "abc");
    }

    #[test]
    fn dnd_end_times() {
        let now = at(2026, 12, 19, 10, 15);
        let t = now.timestamp().as_second();
        assert_eq!(DndFor::DontClear.end(&now), None);
        assert_eq!(DndFor::Minutes30.end(&now), Some(t + 1800));
        assert_eq!(DndFor::Hour1.end(&now), Some(t + 3600));
        assert_eq!(DndFor::Hours2.end(&now), Some(t + 7200));
        assert_eq!(DndFor::Tomorrow.end(&now), Some(at(2026, 12, 20, 9, 0).timestamp().as_second()));
        let late = at(2026, 12, 31, 23, 50);
        assert_eq!(DndFor::Tomorrow.end(&late), Some(at(2027, 1, 1, 9, 0).timestamp().as_second()), "across a year end");
        let early = at(2026, 12, 19, 0, 5);
        assert_eq!(DndFor::Tomorrow.end(&early), Some(at(2026, 12, 20, 9, 0).timestamp().as_second()), "always the next date, never later today");
    }

    #[test]
    fn dnd_body_and_state() {
        assert_eq!(dnd_body("u1", Some(99)), json!({"user_id": "u1", "status": "dnd", "dnd_end_time": 99}));
        assert_eq!(dnd_body("u1", None), json!({"user_id": "u1", "status": "dnd"}));
        assert!(dnd_active(true, None, 100));
        assert!(dnd_active(true, Some(101), 100));
        assert!(!dnd_active(true, Some(100), 100));
        assert!(!dnd_active(false, Some(500), 100), "the server's word comes first");
        assert!(!dnd_active(false, None, 100));
    }

    #[test]
    fn the_end_time_reads_naturally() {
        let now = at(2026, 12, 19, 10, 15);
        assert_eq!(until_label(at(2026, 12, 19, 14, 30).timestamp().as_second(), &now, false), "14:30");
        assert_eq!(until_label(at(2026, 12, 19, 14, 30).timestamp().as_second(), &now, true), "2:30 PM");
        assert_eq!(until_label(at(2026, 12, 20, 9, 0).timestamp().as_second(), &now, false), "Sun 09:00");
        assert_eq!(until_label(i64::MAX, &now, false), "");
    }

    #[test]
    fn other_peoples_statuses_are_bounded() {
        let mut s = State::default();
        for i in 0..2000 {
            s.note(&format!("u{i}"), None);
            assert!(s.others.len() <= OTHERS_MAX);
        }
        assert_eq!(s.others.len(), OTHERS_MAX, "one entry goes at a time, not everyone");
        s.note("me", parse(&json!({"text": "x"})));
        assert!(s.others["me"].is_some());
    }

    #[test]
    fn recent_statuses_are_unique_and_capped() {
        let mut s = State::default();
        for i in 0..10 {
            s.remember("e", &i.to_string());
        }
        s.remember("e", "7");
        assert_eq!(s.recent.len(), RECENT_MAX);
        assert_eq!(s.recent[0].1, "7");
        assert_eq!(s.recent.iter().filter(|r| r.1 == "7").count(), 1);
    }

    #[test]
    fn my_accounts_recent_statuses_are_offered() {
        let mut s = State::default();
        let pref = |v: &str| json!({"category": "custom_status", "name": "recent_custom_statuses", "value": v});
        let list: Vec<Value> = (0..9).map(|i| json!({"emoji": "calendar", "text": format!("s{i}\u{202E}"), "duration": "", "expires_at": "0001-01-01T00:00:00Z"})).collect();
        s.note_recent(&pref(&json!(list).to_string()), false);
        assert_eq!((s.recent.len(), s.recent[0].clone()), (RECENT_MAX, ("calendar".into(), "s0".into())), "cleaned and capped");
        for bad in ["", "{}", "[", &format!("[{}]", " ".repeat(RECENT_RAW_MAX))] {
            s.note_recent(&pref(bad), false);
            assert_eq!(s.recent.len(), RECENT_MAX);
        }
        s.note_recent(&json!({"category": "custom_status", "name": "other", "value": "[]"}), false);
        assert_eq!(s.recent.len(), RECENT_MAX);
        s.note_recent(&pref(""), true);
        assert!(s.recent.is_empty());
    }

    #[test]
    fn after_a_reconnect_the_known_statuses_and_my_partners_are_asked_for() {
        let mut s = State::default();
        s.note("has", parse(&json!({"text": "x"})));
        s.note("none", None);
        assert_eq!(s.reread(["has", "dm", "a/b"].into_iter()), ["has", "dm"]);
        let many: Vec<String> = (0..500).map(|i| format!("u{i}")).collect();
        assert_eq!(s.reread(many.iter().map(String::as_str)).len(), REREAD_MAX);
    }

    /// The server's own emoji is drawn as its picture wherever a status is shown, and asked for once.
    #[test]
    fn a_custom_emoji_is_a_picture_once_it_is_loaded() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        (0..8).for_each(|_| demo::frame(&mut app, vec![])); // signed in
        let set = |emoji: &str| parse(&json!({"emoji": emoji, "text": "Away"}));
        app.me.as_mut().unwrap().custom_status = set("office_dog");
        let friend = app.channels.iter().find_map(|c| (c.kind == "D").then(|| dm_other(&c.name, app.my_id())).flatten()).unwrap().to_string();
        app.cstat.note(&friend, set("office_dog"));
        app.custom.set_list(Ok(vec![custom_emoji::Emoji { id: "dog1".into(), name: "office_dog".into(), creator_id: String::new() }]));
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        let pictures = |app: &mut App, of: egui::TextureId| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), ..Default::default() };
            let mut out = app.ctx.clone().run_ui(input, |ui| app.main_ui(ui));
            out.textures_delta.clear();
            fn count(s: &egui::Shape, of: egui::TextureId) -> usize {
                match s {
                    egui::Shape::Vec(v) => v.iter().map(|s| count(s, of)).sum(),
                    s => usize::from(s.texture_id() == of),
                }
            }
            out.shapes.iter().map(|s| count(&s.shape, of)).sum::<usize>()
        };
        (0..3).for_each(|_| demo::frame(&mut app, vec![]));
        assert_eq!(rx.try_iter().filter(|c| matches!(c, Cmd::Media(Key::Emoji(id)) if id == "dog1")).count(), 1);
        let t = ctx.load_texture("dog", egui::ColorImage::filled([8, 8], Color32::RED), Default::default());
        app.custom.on_picture("dog1".into(), Some(t.clone()));
        let main = pictures(&mut app, t.id());
        assert!(main >= 2, "my name at the bottom and the friend's row: {main}");
        app.open_cstat_dialog();
        app.cstat.remember("office_dog", "Walking");
        (0..3).for_each(|_| demo::frame(&mut app, vec![]));
        assert_eq!(pictures(&mut app, t.id()), main + 2, "the button and the recent one");
    }

    #[test]
    fn a_line_shows_the_emoji_when_it_is_a_standard_one() {
        let c = parse(&json!({"emoji": "calendar", "text": "Busy"})).unwrap();
        assert!(line(&c).ends_with(" Busy") && line(&c).chars().count() > 5);
        let custom = parse(&json!({"emoji": "my_custom", "text": "Busy"})).unwrap();
        assert_eq!(line(&custom), ":my_custom: Busy");
        assert_eq!(line(&parse(&json!({"emoji": "my_custom"})).unwrap()), ":my_custom:", "a custom emoji alone can still be seen and cleared");
    }

    #[test]
    fn the_servers_dnd_end_replaces_mine_and_never_goes_stale() {
        assert_eq!(dnd_end_after("dnd", Some(500)), Some(500), "set elsewhere or with /dnd");
        assert_eq!(dnd_end_after("dnd", None), None, "an unknown end means no expiry");
        assert_eq!(dnd_end_after("dnd", Some(0)), None);
        for s in ["online", "away", "offline", ""] {
            assert_eq!(dnd_end_after(s, Some(500)), None, "{s}");
        }
        // an unknown end keeps silencing popups; a known one stops at its time
        assert!(silences("dnd") && silences("ooo") && !silences("away"));
        assert!(dnd_active(true, dnd_end_after("dnd", None), 1_000_000));
        assert!(!dnd_active(true, dnd_end_after("dnd", Some(500)), 1_000_000));
    }

    #[test]
    fn a_finished_set_or_clear_settles_what_i_have() {
        let body = json!({"emoji": "calendar", "text": "Busy", "duration": ""});
        let mut u = Me { id: "me".into(), ..Default::default() };
        u.custom_status = parse(&json!({"text": "from the server"}));
        assert_eq!(settled("me", Ok(Some(&u)), Some(&body)).unwrap().unwrap().text, "from the server");
        assert_eq!(settled("me", Ok(None), Some(&body)).unwrap().unwrap().text, "Busy", "the PUT is the success signal, the re-read failed");
        assert_eq!(settled("me", Ok(None), None).unwrap(), None, "a clear without a re-read");
        let other = Me { id: "x".into(), ..Default::default() };
        assert_eq!(settled("me", Ok(Some(&other)), Some(&body)).unwrap().unwrap().text, "Busy", "an answer about someone else is not used");
        assert_eq!(settled("me", Err("no"), Some(&body)), Err("no".to_string()));
    }

    #[test]
    fn the_dialog_starts_with_a_sensible_clear_after() {
        assert_eq!(default_clear(None), Clear::Today);
        assert_eq!(default_clear(parse(&json!({"text": "x"})).as_ref()), Clear::Never);
        assert_eq!(default_clear(parse(&json!({"text": "x", "duration": "today", "expires_at": "2026-12-19T23:59:59Z"})).as_ref()), Clear::Today);
    }

    #[test]
    fn skin_tone_names_from_the_web_client_are_accepted() {
        assert_eq!(base_emoji("wave::skin-tone-3"), Some("wave"));
        assert_eq!(base_emoji("wave"), Some("wave"));
        for bad in ["wave::skin-tone-1", "wave::skin-tone-7", "wave::skin-tone-", "::skin-tone-2", "a/b::skin-tone-2", "wave::skin-tone-2::skin-tone-2", "wave:", ""] {
            assert_eq!(base_emoji(bad), None, "{bad}");
        }
        let c = parse(&json!({"emoji": "+1::skin-tone-4", "text": "ok"})).unwrap();
        assert_eq!(c.emoji, "+1::skin-tone-4");
        assert_eq!(glyph("+1::skin-tone-4"), glyph("+1"));
        assert!(!glyph("+1").is_empty());
        assert!(set_body("wave::skin-tone-2", "", Clear::Never, &at(2026, 1, 1, 0, 0)).is_some());
    }

    #[test]
    fn live_props_update_me_or_the_cache() {
        let mut s = State::default();
        s.note("u2", parse(&json!({"text": "a"})));
        s.note("u2", None);
        assert!(s.others["u2"].is_none(), "a newer user object without a status clears it");
    }
}
