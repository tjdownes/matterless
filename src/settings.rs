// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! User preferences (theme, clock, density, notifications), the two color palettes, and the Settings window.
//! Preferences live in the config file next to the server name; nothing here is secret.
use chrono::{Datelike, Timelike};
use eframe::egui::{self, Color32, Margin, RichText, Stroke};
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
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Clock {
    /// Follow the system locale.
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

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum NotifyMode {
    /// Every message in a channel you are in.
    All,
    /// Direct messages and mentions (the original behavior).
    #[default]
    Mentions,
    Nothing,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(default)] // a config file from an older version, or with a field missing, still loads
pub struct Settings {
    #[serde(deserialize_with = "lenient")]
    pub theme: Theme,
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
    /// Experimental, off by default: use the server's sidebar categories (reads them and writes changes back to the server).
    #[serde(deserialize_with = "lenient")]
    pub server_categories: bool,
    /// Do not keep unsent drafts on the disk (off by default: drafts are kept between runs, see `store::Drafts`).
    #[serde(deserialize_with = "lenient")]
    pub forget_drafts: bool,
    #[serde(deserialize_with = "lenient")]
    pub text_size: TextSize,
    /// Show animated emoji and GIFs as their first frame only (off by default: they play).
    #[serde(deserialize_with = "lenient")]
    pub still_images: bool,
    /// Off by default (so link pictures load by themselves): when the server has no image proxy, ask before loading a link picture straight from its site.
    #[serde(deserialize_with = "lenient")]
    pub ask_before_direct_pictures: bool,
}

impl Theme {
    /// What egui is told. For "follow system" egui itself watches the OS, so a change is seen while the app runs.
    pub fn preference(self) -> egui::ThemePreference {
        match self {
            Theme::Dark => egui::ThemePreference::Dark,
            Theme::Light => egui::ThemePreference::Light,
            Theme::System => egui::ThemePreference::System,
        }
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
            Clock::System => locale_prefers_12h(lang),
        }
    }
}

/// shortcut: a short list of locales that use a 12-hour clock, read from the environment; upgrade to the OS setting if it matters.
/// An unknown or empty locale (a GUI app often has none) gives 12 hours, which is what the app showed before this setting existed.
pub fn locale_prefers_12h(lang: &str) -> bool {
    let l = lang.split(['.', '@']).next().unwrap_or("").replace('-', "_");
    let (language, region) = match l.split_once('_') {
        Some((a, b)) => (a, Some(b)),
        None => (l.as_str(), None),
    };
    matches!(
        (language, region),
        ("" | "C" | "POSIX", None) | ("en", None | Some("US" | "CA" | "AU" | "NZ" | "IN" | "PH")) | ("es", Some("MX" | "US")) | ("ar" | "hi" | "ko", _)
    )
}

/// The locale as the standard variables give it: `LC_ALL`, then `LC_TIME`, then `LANG`, the first one that is set and not empty.
pub fn lang_from(get: impl Fn(&str) -> Option<String>) -> String {
    ["LC_ALL", "LC_TIME", "LANG"].iter().find_map(|k| get(k).filter(|v| !v.is_empty())).unwrap_or_default()
}

pub fn system_lang() -> String {
    lang_from(|k| std::env::var(k).ok())
}

pub fn format_time(t: &impl Timelike, twelve: bool) -> String {
    if twelve {
        let (pm, h) = t.hour12();
        format!("{h}:{:02} {}", t.minute(), if pm { "PM" } else { "AM" })
    } else {
        format!("{:02}:{:02}", t.hour(), t.minute())
    }
}

/// "Dec 19, 2026 3:05 PM" (with the year) or "Dec 19 3:05 PM", for lists.
pub fn format_date_time<T: Datelike + Timelike>(t: &T, twelve: bool, year: bool) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let month = MONTHS[t.month0() as usize % 12];
    let date = if year { format!("{month} {}, {}", t.day(), t.year()) } else { format!("{month} {}", t.day()) };
    format!("{date} {}", format_time(t, twelve))
}

/// Every color the UI draws with.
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
    /// Quieter error text (a failed load), and the notification dialog's.
    pub error_soft: Color32,
    pub error_dialog: Color32,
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
    error_dialog: rgb(0xe0, 0x6c, 0x5f),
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
    error_dialog: rgb(0xb3, 0x26, 0x1e),
    strong: rgb(0x00, 0x00, 0x00),
    online: rgb(0x1e, 0x8e, 0x3e),
    away: rgb(0x9a, 0x62, 0x00),
    busy: rgb(0xc6, 0x28, 0x28),
    warn_bg: rgb(0xff, 0xf4, 0xd6),
    warn_border: rgb(0xe8, 0xcf, 0x8a),
    warn_text: rgb(0x6b, 0x4e, 0x00),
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

// The UI runs on one thread; the switch keeps `pal()` callable from any drawing helper.
// (per thread, so tests that draw in different themes do not disturb each other)
thread_local! {
    static LIGHT_ON: Cell<bool> = const { Cell::new(false) };
}

pub fn set_light(light: bool) {
    LIGHT_ON.set(light);
}

pub fn pal() -> &'static Palette {
    if LIGHT_ON.get() { &LIGHT } else { &DARK }
}

/// egui's own widgets (buttons, text boxes) in the palette's colors.
pub fn visuals(light: bool) -> egui::Visuals {
    let p = if light { &LIGHT } else { &DARK };
    let mut v = if light { egui::Visuals::light() } else { egui::Visuals::dark() };
    v.panel_fill = p.ground;
    v.window_fill = p.panel;
    v.extreme_bg_color = if light { p.ground } else { p.panel };
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = p.accent.gamma_multiply(0.35);
    v.widgets.noninteractive.fg_stroke.color = p.text;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    // egui grows a hovered or pressed button by a pixel all round: on the small reaction chips that reads as the layout shifting
    v.widgets.hovered.expansion = 0.0;
    v.widgets.active.expansion = 0.0;
    v
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Display,
    Notifications,
    Shortcuts,
}

fn choice<T: PartialEq + Copy>(ui: &mut egui::Ui, title: &str, value: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
    ui.label(RichText::new(title).strong());
    ui.horizontal_wrapped(|ui| {
        for (v, label) in options {
            changed |= ui.selectable_value(value, *v, *label).changed();
        }
    });
    ui.add_space(8.0);
    changed
}

/// The Settings window. Returns (changed, close).
pub fn show(host: &egui::Ui, s: &mut Settings, tab: &mut Tab) -> (bool, bool) {
    let p = pal();
    let (mut changed, mut close) = (false, false);
    let resp = egui::Modal::new(host.make_persistent_id("settings"))
        .frame(egui::Frame::new().fill(p.panel).stroke(Stroke::new(1.0, p.border)).corner_radius(12).inner_margin(Margin::same(16)))
        .show(host.ctx(), |ui| {
            ui.set_width(380.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Settings").strong().size(16.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| close = ui.button("Close").clicked());
            });
            ui.horizontal(|ui| {
                ui.selectable_value(tab, Tab::Display, "Display");
                ui.selectable_value(tab, Tab::Notifications, "Notifications");
                ui.selectable_value(tab, Tab::Shortcuts, "Keyboard shortcuts");
            });
            ui.separator();
            match *tab {
                Tab::Display => {
                    changed |= choice(ui, "Theme", &mut s.theme, &[(Theme::Dark, "Dark"), (Theme::Light, "Light"), (Theme::System, "Follow system")]);
                    changed |= choice(ui, "Clock", &mut s.clock, &[(Clock::System, "Follow system"), (Clock::H12, "12-hour"), (Clock::H24, "24-hour")]);
                    changed |= choice(ui, "Message density", &mut s.density, &[(Density::Standard, "Standard"), (Density::Compact, "Compact")]);
                    changed |= choice(ui, "Text size", &mut s.text_size, &[(TextSize::Small, "Small"), (TextSize::Default, "Default"), (TextSize::Large, "Large"), (TextSize::ExtraLarge, "Extra large")]);
                    let mut play = !s.still_images;
                    if ui.checkbox(&mut play, "Play animations").on_hover_text("Off: animated emoji and GIFs show their first frame only.").changed() {
                        s.still_images = !play;
                        changed = true;
                    }
                    let mut direct = !s.ask_before_direct_pictures;
                    if ui.checkbox(&mut direct, "Load link pictures straight from their sites when my server has no image proxy").on_hover_text("Like the official web app. Those sites see your address. Off: each picture waits for a click. With an image proxy your server always fetches them, after a click.").changed() {
                        s.ask_before_direct_pictures = !direct;
                        changed = true;
                    }
                    changed |= ui.checkbox(&mut s.always_timestamps, "Show the time on every message").changed();
                    changed |= ui.checkbox(&mut s.server_categories, "Use my server's sidebar categories (experimental)").changed();
                    ui.label(RichText::new("Shows the categories you set in Mattermost, and writes changes you make here (fold, sort, move, create, rename, delete, order) back to your account on the server. Not yet tested against every server. Off: the app's own grouping, and nothing is read or written.").size(12.0).color(p.faint));
                    let mut keep = !s.forget_drafts;
                    if ui.checkbox(&mut keep, "Keep drafts between runs").on_hover_text("Unsent text is saved in your settings file. Off: it is never written, and what was saved is deleted. It is also not kept when \"Stay signed in\" is off.").changed() {
                        s.forget_drafts = !keep;
                        changed = true;
                    }
                }
                Tab::Shortcuts => {
                    egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                        for (keys, what) in crate::a11y::SHORTCUTS {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(*keys).strong());
                                ui.label(*what);
                            });
                        }
                    });
                    ui.label(RichText::new("On Windows and Linux, use Ctrl where it says Cmd.").size(12.0).color(p.faint));
                }
                Tab::Notifications => {
                    changed |= choice(ui, "Desktop notifications for", &mut s.notify, &[(NotifyMode::All, "All messages"), (NotifyMode::Mentions, "As my account is set"), (NotifyMode::Nothing, "Nothing")]);
                    changed |= ui.checkbox(&mut s.sound, "Play a sound").changed();
                    ui.label(RichText::new("\"All\" never overrides a muted channel or a channel's own level; \"Nothing\" overrides everything. The Alerts switch in the sidebar is a master switch on top.").size(12.0).color(p.faint));
                }
            }
        });
    (changed, close || resp.should_close())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveTime;

    #[test]
    fn follow_system_hands_the_choice_to_egui() {
        assert_eq!(Theme::System.preference(), egui::ThemePreference::System); // never forced, so an OS change is seen
        assert_eq!(Theme::Dark.preference(), egui::ThemePreference::Dark);
        assert_eq!(Theme::Light.preference(), egui::ThemePreference::Light);
    }

    #[test]
    fn clock_formats() {
        let t = |h, m| NaiveTime::from_hms_opt(h, m, 0).unwrap();
        assert_eq!(format_time(&t(15, 5), true), "3:05 PM");
        assert_eq!(format_time(&t(0, 7), true), "12:07 AM");
        assert_eq!(format_time(&t(12, 0), true), "12:00 PM");
        assert_eq!(format_time(&t(15, 5), false), "15:05");
        assert_eq!(format_time(&t(0, 7), false), "00:07");
    }

    #[test]
    fn list_dates_follow_the_clock() {
        let t = chrono::NaiveDate::from_ymd_opt(2026, 12, 19).unwrap().and_hms_opt(15, 5, 0).unwrap();
        assert_eq!(format_date_time(&t, false, true), "Dec 19, 2026 15:05");
        assert_eq!(format_date_time(&t, true, false), "Dec 19 3:05 PM");
    }

    #[test]
    fn clock_follows_locale() {
        assert!(locale_prefers_12h("en_US.UTF-8"));
        assert!(locale_prefers_12h("")); // unknown: the old behavior
        assert!(locale_prefers_12h("en_US@posix") && locale_prefers_12h("es_MX.UTF-8") && locale_prefers_12h("ko_KR") && locale_prefers_12h("C"));
        assert!(!locale_prefers_12h("arn_CL") && !locale_prefers_12h("hil_PH") && !locale_prefers_12h("kok_IN") && !locale_prefers_12h("es_ES") && !locale_prefers_12h("enm_GB"));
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
    fn new_accessibility_settings_default_and_tolerate_junk() {
        let s: Settings = serde_json::from_str(r#"{"text_size":"Huge"}"#).unwrap();
        assert!(s.text_size == TextSize::Default && !s.still_images);
        let s: Settings = serde_json::from_str(r#"{"text_size":"Large","still_images":true}"#).unwrap();
        assert!(s.text_size.zoom() > 1.0 && s.still_images);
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
    }

    #[test]
    fn default_palette_is_the_original_dark() {
        let c = |r, g, b| Color32::from_rgb(r, g, b);
        // every value the app drew with before the palette existed
        for (got, want) in [
            (DARK.ground, c(0x14, 0x16, 0x1a)), (DARK.panel, c(0x1b, 0x1e, 0x24)), (DARK.rail, c(0x0f, 0x11, 0x15)), (DARK.raised, c(0x2a, 0x2f, 0x39)),
            (DARK.border, c(0x2d, 0x32, 0x3c)), (DARK.border_strong, c(0x3a, 0x40, 0x4c)), (DARK.text, c(0xe6, 0xe8, 0xec)), (DARK.body, c(0xd5, 0xd9, 0xe0)),
            (DARK.muted, c(0x9a, 0xa1, 0xad)), (DARK.faint, c(0x93, 0x9a, 0xa7)), (DARK.accent, c(0x3f, 0xd0, 0xb4)), (DARK.on_accent, c(0x06, 0x24, 0x1e)),
            (DARK.danger, c(0xe5, 0x73, 0x73)), (DARK.error, c(0xff, 0x8f, 0x8f)), (DARK.error_soft, c(0xe0, 0x6c, 0x6c)), (DARK.error_dialog, c(0xe0, 0x6c, 0x5f)),
            (DARK.warn_bg, c(0x3a, 0x2f, 0x12)), (DARK.warn_border, c(0x5c, 0x4a, 0x1c)), (DARK.warn_text, c(0xff, 0xd5, 0x8a)),
            (DARK.strong, Color32::WHITE), (DARK.online, c(0x4c, 0xc3, 0x6b)), (DARK.away, c(0xe0, 0xa8, 0x3a)), (DARK.busy, c(0xe0, 0x5a, 0x5a)),
        ] {
            assert_eq!(got, want);
        }
        assert_eq!(DARK.ground, Color32::from_rgb(0x14, 0x16, 0x1a));
        assert_eq!(visuals(false).panel_fill, DARK.ground);
        assert_eq!(visuals(true).panel_fill, LIGHT.ground);
    }
}
