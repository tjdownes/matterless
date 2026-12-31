// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! User preferences (theme, clock, density, notifications), the color palettes, and the Settings window.
//! Preferences live in the config file next to the server name; nothing here is secret.
use jiff::civil::{Date, Time};
use jiff::{ZonedDateTime, tz::AmbiguousOffset};
use crate::icons::Icon;
use crate::kit;
use eframe::egui::{self, Color32, RichText, Stroke};
use serde::{Deserialize, Serialize};
use std::cell::Cell;

/// Reads a value, and falls back to the default for one this version does not know (a newer version may have written it) instead of
/// failing the whole config file, which would also lose the server and user name.
pub fn lenient<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned + Default>(d: D) -> Result<T, D::Error> {
    Ok(T::deserialize(serde_json::Value::deserialize(d)?).unwrap_or_default())
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Theme {
    #[default]
    Dark,
    Light,
    System,
    /// Mattermost's presets (spec 073), with their own sidebar colours.
    Denim,
    Sapphire,
    Quartz,
    Indigo,
    Onyx,
    /// The colours in `Settings::custom_theme`.
    Custom,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Clock {
    /// Follow the system (`osprefs::twelve_hour`).
    #[default]
    System,
    H12,
    H24,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Density {
    #[default]
    Standard,
    Compact,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TextSize {
    Small,
    #[default]
    Default,
    Large,
    ExtraLarge,
}

impl TextSize {
    /// egui's zoom factor: it scales text and every fixed size together, so no layout breaks.
    pub fn zoom(self) -> f32 {
        match self {
            TextSize::Small => 0.9,
            TextSize::Default => 1.0,
            TextSize::Large => 1.15,
            TextSize::ExtraLarge => 1.3,
        }
    }
}

/// The largest video or sound file the player takes.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PlayLimit {
    /// `video::MAX_PREVIEW_BYTES`: all in memory, nothing on the disk.
    Mb16,
    Mb64,
    #[default]
    Mb256,
    /// `video_proto::MAX_FILE`
    Gb1,
}

impl PlayLimit {
    fn bytes(self) -> u64 {
        match self {
            PlayLimit::Mb16 => crate::video::MAX_PREVIEW_BYTES,
            PlayLimit::Mb64 => 64 << 20,
            PlayLimit::Mb256 => 256 << 20,
            PlayLimit::Gb1 => crate::video_proto::MAX_FILE,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum NotifyMode {
    /// Every message in a channel you are in.
    All,
    /// Direct messages and mentions (the original behavior).
    #[default]
    Mentions,
    Nothing,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug, Default)]
#[serde(default)] // a config file from an older version, or with a field missing, still loads
pub struct Settings {
    #[serde(deserialize_with = "lenient")]
    pub theme: Theme,
    #[serde(deserialize_with = "lenient")]
    pub custom_theme: Option<crate::custom_theme::Custom>,
    /// Off by default: draw with the theme set in my account (`App::look`) instead of the two above.
    #[serde(deserialize_with = "lenient")]
    pub account_theme: bool,
    #[serde(deserialize_with = "lenient")]
    pub clock: Clock,
    #[serde(deserialize_with = "lenient")]
    pub density: Density,
    /// Show the time on every message, not only on the first of a run by the same person.
    #[serde(deserialize_with = "lenient")]
    pub always_timestamps: bool,
    #[serde(deserialize_with = "lenient")]
    pub notify: NotifyMode,
    #[serde(deserialize_with = "lenient")]
    pub sound: bool,
    /// Use the server's sidebar categories (reads them and writes changes back to the server), as chosen here; `None`: never saved, so on
    /// (`categories_on`). Files written before that was the default all say `false`, chosen or not: they keep it.
    #[serde(deserialize_with = "lenient")]
    pub server_categories: Option<bool>,
    /// Do not keep unsent drafts on the disk (off by default: drafts are kept between runs, see `store::Drafts`).
    #[serde(deserialize_with = "lenient")]
    pub forget_drafts: bool,
    /// Do not keep the last searches on the disk (off by default; they are never kept when drafts are not).
    #[serde(deserialize_with = "lenient")]
    pub forget_searches: bool,
    /// Keep recent messages on the disk for reading offline (spec 079).
    #[serde(deserialize_with = "lenient")]
    pub offline_copy: bool,
    #[serde(deserialize_with = "lenient")]
    pub text_size: TextSize,
    /// Inverted, so that the default is on: the system's text size (see `osprefs`) comes on top of the one above.
    #[serde(deserialize_with = "lenient")]
    pub ignore_system_text: bool,
    /// Show animated emoji and GIFs as their first frame only (off by default: they play).
    #[serde(deserialize_with = "lenient")]
    pub still_images: bool,
    /// No fades, slides or other transitions (off by default). See `motion.rs`.
    #[serde(deserialize_with = "lenient")]
    pub reduce_motion: bool,
    /// Off by default (so link pictures load by themselves): when the server has no image proxy, ask before loading a link picture straight from its site.
    #[serde(deserialize_with = "lenient")]
    pub ask_before_direct_pictures: bool,
    /// Hosts whose pictures load without a click, as saved by `advanced_tab` (`picture_hosts`; empty by default).
    #[serde(deserialize_with = "lenient")]
    pub picture_hosts: String,
    /// Off by default (so lookups are on): do not ask X for previews of its links (see `social`).
    #[serde(deserialize_with = "lenient")]
    pub no_social_previews: bool,
    #[serde(deserialize_with = "lenient")]
    pub play_limit: PlayLimit,
    /// Off by default: show the Admin console entry in the account menu.
    #[serde(deserialize_with = "lenient")]
    pub show_admin_preview: bool,
    /// Account preferences kept on the server (see `serverprefs`), here as the app uses them. Inverted, so that the default is "on".
    #[serde(deserialize_with = "lenient")]
    pub hide_link_previews: bool,
    #[serde(deserialize_with = "lenient")]
    pub hide_inline_images: bool,
    /// Join and leave messages are hidden (`advanced_settings.join_leave`); the ones about me still show.
    #[serde(deserialize_with = "lenient")]
    pub hide_join_leave: bool,
    /// Drafts are not shared with the server (`advanced_settings.sync_drafts` = false).
    #[serde(deserialize_with = "lenient")]
    pub local_drafts_only: bool,
    /// Off by default (so spelling is checked), see `spell`.
    #[serde(deserialize_with = "lenient")]
    pub no_spell_check: bool,
    /// Unread channels get their own sidebar section (off: they stay in their normal section).
    #[serde(deserialize_with = "lenient")]
    pub ungroup_unreads: bool,
    #[serde(deserialize_with = "lenient")]
    pub send_mode: SendMode,
    /// The clock was chosen here (so "Follow system" is a choice, and the server's 12/24-hour value does not replace it).
    #[serde(deserialize_with = "lenient")]
    pub clock_set: bool,
    /// Folded sidebar sections of the app's own grouping, one bit each (see `FOLD_*`).
    #[serde(deserialize_with = "lenient")]
    pub fold_mask: u8,
    /// The message box shows its formatting bar (Markdown buttons and Preview; spec 062).
    #[serde(deserialize_with = "lenient")]
    pub format_bar: bool,
    /// Inverted, so that the default is on: the plain sidebar (no pictures or icons in front of the names; spec 065).
    #[serde(deserialize_with = "lenient")]
    pub plain_sidebar: bool,
    /// The four buttons under the team name show a word under each icon (spec 067).
    #[serde(deserialize_with = "lenient")]
    pub top_labels: bool,
    /// Collapsed categories of the Admin console's menu, one bit per category (not secret).
    #[serde(deserialize_with = "lenient")]
    pub admin_fold: u16,
    /// Sidebar sort of the app's own Channels and Direct messages sections: most recent activity first instead of by name (spec 069).
    #[serde(deserialize_with = "lenient")]
    pub sort_channels_recent: bool,
    #[serde(deserialize_with = "lenient")]
    pub sort_dms_recent: bool,
    /// How many direct messages the sidebar lists (10, 15, 20 or 40; 0 = the server's default, 20): `sidebar_settings.limit_visible_dms_gms`.
    #[serde(deserialize_with = "lenient")]
    pub dm_limit: u8,
    /// The skin tone of picked emoji (1 lightest to 5 darkest, 0 none): `emoji.emoji_skintone`.
    #[serde(deserialize_with = "lenient")]
    pub skin_tone: u8,
    /// Inverted, so that the default is on: ask GitHub about once a day whether a newer version exists (spec 072; no identity is sent).
    #[serde(deserialize_with = "lenient")]
    pub no_update_check: bool,
    /// Off by default: a tray (menu bar) icon with the unread state (spec 076).
    #[serde(deserialize_with = "lenient")]
    pub tray: bool,
    /// Off by default: with the icon, closing the window hides it instead of quitting.
    #[serde(deserialize_with = "lenient")]
    pub close_to_tray: bool,
    /// Off by default: start when the user signs in to the computer (see `autostart`; the entry is written when this changes).
    #[serde(deserialize_with = "lenient")]
    pub start_at_login: bool,
    /// Draw LaTeX formulas, as chosen here; `None`: never chosen, so on (`latex_on`). Development builds before 0.6.0, where the
    /// default was off, wrote `false` in every file, chosen or not: they keep it.
    #[serde(deserialize_with = "lenient")]
    pub show_latex: Option<bool>,
}

/// The numbers the "Show" menu of the Direct messages section offers.
pub const DM_LIMITS: [u8; 4] = [10, 15, 20, 40];

impl Settings {
    pub fn latex_on(&self) -> bool {
        self.show_latex != Some(false)
    }
    pub fn categories_on(&self) -> bool {
        self.server_categories != Some(false)
    }

    /// The direct messages shown: the saved limit when it is one of the offered numbers, else 20 (what the web app does).
    pub fn dm_shown(&self) -> usize {
        if DM_LIMITS.contains(&self.dm_limit) { self.dm_limit as usize } else { 20 }
    }
}

/// Bits of `Settings::fold_mask`: the sections in the order the sidebar draws them (Unreads is never folded: all its channels are unread).
pub const FOLD_FAVORITES: u8 = 1;
pub const FOLD_CHANNELS: u8 = 4;
pub const FOLD_DIRECT: u8 = 8;

/// Which key sends the message (the server's `send_on_ctrl_enter`).
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SendMode {
    #[default]
    Enter,
    CtrlEnter,
    /// Enter sends, except inside an open code block, where only Ctrl+Enter does.
    CtrlEnterInCode,
}

/// Whether the text ends inside a fenced code block (CommonMark rules, simplified): ``` or ~~~ fences, closed by the same character with at
/// least as many; a one-line ```x``` is not a fence, and a line indented four spaces or more is not one either.
pub fn in_code_fence(text: &str) -> bool {
    let mut open: Option<(char, usize)> = None;
    for line in text.lines() {
        if line.len() - line.trim_start_matches(' ').len() >= 4 {
            continue;
        }
        let t = line.trim();
        let Some(ch) = t.chars().next().filter(|c| matches!(c, '`' | '~')) else { continue };
        let n = t.chars().take_while(|c| *c == ch).count();
        if n < 3 {
            continue;
        }
        let rest = &t[n..];
        match open {
            Some((c, len)) if c == ch && n >= len && rest.trim().is_empty() => open = None,
            Some(_) => {}
            None if ch == '`' && rest.contains('`') => {} // ```x``` on one line
            None => open = Some((ch, n)),
        }
    }
    open.is_some()
}

/// Consumes the "send" key press of the composer. Shift+Enter is always a new line. A held key sends nothing: its first press may have
/// closed a menu or sent the message before.
pub fn send_pressed(i: &mut egui::InputState, mode: SendMode, draft: &str) -> bool {
    let plain = match mode {
        SendMode::Enter => true,
        SendMode::CtrlEnter => false,
        SendMode::CtrlEnterInCode => !in_code_fence(draft),
    };
    let fresh = i.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::Enter, pressed: true, repeat: false, .. }));
    let ctrl = !i.modifiers.shift && i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter); // sends in every mode
    let sent = ctrl || (plain && !i.modifiers.shift && i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    sent && fresh
}

impl Theme {
    /// What egui is told. For "follow system" egui itself watches the OS, so a change is seen while the app runs.
    pub fn preference(self) -> egui::ThemePreference {
        match self {
            Theme::Dark | Theme::Indigo | Theme::Onyx | Theme::Custom => egui::ThemePreference::Dark,
            Theme::Light | Theme::Denim | Theme::Sapphire | Theme::Quartz => egui::ThemePreference::Light,
            Theme::System => egui::ThemePreference::System,
        }
    }

    /// The palettes to draw with. `light` is what egui resolved, which only matters to "follow system".
    pub fn scheme(self, light: bool) -> Scheme {
        let (main, side, side_light) = match self {
            Theme::Denim => (MM_LIGHT, DENIM_SIDE, false),
            Theme::Sapphire => (MM_LIGHT, SAPPHIRE_SIDE, false),
            Theme::Quartz => (MM_LIGHT, QUARTZ_SIDE, true),
            Theme::Indigo => (INDIGO, INDIGO_SIDE, false),
            Theme::Onyx => (ONYX, ONYX_SIDE, false),
            Theme::Dark | Theme::Light | Theme::System if light => (LIGHT, LIGHT, true),
            Theme::Dark | Theme::Light | Theme::System | Theme::Custom => (DARK, DARK, false),
        };
        Scheme { main, side, side_light, link: None, extra: Default::default() }
    }
}

/// Mattermost's presets: the light ones, then the dark ones.
pub const PRESETS: [Theme; 5] = [Theme::Denim, Theme::Sapphire, Theme::Quartz, Theme::Indigo, Theme::Onyx];

/// What decides the palettes: `Settings::theme` and `custom_theme`, or the theme of my account in the same form.
pub type Look = (Theme, Option<crate::custom_theme::Custom>);

impl Settings {
    fn custom(&self) -> Option<crate::custom_theme::Custom> {
        self.custom_theme.filter(|_| self.theme == Theme::Custom)
    }

    /// `Theme::preference`, also for the custom colours.
    pub fn theme_preference(&self) -> egui::ThemePreference {
        match self.custom() {
            Some(c) if !c.is_dark() => egui::ThemePreference::Light,
            _ => self.theme.preference(),
        }
    }

    /// `Theme::scheme`, also for the custom colours. Worked out when the theme changes, not per frame.
    pub fn scheme(&self, light: bool) -> Scheme {
        self.custom().map_or_else(|| self.theme.scheme(light), |c| c.scheme())
    }
}

impl Density {
    /// Space under a message row.
    pub fn gap(self, grouped: bool, standard: f32) -> f32 {
        match (self, grouped) {
            (_, true) => 2.0,
            (Density::Standard, false) => standard,
            (Density::Compact, false) => 6.0,
        }
    }
}

impl Settings {
    pub fn is_12h(&self, lang: &str) -> bool {
        match self.clock {
            Clock::H12 => true,
            Clock::H24 => false,
            Clock::System => crate::osprefs::twelve_hour().unwrap_or_else(|| locale_prefers_12h(lang)),
        }
    }
}

/// For a system that does not say which clock it uses, and for KDE, which names a locale. An unknown or empty locale (a GUI app often has
/// none) gives 12 hours, which is what the app showed before this setting existed.
/// shortcut: a short list of locales with a 12-hour clock, see `osprefs`. Each was compared with the short time of CLDR 48 (ICU 78).
pub fn locale_prefers_12h(lang: &str) -> bool {
    let l = lang.split(['.', '@']).next().unwrap_or("").replace('-', "_");
    let (language, region) = match l.split_once('_') {
        Some((a, b)) => (a, Some(b)),
        None => (l.as_str(), None),
    };
    matches!(
        (language, region),
        ("" | "C" | "POSIX", None) | ("en", None | Some("US" | "CA" | "AU" | "NZ" | "IN" | "PH" | "SG" | "HK" | "PK")) | ("es", Some("MX" | "US" | "CO")) | ("hi" | "ko" | "el" | "bn" | "ur", _)
    ) || (language == "ar" && !matches!(region, Some("MA" | "IL" | "KM"))) || (language == "ta" && region != Some("LK"))
}

/// The locale as the standard variables give it: `LC_ALL`, then `LC_TIME`, then `LANG`, the first one that is set and not empty.
pub fn lang_from(get: impl Fn(&str) -> Option<String>) -> String {
    ["LC_ALL", "LC_TIME", "LANG"].iter().find_map(|k| get(k).filter(|v| !v.is_empty())).unwrap_or_default()
}

pub fn system_lang() -> String {
    lang_from(|k| std::env::var(k).ok())
}

pub fn format_time(t: Time, twelve: bool) -> String {
    t.strftime(if twelve { "%-I:%M %p" } else { "%H:%M" }).to_string()
}

/// The text of a day divider: "Today", "Yesterday", else weekday and date (with the year when it is not this one).
pub fn day_label(day: Date, today: Date) -> String {
    if day == today {
        "Today".into()
    } else if today.yesterday().is_ok_and(|y| y == day) {
        "Yesterday".into()
    } else if day.year() == today.year() {
        day.strftime("%a, %b %-d").to_string()
    } else {
        day.strftime("%a, %b %-d, %Y").to_string()
    }
}

/// How long until the date changes in `now`'s time zone (a day with a clock change is not 24 hours long). An hour when the next midnight
/// does not exist there (some zones jump over it), after which it is asked again.
pub fn until_midnight(now: &ZonedDateTime) -> std::time::Duration {
    let next = now.date().tomorrow().ok().map(|d| now.time_zone().to_ambiguous_timestamp(d.at(0, 0, 0, 0)));
    let next = next.filter(|t| !matches!(t.offset(), AmbiguousOffset::Gap { .. })).and_then(|t| t.earlier().ok());
    let left = next.and_then(|n| std::time::Duration::try_from(n.duration_since(now.timestamp())).ok());
    left.map_or(std::time::Duration::from_secs(3600), |d| d + std::time::Duration::from_secs(1))
}

/// "Saturday, December 19, 2026 3:05 PM", for the hover text of a time.
pub fn full_date(t: &ZonedDateTime, twelve: bool) -> String {
    format!("{} {}", t.strftime("%A, %B %-d, %Y"), format_time(t.time(), twelve))
}

/// "Dec 19, 2026 3:05 PM" (with the year) or "Dec 19 3:05 PM", for lists.
pub fn format_date_time(t: &ZonedDateTime, twelve: bool, year: bool) -> String {
    format!("{} {}", t.strftime(if year { "%b %-d, %Y" } else { "%b %-d" }), format_time(t.time(), twelve))
}

/// Every color the UI draws with.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Palette {
    pub ground: Color32,
    pub panel: Color32,
    pub rail: Color32,
    pub raised: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub body: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub danger: Color32,
    /// Fill of a mention badge and of a destructive button, and the text on it (white on this red is 5.4:1).
    pub badge_bg: Color32,
    pub on_badge: Color32,
    pub error: Color32,
    /// Quieter error text (a failed load).
    pub error_soft: Color32,
    /// Hover highlight: white on dark, black on light.
    pub strong: Color32,
    pub online: Color32,
    pub away: Color32,
    pub busy: Color32,
    pub warn_bg: Color32,
    pub warn_border: Color32,
    pub warn_text: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

// Palette from the design canvas ("matterless: wireframes and mock-ups").
pub static DARK: Palette = Palette {
    ground: rgb(0x14, 0x16, 0x1a),
    panel: rgb(0x1b, 0x1e, 0x24),
    rail: rgb(0x0f, 0x11, 0x15),
    raised: rgb(0x2a, 0x2f, 0x39),
    border: rgb(0x2d, 0x32, 0x3c),
    border_strong: rgb(0x3a, 0x40, 0x4c),
    text: rgb(0xe6, 0xe8, 0xec),
    body: rgb(0xd5, 0xd9, 0xe0),
    muted: rgb(0x9a, 0xa1, 0xad),
    faint: rgb(0x93, 0x9a, 0xa7),
    accent: rgb(0x3f, 0xd0, 0xb4),
    on_accent: rgb(0x06, 0x24, 0x1e),
    danger: rgb(0xe5, 0x73, 0x73),
    badge_bg: rgb(0xc0, 0x39, 0x2b),
    on_badge: rgb(0xff, 0xff, 0xff),
    error: rgb(0xff, 0x8f, 0x8f),
    error_soft: rgb(0xe0, 0x6c, 0x6c),
    strong: rgb(0xff, 0xff, 0xff),
    online: rgb(0x4c, 0xc3, 0x6b),
    away: rgb(0xe0, 0xa8, 0x3a),
    busy: rgb(0xe0, 0x5a, 0x5a),
    warn_bg: rgb(0x3a, 0x2f, 0x12),
    warn_border: rgb(0x5c, 0x4a, 0x1c),
    warn_text: rgb(0xff, 0xd5, 0x8a),
};

pub static LIGHT: Palette = Palette {
    ground: rgb(0xf6, 0xf7, 0xf9),
    panel: rgb(0xff, 0xff, 0xff),
    rail: rgb(0xe6, 0xe9, 0xee),
    raised: rgb(0xe3, 0xe6, 0xec),
    border: rgb(0xd5, 0xd9, 0xe0),
    border_strong: rgb(0xc2, 0xc7, 0xd0),
    text: rgb(0x1b, 0x1e, 0x24),
    body: rgb(0x2b, 0x30, 0x38),
    muted: rgb(0x55, 0x5d, 0x6a),
    faint: rgb(0x5b, 0x62, 0x6f),
    accent: rgb(0x08, 0x72, 0x60),
    on_accent: rgb(0xff, 0xff, 0xff),
    danger: rgb(0xc6, 0x28, 0x28),
    badge_bg: rgb(0xc0, 0x39, 0x2b),
    on_badge: rgb(0xff, 0xff, 0xff),
    error: rgb(0xb3, 0x26, 0x1e),
    error_soft: rgb(0xb3, 0x26, 0x1e),
    strong: rgb(0x00, 0x00, 0x00),
    online: rgb(0x1e, 0x8e, 0x3e),
    away: rgb(0x9a, 0x62, 0x00),
    busy: rgb(0xc6, 0x28, 0x28),
    warn_bg: rgb(0xff, 0xf4, 0xd6),
    warn_border: rgb(0xe8, 0xcf, 0x8a),
    warn_text: rgb(0x6b, 0x4e, 0x00),
};

// Mattermost's presets: hex values from `THEMES` in the web app (mattermost-redux/src/constants/preferences.ts), mapped onto the fields
// above. Changed where the original fails WCAG AA (a11y.rs): the "do not disturb" red on a coloured sidebar, Indigo's button blue.
// Muted and faint are the sidebar text blended towards its background.
pub static MM_LIGHT: Palette = Palette { text: rgb(0x3f, 0x43, 0x50), body: rgb(0x3f, 0x43, 0x50), accent: rgb(0x1c, 0x58, 0xd9), ..LIGHT };

static SIDE_DARK: Palette = Palette {
    text: rgb(0xff, 0xff, 0xff),
    body: rgb(0xff, 0xff, 0xff),
    danger: rgb(0xff, 0xc2, 0xc2),
    error: rgb(0xff, 0xc2, 0xc2),
    error_soft: rgb(0xff, 0xc2, 0xc2),
    online: rgb(0x5f, 0xd6, 0xa4),
    away: rgb(0xff, 0xbc, 0x1f),
    busy: rgb(0xff, 0xa3, 0xa6),
    badge_bg: rgb(0xff, 0xff, 0xff), // the usual red hardly shows on blue; on_badge is each sidebar's own background
    ..DARK
};

pub static DENIM_SIDE: Palette = Palette {
    ground: rgb(0x1e, 0x32, 0x5c),
    panel: rgb(0x1e, 0x32, 0x5c),
    rail: rgb(0x16, 0x25, 0x45),
    raised: rgb(0x28, 0x42, 0x7b),
    border: rgb(0x39, 0x4b, 0x70),
    border_strong: rgb(0x54, 0x63, 0x83),
    muted: rgb(0xc7, 0xcc, 0xd6),
    faint: rgb(0xbb, 0xc1, 0xce),
    accent: rgb(0xff, 0xff, 0xff),
    on_accent: rgb(0x1e, 0x32, 0x5c),
    on_badge: rgb(0x1e, 0x32, 0x5c),
    ..SIDE_DARK
};

pub static SAPPHIRE_SIDE: Palette = Palette {
    ground: rgb(0x15, 0x43, 0xa3),
    panel: rgb(0x15, 0x43, 0xa3),
    rail: rgb(0x12, 0x35, 0x82),
    raised: rgb(0x2a, 0x58, 0xba),
    border: rgb(0x31, 0x5a, 0xae),
    border_strong: rgb(0x4e, 0x70, 0xba),
    muted: rgb(0xdc, 0xe3, 0xf1),
    faint: rgb(0xd0, 0xd9, 0xed),
    accent: rgb(0xff, 0xff, 0xff),
    on_accent: rgb(0x17, 0x4a, 0xb5),
    on_badge: rgb(0x15, 0x43, 0xa3),
    ..SIDE_DARK
};

pub static QUARTZ_SIDE: Palette = Palette {
    ground: rgb(0xf4, 0xf4, 0xf6),
    panel: rgb(0xf4, 0xf4, 0xf6),
    rail: rgb(0xe5, 0xe7, 0xeb),
    raised: rgb(0xe8, 0xea, 0xed),
    text: rgb(0x1f, 0x22, 0x28),
    body: rgb(0x1f, 0x22, 0x28),
    muted: rgb(0x4c, 0x4f, 0x56),
    faint: rgb(0x57, 0x5a, 0x61),
    accent: rgb(0x1c, 0x58, 0xd9),
    badge_bg: rgb(0x1c, 0x58, 0xd9),
    ..LIGHT
};

pub static INDIGO: Palette = Palette {
    ground: rgb(0x11, 0x18, 0x27),
    panel: rgb(0x18, 0x23, 0x39),
    rail: rgb(0x0d, 0x12, 0x1e),
    raised: rgb(0x22, 0x2c, 0x3f),
    border: rgb(0x2a, 0x34, 0x49),
    border_strong: rgb(0x3b, 0x47, 0x60),
    text: rgb(0xdd, 0xdf, 0xe4),
    body: rgb(0xdd, 0xdf, 0xe4),
    muted: rgb(0xa9, 0xae, 0xbb),
    faint: rgb(0x9d, 0xa3, 0xb2),
    accent: rgb(0x6f, 0x97, 0xee),
    on_accent: rgb(0x0b, 0x12, 0x20),
    ..DARK
};

pub static INDIGO_SIDE: Palette = Palette {
    ground: rgb(0x15, 0x1e, 0x32),
    panel: rgb(0x15, 0x1e, 0x32),
    rail: rgb(0x1c, 0x27, 0x40),
    raised: rgb(0x22, 0x2c, 0x3f),
    border: rgb(0x31, 0x39, 0x4b),
    border_strong: rgb(0x4d, 0x54, 0x63),
    muted: rgb(0xc5, 0xc7, 0xcc),
    faint: rgb(0xb8, 0xbb, 0xc2),
    accent: rgb(0x6f, 0x97, 0xee),
    on_accent: rgb(0x0b, 0x12, 0x20),
    on_badge: rgb(0x15, 0x1e, 0x32),
    ..SIDE_DARK
};

pub static ONYX: Palette = Palette {
    ground: rgb(0x19, 0x1b, 0x1f),
    panel: rgb(0x21, 0x23, 0x28),
    rail: rgb(0x13, 0x14, 0x17),
    raised: rgb(0x2b, 0x2d, 0x33),
    border: rgb(0x34, 0x36, 0x3c),
    border_strong: rgb(0x47, 0x4a, 0x52),
    text: rgb(0xe3, 0xe4, 0xe8),
    body: rgb(0xe3, 0xe4, 0xe8),
    muted: rgb(0xb0, 0xb2, 0xb8),
    faint: rgb(0xa3, 0xa5, 0xac),
    accent: rgb(0x6f, 0x97, 0xee),
    on_accent: rgb(0x0b, 0x12, 0x20),
    ..DARK
};

pub static ONYX_SIDE: Palette = Palette {
    ground: rgb(0x20, 0x22, 0x28),
    panel: rgb(0x20, 0x22, 0x28),
    rail: rgb(0x29, 0x2c, 0x33),
    raised: rgb(0x31, 0x34, 0x3b), // Mattermost's #25262a hardly shows which channel is open
    border: rgb(0x3a, 0x3c, 0x42),
    border_strong: rgb(0x55, 0x57, 0x5c),
    muted: rgb(0xc6, 0xc7, 0xc9),
    faint: rgb(0xba, 0xbb, 0xbd),
    accent: rgb(0x6f, 0x97, 0xee),
    on_accent: rgb(0x0b, 0x12, 0x20),
    on_badge: rgb(0x20, 0x22, 0x28),
    ..SIDE_DARK
};

thread_local! {
    static STILL: Cell<bool> = const { Cell::new(false) };
}

/// Mirrors `Settings::still_images` for the drawing code (like `pal()`, so no signature needs to change).
pub fn set_still(still: bool) {
    STILL.set(still);
}

pub fn still() -> bool {
    STILL.get()
}

thread_local! {
    static VIEW: Cell<(bool, bool, SendMode, bool, PlayLimit)> = const { Cell::new((false, false, SendMode::Enter, false, PlayLimit::Mb256)) };
    /// `Settings::picture_hosts`, and the hosts in it.
    static PICTURE_HOSTS: std::cell::RefCell<(String, Vec<String>)> = const { std::cell::RefCell::new((String::new(), Vec::new())) };
}

/// Most hosts whose pictures load without a click, and the characters of the box they are typed in.
const HOSTS_MAX: usize = 50;
const HOSTS_CHARS: usize = 2000;

/// The host names in a typed list, as addresses hold them (lower case, other alphabets as `xn--…`, so a look-alike shows), and the entries
/// that are not one.
fn picture_hosts(text: &str) -> (Vec<String>, Vec<String>) {
    let (mut hosts, mut bad) = (vec![], vec![]);
    for e in text.split([',', ';']).flat_map(str::split_whitespace) {
        match url::Host::parse(e) {
            Ok(url::Host::Domain(d)) if hosts.len() < HOSTS_MAX && d.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')) => {
                if !hosts.contains(&d) {
                    hosts.push(d);
                }
            }
            _ => bad.push(e.to_string()),
        }
    }
    (hosts, bad)
}

/// Whether I chose to load pictures from this address's host without a click: exactly that host (no subdomains), on the usual port.
pub fn picture_host(url: &str) -> bool {
    PICTURE_HOSTS.with_borrow(|(_, hosts)| {
        !hosts.is_empty() && url::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.port().is_none() && u.host_str().is_some_and(|h| hosts.iter().any(|x| x == h)))
    })
}

/// Mirrors the switches for the drawing code, like `set_still`.
pub fn set_view(s: &Settings) {
    VIEW.set((s.hide_link_previews, s.hide_inline_images, s.send_mode, s.latex_on(), s.play_limit));
    PICTURE_HOSTS.with_borrow_mut(|h| {
        if h.0 != s.picture_hosts {
            *h = (s.picture_hosts.clone(), picture_hosts(&s.picture_hosts).0);
        }
    });
    crate::spell::set_enabled(!s.no_spell_check);
}

pub fn hide_link_previews() -> bool {
    VIEW.get().0
}

pub fn hide_inline_images() -> bool {
    VIEW.get().1
}

pub fn show_latex() -> bool {
    VIEW.get().3
}

/// The largest video or sound file to play, in bytes.
pub fn play_max() -> u64 {
    VIEW.get().4.bytes()
}

/// The send key setting, for the editors that have no `Settings` at hand.
pub fn send_mode() -> SendMode {
    VIEW.get().2
}

/// What the frame draws with: the palette of the content, and the one of the sidebar and team rail (the same for Dark and Light).
#[derive(Clone, Copy)]
pub struct Scheme {
    pub main: Palette,
    pub side: Palette,
    pub side_light: bool,
    /// Custom colours only: the colour of links in messages (elsewhere the accent).
    pub link: Option<Color32>,
    pub extra: Extra,
}

/// Colours that only some custom themes have; without one, what is drawn in it has the usual colour.
#[derive(Clone, Copy, PartialEq, Default)]
pub struct Extra {
    /// The "New messages" line.
    pub new_line: Option<Color32>,
    /// A mention of me, on `warn_bg`.
    pub mention: Option<Color32>,
    /// The name of an unread channel.
    pub unread: Option<Color32>,
}

pub fn extra() -> Extra {
    SCHEME.get().extra
}

impl Scheme {
    /// egui's look for the content.
    pub fn visuals(&self, light: bool) -> egui::Visuals {
        let mut v = visuals_of(&self.main, light);
        if let Some(link) = self.link {
            let p = &self.main;
            v.hyperlink_color = link;
            // egui's own greys and blues suit only the built-in backgrounds
            v.widgets.inactive.fg_stroke.color = p.muted;
            v.widgets.inactive.bg_fill = p.raised;
            v.widgets.inactive.weak_bg_fill = p.raised;
            let selected = [p.ground, p.panel, p.raised].map(|bg| bg.blend(v.selection.bg_fill));
            v.selection.stroke.color = crate::custom_theme::readable(p.text, &selected, 4.5);
        }
        v
    }
}

// The UI runs on one thread; the switch keeps `pal()` callable from any drawing helper.
// (per thread, so tests that draw in different themes do not disturb each other)
thread_local! {
    static SCHEME: Cell<Scheme> = Cell::new(Theme::Dark.scheme(false));
    /// The one in use: `main`, or `side` inside `sidebar_colors`.
    static PAL: Cell<Palette> = Cell::new(DARK);
}

pub fn set_scheme(s: Scheme) {
    SCHEME.set(s);
    PAL.set(s.main);
}

/// The plain Dark or Light look (tests).
#[cfg(test)]
pub fn set_light(light: bool) {
    set_scheme(if light { Theme::Light } else { Theme::Dark }.scheme(light));
}

pub fn pal() -> Palette {
    PAL.get()
}

/// Draws `f` (the sidebar, the team rail) in the theme's sidebar colours, `pal()` and egui's widgets both. Popups opened in there
/// keep the content colours, so their bodies must take colours from `ui.visuals()`, not from `pal()`.
pub fn sidebar_colors(ui: &mut egui::Ui, f: impl FnOnce(&mut egui::Ui)) {
    let s = SCHEME.get();
    if s.main == s.side {
        return f(ui);
    }
    let before = ui.visuals().clone();
    let p = s.side;
    let mut v = visuals_of(&p, s.side_light);
    v.selection.bg_fill = p.raised;
    if s.link.is_some() {
        v.selection.stroke.color = p.muted; // (checked on `raised`; egui's blue is not)
    }
    v.widgets.inactive.fg_stroke.color = p.text;
    v.widgets.inactive.weak_bg_fill = p.raised;
    v.widgets.hovered.fg_stroke.color = p.text;
    v.widgets.hovered.weak_bg_fill = p.raised;
    *ui.visuals_mut() = v;
    PAL.set(p);
    f(ui);
    PAL.set(s.main);
    *ui.visuals_mut() = before;
}

/// egui's own widgets (buttons, text boxes) in the palette's colors.
#[cfg(test)]
pub fn visuals(light: bool) -> egui::Visuals {
    visuals_of(if light { &LIGHT } else { &DARK }, light)
}

pub fn visuals_of(p: &Palette, light: bool) -> egui::Visuals {
    let mut v = if light { egui::Visuals::light() } else { egui::Visuals::dark() };
    v.panel_fill = p.ground;
    v.window_fill = p.panel;
    v.extreme_bg_color = if light { p.ground } else { p.panel };
    v.hyperlink_color = p.accent;
    v.error_fg_color = p.error;
    v.weak_text_color = Some(p.faint); // placeholders (hint text) and weak labels: checked at 4.5:1 in a11y.rs
    v.selection.bg_fill = p.accent.gamma_multiply(0.35);
    v.selection.stroke.color = p.text; // egui's is a blue of its own
    v.widgets.noninteractive.fg_stroke.color = p.text;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    // egui grows a hovered or pressed button by a pixel all round: on the small reaction chips that reads as the layout shifting
    v.widgets.hovered.expansion = 0.0;
    v.widgets.active.expansion = 0.0;
    v
}

/// The Settings window: `dialog::Size::Large`, wider for the rail and the preview.
pub const WINDOW: egui::Vec2 = egui::vec2(820.0, crate::dialog::Size::Large.dims().y);
/// The rail of sections, and the live preview beside the Display page.
const RAIL_W: f32 = 72.0;
const PREVIEW_W: f32 = 230.0;
/// The narrowest page the preview may stand beside (Large text still has it there); else it heads the page.
const PAGE_MIN_W: f32 = 370.0;

/// The size of the window's content for a screen: fixed, except that a small screen shrinks it.
#[cfg(test)]
pub fn window_size(screen: egui::Vec2) -> egui::Vec2 {
    crate::dialog::fit(WINDOW, screen)
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Display,
    Sidebar,
    Notifications,
    Advanced,
    Security,
    Shortcuts,
}

impl Tab {
    fn icon(self) -> Icon {
        match self {
            Tab::Display => Icon::Aa,
            Tab::Sidebar => Icon::Bullets,
            Tab::Notifications => Icon::Bell,
            Tab::Advanced => Icon::Gear,
            Tab::Security => Icon::Lock,
            Tab::Shortcuts => Icon::Keyboard,
        }
    }
}

const TABS: [(Tab, &str); 6] = [(Tab::Display, "Display"), (Tab::Sidebar, "Sidebar"), (Tab::Notifications, "Notifications"), (Tab::Advanced, "Advanced"), (Tab::Security, "Security"), (Tab::Shortcuts, "Keyboard shortcuts")];

/// My account, as far as the window needs it.
pub struct Account<'a> {
    pub me: Option<&'a crate::api::Me>,
    /// A change to the account's notification settings or time zone is on its way to the server.
    pub saving: bool,
    /// The server sends no push notifications / no email at all: the setting is shown, but cannot be changed.
    pub no_push: bool,
    pub no_email: bool,
}

#[derive(Default)]
pub struct Outcome {
    pub changed: bool,
    pub close: bool,
    /// "Open security settings" was clicked.
    pub security: bool,
    /// A change to my account's notification settings or time zone: (key, value) for `serverprefs::account_body`.
    pub notify: Option<(&'static str, String)>,
    /// The size of the content, for the test that it never changes.
    pub size: egui::Vec2,
}

fn choice<T: PartialEq + Copy>(ui: &mut egui::Ui, title: &str, value: &mut T, options: &[(T, &str)]) -> bool {
    ui.label(RichText::new(title).color(pal().text));
    let mut changed = false;
    kit::in_row(ui, title, |ui| changed = kit::segmented(ui, value, options));
    ui.add_space(kit::sp::S3);
    changed
}

/// A switch for a setting that is kept as "do not": on means `off` is false.
fn switch_not(ui: &mut egui::Ui, label: &str, desc: &str, off: &mut bool) -> bool {
    let mut on = !*off;
    let changed = kit::switch_row(ui, label, desc, &mut on).changed();
    *off = !on;
    changed
}

fn note(ui: &mut egui::Ui, text: &str) {
    ui.label(kit::caption(text));
}

fn heading(ui: &mut egui::Ui, text: &str) {
    kit::section_header(ui, text);
    ui.add_space(kit::sp::S1);
}

/// A setting of Mattermost's that this app does not have: shown greyed with the reason, never as a working control.
fn na(ui: &mut egui::Ui, title: &str, reason: &str) {
    ui.add_enabled(false, egui::Label::new(RichText::new(title).strong()));
    note(ui, &format!("Not available here: {reason}"));
    ui.add_space(8.0);
}

fn acct_choice(ui: &mut egui::Ui, a: &Account, title: &str, key: &'static str, default: &str, options: &[(&str, &str)], out: &mut Outcome) {
    let cur = crate::serverprefs::notify_get(a.me, key, options.iter().map(|o| o.0), default);
    let mut value = cur.as_str();
    ui.add_enabled_ui(a.me.is_some() && !a.saving, |ui| {
        if choice(ui, title, &mut value, options) {
            out.notify = Some((key, value.to_string()));
        }
    });
}

fn acct_bool(ui: &mut egui::Ui, a: &Account, label: &str, key: &'static str, default: &str, out: &mut Outcome) {
    let mut on = crate::serverprefs::notify_get(a.me, key, ["true", "false"], default) == "true";
    ui.add_enabled_ui(a.me.is_some() && !a.saving, |ui| {
        if kit::switch_row(ui, label, "", &mut on).changed() {
            out.notify = Some((key, on.to_string()));
        }
    });
}

fn display_tab(ui: &mut egui::Ui, s: &mut Settings, a: &Account, o: &mut Outcome) {
    let c = &mut o.changed;
    let mut themes = vec![(Theme::Dark, "Dark"), (Theme::Light, "Light"), (Theme::System, "Follow system"), (Theme::Denim, "Denim"), (Theme::Sapphire, "Sapphire"), (Theme::Quartz, "Quartz"), (Theme::Indigo, "Indigo"), (Theme::Onyx, "Onyx")];
    if s.custom_theme.is_some() {
        themes.push((Theme::Custom, "Custom"));
    }
    *c |= kit::switch_row(ui, "Use my Mattermost theme", "The one set in your account in the web app, for the open team. It is only read, never changed. Off: the theme below.", &mut s.account_theme).changed();
    ui.add_enabled_ui(!s.account_theme, |ui| {
        *c |= choice(ui, "Theme", &mut s.theme, &themes);
        *c |= crate::custom_theme::ui(ui, s);
    });
    note(ui, "Denim to Onyx are Mattermost's presets. For custom colours, press Copy Theme Colors in the web app (Settings, Display, Theme, Custom theme) and paste them here. The theme chosen here is kept on this computer.");
    ui.add_space(8.0);
    if choice(ui, "Clock (account)", &mut s.clock, &[(Clock::System, "Follow system"), (Clock::H12, "12-hour"), (Clock::H24, "24-hour")]) {
        s.clock_set = true;
        *c = true;
    }
    crate::serverprefs::time_zone(ui, a, o);
    let c = &mut o.changed;
    *c |= choice(ui, "Message display (account)", &mut s.density, &[(Density::Standard, "Standard"), (Density::Compact, "Compact")]);
    *c |= choice(ui, "Text size", &mut s.text_size, &[(TextSize::Small, "Small"), (TextSize::Default, "Default"), (TextSize::Large, "Large"), (TextSize::ExtraLarge, "Extra large")]);
    if cfg!(any(test, not(target_os = "macos"))) {
        *c |= switch_not(ui, "Follow the system text size", "Adds the text size set in Windows, or in GNOME on Wayland, as far as the window has room. Off: only the size above.", &mut s.ignore_system_text);
    }
    *c |= switch_not(ui, "Website link previews (account)", "Cards for the links in messages. Off: no preview cards.", &mut s.hide_link_previews);
    *c |= switch_not(ui, "Show pictures that messages link to (account)", "Other Mattermost apps call this expanded image previews. Off: they are not shown here at all.", &mut s.hide_inline_images);
    let mut on = s.latex_on();
    if kit::switch_row(ui, "Show LaTeX formulas (experimental)", "Where your server allows them. Off: formulas stay as typed. A separate small program with limits on memory and time draws them; on Windows it has no sandbox yet.", &mut on).changed() {
        (s.show_latex, *c) = (Some(on), true);
    }
    if let Some(why) = crate::latex::trouble(ui.ctx()).filter(|_| on) {
        ui.label(kit::muted(why));
    }
    *c |= switch_not(ui, "Show join and leave messages (account)", "Off: who joined, left, was added or removed is not listed, except when it is about you.", &mut s.hide_join_leave);
    *c |= switch_not(ui, "Play animations", "Off: animated emoji and GIFs show their first frame only.", &mut s.still_images);
    *c |= kit::switch_row(ui, "Reduce motion", "Off by default. On: screens, dialogs and lists change instantly instead of fading or sliding.", &mut s.reduce_motion).changed();
    *c |= kit::switch_row(ui, "Show the time on every message", "", &mut s.always_timestamps).changed();
    ui.add_space(8.0);
    na(ui, "Teammate name display", "names are shown as usernames.");
    na(ui, "Collapsed reply threads", "this app follows your account's setting; change it in the web app.");
    na(ui, "Channel display", "the message list always uses the full width.");
    na(ui, "Language", "the app is in English only.");
}

fn sidebar_tab(ui: &mut egui::Ui, s: &mut Settings, o: &mut Outcome) {
    o.changed |= switch_not(ui, "Group unread channels separately (account)", "Off: an unread channel stays in its own section. Not used while your server's sidebar categories are shown: they have their own order.", &mut s.ungroup_unreads);
    ui.add_space(8.0);
    o.changed |= switch_not(ui, "Show profile pictures and icons in the sidebar", "Off: the plain list with a dot or ring in front of each name.", &mut s.plain_sidebar);
    ui.add_space(8.0);
    o.changed |= kit::switch_row(ui, "Show text labels on the top buttons", "Off: icons only (Filter by unread, Jump to, Threads, Browse channels, Saved messages); hover one for its name.", &mut s.top_labels).changed();
    ui.add_space(8.0);
    let mut on = s.categories_on();
    if kit::switch_row(ui, "Use my server's sidebar categories", "Shows the categories you set in Mattermost, and writes changes you make here (fold, sort, move, create, rename, delete, order) back to your account on the server. Off: the app's own grouping, and nothing is read or written.", &mut on).changed() {
        (s.server_categories, o.changed) = (Some(on), true);
    }
    ui.add_space(8.0);
    na(ui, "Number of direct messages to show", "choose it in the sidebar: the … menu of the Direct messages title, under Show….");
}

/// Where the unsaved "other words" are kept while the window is open: the same id from the page and from the window that closes it.
fn words_id(me: Option<&crate::api::Me>) -> egui::Id {
    egui::Id::NULL.with(("mention_keys_buf", me.map_or("", |m| m.id.as_str())))
}

fn notifications_tab(ui: &mut egui::Ui, s: &mut Settings, a: &Account, o: &mut Outcome) {
    heading(ui, "In this app");
    o.changed |= choice(ui, "Desktop notifications for", &mut s.notify, &[(NotifyMode::All, "All messages"), (NotifyMode::Mentions, "As my account is set"), (NotifyMode::Nothing, "Nothing")]);
    o.changed |= kit::switch_row(ui, "Play a sound", "", &mut s.sound).changed();
    note(ui, "\"All\" never overrides a muted channel or a channel's own level; \"Nothing\" overrides everything. The Desktop alerts switch in the sidebar is a master switch on top.");
    ui.add_space(8.0);
    heading(ui, "My account (saved on the server)");
    if a.me.is_none() {
        note(ui, "Sign in to see and change these.");
    } else if a.saving {
        note(ui, "Saving…");
    }
    acct_choice(ui, a, "Desktop notifications (\"As my account is set\" above)", "desktop", "all", &[("all", "All messages"), ("mention", "Mentions, direct messages"), ("none", "Nothing")], o);
    acct_bool(ui, a, "My first name triggers a mention", "first_name", "false", o);
    acct_bool(ui, a, "@channel, @all and @here trigger a mention", "channel", "true", o);
    ui.add_space(kit::sp::S1);
    let id = words_id(a.me);
    let mut buf: String = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| crate::serverprefs::notify_get(a.me, "mention_keys", [], ""));
    let field = kit::Field::new("Other words that trigger mentions", &mut buf).help("Separate them with commas. Your @username always counts.").hint("for example: deploy, oncall");
    if field.max(crate::serverprefs::KEYS_CHARS).enabled(a.me.is_some() && !a.saving).show(ui).changed() {
        ui.data_mut(|d| d.insert_temp(id, buf.clone()));
    }
    let saved = crate::serverprefs::notify_get(a.me, "mention_keys", [], "");
    if buf == saved {
        ui.data_mut(|d| d.remove_temp::<String>(id)); // saved (or never edited): show the server's value again, also after a refused save
    }
    if kit::secondary(ui, "Save words", a.me.is_some() && !a.saving && buf != saved) {
        o.notify = Some(("mention_keys", buf)); // the text stays until the server has taken it
    }
    ui.add_space(8.0);
    acct_choice(ui, a, "Replies to threads trigger a notification", "comments", "never", &[("any", "Threads I started or joined"), ("root", "Threads I started"), ("never", "Never")], o);
    heading(ui, "On my other devices");
    note(ui, "These are kept on your server and used by your phone and by email. This app does not send either.");
    let off = |ui: &mut egui::Ui, off: bool, what: &str| {
        if off {
            note(ui, &format!("This server sends no {what}, so this cannot be changed."));
        }
    };
    ui.add_enabled_ui(!a.no_push, |ui| acct_choice(ui, a, "Mobile push notifications", "push", "mention", &[("all", "All messages"), ("mention", "Mentions, direct messages"), ("none", "Nothing")], o));
    off(ui, a.no_push, "push notifications");
    ui.add_enabled_ui(!a.no_email, |ui| acct_bool(ui, a, "Email notifications", "email", "true", o));
    off(ui, a.no_email, "email notifications");
    ui.add_space(8.0);
    na(ui, "Notification sound and duration", "the sound is the Play a sound switch above.");
    na(ui, "Automatic replies", "set them in the web app, where your server allows them.");
}

/// The hosts whose pictures load without a click. Saved with a button: a half-typed name is another site.
fn picture_hosts_box(ui: &mut egui::Ui, s: &mut Settings, o: &mut Outcome) {
    ui.add_space(4.0);
    ui.label(RichText::new("Always load pictures from these hosts").strong());
    note(ui, "Exact host names, separated by commas (img.example.com does not include example.com). Pictures from them load without a click, through your server if it has an image proxy; if not, those sites see your address.");
    let id = ui.make_persistent_id("picture_hosts_buf");
    let mut buf = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| s.picture_hosts.clone());
    let r = kit::boxed(ui, false, |ui| ui.add(egui::TextEdit::singleline(&mut buf).desired_width(320.0).margin(kit::BOX_MARGIN).char_limit(HOSTS_CHARS).hint_text("for example: img.example.com")));
    crate::a11y::name(&r, "Always load pictures from these hosts");
    if r.changed() {
        ui.data_mut(|d| d.insert_temp(id, buf.clone()));
    }
    let (hosts, bad) = picture_hosts(&buf);
    if !bad.is_empty() {
        note(ui, &format!("Not a host name, or more than {HOSTS_MAX}: {}", crate::clean_to(&bad.join(", "), 120)));
    }
    if kit::secondary(ui, "Save hosts", bad.is_empty() && buf != s.picture_hosts) {
        s.picture_hosts = hosts.join(", ");
        o.changed = true;
        ui.data_mut(|d| d.remove_temp::<String>(id)); // shows what was saved: the names as addresses hold them
    }
    ui.add_space(4.0);
}

fn advanced_tab(ui: &mut egui::Ui, s: &mut Settings, o: &mut Outcome) {
    o.changed |= choice(ui, "Send messages on (account)", &mut s.send_mode, &[(SendMode::Enter, "Enter"), (SendMode::CtrlEnter, "Ctrl+Enter (Cmd+Enter on a Mac)"), (SendMode::CtrlEnterInCode, "Enter, but Ctrl+Enter inside a code block")]);
    note(ui, "Shift+Enter is always a new line.");
    ui.add_space(8.0);
    o.changed |= switch_not(ui, "Load link pictures straight from their sites when my server has no image proxy", "Like the official web app. Those sites see your address. Off: each picture waits for a click, except from the hosts below. With an image proxy your server fetches them after a click (without one for the hosts below); if it cannot, you can load one directly.", &mut s.ask_before_direct_pictures);
    picture_hosts_box(ui, s, o);
    o.changed |= switch_not(ui, "Ask X for previews of its links", "X gives your server nothing to preview, so this computer asks X. X sees your address. Off, or with the setting above off: the link stays plain.", &mut s.no_social_previews);
    o.changed |= kit::switch_row(ui, "Show the admin console preview", "Adds Admin console… to your account menu if your server account may use it. It can change users, teams, channels and server settings.", &mut s.show_admin_preview).changed();
    o.changed |= switch_not(ui, "Keep drafts between runs", "Unsent text is saved in your settings file, as plain text that only your user account can read. Off: it is never written, and what was saved is deleted. It is also not kept when \"Stay signed in\" is off.", &mut s.forget_drafts);
    let keep = !s.forget_drafts;
    let mut searches = !s.forget_searches && keep;
    if ui.add_enabled_ui(keep, |ui| kit::switch_row(ui, "Keep recent searches between runs", "Your last 10 searches are saved in your settings file, as plain text like the drafts. Off, or with drafts not kept: they are forgotten when you quit.", &mut searches).changed()).inner {
        s.forget_searches = !searches;
        o.changed = true;
    }
    o.changed |= kit::switch_row(ui, "Keep recent messages on this computer for reading offline", "Messages of the channels you open, private channels and direct messages too, are then stored on this computer's disk, encrypted with a key in your system's keychain: whoever can open your user account here can still read them. Without pictures and files, and never burn-on-read messages. Off: they are deleted at once, for all servers. Signing out deletes them too. If your session is ended elsewhere, they are deleted when the app next reaches the server, or the first time it runs after 14 days without the server: as long as the app is not started, they stay. Needs \"Stay signed in\".", &mut s.offline_copy).changed();
    ui.add_space(8.0);
    o.changed |= switch_not(ui, "Sync drafts with the server (account)", "Unsent text follows you to your other devices, when the server allows it. Burn-on-read text is never sent. Off: drafts stay on this computer.", &mut s.local_drafts_only);
    ui.add_space(8.0);
    if crate::video::helper_path().is_some() {
        o.changed |= choice(ui, "Play videos and sound files up to", &mut s.play_limit, &[(PlayLimit::Mb16, "16 MB"), (PlayLimit::Mb64, "64 MB"), (PlayLimit::Mb256, "256 MB"), (PlayLimit::Gb1, "1 GB")]);
        note(ui, "A file above 16 MB is downloaded to a temporary file while the player is open. Pictures of videos in messages are only made up to 16 MB, whatever is chosen here.");
        ui.add_space(8.0);
    }
    na(ui, "Scroll position when viewing an unread channel", "a channel opens at its first unread message, else at the newest.");
    na(ui, "Unread count on the tab", "the window title and the app icon show the number of your mentions, or a dot for other unread messages.");
    heading(ui, "This app");
    o.changed |= switch_not(ui, "Check for updates", "About once a day, asks github.com for a small signed file that names the newest version. It sends no server address, name or token, and installs nothing. You can also check from About.", &mut s.no_update_check);
    let icon = if cfg!(target_os = "macos") { "Show an icon in the menu bar" } else { "Show an icon in the tray" };
    o.changed |= kit::switch_row(ui, icon, "Off by default. The icon shows unread messages and mentions, and its menu opens the app or its Settings, or quits.", &mut s.tray).changed();
    let hides = crate::tray::can_hide_windows();
    ui.indent("close_to_tray", |ui| {
        let desc = match (hides, s.tray) {
            (false, _) => "Not possible on Wayland: a hidden window cannot be brought back.",
            (true, false) => "Needs the icon.",
            (true, true) => "Off by default. On: the close button hides the window; quit from the icon's menu.",
        };
        ui.add_enabled_ui(s.tray && hides, |ui| o.changed |= kit::switch_row(ui, "Closing the window keeps the app running there", desc, &mut s.close_to_tray).changed());
    });
    o.changed |= kit::switch_row(ui, "Start at login", "Off by default. Starts matterless when you sign in to this computer.", &mut s.start_at_login).changed();
    ui.add_space(8.0);
    na(ui, "Flash the taskbar or bounce the Dock icon", "not built yet.");
    match crate::spell::unavailable() {
        Some(why) => na(ui, "Spell check", why),
        None => {
            o.changed |= switch_not(ui, "Check spelling in message boxes", "Uses this computer's spell checker; what you type is not sent anywhere. Right-click an underlined word (or Cmd+; with the cursor on it) for suggestions.", &mut s.no_spell_check);
            ui.add_space(8.0);
        }
    }
    na(ui, "Hardware acceleration", "the app always draws with the graphics card.");
}

/// Returns true when the Security window is asked for.
fn security_tab(ui: &mut egui::Ui) -> bool {
    ui.label("Change your password, email address or username, set up multi-factor authentication, see where you are signed in, and manage personal access tokens.");
    ui.add_space(8.0);
    let open = kit::primary(ui, "Open security settings…", true);
    ui.add_space(8.0);
    note(ui, "Passwords and new tokens are never saved by this app. With Stay signed in, your session key is kept in the system keychain, and the Sign out button removes it.");
    open
}

fn shortcuts_tab(ui: &mut egui::Ui) {
    for (keys, what) in crate::a11y::SHORTCUTS {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(*keys).strong());
            ui.label(*what);
        });
    }
    note(ui, "On Windows and Linux, use Ctrl where it says Cmd.");
}

/// A fixed-size window (Saved, Pinned): the dialog frame; `body` gets the area below the title, which is the same
/// for every page and text size, so switching pages never resizes the window.
/// Returns (closed, size of the content, for the test that it never changes).
pub fn shell_sized(host: &egui::Ui, id: &'static str, title: &str, size: crate::dialog::Size, body: impl FnOnce(&mut egui::Ui, egui::Vec2)) -> (bool, egui::Vec2) {
    let out = crate::dialog::Dialog::new(id, title).size(size).show(host, |ui, d| {
        // side by side: a menu column and a page
        d.body(ui, |ui, area| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 3.0); // the pages were laid out with egui's own spacing
            drop(ui.allocate_ui_with_layout(area, egui::Layout::left_to_right(egui::Align::Min), |ui| body(ui, area)))
        })
    });
    (out.close, out.rect.size())
}

/// The left menu column of a `shell_sized` body (`width` wide, as tall as the body).
pub fn side_pane(ui: &mut egui::Ui, area: egui::Vec2, width: f32, add: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(egui::vec2(width, area.y), egui::Layout::top_down_justified(egui::Align::Min), |ui| {
        ui.spacing_mut().interact_size.y = 28.0; // the least a target may be
        add(ui);
    });
}

/// The right-hand page of a `shell_sized` body: a separator, then one scrolling page (the scroll position is kept per `salt`).
pub fn page_pane(ui: &mut egui::Ui, area: egui::Vec2, side_width: f32, salt: impl std::hash::Hash + std::fmt::Debug, add: impl FnOnce(&mut egui::Ui)) {
    ui.separator();
    let page = egui::vec2(area.x - side_width - 16.0, area.y);
    ui.allocate_ui_with_layout(page, egui::Layout::top_down(egui::Align::Min), |ui| {
        egui::ScrollArea::vertical().id_salt(salt).auto_shrink([false, false]).max_height(page.y).show(ui, |ui| {
            ui.set_width(page.x - 14.0);
            add(ui);
            crate::a11y::reveal(ui);
        });
    });
}

/// One section on the rail: a round node, named for the pointer and for a screen reader.
fn node(ui: &mut egui::Ui, icon: Icon, name: &str, on: bool) -> egui::Response {
    let p = pal();
    let (rect, r) = ui.allocate_exact_size(egui::Vec2::splat(44.0), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, name));
    let fill = if on { p.accent } else if r.hovered() { p.raised } else { p.panel };
    let painter = ui.painter();
    painter.circle(rect.center(), 21.0, fill, egui::Stroke::new(1.0, if on { p.accent } else { p.border_strong }));
    if r.has_focus() {
        painter.circle_stroke(rect.center(), 24.0, egui::Stroke::new(2.0, p.accent));
    }
    crate::icons::paint(painter, rect.shrink(11.0), icon, if on { p.on_accent } else { p.text });
    r.on_hover_text(name)
}

fn rail(ui: &mut egui::Ui, tab: &mut Tab) {
    ui.add_space(kit::sp::S4);
    ui.spacing_mut().item_spacing.y = 14.0;
    // the line the nodes sit on
    let (x, top) = (ui.max_rect().center().x, ui.cursor().top());
    let line = egui::Rect::from_min_max(egui::pos2(x - 1.0, top + 22.0), egui::pos2(x + 1.0, top + 22.0 + 58.0 * (TABS.len() - 1) as f32));
    ui.painter().rect_filled(line, 0.0, pal().border_strong);
    let before = *tab;
    let rs: Vec<egui::Response> = TABS
        .iter()
        .map(|(t, name)| {
            let r = node(ui, t.icon(), name, *tab == *t);
            if r.clicked() {
                *tab = *t;
            }
            r
        })
        .collect();
    // Up and Down move between the sections while the rail has the keyboard focus
    if let Some(at) = rs.iter().position(|r| r.has_focus()) {
        // else egui moves the focus by the arrow itself, to whatever lies that way
        ui.memory_mut(|m| m.set_focus_lock_filter(rs[at].id, egui::EventFilter { vertical_arrows: true, ..Default::default() }));
        let step = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) as i32 - i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) as i32);
        let to = (at as i32 + step).clamp(0, TABS.len() as i32 - 1) as usize;
        if to != at {
            *tab = TABS[to].0;
            rs[to].request_focus();
            ui.ctx().request_repaint(); // the node asks for the arrows in its second frame
        }
    }
    if *tab != before {
        ui.ctx().request_repaint(); // the header, already drawn, names the section
    }
}

/// Two sample messages in the clock and spacing chosen on the Display page; theme and text size apply to the whole app anyway.
fn preview(ui: &mut egui::Ui, s: &Settings) {
    let p = pal();
    ui.label(kit::caption("Live preview"));
    ui.add_space(kit::sp::S2);
    let shown = egui::Frame::new().fill(p.ground).stroke(egui::Stroke::new(1.0, p.border)).corner_radius(12).inner_margin(12).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        let twelve = s.is_12h(&system_lang());
        let rows = [("Mira", 5, "Crane two is back in service.", false), ("Mira", 6, "Load test passed.", true), ("Oskar", 7, "Tide table for Friday is pinned.", false)];
        for (i, (who, minute, text, grouped)) in rows.into_iter().enumerate() {
            if i > 0 {
                ui.add_space(s.density.gap(grouped, 14.0));
            }
            let time = format_time(Time::constant(14, minute, 0, 0), twelve);
            if !grouped {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(who).strong().color(p.text));
                    ui.label(kit::caption(&time));
                });
            }
            ui.horizontal_top(|ui| {
                if grouped && s.always_timestamps {
                    ui.label(kit::caption(&time));
                }
                ui.add(egui::Label::new(RichText::new(text).color(p.body)).wrap());
            });
        }
    });
    #[cfg(test)]
    crate::icons::SEEN.with(|seen| seen.borrow_mut().push(("preview".into(), shown.response.rect)));
    let _ = shown;
}

/// The Settings window: a rail of sections, one scrolling page and, for Display, a live preview. It is tied to the gear.
pub fn show(host: &egui::Ui, s: &mut Settings, tab: &mut Tab, acct: &Account) -> Outcome {
    let mut o = Outcome::default();
    let section = TABS.iter().find(|t| t.0 == *tab).map_or("", |t| t.1);
    let out = crate::dialog::Dialog::new("settings", "Settings")
        .subtitle(section)
        .size(crate::dialog::Size::Large)
        .width(WINDOW.x - 2.0 * kit::sp::S4)
        .side(RAIL_W)
        .target(crate::tether::key("gear", ""))
        .show(host, |ui, d| {
            d.side(ui, |ui| rail(ui, tab));
            d.body(ui, |ui, area| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 3.0); // the pages were laid out with egui's own spacing
                let preview_w = if *tab == Tab::Display && area.x >= PAGE_MIN_W + PREVIEW_W { PREVIEW_W } else { 0.0 };
                let page = egui::vec2(area.x - preview_w, area.y);
                ui.allocate_ui_with_layout(area, egui::Layout::left_to_right(egui::Align::Min), |ui| {
                    ui.allocate_ui_with_layout(page, egui::Layout::top_down(egui::Align::Min), |ui| {
                        egui::ScrollArea::vertical().id_salt(("settings_page", *tab as u8)).auto_shrink([false, false]).max_height(page.y).show(ui, |ui| {
                            ui.set_width(page.x - 14.0);
                            if *tab == Tab::Display && preview_w == 0.0 {
                                preview(ui, s);
                                ui.add_space(kit::sp::S4);
                            }
                            match *tab {
                                Tab::Display => display_tab(ui, s, acct, &mut o),
                                Tab::Sidebar => sidebar_tab(ui, s, &mut o),
                                Tab::Notifications => notifications_tab(ui, s, acct, &mut o),
                                Tab::Advanced => advanced_tab(ui, s, &mut o),
                                Tab::Security => o.security = security_tab(ui),
                                Tab::Shortcuts => shortcuts_tab(ui),
                            }
                            crate::a11y::reveal(ui);
                        });
                    });
                    if preview_w > 0.0 {
                        ui.allocate_ui_with_layout(egui::vec2(preview_w - 8.0, area.y), egui::Layout::top_down(egui::Align::Min), |ui| preview(ui, s));
                    }
                });
            });
        });
    o.close |= out.close;
    o.size = out.rect.size();
    if o.close {
        let id = words_id(acct.me);
        host.data_mut(|d| d.remove_temp::<String>(id)); // unsaved words do not linger for the next opening
        host.data_mut(|d| d.remove_temp::<(String, String)>(crate::custom_theme::buf_id()));
    }
    o
}

#[cfg(test)]
mod tests {
    #[test]
    fn latex_is_on_unless_the_config_says_off() {
        // 0.5.0 knew no such switch; development builds after it wrote it in every file, `false` unless it was turned on.
        // A damaged value is no choice, so it is the default: on
        let v050 = r#"{"theme":"Light","sound":true}"#;
        for (file, on) in [("{}", true), (v050, true), (r#"{"show_latex":null}"#, true), (r#"{"show_latex":"false"}"#, true), (r#"{"show_latex":false}"#, false), (r#"{"show_latex":true}"#, true)] {
            let s: Settings = serde_json::from_str(file).unwrap();
            let again: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
            assert!(s.latex_on() == on && again == s, "{file}");
        }
    }

    #[test]
    fn an_old_config_without_the_formatting_bar_loads_with_it_off() {
        let s: Settings = serde_json::from_str(r#"{"fold_mask": 3}"#).unwrap();
        assert!(!s.format_bar);
        assert_eq!(s.fold_mask, 3);
        assert!(!serde_json::from_str::<Settings>("{}").unwrap().format_bar);
        assert!(!serde_json::from_str::<Settings>(r#"{"format_bar": "odd"}"#).unwrap().format_bar, "a wrong type falls back to off");
    }

    use super::*;

    /// Every switch of the Settings pages, pressed as a screen reader does: only the field it names changes (or, for the account's
    /// notification settings, only that key is sent), and it changes back.
    #[test]
    fn each_settings_switch_changes_its_own_field_only() {
        use egui::accesskit::{Action, ActionRequest, NodeId, Role, Toggled, TreeId};
        let me: crate::api::Me = serde_json::from_value(serde_json::json!({"id": "u", "username": "me"})).unwrap();
        let start = Settings { tray: true, server_categories: Some(true), show_latex: Some(true), ..Default::default() }; // (the row under the tray's is greyed out without; a choice never made is not "on")
        let frame = |ctx: &egui::Context, s: &mut Settings, tab: Tab, press: Option<NodeId>| {
            ctx.enable_accesskit();
            let events = press.map(|target_node| egui::Event::AccessKitActionRequest(ActionRequest { action: Action::Click, target_tree: TreeId::ROOT, target_node, data: None })).into_iter().collect();
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 900.0))), events, ..Default::default() };
            let (mut o, mut tab) = (Outcome::default(), tab);
            let mut out = ctx.run_ui(input, |ui| o = show(ui, s, &mut tab, &Account { me: Some(&me), saving: false, no_push: false, no_email: false }));
            out.textures_delta.clear();
            let nodes = out.platform_output.accesskit_update.unwrap().nodes;
            let switches: Vec<(NodeId, String, bool)> = nodes.iter().filter(|(_, n)| n.role() == Role::Switch && !n.is_disabled()).map(|(id, n)| (*id, n.label().unwrap_or_default().to_string(), n.toggled() == Some(Toggled::True))).collect();
            (o, switches)
        };
        let json = |s: &Settings| serde_json::to_value(s).unwrap().as_object().unwrap().clone();
        let mut found = vec![];
        for (tab, _) in TABS {
            let ctx = egui::Context::default();
            let mut s = start.clone();
            let switches = (0..3).map(|_| frame(&ctx, &mut s, tab, None).1).last().unwrap();
            for (id, label, on) in switches {
                let (o, _) = frame(&ctx, &mut s, tab, Some(id));
                let (old, new) = (json(&start), json(&s));
                let mut changed: Vec<String> = new.iter().filter(|(k, v)| old[*k] != **v).map(|(k, _)| k.clone()).collect();
                assert_eq!(o.changed, !changed.is_empty(), "{label}");
                changed.extend(o.notify.map(|(k, v)| {
                    assert!(v == (!on).to_string() || k == "timezone" && crate::dates::zone(&v).is_some(), "{label}: {v}");
                    format!("account {k}")
                }));
                assert_eq!(changed.len(), 1, "{label}: {changed:?}");
                if o.changed {
                    let (_, now) = frame(&ctx, &mut s, tab, None);
                    assert!(now.iter().any(|(i, _, now)| *i == id && *now != on), "{label} shows its new state");
                    frame(&ctx, &mut s, tab, Some(id));
                    assert_eq!(json(&s), old, "{label} turns back");
                }
                found.push((label, changed.remove(0)));
            }
        }
        let want = [
            ("Use my Mattermost theme", "account_theme"),
            ("Set the time zone automatically (account)", "account timezone"),
            ("Follow the system text size", "ignore_system_text"),
            ("Website link previews (account)", "hide_link_previews"),
            ("Show pictures that messages link to (account)", "hide_inline_images"),
            ("Show LaTeX formulas (experimental)", "show_latex"),
            ("Show join and leave messages (account)", "hide_join_leave"),
            ("Play animations", "still_images"),
            ("Reduce motion", "reduce_motion"),
            ("Show the time on every message", "always_timestamps"),
            ("Group unread channels separately (account)", "ungroup_unreads"),
            ("Show profile pictures and icons in the sidebar", "plain_sidebar"),
            ("Show text labels on the top buttons", "top_labels"),
            ("Use my server's sidebar categories", "server_categories"),
            ("Play a sound", "sound"),
            ("My first name triggers a mention", "account first_name"),
            ("@channel, @all and @here trigger a mention", "account channel"),
            ("Email notifications", "account email"),
            ("Load link pictures straight from their sites when my server has no image proxy", "ask_before_direct_pictures"),
            ("Ask X for previews of its links", "no_social_previews"),
            ("Show the admin console preview", "show_admin_preview"),
            ("Keep drafts between runs", "forget_drafts"),
            ("Keep recent searches between runs", "forget_searches"),
            ("Keep recent messages on this computer for reading offline", "offline_copy"),
            ("Sync drafts with the server (account)", "local_drafts_only"),
            ("Check for updates", "no_update_check"),
            (if cfg!(target_os = "macos") { "Show an icon in the menu bar" } else { "Show an icon in the tray" }, "tray"),
            ("Closing the window keeps the app running there", "close_to_tray"),
            ("Start at login", "start_at_login"),
            ("Check spelling in message boxes", "no_spell_check"),
        ];
        // two rows depend on the computer: a hidden window (not on Wayland) and a spell checker
        let here = |field: &str| (field != "close_to_tray" || crate::tray::can_hide_windows()) && (field != "no_spell_check" || crate::spell::unavailable().is_none());
        let mut want: Vec<_> = want.iter().filter(|w| here(w.1)).map(|(l, f)| (l.to_string(), f.to_string())).collect();
        found.sort();
        want.sort();
        assert_eq!(found, want);
    }

    #[test]
    fn a_switch_for_a_do_not_setting_turns_it_the_right_way() {
        let (ctx, mut off) = (egui::Context::default(), false);
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        let mut frame = |events| {
            let mut changed = false;
            ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| changed |= switch_not(ui, "Play animations", "", &mut off)).textures_delta.clear();
            (changed, off)
        };
        assert_eq!(frame(vec![key(egui::Key::Tab)]), (false, false));
        assert_eq!(frame(vec![key(egui::Key::Space)]), (true, true));
        assert_eq!(frame(vec![]), (false, true));
        assert_eq!(frame(vec![key(egui::Key::Space)]), (true, false));
    }

    #[test]
    fn the_wait_for_midnight_follows_the_clock_change() {
        // the day Paris puts its clocks back is 25 hours long
        let now = "2026-10-25T00:30[Europe/Paris]".parse().unwrap();
        assert_eq!(until_midnight(&now).as_secs(), 24 * 3600 + 1800 + 1);
    }

    #[test]
    fn day_labels_and_full_dates() {
        let d = |y, m, day| jiff::civil::date(y, m, day);
        let today = d(2026, 1, 1);
        assert_eq!(day_label(today, today), "Today");
        assert_eq!(day_label(d(2025, 12, 31), today), "Yesterday");
        assert_eq!(day_label(d(2025, 12, 30), today), "Tue, Dec 30, 2025");
        assert_eq!(day_label(d(2026, 12, 19), d(2026, 12, 21)), "Sat, Dec 19");
        let t = "2026-12-19T15:05[UTC]".parse().unwrap();
        assert_eq!(full_date(&t, true), "Saturday, December 19, 2026 3:05 PM");
        assert_eq!(full_date(&t, false), "Saturday, December 19, 2026 15:05");
    }

    #[test]
    fn the_window_is_the_same_size_in_every_section() {
        let ctx = egui::Context::default();
        let mut sizes = Vec::new();
        for screen in [egui::vec2(1400.0, 900.0), egui::vec2(500.0, 400.0)] {
            for (t, _) in TABS {
                let mut s = Settings::default();
                let mut tab = t;
                let mut got = egui::Vec2::ZERO;
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)), ..Default::default() };
                for _ in 0..2 {
                    let mut out = ctx.run_ui(input.clone(), |ui| {
                        got = show(ui, &mut s, &mut tab, &Account { me: None, saving: false, no_push: true, no_email: false }).size;
                    });
                    out.textures_delta.clear();
                }
                sizes.push((screen, got));
            }
        }
        for (screen, got) in &sizes {
            let want = window_size(*screen);
            assert!(got.x >= want.x && got.y >= want.y && got.x - want.x < 12.0 && got.y - want.y < 12.0, "size on {screen:?}: {got:?}"); // only item spacing on top
            assert_eq!(*got, sizes.iter().find(|(sc, _)| sc == screen).unwrap().1, "same in every section on {screen:?}");
        }
        assert_eq!(window_size(egui::vec2(1400.0, 900.0)), WINDOW);
        assert!(window_size(egui::vec2(100.0, 100.0)).x >= 420.0); // never collapses
    }

    /// Every section is a named button on the rail, and Up and Down walk along all of them.
    #[test]
    fn up_and_down_walk_the_named_sections_of_the_rail() {
        use egui::accesskit::{Action, ActionRequest, TreeId};
        let (ctx, mut s, mut tab) = (egui::Context::default(), Settings::default(), Tab::Display);
        ctx.enable_accesskit();
        let mut frame = |tab: &mut Tab, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 900.0))), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| drop(show(ui, &mut s, tab, &Account { me: None, saving: false, no_push: true, no_email: true })));
            out.textures_delta.clear();
            out.platform_output.accesskit_update.unwrap().nodes
        };
        frame(&mut tab, vec![]);
        let nodes = frame(&mut tab, vec![]);
        let ids: Vec<_> = TABS.iter().map(|(_, name)| nodes.iter().find(|(_, n)| n.role() == egui::accesskit::Role::Tab && n.label() == Some(*name)).expect("named").0).collect();
        frame(&mut tab, vec![egui::Event::AccessKitActionRequest(ActionRequest { action: Action::Focus, target_tree: TreeId::ROOT, target_node: ids[0], data: None })]);
        let key = |k| egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        for (step, k) in TABS.iter().skip(1).map(|t| (t.0, egui::Key::ArrowDown)).chain(TABS.iter().rev().skip(1).map(|t| (t.0, egui::Key::ArrowUp))) {
            frame(&mut tab, vec![]); // the node asks for the arrows once it has had the focus for a frame
            frame(&mut tab, vec![key(k)]);
            frame(&mut tab, vec![]);
            assert!(tab == step, "{k:?}");
        }
    }

    #[test]
    fn code_fence_decides_where_enter_sends() {
        assert!(!in_code_fence("hello"));
        assert!(in_code_fence("look\n```rust\nfn a() {}"));
        assert!(!in_code_fence("```\nx\n```\ndone"));
        assert!(!in_code_fence("a ``` b")); // not at the start of a line
        assert!(!in_code_fence("```x``` and more")); // one line
        assert!(in_code_fence("~~~\ncode")); // tilde fences
        assert!(in_code_fence("````\n```\ncode")); // a shorter fence inside does not close it
        assert!(!in_code_fence("    ```\ncode")); // indented code, not a fence
        assert!(!in_code_fence("~~~\ncode\n~~~~")); // closed by at least as many
    }

    #[test]
    fn follow_system_hands_the_choice_to_egui() {
        assert_eq!(Theme::System.preference(), egui::ThemePreference::System); // never forced, so an OS change is seen
        assert_eq!(Theme::Dark.preference(), egui::ThemePreference::Dark);
        assert_eq!(Theme::Light.preference(), egui::ThemePreference::Light);
        assert_eq!(Theme::Indigo.preference(), egui::ThemePreference::Dark);
        assert_eq!(Theme::Denim.preference(), egui::ThemePreference::Light);
        assert_eq!(Theme::Onyx.preference(), egui::ThemePreference::Dark);
    }

    #[test]
    fn a_presets_sidebar_colours_end_with_the_sidebar() {
        set_scheme(Theme::Denim.scheme(true));
        egui::__run_test_ui(|ui| {
            let before = ui.visuals().clone();
            sidebar_colors(ui, |ui| {
                assert_eq!(pal(), DENIM_SIDE);
                assert_eq!(ui.visuals().panel_fill, DENIM_SIDE.panel);
            });
            assert_eq!(pal(), MM_LIGHT);
            assert!(*ui.visuals() == before);
        });
        set_light(false);
    }

    #[test]
    fn clock_formats() {
        let t = |h, m| jiff::civil::time(h, m, 0, 0);
        assert_eq!(format_time(t(15, 5), true), "3:05 PM");
        assert_eq!(format_time(t(0, 7), true), "12:07 AM");
        assert_eq!(format_time(t(12, 0), true), "12:00 PM");
        assert_eq!(format_time(t(15, 5), false), "15:05");
        assert_eq!(format_time(t(0, 7), false), "00:07");
    }

    #[test]
    fn list_dates_follow_the_clock() {
        let t = "2026-12-19T15:05[UTC]".parse().unwrap();
        assert_eq!(format_date_time(&t, false, true), "Dec 19, 2026 15:05");
        assert_eq!(format_date_time(&t, true, false), "Dec 19 3:05 PM");
    }

    #[test]
    fn clock_follows_locale() {
        assert!(locale_prefers_12h("en_US.UTF-8"));
        assert!(locale_prefers_12h("")); // unknown: the old behavior
        assert!(locale_prefers_12h("en_US@posix") && locale_prefers_12h("es_MX.UTF-8") && locale_prefers_12h("ko_KR") && locale_prefers_12h("C"));
        assert!(!locale_prefers_12h("arn_CL") && !locale_prefers_12h("hil_PH") && !locale_prefers_12h("kok_IN") && !locale_prefers_12h("es_ES") && !locale_prefers_12h("enm_GB"));
        for twelve in ["en_SG", "en_HK", "en_PK", "es_CO", "el_GR", "bn_BD", "bn_IN", "ta_IN", "ur_PK", "ar_EG", "ar_SA", "ar_DZ", "ar_TN", "ar"] {
            assert!(locale_prefers_12h(twelve), "{twelve}");
        }
        for not in ["en_IE", "en_ZA", "ta_LK", "ar_MA.UTF-8", "ar_IL", "ar_KM"] {
            assert!(!locale_prefers_12h(not), "{not}");
        }
        assert!(!locale_prefers_12h("de_DE.UTF-8"));
        assert!(!locale_prefers_12h("en_GB.UTF-8"));
        let s = |clock| Settings { clock, ..Default::default() };
        assert!(s(Clock::H12).is_12h("de_DE"));
        assert!(!s(Clock::H24).is_12h("en_US"));
        assert!(!s(Clock::System).is_12h("fr_FR.UTF-8"));
    }

    #[test]
    fn locale_variable_precedence() {
        let env = |pairs: &'static [(&'static str, &'static str)]| move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
        assert_eq!(lang_from(env(&[("LANG", "de_DE"), ("LC_TIME", "en_US"), ("LC_ALL", "fr_FR")])), "fr_FR");
        assert_eq!(lang_from(env(&[("LANG", "de_DE"), ("LC_TIME", "en_US")])), "en_US");
        assert_eq!(lang_from(env(&[("LANG", "de_DE"), ("LC_ALL", "")])), "de_DE"); // empty counts as unset
        assert_eq!(lang_from(env(&[])), "");
    }

    #[test]
    fn unknown_values_from_a_newer_version_do_not_break_the_file() {
        let s: Settings = serde_json::from_str(r#"{"theme":"Sepia","clock":7,"sound":true,"notify":"All"}"#).unwrap();
        assert!(s.theme == Theme::Dark && s.clock == Clock::System && s.sound && s.notify == NotifyMode::All);
    }

    #[test]
    fn pictures_load_without_a_click_only_from_exactly_the_listed_hosts() {
        assert!(!picture_host("https://img.example.com/a.png"), "none by default");
        let (hosts, bad) = picture_hosts("IMG.Example.com, img.example.com; b\u{fc}cher.example https://x.example/ a.example:8443 *.example.org 10.0.0.1");
        assert_eq!(hosts, ["img.example.com", "xn--bcher-kva.example"]);
        assert_eq!(bad, ["https://x.example/", "a.example:8443", "*.example.org", "10.0.0.1"]);
        assert_eq!(picture_hosts(&(0..99).map(|n| format!("h{n}.example ")).collect::<String>()).0.len(), HOSTS_MAX);
        set_view(&Settings { picture_hosts: hosts.join(", "), ..Default::default() });
        for ok in ["https://img.example.com/a.png", "http://IMG.example.com/", "https://img.example.com:443/a", "https://b\u{fc}cher.example/a"] {
            assert!(picture_host(ok), "{ok}");
        }
        for no in ["https://example.com/a", "https://a.img.example.com/", "https://img.example.com.evil.example/", "https://img.example.com@evil.example/", "https://img.example.com:8443/", "https://img.example.com./", "https://\u{456}mg.example.com/", "ftp://img.example.com/a", ""] {
            assert!(!picture_host(no), "{no}");
        }
        set_view(&Settings::default());
        assert!(!picture_host("https://img.example.com/a.png"));
    }

    #[test]
    fn new_accessibility_settings_default_and_tolerate_junk() {
        let s: Settings = serde_json::from_str(r#"{"text_size":"Huge"}"#).unwrap();
        assert!(s.text_size == TextSize::Default && !s.still_images);
        let s: Settings = serde_json::from_str(r#"{"text_size":"Large","still_images":true}"#).unwrap();
        assert!(s.text_size.zoom() > 1.0 && s.still_images);
        assert!(!Settings::default().top_labels); // icons only unless asked
        assert!(!Settings::default().plain_sidebar); // pictures and icons in the sidebar are on by default
        assert!(!Settings::default().show_admin_preview); // the unfinished console stays hidden unless asked for
        assert!(!Settings::default().ask_before_direct_pictures); // link pictures load by themselves unless the user turns it off
        // one bad value falls back to its own default and leaves the other settings alone
        let s: Settings = serde_json::from_str(r#"{"theme":"Light","sound":true,"ask_before_direct_pictures":"banana"}"#).unwrap();
        assert!(!s.ask_before_direct_pictures && s.sound && s.theme == Theme::Light);
    }

    #[test]
    fn old_and_partial_config_still_loads() {
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(s, Settings::default());
        let s: Settings = serde_json::from_str(r#"{"theme":"Light","sound":true}"#).unwrap();
        assert!(s.theme == Theme::Light && s.sound && s.notify == NotifyMode::Mentions);
        // the server's sidebar categories: on, unless the file says otherwise
        for (file, on) in [("{}", true), (r#"{"server_categories":null}"#, true), (r#"{"server_categories":false}"#, false), (r#"{"server_categories":true}"#, true)] {
            let s: Settings = serde_json::from_str(file).unwrap();
            let again: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
            assert!(s.categories_on() == on && again == s, "{file}");
        }
    }

    #[test]
    fn default_palette_is_the_original_dark() {
        let c = |r, g, b| Color32::from_rgb(r, g, b);
        // every value the app drew with before the palette existed
        for (got, want) in [
            (DARK.ground, c(0x14, 0x16, 0x1a)), (DARK.panel, c(0x1b, 0x1e, 0x24)), (DARK.rail, c(0x0f, 0x11, 0x15)), (DARK.raised, c(0x2a, 0x2f, 0x39)),
            (DARK.border, c(0x2d, 0x32, 0x3c)), (DARK.border_strong, c(0x3a, 0x40, 0x4c)), (DARK.text, c(0xe6, 0xe8, 0xec)), (DARK.body, c(0xd5, 0xd9, 0xe0)),
            (DARK.muted, c(0x9a, 0xa1, 0xad)), (DARK.faint, c(0x93, 0x9a, 0xa7)), (DARK.accent, c(0x3f, 0xd0, 0xb4)), (DARK.on_accent, c(0x06, 0x24, 0x1e)),
            (DARK.danger, c(0xe5, 0x73, 0x73)), (DARK.error, c(0xff, 0x8f, 0x8f)), (DARK.error_soft, c(0xe0, 0x6c, 0x6c)),
            (DARK.warn_bg, c(0x3a, 0x2f, 0x12)), (DARK.warn_border, c(0x5c, 0x4a, 0x1c)), (DARK.warn_text, c(0xff, 0xd5, 0x8a)),
            (DARK.strong, Color32::WHITE), (DARK.online, c(0x4c, 0xc3, 0x6b)), (DARK.away, c(0xe0, 0xa8, 0x3a)), (DARK.busy, c(0xe0, 0x5a, 0x5a)),
        ] {
            assert_eq!(got, want);
        }
        for (got, want) in [
            (LIGHT.ground, c(0xf6, 0xf7, 0xf9)), (LIGHT.panel, Color32::WHITE), (LIGHT.rail, c(0xe6, 0xe9, 0xee)), (LIGHT.raised, c(0xe3, 0xe6, 0xec)),
            (LIGHT.border, c(0xd5, 0xd9, 0xe0)), (LIGHT.border_strong, c(0xc2, 0xc7, 0xd0)), (LIGHT.text, c(0x1b, 0x1e, 0x24)), (LIGHT.body, c(0x2b, 0x30, 0x38)),
            (LIGHT.muted, c(0x55, 0x5d, 0x6a)), (LIGHT.faint, c(0x5b, 0x62, 0x6f)), (LIGHT.accent, c(0x08, 0x72, 0x60)), (LIGHT.on_accent, Color32::WHITE),
            (LIGHT.danger, c(0xc6, 0x28, 0x28)), (LIGHT.error, c(0xb3, 0x26, 0x1e)), (LIGHT.error_soft, c(0xb3, 0x26, 0x1e)),
            (LIGHT.warn_bg, c(0xff, 0xf4, 0xd6)), (LIGHT.warn_border, c(0xe8, 0xcf, 0x8a)), (LIGHT.warn_text, c(0x6b, 0x4e, 0x00)),
            (LIGHT.strong, Color32::BLACK), (LIGHT.online, c(0x1e, 0x8e, 0x3e)), (LIGHT.away, c(0x9a, 0x62, 0x00)), (LIGHT.busy, c(0xc6, 0x28, 0x28)),
            (DARK.badge_bg, c(0xc0, 0x39, 0x2b)), (DARK.on_badge, Color32::WHITE), (LIGHT.badge_bg, c(0xc0, 0x39, 0x2b)), (LIGHT.on_badge, Color32::WHITE),
        ] {
            assert_eq!(got, want);
        }
        for (theme, light, p) in [(Theme::Dark, false, DARK), (Theme::Light, true, LIGHT), (Theme::System, false, DARK), (Theme::System, true, LIGHT)] {
            let s = Settings { theme, ..Default::default() }.scheme(light);
            assert!(s.main == p && s.side == p && s.link.is_none() && s.side_light == light, "{theme:?}");
        }
        assert_eq!(visuals(false).panel_fill, DARK.ground);
        assert_eq!(visuals(true).panel_fill, LIGHT.ground);
    }
}
