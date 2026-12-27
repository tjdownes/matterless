// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Custom colours: a theme pasted in the format Mattermost's web app copies out (a JSON object of colours), checked and turned into the
//! app's palettes. The text is hostile input (people share themes in messages): only colours are taken from it. The theme set in my account
//! (`of_account`) goes the same way.
use crate::a11y::contrast;
use crate::kit;
use crate::settings::{Extra, Look, Palette, Scheme, Settings, Theme, DARK, LIGHT, pal};
use eframe::egui::{self, Color32, RichText};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The web app's themes are under 1 KB.
const MAX_LEN: usize = 8_000;
/// WCAG AA for body text.
const AA: f32 = 4.5;

/// The colours of a pasted theme that this app draws with. Kept in the settings file under Mattermost's own names.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(try_from = "Value", into = "serde_json::Map<String, Value>")]
pub struct Custom {
    side: Color32,
    side_text: Color32,
    side_hover: Color32,
    rail: Color32,
    online: Color32,
    away: Color32,
    busy: Color32,
    badge: Color32,
    on_badge: Color32,
    bg: Color32,
    text: Color32,
    link: Color32,
    button: Color32,
    on_button: Color32,
    error: Color32,
    mention: Color32,
    /// Of `EXTRA`: a theme without them is complete.
    extra: [Option<Color32>; 3],
}

/// Not mapped: `codeTheme` (the app has its own colours for code), `sidebarHeader*` (its sidebar has no header of another colour) and
/// `sidebarTextActiveBorder` (a bar at a channel means unread here).
const EXTRA: [&str; 3] = ["newMessageSeparator", "mentionHighlightLink", "sidebarUnreadText"];

/// What a missing or unusable colour falls back to, as in the web app: the Denim preset.
const DENIM: Custom = Custom {
    side: Color32::from_rgb(0x1e, 0x32, 0x5c),
    side_text: Color32::WHITE,
    side_hover: Color32::from_rgb(0x28, 0x42, 0x7b),
    rail: Color32::from_rgb(0x16, 0x25, 0x45),
    online: Color32::from_rgb(0x3d, 0xb8, 0x87),
    away: Color32::from_rgb(0xff, 0xbc, 0x1f),
    busy: Color32::from_rgb(0xd2, 0x4b, 0x4e),
    badge: Color32::WHITE,
    on_badge: Color32::from_rgb(0x1e, 0x32, 0x5c),
    bg: Color32::WHITE,
    text: Color32::from_rgb(0x3f, 0x43, 0x50),
    link: Color32::from_rgb(0x1c, 0x58, 0xd9),
    button: Color32::from_rgb(0x1c, 0x58, 0xd9),
    on_button: Color32::WHITE,
    error: Color32::from_rgb(0xd2, 0x4b, 0x4e),
    mention: Color32::from_rgb(0xff, 0xd4, 0x70),
    extra: [None; 3],
};

impl Custom {
    fn fields(&mut self) -> [(&'static str, &mut Color32); 16] {
        [
            ("sidebarBg", &mut self.side),
            ("sidebarText", &mut self.side_text),
            ("sidebarTextHoverBg", &mut self.side_hover),
            ("sidebarTeamBarBg", &mut self.rail),
            ("onlineIndicator", &mut self.online),
            ("awayIndicator", &mut self.away),
            ("dndIndicator", &mut self.busy),
            ("mentionBg", &mut self.badge),
            ("mentionColor", &mut self.on_badge),
            ("centerChannelBg", &mut self.bg),
            ("centerChannelColor", &mut self.text),
            ("linkColor", &mut self.link),
            ("buttonBg", &mut self.button),
            ("buttonColor", &mut self.on_button),
            ("errorTextColor", &mut self.error),
            ("mentionHighlightBg", &mut self.mention),
        ]
    }

    /// The colours of a theme, and the names of the ones that were missing or not a colour (Denim's are used for those).
    fn read(v: &Value) -> Result<(Self, Vec<&'static str>), &'static str> {
        let map = v.as_object().ok_or("This is not a Mattermost theme: it should start with { and end with }.")?;
        let get = |key: &str| map.get(key).and_then(Value::as_str).and_then(color);
        let mut c = DENIM;
        // a translucent colour is drawn over the background it belongs to
        let side = get("sidebarBg").map_or(DENIM.side, |c| c.0);
        let bg = get("centerChannelBg").map_or(DENIM.bg, |c| c.0);
        let (mut found, mut bad) = (false, vec![]);
        for (key, slot) in c.fields() {
            let under = if key.starts_with("sidebar") || key.ends_with("Indicator") || matches!(key, "mentionBg" | "mentionColor") { side } else { bg };
            let old = match key {
                "mentionBg" => get("mentionBj"), // older themes spell it so
                "sidebarTeamBarBg" => get("sidebarHeaderBg").map(|(c, a)| (c.lerp_to_gamma(Color32::BLACK, 0.2), a)), // or have no team bar
                _ => None,
            };
            match get(key).or(if map.contains_key(key) { None } else { old }) {
                Some((c, alpha)) => (*slot, found) = (under.lerp_to_gamma(c, alpha), true),
                None => bad.push(key),
            }
        }
        c.extra = EXTRA.map(|key| get(key).map(|(c, alpha)| if key.starts_with("sidebar") { side } else { bg }.lerp_to_gamma(c, alpha)));
        if found { Ok((c, bad)) } else { Err("There are no theme colours in this text.") }
    }

    fn parse(text: &str) -> Result<(Self, Vec<&'static str>), &'static str> {
        if text.len() > MAX_LEN {
            return Err("This text is too long to be a theme.");
        }
        Self::read(&serde_json::from_str(text).map_err(|_| "This is not a Mattermost theme: the text is not valid JSON.")?)
    }

    pub fn is_dark(&self) -> bool {
        is_dark(self.bg)
    }

    /// The backgrounds of messages (as pasted), dialogs, the rail and raised areas.
    fn grounds(&self) -> [Color32; 4] {
        let ink = if self.is_dark() { Color32::WHITE } else { Color32::BLACK };
        [0.0, 0.04, 0.06, 0.1].map(|t| self.bg.lerp_to_gamma(ink, t))
    }

    /// The palettes. Message text, sidebar text, links and the two backgrounds are drawn as pasted (`warnings` says when they are hard to
    /// read); the rest is moved towards black or white until it can be seen, so buttons, focus rings, errors and Reset always can.
    pub fn scheme(&self) -> Scheme {
        let base = if self.is_dark() { DARK } else { LIGHT };
        let tint = |t| self.bg.lerp_to_gamma(base.strong, t);
        let grounds = self.grounds();
        let all = grounds;
        let [ground, panel, rail, raised] = all;
        let quiet = |t| readable(ground.lerp_to_gamma(self.text, t), &all, AA);
        let accent = readable(self.button, &all, AA);
        let warn_text = readable(base.warn_text, &all, AA); // names where a disguised link goes: it must show, whatever was pasted
        let warn_bg = Some(readable(self.mention, &[self.link, warn_text], AA)) // (links to people sit on it)
            .filter(|bg| contrast(*bg, warn_text) >= 3.0)
            .unwrap_or_else(|| readable(self.mention, &[warn_text], AA)); // no colour suits both: the warning wins
        let error = readable(self.error, &all, AA);
        let dot = |c| readable(c, &all, 3.0);
        let main = Palette {
            ground,
            panel,
            rail,
            raised,
            border: tint(0.16),
            border_strong: tint(0.28),
            text: self.text,
            body: self.text,
            muted: quiet(0.8),
            faint: quiet(0.75),
            accent,
            on_accent: readable(self.on_button, &[accent], AA),
            danger: error,
            error,
            error_soft: error,
            online: dot(self.online),
            away: dot(self.away),
            busy: dot(self.busy),
            warn_bg,
            warn_border: warn_bg.lerp_to_gamma(self.text, 0.2),
            warn_text,
            ..base
        };

        let side_dark = is_dark(self.side);
        let base = if side_dark { DARK } else { LIGHT };
        let tint = |t| self.side.lerp_to_gamma(base.strong, t);
        // as pasted, or as near to it as leaves the sidebar's text as readable there as on the sidebar, and one kind of ink (light or dark) for all
        let least = contrast(self.side_text, self.side).min(AA);
        let near = |c: Color32| {
            let ok = |c: &Color32| is_dark(*c) == side_dark && contrast(self.side_text, *c) >= least;
            (0..20).map(|i| c.lerp_to_gamma(self.side, i as f32 / 20.0)).find(ok).unwrap_or(self.side)
        };
        let (rail, raised) = (near(self.rail), near(self.side_hover));
        let all = [self.side, rail, raised];
        let quiet = |t| readable(self.side.lerp_to_gamma(self.side_text, t), &all, AA);
        let accent = readable(self.badge, &all, 3.0);
        let on_accent = readable(self.on_badge, &[accent], AA);
        let error = readable(self.error, &all, AA);
        let dot = |c| readable(c, &all, 3.0);
        let side = Palette {
            ground: self.side,
            panel: self.side,
            rail,
            raised,
            border: tint(0.16),
            border_strong: tint(0.28),
            text: self.side_text,
            body: self.side_text,
            muted: quiet(0.8),
            faint: quiet(0.75),
            accent,
            on_accent,
            badge_bg: accent,
            on_badge: on_accent,
            danger: error,
            error,
            error_soft: error,
            online: dot(self.online),
            away: dot(self.away),
            busy: dot(self.busy),
            ..base
        };
        let [new_line, mention, unread] = self.extra;
        let extra = Extra {
            new_line: new_line.map(|c| readable(c, &grounds, AA)),
            mention: mention.map(|c| readable(c, &[warn_bg], AA)),
            unread: unread.map(|c| readable(c, &all, AA)),
        };
        Scheme { main, side, side_light: !side_dark, link: Some(self.link), extra }
    }

    /// The pairs drawn as pasted that are hard to read, with their contrast.
    fn warnings(&self) -> Vec<String> {
        let all = self.grounds();
        [("message text", self.text, &all[..]), ("links", self.link, &all[..2]), ("sidebar text", self.side_text, &[self.side])]
            .iter()
            .map(|(what, fg, on)| (what, worst(*fg, on)))
            .filter(|(_, r)| *r < AA)
            .map(|(what, r)| format!("{what} {:.1}:1", (r * 10.0).floor() / 10.0)) // never rounded up to the limit
            .collect()
    }
}

impl Theme {
    /// One of Mattermost's own themes by the name the web app keeps, the names of older versions included (its `themeTypeMap`).
    pub fn preset(name: &str) -> Option<Theme> {
        Some(match name.to_ascii_lowercase().as_str() {
            "denim" | "mattermost" => Theme::Denim,
            "sapphire" | "organization" => Theme::Sapphire,
            "quartz" => Theme::Quartz,
            "indigo" | "mattermost dark" => Theme::Indigo,
            "onyx" | "windows dark" => Theme::Onyx,
            _ => return None,
        })
    }
}

/// A `theme` preference of my account, as this app draws it: one of Mattermost's presets by its name (as the web app does, whatever colours
/// came with it), else its colours. The server keeps only `#rgb` and `#rrggbb`, so here anything else counts as missing. None: not a theme.
/// It comes unasked (any device, any moment) and Settings warns only about a pasted one, so its text, links and sidebar text are made readable.
pub fn of_account(text: &str) -> Option<Look> {
    if text.len() > MAX_LEN {
        return None;
    }
    #[cfg(test)]
    PARSED.set(PARSED.get() + 1);
    let mut map: serde_json::Map<String, Value> = serde_json::from_str(text).ok()?;
    if let Some(preset) = map.get("type").and_then(Value::as_str).and_then(Theme::preset) {
        return Some((preset, None));
    }
    map.retain(|_, v| v.as_str().is_some_and(|c| c.starts_with('#')));
    let (mut c, _) = Custom::read(&Value::Object(map)).ok()?;
    let all = c.grounds();
    (c.text, c.link, c.side_text) = (readable(c.text, &all, AA), readable(c.link, &all, AA), readable(c.side_text, &[c.side], AA));
    Some((Theme::Custom, Some(c)))
}

#[cfg(test)]
thread_local! {
    /// Texts `of_account` gave to the JSON parser: a refused one must not get there.
    pub static PARSED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl TryFrom<Value> for Custom {
    type Error = &'static str;
    fn try_from(v: Value) -> Result<Self, Self::Error> {
        Self::read(&v).map(|(c, _)| c)
    }
}

impl From<Custom> for serde_json::Map<String, Value> {
    fn from(mut c: Custom) -> Self {
        let extra = EXTRA.into_iter().zip(c.extra).filter_map(|(k, c)| Some((k, c?)));
        let own = c.fields().map(|(k, c)| (k, *c));
        own.into_iter().chain(extra).map(|(k, c)| (k.into(), format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b()).into())).collect()
    }
}

/// `#rgb`, `#rrggbb`, `rgb(r, g, b)` or `rgba(r, g, b, a)`, and nothing else: the colour without its alpha, and the alpha.
fn color(s: &str) -> Option<(Color32, f32)> {
    let s = s.trim().to_ascii_lowercase();
    if let Some(hex) = s.strip_prefix('#') {
        let ok = matches!(hex.len(), 3 | 6) && hex.bytes().all(|b| b.is_ascii_hexdigit()); // (`from_hex` alone would take "#+12")
        return Color32::from_hex(&s).ok().filter(|_| ok).map(|c| (c, 1.0));
    }
    let (args, n) = s.strip_prefix("rgba(").map(|a| (a, 4)).or_else(|| s.strip_prefix("rgb(").map(|a| (a, 3)))?;
    let args: Vec<&str> = args.strip_suffix(')')?.split(',').map(str::trim).collect();
    if args.len() != n {
        return None;
    }
    let ch = |i: usize| args[i].parse::<u8>().ok();
    let alpha = args.get(3).map_or(Some(1.0), |a| a.parse::<f32>().ok())?;
    (0.0..=1.0).contains(&alpha).then_some((Color32::from_rgb(ch(0)?, ch(1)?, ch(2)?), alpha))
}

/// `c`, moved towards black or white only as far as it takes to reach `min` contrast against all of `on` (or as near as can be had).
pub fn readable(c: Color32, on: &[Color32], min: f32) -> Color32 {
    let end = if worst(Color32::WHITE, on) > worst(Color32::BLACK, on) { Color32::WHITE } else { Color32::BLACK };
    (0..=20).map(|i| c.lerp_to_gamma(end, i as f32 / 20.0)).find(|c| worst(*c, on) >= min).unwrap_or(end)
}

fn worst(c: Color32, on: &[Color32]) -> f32 {
    on.iter().map(|b| contrast(c, *b)).fold(f32::MAX, f32::min)
}

/// Does white show better on it than black?
fn is_dark(c: Color32) -> bool {
    contrast(c, Color32::WHITE) > contrast(c, Color32::BLACK)
}

/// The pasted text and what was wrong with it, while Settings is open.
pub fn buf_id() -> egui::Id {
    egui::Id::unique("custom_theme_buf")
}

/// The "Custom colours" part of Settings > Display. A theme applies as soon as it is pasted: the app is the preview. True: changed.
pub fn ui(ui: &mut egui::Ui, s: &mut Settings) -> bool {
    let mut changed = false;
    let (mut text, mut said): (String, String) = ui.data(|d| d.get_temp(buf_id())).unwrap_or_default();
    let r = kit::Field::new("Custom colours: paste a Mattermost theme", &mut text).max(MAX_LEN + 1).hint("{\"sidebarBg\":\"#1e325c\", ...}").error(&said).show(ui);
    if r.changed() {
        said = match Custom::parse(&text) {
            _ if text.trim().is_empty() => String::new(),
            Err(e) => format!("{e} Nothing was changed."),
            Ok((c, bad)) => {
                changed = s.theme != Theme::Custom || s.custom_theme != Some(c);
                (s.theme, s.custom_theme) = (Theme::Custom, Some(c));
                text.clear(); // ready for the next one: a paste goes in at the cursor, not over what is there
                if bad.is_empty() { String::new() } else { format!("Missing or not a colour, so Denim's is used: {}.", bad.join(", ")) }
            }
        };
        ui.data_mut(|d| d.insert_temp(buf_id(), (text, said.clone())));
    }
    let Some(c) = s.custom_theme else { return changed };
    let low = if s.theme == Theme::Custom { c.warnings() } else { vec![] };
    if !low.is_empty() {
        let why = format!("Hard to read: {}. At least 4.5:1 is advised.", low.join(", "));
        ui.add(egui::Label::new(RichText::new(why).size(12.0).color(pal().error)).wrap()); // not `body`: that may be what cannot be read
    }
    // (not `kit::primary`: Enter in the box above would press it)
    if ui.add(egui::Button::new(RichText::new("Reset").color(pal().on_accent)).fill(pal().accent)).on_hover_text("Forgets the custom colours and goes back to the Dark theme.").clicked() {
        s.custom_theme = None;
        if s.theme == Theme::Custom {
            s.theme = Theme::default();
        }
        ui.data_mut(|d| d.remove_temp::<(String, String)>(buf_id()));
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::a11y::tests::pairs;

    /// Mattermost's presets as the web app copies them out (values from its `THEMES`), as sidebar, centre and shared colours.
    const PRESETS: [&str; 5] = [
        r##"{"type":"Denim","sidebarBg":"#1e325c","sidebarText":"#ffffff","sidebarTextHoverBg":"#28427b","sidebarTeamBarBg":"#162545","onlineIndicator":"#3db887","awayIndicator":"#ffbc1f","dndIndicator":"#d24b4e","mentionBg":"#ffffff","mentionColor":"#1e325c","centerChannelBg":"#ffffff","centerChannelColor":"#3f4350","linkColor":"#1c58d9","buttonBg":"#1c58d9","buttonColor":"#ffffff","errorTextColor":"#d24b4e","mentionHighlightBg":"#ffd470","codeTheme":"github"}"##,
        r##"{"type":"Sapphire","sidebarBg":"#1543a3","sidebarText":"#ffffff","sidebarTextHoverBg":"#2a58ba","sidebarTeamBarBg":"#123582","onlineIndicator":"#3db887","awayIndicator":"#ffbc1f","dndIndicator":"#d24b4e","mentionBg":"#ffffff","mentionColor":"#174ab5","centerChannelBg":"#ffffff","centerChannelColor":"#3f4350","linkColor":"#1c58d9","buttonBg":"#1c58d9","buttonColor":"#ffffff","errorTextColor":"#d24b4e","mentionHighlightBg":"#7ff0f0"}"##,
        r##"{"type":"Quartz","sidebarBg":"#f4f4f6","sidebarText":"#1f2228","sidebarTextHoverBg":"#e8eaed","sidebarTeamBarBg":"#e5e7eb","onlineIndicator":"#3db887","awayIndicator":"#f5ab07","dndIndicator":"#d24b4e","mentionBg":"#1c58d9","mentionColor":"#ffffff","centerChannelBg":"#ffffff","centerChannelColor":"#3f4350","linkColor":"#1c58d9","buttonBg":"#1c58d9","buttonColor":"#ffffff","errorTextColor":"#d24b4e","mentionHighlightBg":"#7ff0f0"}"##,
        r##"{"type":"Indigo","sidebarBg":"#151e32","sidebarText":"#ffffff","sidebarTextHoverBg":"#222c3f","sidebarTeamBarBg":"#1c2740","onlineIndicator":"#3db887","awayIndicator":"#f5ab00","dndIndicator":"#d24b4e","mentionBg":"#4a7ce8","mentionColor":"#ffffff","centerChannelBg":"#111827","centerChannelColor":"#dddfe4","linkColor":"#5d89ea","buttonBg":"#4a7ce8","buttonColor":"#ffffff","errorTextColor":"#d24b4e","mentionHighlightBg":"#133a91"}"##,
        r##"{"type":"Onyx","sidebarBg":"#202228","sidebarText":"#ffffff","sidebarTextHoverBg":"#25262a","sidebarTeamBarBg":"#292c33","onlineIndicator":"#3db887","awayIndicator":"#f5ab00","dndIndicator":"#d24b4e","mentionBg":"#4b7ce7","mentionColor":"#ffffff","centerChannelBg":"#191b1f","centerChannelColor":"#e3e4e8","linkColor":"#5d89ea","buttonBg":"#4a7ce8","buttonColor":"#ffffff","errorTextColor":"#da6c6e","mentionHighlightBg":"#0d6e6e"}"##,
    ];

    fn hex(s: &str) -> Color32 {
        Color32::from_hex(s).unwrap()
    }

    #[test]
    fn only_the_four_colour_forms_are_read() {
        let c = |r, g, b| Color32::from_rgb(r, g, b);
        assert_eq!(color("#1e325c"), Some((c(0x1e, 0x32, 0x5c), 1.0)));
        assert_eq!(color(" #FA0 "), Some((c(0xff, 0xaa, 0), 1.0)));
        assert_eq!(color("rgb(1, 2,3)"), Some((c(1, 2, 3), 1.0)));
        assert_eq!(color("RGBA(1,2,3,0.5)"), Some((c(1, 2, 3), 0.5)));
        for bad in [
            "", "#", "#12", "#1234", "#12345", "#12345678", "#ggg", "#é1", "#ééé", "#+12", "1e325c", "red", "rgb(1,2)", "rgb(1,2,3,1)", "rgba(1,2,3)", "rgb(256,0,0)", "rgb(-1,0,0)", "rgb(1.5,0,0)", "rgb(1,2,3",
            "rgba(1,2,3,2)", "rgba(1,2,3,NaN)", "rgba(1,2,3,inf)", "url(http://x)", "var(--a)", "hsl(1,2%,3%)", "rgb(1,2,3);",
        ] {
            assert_eq!(color(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_whole_theme_is_taken_as_it_is() {
        for p in PRESETS {
            let (c, bad) = Custom::parse(p).unwrap();
            assert!(bad.is_empty(), "{bad:?}");
            assert!(c.warnings().is_empty(), "{p}: {:?}", c.warnings());
        }
        let (c, _) = Custom::parse(PRESETS[4]).unwrap();
        let s = c.scheme();
        assert_eq!((s.main.ground, s.main.text, s.link), (hex("#191b1f"), hex("#e3e4e8"), Some(hex("#5d89ea"))));
        assert_eq!((s.side.panel, s.side.rail, s.side.text), (hex("#202228"), hex("#292c33"), Color32::WHITE));
        assert!(c.is_dark() && !Custom::parse(PRESETS[0]).unwrap().0.is_dark());
        assert_eq!(Custom::parse(PRESETS[0]).unwrap().0, DENIM);
    }

    #[test]
    fn a_partial_or_partly_wrong_theme_says_what_was_replaced() {
        let (c, bad) = Custom::parse(r##"{"centerChannelBg":"#000","linkColor":"javascript:1","buttonBg":7,"sidebarText":null,"extra":{"a":[1]},"image":"http://x/y.png"}"##).unwrap();
        assert_eq!((c.bg, c.link, c.button, c.side_text), (Color32::BLACK, DENIM.link, DENIM.button, DENIM.side_text));
        assert!(bad.contains(&"linkColor") && bad.contains(&"buttonBg") && bad.contains(&"sidebarText") && !bad.contains(&"centerChannelBg"));
        assert!(bad.iter().all(|k| *k != "extra" && *k != "image"), "unknown names are ignored");
        // older themes: a misspelt mention colour, and no team bar
        let (c, _) = Custom::parse(r##"{"mentionBj":"#010203","sidebarHeaderBg":"#646464"}"##).unwrap();
        assert_eq!((c.badge, c.rail), (hex("#010203"), hex("#505050")));
        // see-through colours are drawn over their background
        let (c, _) = Custom::parse(r##"{"sidebarBg":"#000000","sidebarTextHoverBg":"rgba(255,255,255,0.2)","centerChannelBg":"rgba(255,255,255,0)"}"##).unwrap();
        assert_eq!((c.side_hover, c.bg), (hex("#333333"), Color32::WHITE));
    }

    #[test]
    fn colours_that_only_some_themes_have_are_used_when_they_are_there() {
        let own = PRESETS[0].replace("Denim", "custom");
        let more = own.replace(r##""codeTheme""##, r##""newMessageSeparator":"#cc8f00","mentionHighlightLink":"#1b1d22","sidebarUnreadText":"#fff000","codeTheme""##);
        let (theme, c) = of_account(&more).unwrap();
        let s = c.unwrap().scheme();
        assert_eq!((theme, s.extra.mention, s.extra.unread), (Theme::Custom, Some(hex("#1b1d22")), Some(hex("#fff000"))));
        assert!(s.extra.new_line.is_some_and(|l| l != s.main.accent && worst(l, &c.unwrap().grounds()) >= AA), "moved until it can be read");
        assert!(of_account(&own).unwrap().1.unwrap().scheme().extra == Extra::default());
        // the settings file keeps them; one from before them has none
        let text = serde_json::to_string(&c.unwrap()).unwrap();
        assert_eq!(serde_json::from_str::<Custom>(&text).unwrap(), c.unwrap());
        assert_eq!(of_account(&more.replace("#fff000", "rgb(1,2,3)")).unwrap().1.unwrap().extra[2], None, "only #rgb and #rrggbb");
    }

    #[test]
    fn text_that_is_not_a_theme_changes_nothing() {
        let deep = "[".repeat(5_000);
        let long = format!("{{\"linkColor\":\"#fff\",\"x\":\"{}\"}}", "a".repeat(MAX_LEN));
        for bad in ["", "hello", "[]", "\"#fff\"", "3", "null", "{", "{}", r##"{"type":"Onyx"}"##, r##"{"linkColor":"red"}"##, r##"{"LINKCOLOR":"#fff"}"##, &deep, &long] {
            assert!(Custom::parse(bad).is_err(), "{:.40}", bad);
        }
    }

    #[test]
    fn a_theme_of_the_account_is_a_preset_by_name_or_its_hex_colours() {
        assert_eq!(of_account(PRESETS[4]), Some((Theme::Onyx, None)));
        assert_eq!(of_account(r##"{"type":"Windows Dark","linkColor":"#123456"}"##), Some((Theme::Onyx, None)), "an old name");
        let custom = |t: &str| of_account(t).and_then(|(theme, c)| c.filter(|_| theme == Theme::Custom));
        let c = custom(r##"{"type":"custom","centerChannelBg":"#000","linkColor":"rgb(1,2,3)","buttonBg":" #010203","sidebarText":"url(http://x)","sidebarBg":"#12345678","image":"http://x/y.png","codeTheme":"github"}"##).unwrap();
        assert_eq!((c.bg, c.link, c.button, c.side_text, c.side), (Color32::BLACK, readable(DENIM.link, &c.grounds(), AA), DENIM.button, DENIM.side_text, DENIM.side));
        let long = format!("{{\"linkColor\":\"#fff\",\"x\":\"{}\"}}", "a".repeat(MAX_LEN));
        for bad in ["", "null", "[]", "{}", r#"{"type":"custom"}"#, r#"{"type":{"a":1}}"#, r#"{"linkColor":"rgb(1,2,3)"}"#, &"[".repeat(5_000), &long] {
            assert_eq!(of_account(bad), None, "{:.40}", bad);
        }
        let before = PARSED.get();
        assert_eq!((of_account(&long), PARSED.get()), (None, before), "too long: not even parsed");
    }

    #[test]
    fn a_theme_of_the_account_can_always_be_read() {
        for bg in ["#fff", "#000", "#777", "#808080", "#f00", "#1e325c"] {
            let t = format!(r##"{{"type":"custom","centerChannelBg":"{bg}","centerChannelColor":"{bg}","linkColor":"{bg}","sidebarBg":"{bg}","sidebarText":"{bg}"}}"##);
            assert!(!Custom::parse(&t).unwrap().0.warnings().is_empty(), "a pasted one is drawn as it is, with a warning");
            let c = of_account(&t).unwrap().1.unwrap();
            let best = |on: &[Color32]| worst(Color32::WHITE, on).max(worst(Color32::BLACK, on)).min(AA); // on a middle grey nothing reaches AA on all four
            assert!(worst(c.text, &c.grounds()) >= best(&c.grounds()) && worst(c.link, &c.grounds()) >= best(&c.grounds()) && contrast(c.side_text, c.side) >= AA, "{bg}: {c:?}");
            assert!(best(&c.grounds()) > 3.5, "{bg}");
            check_visible(&c);
        }
        let fine = of_account(&PRESETS[0].replace("Denim", "custom")).unwrap().1.unwrap();
        assert_eq!((fine.text, fine.link, fine.side_text), (DENIM.text, DENIM.link, DENIM.side_text), "readable colours stay as they are");
    }

    #[test]
    fn unreadable_text_is_named_and_the_rest_stays_visible() {
        let (c, _) = Custom::parse(r##"{"centerChannelBg":"#ffffff","centerChannelColor":"#777777","linkColor":"#767676","sidebarBg":"#fff","sidebarText":"#fff"}"##).unwrap();
        assert_eq!(c.warnings(), ["message text 3.5:1", "links 4.1:1", "sidebar text 1.0:1"]);
    }

    /// What must be seen whatever was pasted: warnings, errors, buttons, badges, focus rings and the labels in Settings.
    fn check_visible(c: &Custom) {
        let s = c.scheme();
        let (m, d) = (s.main, s.side);
        let v = s.visuals(!c.is_dark());
        let selected = m.panel.blend(v.selection.bg_fill);
        let mut pairs = vec![
            ("button", m.on_accent, m.accent),
            ("warning on its background", m.warn_text, m.warn_bg),
            ("sidebar badge", d.on_badge, d.badge_bg),
            ("selected label", v.selection.stroke.color, selected),
            ("button label", v.widgets.inactive.fg_stroke.color, v.widgets.inactive.weak_bg_fill),
        ];
        pairs.extend(s.extra.mention.map(|fg| ("a mention of me", fg, m.warn_bg)));
        pairs.extend(c.grounds().into_iter().filter_map(|on| Some(("new messages", s.extra.new_line?, on))));
        pairs.extend([d.panel, d.rail, d.raised].into_iter().filter_map(|on| Some(("unread channel", s.extra.unread?, on))));
        for on in c.grounds() {
            pairs.extend([("warning", m.warn_text, on), ("accent", m.accent, on), ("error", m.error, on), ("muted", m.muted, on), ("busy", m.busy, on), ("label", v.widgets.inactive.fg_stroke.color, on)]);
        }
        for on in [d.panel, d.rail, d.raised] {
            pairs.extend([("sidebar muted", d.muted, on), ("sidebar badge", d.badge_bg, on), ("sidebar error", d.error, on), ("sidebar busy", d.busy, on)]);
        }
        for (what, fg, bg) in pairs {
            assert!(contrast(fg, bg) >= 3.0, "{what}: {fg:?} on {bg:?} is {:.2}:1 in {c:?}", contrast(fg, bg));
        }
    }

    #[test]
    fn whatever_is_pasted_warnings_and_controls_stay_visible() {
        for t in [
            r##"{"sidebarBg":"#2f3136","sidebarText":"#ffffff","centerChannelBg":"#36393f","centerChannelColor":"#dcddde"}"##,
            r##"{"centerChannelBg":"#000","centerChannelColor":"#ddd","linkColor":"#767676","mentionHighlightBg":"#fff"}"##,
            r##"{"sidebarBg":"#202020","sidebarText":"#6a6a6a","sidebarTeamBarBg":"#151515"}"##,
            r##"{"sidebarBg":"#000","sidebarText":"#767676","sidebarTeamBarBg":"#fff"}"##,
        ] {
            check_visible(&Custom::parse(t).unwrap().0);
        }
        for one in ["#000000", "#ffffff", "#777777", "#ff0000", "#1c58d9"] {
            let mut c = DENIM;
            c.fields().into_iter().for_each(|(_, slot)| *slot = hex(one));
            c.extra = [Some(hex(one)); 3];
            check_visible(&c);
        }
        // random themes, from a fixed seed: half of the colours are extremes and mid greys, where it is hardest
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        for _ in 0..5_000 {
            let mut c = DENIM;
            let mut slots = [Color32::BLACK; 3];
            for slot in c.fields().into_iter().map(|(_, slot)| slot).chain(&mut slots) {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let [r, g, b, pick, ..] = seed.to_le_bytes();
                *slot = match pick % 8 {
                    0 => Color32::BLACK,
                    1 => Color32::WHITE,
                    2 | 3 => Color32::from_gray(0x60 + r % 0x30),
                    _ => Color32::from_rgb(r, g, b),
                };
            }
            c.extra = slots.map(Some);
            check_visible(&c);
        }
    }

    /// What the app derives from a theme passes the same checks as the built-in palettes, for themes that are readable themselves.
    #[test]
    fn mattermosts_own_themes_pasted_meet_wcag_aa() {
        let mut failed = vec![];
        for p in PRESETS {
            let s = Custom::parse(p).unwrap().0.scheme();
            for (what, fg, bg, min) in pairs(&s.main) {
                if contrast(fg, bg) < min {
                    failed.push(format!("{:.18}: {what} is {:.2}:1, needs {min}:1", p, contrast(fg, bg)));
                }
            }
            for bg in [s.side.panel, s.side.rail, s.side.raised] {
                for (what, fg, min) in [("text", s.side.text, AA), ("muted", s.side.muted, AA), ("badge", s.side.badge_bg, 3.0), ("busy", s.side.busy, 3.0)] {
                    if contrast(fg, bg) < min {
                        failed.push(format!("{:.18}: sidebar {what} is {:.2}:1", p, contrast(fg, bg)));
                    }
                }
            }
        }
        assert!(failed.is_empty(), "{}", failed.join("\n"));
    }

    #[test]
    fn the_settings_file_keeps_it_and_survives_a_damaged_one() {
        let custom_theme = Some(Custom::parse(PRESETS[3]).unwrap().0);
        let s = Settings { theme: Theme::Custom, custom_theme, ..Default::default() };
        let text = serde_json::to_string(&s).unwrap();
        assert!(text.contains(r##""centerChannelBg":"#111827""##), "Mattermost's names: {text}");
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), s);
        assert_eq!(s.scheme(true).main.ground, hex("#111827"));
        for junk in ["7", "null", "{}", r#""x""#] {
            let s: Settings = serde_json::from_str(&format!(r#"{{"theme":"Custom","sound":true,"custom_theme":{junk}}}"#)).unwrap();
            assert!(s.custom_theme.is_none() && s.sound);
            assert_eq!(s.scheme(false).main, DARK, "drawn as Dark");
        }
    }

    /// Paste in the box, then press Reset, through the real widgets.
    #[test]
    fn pasting_applies_at_once_and_reset_goes_back() {
        let ctx = egui::Context::default();
        let mut s = Settings { theme: Theme::Light, ..Default::default() };
        let frame = |s: &mut Settings, events: Vec<egui::Event>| {
            let mut changed = false;
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| changed |= super::ui(ui, s));
            out.textures_delta.clear();
            changed
        };
        let key = |key| [true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() }).to_vec();
        frame(&mut s, vec![]);
        frame(&mut s, key(egui::Key::Tab)); // into the box
        assert!(!frame(&mut s, vec![egui::Event::Paste("nonsense".into())]));
        assert_eq!((s.theme, s.custom_theme), (Theme::Light, None));
        frame(&mut s, vec![egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND }]);
        assert!(frame(&mut s, vec![egui::Event::Paste(PRESETS[0].into())]));
        assert_eq!((s.theme, s.custom_theme), (Theme::Custom, Some(DENIM)));
        assert!(frame(&mut s, vec![egui::Event::Paste(PRESETS[4].into())]), "a second paste, with nothing selected");
        assert_eq!((s.theme, s.custom_theme.unwrap().bg), (Theme::Custom, hex("#191b1f")));
        frame(&mut s, key(egui::Key::Tab)); // to Reset
        frame(&mut s, vec![]);
        assert!(frame(&mut s, key(egui::Key::Space)));
        assert_eq!((s.theme, s.custom_theme), (Theme::Dark, None));
    }
}
