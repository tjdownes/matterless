// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Account preferences kept on the Mattermost server (spec 059): read at sign-in from `GET /users/me/preferences`, written with
//! `PUT /users/me/preferences` when the Settings window changes one, and the notification settings of my user (`notify_props`).
//! Everything from the server is hostile input: only known names are read, only allowed values are taken, anything else is ignored.
//! This module is a child of the crate root, so it can reach `App`'s private fields.

use super::*;
use crate::forms::Source;
use crate::forms_ui::Menu;
use crate::settings::{Account, Clock, Density, Look, Outcome, SendMode, Settings, Theme};
use serde_json::Value;

/// Longest list of mention words (characters) we send or show.
pub const KEYS_CHARS: usize = 200;
/// Most preferences read from one answer (the list also holds every saved post and favorite).
const SCAN_MAX: usize = 50_000;
/// Most themes kept (one for all teams, and one per team that has its own).
const THEMES_MAX: usize = 500;
/// The preferences the app reads and writes: (category, name).
const SYNCED: [(&str, &str); 10] = [
    ("display_settings", "military_time"),
    ("display_settings", "message_display"),
    ("display_settings", "link_previews"),
    ("display_settings", "collapse_previews"),
    ("advanced_settings", "send_on_ctrl_enter"),
    ("advanced_settings", "join_leave"),
    ("advanced_settings", "sync_drafts"),
    ("sidebar_settings", "show_unread_section"),
    ("sidebar_settings", "limit_visible_dms_gms"),
    ("emoji", "emoji_skintone"),
];
/// The values of `emoji_skintone`; the place in the list is `Settings::skin_tone`.
const SKIN_TONES: [&str; 6] = ["default", "1F3FB", "1F3FC", "1F3FD", "1F3FE", "1F3FF"];

/// Whether this preference is one of the settings the app shares with the account.
pub fn synced(p: &Value) -> bool {
    SYNCED.iter().any(|(cat, name)| p["category"] == *cat && p["name"] == *name)
}

/// What one setting is now, as the server writes it; `None` when this value has no server form (the clock that follows the system).
pub fn render(s: &Settings, name: &str) -> Option<&'static str> {
    let b = |v: bool| if v { "true" } else { "false" };
    Some(match name {
        "military_time" => match s.clock {
            Clock::System => return None,
            Clock::H12 => "false",
            Clock::H24 => "true",
        },
        "message_display" => if s.density == Density::Compact { "compact" } else { "clean" },
        "link_previews" => b(!s.hide_link_previews),
        "collapse_previews" => b(s.hide_inline_images),
        "send_on_ctrl_enter" => match s.send_mode {
            SendMode::Enter => "false",
            SendMode::CtrlEnter => "true",
            SendMode::CtrlEnterInCode => "code_block_ctrl_enter",
        },
        "join_leave" => b(!s.hide_join_leave),
        "sync_drafts" => b(!s.local_drafts_only),
        "show_unread_section" => b(!s.ungroup_unreads),
        "limit_visible_dms_gms" => match s.dm_shown() {
            10 => "10",
            15 => "15",
            40 => "40",
            _ => "20",
        },
        "emoji_skintone" => SKIN_TONES.get(usize::from(s.skin_tone)).copied().unwrap_or("default"),
        _ => return None,
    })
}

/// Take a value from the server into the settings. Anything but a known name with an allowed value changes nothing.
pub fn apply(s: &mut Settings, cat: &str, name: &str, value: &str) -> bool {
    if !SYNCED.contains(&(cat, name)) {
        return false;
    }
    let flag = match value {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    };
    match (name, value, flag) {
        ("military_time", _, Some(f)) => {
            if s.clock == Clock::System && s.clock_set {
                return false; // "Follow system" was chosen here: the server's value does not replace it
            }
            s.clock = if f { Clock::H24 } else { Clock::H12 }
        }
        ("message_display", "clean", _) => s.density = Density::Standard,
        ("message_display", "compact", _) => s.density = Density::Compact,
        ("link_previews", _, Some(f)) => s.hide_link_previews = !f,
        ("collapse_previews", _, Some(f)) => s.hide_inline_images = f,
        ("send_on_ctrl_enter", "false", _) => s.send_mode = SendMode::Enter,
        ("send_on_ctrl_enter", "true", _) => s.send_mode = SendMode::CtrlEnter,
        ("send_on_ctrl_enter", "code_block_ctrl_enter", _) => s.send_mode = SendMode::CtrlEnterInCode,
        ("join_leave", _, Some(f)) => s.hide_join_leave = !f,
        ("sync_drafts", _, Some(f)) => s.local_drafts_only = !f,
        ("show_unread_section", _, Some(f)) => s.ungroup_unreads = !f,
        ("limit_visible_dms_gms", "10" | "15" | "20" | "40", _) => s.dm_limit = value.parse().unwrap_or(20),
        ("emoji_skintone", _, _) => match SKIN_TONES.iter().position(|t| *t == value) {
            Some(i) => s.skin_tone = i as u8,
            None => return false,
        },
        _ => return false,
    }
    true
}

/// Put one setting back to what `prev` had (a failed save).
fn restore(s: &mut Settings, prev: &Settings, name: &str) {
    match name {
        "military_time" => (s.clock, s.clock_set) = (prev.clock, prev.clock_set),
        "message_display" => s.density = prev.density,
        "link_previews" => s.hide_link_previews = prev.hide_link_previews,
        "collapse_previews" => s.hide_inline_images = prev.hide_inline_images,
        "send_on_ctrl_enter" => s.send_mode = prev.send_mode,
        "join_leave" => s.hide_join_leave = prev.hide_join_leave,
        "sync_drafts" => s.local_drafts_only = prev.local_drafts_only,
        "show_unread_section" => s.ungroup_unreads = prev.ungroup_unreads,
        "limit_visible_dms_gms" => s.dm_limit = prev.dm_limit,
        "emoji_skintone" => s.skin_tone = prev.skin_tone,
        _ => {}
    }
}

/// Undo failed writes: the queued ones first, then the one in flight, whose "before" is the older, so the server's value is what is left.
fn revert(s: &mut Settings, queued: &[Item], sent: &[Item]) {
    for it in queued.iter().chain(sent) {
        restore(s, &it.prev, it.name);
    }
}

/// One setting to write: its new value, and the settings from before (to show again if the server refuses).
#[derive(Clone, Debug)]
pub struct Item {
    pub cat: &'static str,
    pub name: &'static str,
    pub value: String,
    pub prev: Settings,
}

/// What differs between two states of the settings, as preferences to write.
pub fn diff(old: &Settings, new: &Settings) -> Vec<Item> {
    SYNCED
        .iter()
        .filter_map(|&(cat, name)| {
            let v = render(new, name)?;
            (render(old, name) != Some(v)).then(|| Item { cat, name, value: v.into(), prev: old.clone() })
        })
        .collect()
}

/// The preferences of one answer that the app knows, with allowed values only (later duplicates win, like on the server).
pub fn parse(list: &[Value]) -> Vec<(&'static str, &'static str, String)> {
    let mut found: Vec<(&'static str, &'static str, String)> = Vec::new();
    for p in list.iter().take(SCAN_MAX) {
        let (Some(c), Some(n), Some(v)) = (p["category"].as_str(), p["name"].as_str(), p["value"].as_str()) else { continue };
        // an older name for the DM limit is read (never written); the current name wins whatever the order
        let legacy = (c, n) == ("sidebar_settings", "limit_visible_dms");
        let Some(&(cat, name)) = SYNCED.iter().find(|k| **k == (c, n) || legacy && k.1 == "limit_visible_dms_gms") else { continue };
        if legacy && found.iter().any(|f| f.1 == name) {
            continue;
        }
        if v.len() <= 32 && apply(&mut Settings::default(), cat, name, v) {
            found.retain(|f| f.1 != name);
            found.push((cat, name, v.to_string()));
        }
    }
    found
}

/// The conversations I closed: `direct_channel_show` (name = the other person's id) and `group_channel_show` (name = the channel id) set to
/// "false". Only well-formed ids are kept, at most `FLAGS_MAX`.
pub fn closed_conversations(list: &[Value]) -> HashSet<String> {
    list.iter().take(SCAN_MAX).filter_map(conversation_pref).filter(|(_, closed)| *closed).take(FLAGS_MAX).map(|(n, _)| n.to_string()).collect()
}

/// One `direct_channel_show` / `group_channel_show` preference: (the other person's or the channel's id, whether it says "hidden").
pub fn conversation_pref(p: &Value) -> Option<(&str, bool)> {
    let name = p["name"].as_str()?;
    (matches!(p["category"].as_str()?, "direct_channel_show" | "group_channel_show") && safe_id(name).is_ok()).then(|| (name, p["value"] == "false"))
}

/// The settings (names) with a write in flight or waiting: a live copy of those must not undo it.
/// shortcut: another device's change of the same setting in that moment is not shown until the next sign-in or reconnect; read again after the
/// save if that is ever noticed.
pub fn inflight(sp: &PrefsState) -> HashSet<&'static str> {
    sp.inflight.values().flatten().copied().chain(sp.queued.values().flatten().map(|i| i.name)).collect()
}

/// The settings with the server's values applied (but the ones named in `skip`: a save of ours is still on its way).
pub fn merged(s: &Settings, list: &[Value], skip: &HashSet<&str>) -> Settings {
    let mut out = s.clone();
    for (cat, name, v) in parse(list) {
        if !skip.contains(name) {
            apply(&mut out, cat, name, &v);
        }
    }
    out
}

// ---- my notification settings (notify_props of my user)

const LEVELS: [&str; 3] = ["all", "mention", "none"];
const BOOLS: [&str; 2] = ["true", "false"];
const COMMENTS: [&str; 3] = ["any", "root", "never"];

/// A value for one of my account's settings (see `account_body`) in a form the server takes, or None.
pub fn notify_value(key: &str, value: &str) -> Option<String> {
    let one_of = |a: &[&str]| a.contains(&value).then(|| value.to_string());
    match key {
        "desktop" | "push" => one_of(&LEVELS),
        "email" | "first_name" | "channel" => one_of(&BOOLS),
        "comments" => one_of(&COMMENTS),
        "timezone" if value.is_empty() => Some(String::new()),
        "timezone" => crate::dates::zone(value).and_then(|z| crate::dates::name(&z).map(String::from)),
        "mention_keys" => {
            let words: Vec<String> = value.split(',').map(|w| w.chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string()).filter(|w| !w.is_empty()).collect();
            let joined: String = words.join(",").chars().take(KEYS_CHARS).collect();
            Some(joined.trim_end_matches(',').to_string())
        }
        _ => None,
    }
}

/// The body of `PUT /users/me/patch` that changes one of my account's settings: a notify setting, or "timezone" (the name of a zone, "" for
/// automatic, which tells the server this computer's; the server takes the whole map, with text for the switch, as the web app sends it).
pub fn account_body(me: &crate::api::Me, key: &str, value: &str) -> Option<Value> {
    if key != "timezone" {
        return Some(serde_json::json!({"notify_props": notify_body(me, key, value)?}));
    }
    let zone = notify_value(key, value)?;
    let system = jiff::tz::TimeZone::system();
    let here = if zone.is_empty() { crate::dates::name(&system).unwrap_or_default() } else { "" };
    Some(serde_json::json!({"timezone": {"useAutomaticTimezone": zone.is_empty().to_string(), "automaticTimezone": here, "manualTimezone": zone}}))
}

/// Settings > Display: the time zone of my account, automatic (this computer's) or one from the list.
pub fn time_zone(ui: &mut egui::Ui, a: &Account, o: &mut Outcome) {
    static ZONES: std::sync::LazyLock<Source> = std::sync::LazyLock::new(|| Source::Options(dates::names().into_iter().map(|n| (n.replace('_', " "), n)).collect()));
    let zone = a.me.map(|m| m.timezone.clone()).unwrap_or_default();
    let mut auto = !zone.manual;
    ui.add_enabled_ui(a.me.is_some() && !a.saving, |ui| {
        if kit::switch_row(ui, "Set the time zone automatically (account)", "Uses this computer's. Off: times here, in the web app and in your server's emails follow the zone you choose.", &mut auto).changed() {
            let system = jiff::tz::TimeZone::system();
            o.notify = Some(("timezone", if auto { String::new() } else { dates::name(&system).unwrap_or("UTC").to_string() })); // as the web app: start from here
        }
        if zone.manual {
            let name = zone.chosen.as_ref().and_then(dates::name).map(String::from);
            let chosen: Vec<String> = name.into_iter().collect();
            let known: Vec<_> = chosen.iter().map(|n| (n.clone(), n.clone())).collect(); // one that is not in the list, such as Etc/UTC
            let menu = Menu { salt: egui::Id::unique("time_zone"), hint: "Choose a time zone", chosen: &chosen, multi: false, source: &ZONES, known: &known };
            if let Some((_, zone)) = menu.show(ui, (&Default::default(), &[]), "Time zone") {
                o.notify = Some(("timezone", zone));
            }
            if chosen.is_empty() {
                ui.label(kit::caption(UNKNOWN_ZONE));
            }
        }
    });
}

const UNKNOWN_ZONE: &str = "This app does not know the zone chosen in your account, so times here are this computer's.";

/// My notify settings with one changed: the whole map, because the server replaces it. Only text values are carried over.
pub fn notify_body(me: &crate::api::Me, key: &str, value: &str) -> Option<Value> {
    let v = notify_value(key, value)?;
    me.notify_props.as_ref().filter(|p| !p.is_empty())?; // none known: a one-key map would erase the rest on the server
    let mut map: serde_json::Map<String, Value> = me.notify_props.iter().flatten().filter(|(_, v)| v.is_string()).map(|(k, v)| (k.clone(), v.clone())).collect();
    map.insert(key.to_string(), Value::String(v));
    Some(Value::Object(map))
}

/// What my user has for a notify key, when it is one of the allowed values (an empty `allowed` takes any text); else `default`.
pub fn notify_get<'a>(me: Option<&crate::api::Me>, key: &str, allowed: impl IntoIterator<Item = &'a str>, default: &str) -> String {
    let got = me.and_then(|m| m.notify_props.as_ref()).and_then(|p| p.get(key)).and_then(Value::as_str);
    let allowed: Vec<&str> = allowed.into_iter().collect();
    match got {
        Some(g) if allowed.is_empty() => g.chars().take(KEYS_CHARS).collect(),
        Some(g) if allowed.contains(&g) => g.to_string(),
        _ => default.to_string(),
    }
}

// ---- the App side

/// Writes in flight (the names) and waiting, per category (one at a time per category, so the server sees them in order).
#[derive(Default)]
pub struct PrefsState {
    inflight: HashMap<&'static str, Vec<&'static str>>,
    queued: HashMap<&'static str, Vec<Item>>,
    /// A change to my account's notification settings or time zone is being saved.
    pub notify_busy: bool,
    /// The themes set in my account, by team ("": every other team); None until my preferences are here.
    themes: Option<HashMap<String, Look>>,
    /// My theme follows the system, and the dark and the light one for that (newer servers).
    follow_system: bool,
    pair: [Option<Look>; 2],
    /// My preferences are being read.
    asked: bool,
    /// The settings written since then: that answer may be older than the write.
    wrote: HashSet<&'static str>,
}

/// The categories of the dark and the light theme.
const PAIR: [&str; 2] = ["dark_theme", "light_theme"];

/// Whether a preference is for `PrefsState::note_theme`.
pub fn is_theme(p: &Value) -> bool {
    p["category"] == "theme" || PAIR.iter().any(|c| p["category"] == *c) || (p["category"] == "display_settings" && p["name"] == "sync_theme_with_os")
}

fn is_dark(look: &Look) -> bool {
    look.1.map_or(look.0.preference() == egui::ThemePreference::Dark, |c| c.is_dark())
}

impl PrefsState {
    /// A preference about my theme (`is_theme`), from the list at sign-in or live. One that is not a theme counts as not set, as in the web app.
    pub fn note_theme(&mut self, p: &Value, deleted: bool) {
        if let Some(slot) = PAIR.iter().position(|c| p["category"] == *c) {
            if p["name"] == "" {
                self.pair[slot] = p["value"].as_str().filter(|_| !deleted).and_then(crate::custom_theme::of_account);
            }
            return;
        }
        if p["category"] == "display_settings" {
            self.follow_system = !deleted && p["value"] == "true";
            return;
        }
        let (Some(themes), Some(team)) = (self.themes.as_mut(), p["name"].as_str().filter(|n| n.is_empty() || safe_id(n).is_ok())) else { return };
        if themes.len() >= THEMES_MAX && !themes.contains_key(team) {
            return;
        }
        match p["value"].as_str().filter(|_| !deleted).and_then(crate::custom_theme::of_account) {
            Some(look) => drop(themes.insert(team.to_string(), look)),
            None => drop(themes.remove(team)),
        }
    }
}

impl App {
    /// Ask for my preferences (after sign-in, and when the connection is back), unless they are on their way.
    pub fn load_prefs(&mut self) {
        if std::mem::replace(&mut self.sp.asked, true) {
            return;
        }
        self.sp.wrote.clear();
        self.cmd(Cmd::Prefs);
    }

    pub fn on_prefs(&mut self, r: Result<Vec<Value>, String>) {
        self.sp.asked = false;
        // a failure is not worth a message: the app keeps what it has and asks again in a while (draft sync waits for the answer)
        if r.is_err() {
            self.dsync.prefs_retry_at = Some(self.now + 60.0);
            self.ctx.request_repaint_after(std::time::Duration::from_secs(61));
        }
        if let Ok(list) = r {
            (self.dsync.prefs_known, self.dsync.dirty) = (true, true);
            let lost = self.rows.adopt(closed_conversations(&list));
            self.note_lost(lost);
            (self.sp.themes, self.sp.follow_system, self.sp.pair) = (Some(HashMap::new()), false, [None; 2]);
            list.iter().take(SCAN_MAX).filter(|p| is_theme(p)).for_each(|p| self.sp.note_theme(p, false));
            list.iter().take(SCAN_MAX).for_each(|p| self.cstat.note_recent(p, false));
            let mut skip = inflight(&self.sp);
            skip.extend(&self.sp.wrote);
            let new = merged(&self.settings, &list, &skip);
            if new != self.settings {
                self.settings = new;
                self.save_settings();
            }
        }
    }

    /// What to draw with on a dark and on a light system: the same twice, unless the account's theme follows the system.
    pub fn looks(&self) -> [Look; 2] {
        if self.settings.account_theme && self.sp.themes.is_some() && self.sp.follow_system && !self.caps.theme_rules.no_choice {
            [true, false].map(|dark| self.paired(dark))
        } else {
            [self.look(); 2]
        }
    }

    /// The account's theme for a dark or a light system (`getSyncedDarkTheme`, `getSyncedLightTheme` in the web app): the one chosen for it, else
    /// the common one if that is dark (light), else the server's default; and only what the server allows.
    fn paired(&self, dark: bool) -> Look {
        let (slot, rules) = (usize::from(!dark), &self.caps.theme_rules);
        let fits = |t: &Theme| is_dark(&(*t, None)) == dark;
        let default = rules.defaults[slot].filter(fits).or(self.caps.default_theme.filter(fits)).unwrap_or(if dark { Theme::Onyx } else { Theme::Denim });
        let common = self.sp.themes.as_ref().and_then(|t| t.get("")).filter(|l| is_dark(l) == dark);
        let look = self.sp.pair[slot].as_ref().or(common).copied().unwrap_or((default, None));
        let allowed = |t: &Theme| rules.allowed.is_empty() || rules.allowed.contains(t);
        let ok = if look.1.is_some() { rules.custom } else { allowed(&look.0) };
        if ok {
            return look;
        }
        // (a server that allows only dark or only light ones: the first of those)
        let theme = Some(default).filter(allowed).or(rules.allowed.iter().copied().find(fits)).or(rules.allowed.first().copied());
        (theme.unwrap_or(default), None)
    }

    /// The theme when it does not follow the system: the theme in Settings, or with "Use my Mattermost theme" the one my account has for the open team, else for all teams,
    /// else the server's default (`getTheme` in the web app). The one in Settings also serves until I am signed in and my preferences are here.
    pub fn look(&self) -> Look {
        let Some(themes) = self.sp.themes.as_ref().filter(|_| self.settings.account_theme) else {
            return (self.settings.theme, self.settings.custom_theme);
        };
        let own = self.team_id().and_then(|t| themes.get(t));
        own.or_else(|| themes.get("")).copied().unwrap_or((self.caps.default_theme.unwrap_or(Theme::Denim), None))
    }

    pub fn save_settings(&mut self) {
        if let Err(e) = self.config(&self.server).save() {
            self.status = e;
        }
    }

    /// Write the settings that live events changed: at most once in 2 s (a server that flips a value all the time cannot make a write per
    /// event), at once with `force` (sign-out, exit).
    pub fn flush_prefs(&mut self, force: bool) {
        if self.prefs_dirty && (force || self.now - self.prefs_saved_at > 2.0) {
            self.prefs_dirty = false;
            self.prefs_saved_at = self.now;
            self.save_settings();
        }
    }

    /// Write what the Settings window changed (not before my account is known).
    pub fn write_prefs(&mut self, items: Vec<Item>) {
        if self.my_id().is_empty() {
            return;
        }
        for it in items {
            if self.sp.inflight.contains_key(it.cat) {
                let q = self.sp.queued.entry(it.cat).or_default();
                match q.iter_mut().find(|x| x.name == it.name) {
                    Some(x) => x.value = it.value, // the newest value, the oldest "before"
                    None => q.push(it),
                }
            } else {
                self.send_prefs(it.cat, vec![it]);
            }
        }
    }

    fn send_prefs(&mut self, cat: &'static str, items: Vec<Item>) {
        self.sp.inflight.insert(cat, items.iter().map(|i| i.name).collect());
        self.sp.wrote.extend(items.iter().map(|i| i.name));
        self.cmd(Cmd::PrefsPut { me: self.my_id().to_string(), cat, items });
    }

    pub fn on_prefs_put(&mut self, cat: &'static str, items: Vec<Item>, error: Option<String>) {
        if self.sp.inflight.remove(cat).is_none() {
            return; // not ours (a session that ended)
        }
        let queued = self.sp.queued.remove(cat).unwrap_or_default();
        if let Some(e) = error {
            revert(&mut self.settings, &queued, &items);
            self.save_settings();
            self.status = format!("Could not save the setting on the server: {}", clean_to(&e, 200));
        } else if !queued.is_empty() {
            self.send_prefs(cat, queued);
        }
    }

    /// Change one of my account's notification settings, or its time zone (`account_body`).
    pub fn patch_notify(&mut self, key: &str, value: &str) {
        if self.sp.notify_busy {
            return;
        }
        if self.me.is_some() && notify_value(key, value).is_some() {
            self.sp.notify_busy = true;
            self.cmd(Cmd::NotifyPatch { key: key.to_string(), value: value.to_string() });
        }
    }

    pub fn on_notify_patched(&mut self, r: Result<crate::api::Me, String>) {
        if !std::mem::take(&mut self.sp.notify_busy) {
            return;
        }
        match r {
            Ok(m) if m.id == self.my_id() => {
                self.notif.prefs = notify::Prefs::of(&m);
                self.me = Some(m);
            }
            Ok(_) => {}
            Err(e) => self.status = format!("Could not save the setting on the server: {}", clean_to(&e, 200)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pref(c: &str, n: &str, v: Value) -> Value {
        serde_json::json!({"user_id": "u", "category": c, "name": n, "value": v})
    }

    #[test]
    fn every_synced_setting_round_trips() {
        for (_, name) in SYNCED {
            for flip in 0..2 {
                let mut s = Settings::default();
                let cat = SYNCED.iter().find(|k| k.1 == name).unwrap().0;
                let before = render(&s, name);
                let other = ["true", "false", "compact", "clean", "code_block_ctrl_enter", "10", "15", "1F3FD"].iter().find(|v| apply(&mut s, cat, name, v) && render(&s, name) != before).copied().unwrap_or("");
                assert!(!other.is_empty() || flip == 1, "{name}");
                if !other.is_empty() {
                    assert_eq!(render(&s, name), Some(other));
                }
            }
        }
    }

    #[test]
    fn the_join_leave_preference_is_read_and_written() {
        let s = merged(&Settings::default(), &[pref("advanced_settings", "join_leave", "false".into())], &HashSet::new());
        assert!(s.hide_join_leave);
        assert_eq!(diff(&s, &Settings::default()).iter().map(|i| (i.cat, i.name, i.value.as_str())).collect::<Vec<_>>(), [("advanced_settings", "join_leave", "true")]);
    }

    #[test]
    fn hostile_values_change_nothing() {
        let list = vec![
            pref("display_settings", "military_time", Value::from("maybe")),
            pref("display_settings", "message_display", Value::from("x".repeat(10_000))),
            pref("display_settings", "link_previews", Value::from(5)),
            pref("advanced_settings", "send_on_ctrl_enter", Value::from("sometimes")),
            pref("display_settings", "show_unread_section", Value::from("false")), // right name, wrong category
            pref("evil", "military_time", Value::from("true")),
            serde_json::json!(null),
            serde_json::json!({"category": 3}),
        ];
        assert!(parse(&list).is_empty());
        assert_eq!(merged(&Settings::default(), &list, &HashSet::new()), Settings::default());
    }

    #[test]
    fn server_values_are_taken_and_a_pending_setting_is_skipped() {
        let list = vec![pref("display_settings", "military_time", Value::from("true")), pref("display_settings", "message_display", Value::from("compact")), pref("advanced_settings", "send_on_ctrl_enter", Value::from("true"))];
        let s = merged(&Settings::default(), &list, &HashSet::from(["send_on_ctrl_enter"]));
        assert!(s.clock == Clock::H24 && s.density == Density::Compact && s.send_mode == SendMode::Enter);
    }

    #[test]
    fn another_setting_changed_elsewhere_is_taken_while_one_of_mine_is_being_saved() {
        let mut app = demo::app(&egui::Context::default(), "main");
        demo::frame(&mut app, vec![]);
        app.settings = Settings::default();
        let mine = Settings { density: Density::Compact, ..Settings::default() };
        let items = diff(&app.settings, &mine);
        app.settings = mine;
        app.load_prefs();
        app.write_prefs(items);
        // (both are in `display_settings`; the old value of mine must not undo it)
        let list = || vec![pref("display_settings", "military_time", "true".into()), pref("display_settings", "message_display", "clean".into())];
        app.on_prefs_live(list(), false);
        assert_eq!((app.settings.clock, app.settings.density), (Clock::H24, Density::Compact));
        app.settings.clock = Clock::System;
        app.on_prefs(Ok(list())); // the same for the answer that was on its way
        assert_eq!((app.settings.clock, app.settings.density), (Clock::H24, Density::Compact));
    }

    #[test]
    fn a_change_becomes_only_the_prefs_that_differ_and_system_clock_is_never_written() {
        let old = Settings::default();
        let new = Settings { density: Density::Compact, clock: Clock::H24, ..old.clone() };
        let d = diff(&old, &new);
        assert_eq!(d.iter().map(|i| (i.name, i.value.as_str())).collect::<Vec<_>>(), [("military_time", "true"), ("message_display", "compact")]);
        assert!(diff(&new, &Settings { clock: Clock::System, ..new.clone() }).is_empty());
        let mut s = new;
        for it in &d {
            restore(&mut s, &it.prev, it.name);
        }
        assert_eq!(s, old);
    }

    #[test]
    fn a_failed_write_with_a_queued_one_returns_to_the_servers_value() {
        let server = Settings::default(); // Standard
        let sent = Item { cat: "display_settings", name: "message_display", value: "compact".into(), prev: server.clone() };
        let mid = Settings { density: Density::Compact, ..server.clone() };
        let queued = Item { cat: "display_settings", name: "message_display", value: "clean".into(), prev: mid };
        let mut s = server.clone(); // the user went Compact, then back to Standard while the first write was out
        revert(&mut s, std::slice::from_ref(&queued), std::slice::from_ref(&sent));
        assert_eq!(s.density, Density::Standard);
        let mut s = Settings { density: Density::Compact, ..server };
        revert(&mut s, &[queued], &[sent]);
        assert_eq!(s.density, Density::Standard);
    }

    #[test]
    fn a_chosen_follow_system_clock_is_kept_but_the_default_takes_the_server() {
        let list = vec![pref("display_settings", "military_time", Value::from("true"))];
        assert_eq!(merged(&Settings::default(), &list, &HashSet::new()).clock, Clock::H24);
        let chosen = Settings { clock_set: true, ..Default::default() };
        assert_eq!(merged(&chosen, &list, &HashSet::new()).clock, Clock::System);
    }

    fn me(props: Value) -> crate::api::Me {
        serde_json::from_value(serde_json::json!({"id": "u1", "username": "tj", "notify_props": props})).unwrap()
    }

    #[test]
    fn notify_body_keeps_the_rest_and_validates() {
        let m = me(serde_json::json!({"desktop": "all", "email": "true", "weird": 5}));
        let b = notify_body(&m, "push", "none").unwrap();
        assert_eq!(b["desktop"], "all");
        assert_eq!(b["push"], "none");
        assert!(b.get("weird").is_none()); // non-text values are not sent back
        let bare: crate::api::Me = serde_json::from_value(serde_json::json!({"id": "u1", "username": "tj"})).unwrap();
        assert!(notify_body(&bare, "push", "none").is_none());
        assert!(notify_body(&m, "push", "sometimes").is_none() && notify_body(&m, "nope", "true").is_none());
        assert_eq!(notify_value("mention_keys", " a ,, b\u{7}c ,"), Some("a,bc".to_string()));
        assert!(notify_value("mention_keys", &"w,".repeat(1000)).unwrap().chars().count() <= KEYS_CHARS);
        assert_eq!(notify_get(Some(&m), "desktop", LEVELS, "mention"), "all");
        assert_eq!(notify_get(Some(&me(serde_json::json!({"desktop": "bogus"}))), "desktop", LEVELS, "mention"), "mention");
        assert_eq!(notify_get(None, "channel", BOOLS, "true"), "true");
    }

    #[test]
    fn the_time_zone_is_sent_as_the_web_app_sends_it_and_read_back() {
        let m = me(serde_json::json!({}));
        let body = account_body(&m, "timezone", "asia/tokyo").unwrap();
        assert_eq!(body, serde_json::json!({"timezone": {"useAutomaticTimezone": "false", "automaticTimezone": "", "manualTimezone": "Asia/Tokyo"}}));
        let read = |v: &Value| crate::profile::Zone::from(v.clone());
        assert_eq!(read(&body["timezone"]).chosen, crate::dates::zone("Asia/Tokyo"));
        let auto = account_body(&m, "timezone", "").unwrap();
        assert_eq!((&auto["timezone"]["useAutomaticTimezone"], &auto["timezone"]["manualTimezone"]), (&Value::from("true"), &Value::from("")));
        assert_eq!(read(&auto["timezone"]), crate::profile::Zone { zone: read(&auto["timezone"]).zone, ..Default::default() });
        assert!(account_body(&m, "timezone", "../etc/passwd").is_none() && account_body(&m, "timezone", "Mars/Base").is_none());
        // a manual zone nobody knows, and one left over from before automatic was chosen
        let mars = read(&serde_json::json!({"useAutomaticTimezone": "false", "manualTimezone": "Mars/Base", "automaticTimezone": "Asia/Tokyo"}));
        assert!(mars.manual && mars.chosen.is_none(), "not automatic, and not the other one either");
        let left = read(&serde_json::json!({"useAutomaticTimezone": "true", "manualTimezone": "Asia/Tokyo"}));
        assert!(!left.manual && left.chosen.is_none());
        // Settings says so, instead of "automatic"
        for (zone, said) in [(mars, true), (left, false), (read(&body["timezone"]), false)] {
            let mine = Me { timezone: zone, ..me(serde_json::json!({})) };
            let a = Account { me: Some(&mine), saving: false, no_push: false, no_email: false };
            let mut out = egui::Context::default().run_ui(Default::default(), |ui| time_zone(ui, &a, &mut Outcome::default()));
            out.textures_delta.clear();
            let seen = out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == UNKNOWN_ZONE));
            assert_eq!(seen, said, "{:?}", mine.timezone);
        }
        assert_eq!(account_body(&me(serde_json::json!({"desktop": "all"})), "push", "none").unwrap()["notify_props"]["push"], "none");
    }

    #[test]
    fn my_accounts_zone_moves_the_times_on_screen_and_goes_with_the_account() {
        let mut app = demo::app(&egui::Context::default(), "main");
        demo::frame(&mut app, vec![]);
        let tokyo = crate::profile::Zone::from(serde_json::json!({"useAutomaticTimezone": "false", "manualTimezone": "Asia/Tokyo"}));
        let mine = Me { timezone: tokyo, ..app.me.clone().unwrap() };
        app.on_my_props(Some(Box::new(mine))); // chosen on another device
        demo::frame(&mut app, vec![]);
        assert_eq!(when(0).unwrap().hour(), 9);
        app.me = None;
        demo::frame(&mut app, vec![]);
        assert_eq!(crate::dates::here(), jiff::tz::TimeZone::system());
    }

    #[test]
    fn the_accounts_theme_is_the_open_teams_else_the_common_one_else_the_servers() {
        use crate::settings::{ONYX, pal};
        let mut app = demo::app(&egui::Context::default(), "main");
        demo::frame(&mut app, vec![]);
        let team = app.team_id().unwrap().to_string();
        let theme = |name: &str, value: &str| pref("theme", name, value.into());
        app.settings.account_theme = true;
        assert_eq!(app.look(), (Theme::Dark, None), "the preferences are not here yet");
        app.on_prefs(Ok(vec![]));
        assert_eq!(app.look(), (Theme::Denim, None));
        app.caps.default_theme = Some(Theme::Quartz);
        assert_eq!(app.look(), (Theme::Quartz, None));
        app.on_prefs(Ok(vec![theme("", r##"{"type":"custom","centerChannelBg":"#010203"}"##), theme(&team, r#"{"type":"Onyx"}"#), theme("../x", r#"{"type":"Indigo"}"#)]));
        demo::frame(&mut app, vec![]);
        assert_eq!((app.look(), pal()), ((Theme::Onyx, None), ONYX));
        app.on_prefs_live(vec![theme(&team, "")], true); // deleted on another device
        demo::frame(&mut app, vec![]);
        assert_eq!((app.look().0, pal().ground), (Theme::Custom, egui::Color32::from_rgb(1, 2, 3)));
        app.on_prefs_live(vec![theme("", r#"{"type":"Denim"}"#)], false);
        assert_eq!(app.look(), (Theme::Denim, None));
        app.settings.account_theme = false;
        demo::frame(&mut app, vec![]);
        assert_eq!((app.look(), pal()), ((Theme::Dark, None), crate::settings::DARK), "the theme in Settings was not touched");
        app.settings.account_theme = true;
        app.on_prefs(Ok((0..THEMES_MAX + 9).map(|n| theme(&format!("t{n}"), r#"{"type":"Onyx"}"#)).collect()));
        assert_eq!(app.sp.themes.as_ref().unwrap().len(), THEMES_MAX);
        let before = crate::custom_theme::PARSED.get();
        app.on_prefs_live(vec![theme("one-more", r#"{"type":"Onyx"}"#)], false);
        assert_eq!(crate::custom_theme::PARSED.get(), before, "no room: not even parsed");
        app.load_prefs();
        app.sp.wrote.insert("emoji_skintone");
        app.sign_out();
        assert!(app.settings.account_theme && app.sp.themes.is_none() && !app.sp.asked && app.sp.wrote.is_empty(), "they go with the session");
        assert_eq!(app.look(), (Theme::Dark, None));
    }

    #[test]
    fn a_theme_that_follows_the_system_is_a_pair_within_the_servers_rules() {
        let mut app = demo::app(&egui::Context::default(), "main");
        demo::frame(&mut app, vec![]);
        app.settings.account_theme = true;
        let rules = |app: &mut App, v: Value| app.caps = crate::priority::Caps::parse(&v);
        let names = |app: &App| app.looks().map(|l| l.0);
        rules(&mut app, serde_json::json!({"AllowCustomThemes": "true"}));
        let team = app.team_id().unwrap().to_string();
        let sync = || pref("display_settings", "sync_theme_with_os", "true".into());
        let onyx = |cat: &str, name: &str| pref(cat, name, r#"{"type":"Onyx"}"#.into());
        app.on_prefs(Ok(vec![onyx("theme", &team), onyx("dark_theme", "")]));
        assert_eq!(names(&app), [Theme::Onyx; 2], "not switched on: the open team's");
        app.on_prefs(Ok(vec![sync(), onyx("theme", &team)]));
        assert_eq!(names(&app), [Theme::Onyx, Theme::Denim], "a team's theme does not count here");
        app.on_prefs(Ok(vec![sync(), pref("theme", "", r#"{"type":"Indigo"}"#.into())]));
        assert_eq!(names(&app), [Theme::Indigo, Theme::Denim], "the common one serves where it fits");
        app.on_prefs_live(vec![pref("light_theme", "", r##"{"centerChannelBg":"#fefefe"}"##.into()), pref("light_theme", &team, r#"{"type":"Quartz"}"#.into()), onyx("dark_theme", "")], false);
        assert_eq!(names(&app), [Theme::Onyx, Theme::Custom]);
        // the system decides between them, while the app runs
        for (system, ground) in [(egui::Theme::Light, egui::Color32::from_rgb(0xfe, 0xfe, 0xfe)), (egui::Theme::Dark, crate::settings::ONYX.ground)] {
            let ctx = app.ctx.clone();
            for _ in 0..2 {
                let mut out = ctx.run_ui(egui::RawInput { system_theme: Some(system), ..Default::default() }, |ui| app.main_ui(ui));
                out.textures_delta.clear();
            }
            assert_eq!(crate::settings::pal().ground, ground, "{system:?}");
        }
        // the server's rules
        rules(&mut app, serde_json::json!({}));
        assert_eq!(names(&app), [Theme::Onyx, Theme::Denim], "no colours of one's own");
        for (json, want) in [
            (serde_json::json!({"AllowedThemes": "quartz, INDIGO"}), [Theme::Indigo, Theme::Quartz]),
            (serde_json::json!({"AllowedThemes": "sapphire"}), [Theme::Sapphire; 2]),
            (serde_json::json!({"AllowedThemes": "nonsense,<b>", "DefaultTheme": "quartz"}), [Theme::Quartz; 2]),
            (serde_json::json!({"AllowedThemes": ",", "DefaultLightTheme": "sapphire", "DefaultDarkTheme": 7}), [Theme::Onyx, Theme::Sapphire]),
            (serde_json::json!({"DefaultLightTheme": "onyx", "DefaultTheme": "quartz"}), [Theme::Onyx, Theme::Quartz]),
        ] {
            rules(&mut app, json.clone());
            assert_eq!(names(&app), want, "{json}");
        }
        rules(&mut app, serde_json::json!({"EnableThemeSelection": "false"}));
        assert_eq!(names(&app), [Theme::Indigo; 2]);
        rules(&mut app, serde_json::json!({}));
        app.on_prefs_live(vec![onyx("dark_theme", "")], true);
        assert_eq!(names(&app), [Theme::Indigo, Theme::Denim], "deleted: the common one again");
        app.on_prefs_live(vec![sync()], true);
        assert_eq!(names(&app), [Theme::Indigo; 2]);
    }

    /// What changed while the connection was down is read again: one request for a reconnect, which does not undo what I set meanwhile.
    #[test]
    fn a_reconnect_reads_the_preferences_again() {
        let mut app = demo::app(&egui::Context::default(), "main");
        demo::frame(&mut app, vec![]);
        app.on_prefs(Ok(vec![]));
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        let asked = || rx.try_iter().filter(|c| matches!(c, Cmd::Prefs)).count();
        app.on_resync();
        app.on_resync(); // that request is still on its way
        assert_eq!(asked(), 1);
        app.write_prefs(vec![Item { cat: "display_settings", name: "military_time", value: "true".into(), prev: app.settings.clone() }]);
        app.settings.clock = Clock::H24;
        app.on_prefs_put("display_settings", vec![], None);
        app.settings.account_theme = true;
        app.on_prefs(Ok(vec![pref("theme", "", r#"{"type":"Onyx"}"#.into()), pref("display_settings", "military_time", "false".into())]));
        assert_eq!((app.look(), app.settings.clock), ((Theme::Onyx, None), Clock::H24), "the answer may be older than my change");
        app.on_resync();
        assert_eq!(asked(), 1);
        app.on_prefs(Err("offline".into()));
        assert_eq!(app.look(), (Theme::Onyx, None), "a failure keeps what is known");
        app.now += 61.0;
        app.draft_sync_tick();
        assert_eq!(asked(), 1, "and it is tried again");
    }

    #[test]
    fn closed_conversations_are_read_from_both_preferences_and_hostile_ones_are_ignored() {
        let id = "a".repeat(26);
        let list = serde_json::json!([
            {"category": "direct_channel_show", "name": id, "value": "false"},
            {"category": "group_channel_show", "name": "b".repeat(26), "value": "false"},
            {"category": "direct_channel_show", "name": "c".repeat(26), "value": "true"},
            {"category": "favorite_channel", "name": "d".repeat(26), "value": "false"},
            {"category": "direct_channel_show", "name": "../x", "value": "false"},
            {"category": "direct_channel_show", "value": "false"},
        ]);
        let got = closed_conversations(list.as_array().unwrap());
        assert_eq!(got.len(), 2);
        assert!(got.contains(&id) && got.contains(&"b".repeat(26)));
    }

    #[test]
    fn the_legacy_dm_limit_name_is_read_but_the_current_one_wins() {
        let legacy = pref("sidebar_settings", "limit_visible_dms", "10".into());
        let now = pref("sidebar_settings", "limit_visible_dms_gms", "40".into());
        assert_eq!(parse(std::slice::from_ref(&legacy)), [("sidebar_settings", "limit_visible_dms_gms", "10".to_string())]);
        for list in [[legacy.clone(), now.clone()], [now, legacy]] {
            assert_eq!(parse(&list), [("sidebar_settings", "limit_visible_dms_gms", "40".to_string())]);
        }
    }

    #[test]
    fn the_skin_tone_is_a_synced_preference() {
        let s = merged(&Settings::default(), &[pref("emoji", "emoji_skintone", "1F3FF".into())], &HashSet::new());
        assert_eq!(s.skin_tone, 5);
        assert!(parse(&[pref("emoji", "emoji_skintone", "1F600".into())]).is_empty());
        assert_eq!(diff(&s, &Settings { skin_tone: 0, ..s.clone() }).iter().map(|i| (i.cat, i.name, i.value.as_str())).collect::<Vec<_>>(), [("emoji", "emoji_skintone", "default")]);
    }

    #[test]
    fn the_dm_limit_is_a_synced_preference_with_allowed_values_only() {
        let mut s = Settings::default();
        assert!(apply(&mut s, "sidebar_settings", "limit_visible_dms_gms", "40"));
        assert_eq!(s.dm_limit, 40);
        assert!(!apply(&mut s, "sidebar_settings", "limit_visible_dms_gms", "9999"));
        assert_eq!(s.dm_limit, 40);
        let new = Settings { dm_limit: 10, ..s.clone() };
        assert_eq!(diff(&s, &new).iter().map(|i| (i.name, i.value.as_str())).collect::<Vec<_>>(), [("limit_visible_dms_gms", "10")]);
    }
}
