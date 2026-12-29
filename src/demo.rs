// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Demo mode and the screenshot harness (a developer tool, see docs/dev-screenshots.md).
//!
//! `MATTERLESS_DEMO=1` starts the app offline with built-in fixture data: nothing is read from or written to the config or the keychain,
//! no worker thread runs, and every command is dropped. The fixtures are fed through the same `Evt` path the worker uses, so the real
//! drawing code runs. `MATTERLESS_SCREENSHOT=/abs/path.png` (which implies demo mode) renders a scene, writes one PNG and exits.
//! Demo mode writes nothing else: no config, no pasted-picture files; eframe's own state file (a temp file) is deleted when the window closes.

use crate::{
    api::{Channel, Me, Member, Post, Team},
    media::Rgba,
    proto::{Evt, Key},
};
use crate::settings::Theme;
use eframe::egui;
use serde_json::{Value, json};
use std::path::PathBuf;

/// 09:00 UTC of the demo's "today", in milliseconds (a fixed time keeps the pictures the same from run to run).
const BASE: i64 = 1_797_584_400_000;
const MIN: i64 = 60_000;
pub const TEAM: &str = "team-america";
pub const ME: &str = "u-tj";
/// The channel that is open at start, the root of the demo thread, and the chart picture.
pub const MAIN: &str = "c-engineering";
pub const ROOT: &str = "p-thread";
pub const CHART: &str = "f-chart";

pub const SCENES: [&str; 92] = [
    "update", "aboutupdate", "rowmenu", "dmmenu", "catmenu", "catmenu2", "main", "rich", "rich2", "rich3", "format", "emojis", "latex", "settings", "setsidebar", "setnotify", "setadvanced", "saved", "admin", "adminusers", "adminuser", "adminteams", "adminchannels", "adminteam", "adminchannel", "adminhooks", "adminoutgoing", "admincommand", "adminbots", "adminoauth", "adminplugins", "adminconfig", "adminsettings", "adminedition", "adminstats", "adminteamstats", "adminlogs", "adminpermissions", "thread", "switcher", "picker", "splash", "login", "dm", "dm2", "priority", "priority2", "confirmburn", "about", "confirm", "archive", "leavechan", "create", "browse", "archived", "details", "card", "cardadd", "myprofile", "status", "notif", "search", "files", "fileslist", "filespick", "threads", "pinned", "jointeam", "leaveteam", "link", "catnew", "confirmread", "plusmenu", "addmenu", "createtaken", "createcat", "teammenu", "createteam", "inviteteam", "addpeople", "teamsettings", "teamaccess", "teammembers", "scheduled", "security", "bookmarks", "bookmarkedit", "pdf", "audio", "admincustom", "adminworkspace", "pdfzoom",
];

/// What `MATTERLESS_SCREENSHOT*` asked for.
#[derive(Debug, PartialEq)]
pub struct Shot {
    pub path: PathBuf,
    pub scene: &'static str,
    pub size: (f32, f32),
    pub theme: crate::settings::Theme,
    pub hover: Option<(f32, f32)>,
    pub scale: f32,
}

impl Shot {
    /// From a variable lookup (so tests need no environment). `Ok(None)`: no screenshot asked for.
    pub fn parse(get: impl Fn(&str) -> Option<String>) -> Result<Option<Shot>, String> {
        let Some(path) = get("MATTERLESS_SCREENSHOT").filter(|p| !p.is_empty()) else { return Ok(None) };
        let path = PathBuf::from(path);
        if !path.is_absolute() || path.extension().is_none_or(|e| e != "png") {
            return Err("MATTERLESS_SCREENSHOT must be an absolute path ending in .png".into());
        }
        let scene = match get("MATTERLESS_SCREENSHOT_SCENE") {
            None => "main",
            Some(s) => SCENES.iter().copied().find(|k| *k == s).ok_or_else(|| format!("unknown scene {s:?}; one of {SCENES:?}"))?,
        };
        let size = match get("MATTERLESS_SCREENSHOT_SIZE") {
            None => (1280.0, 800.0),
            Some(s) => {
                let (w, h) = s.split_once('x').ok_or("MATTERLESS_SCREENSHOT_SIZE is WIDTHxHEIGHT")?;
                let n = |t: &str| t.trim().parse::<f32>().ok().filter(|v| (400.0..=4000.0).contains(v)).ok_or("MATTERLESS_SCREENSHOT_SIZE: 400 to 4000 each");
                (n(w)?, n(h)?)
            }
        };
        let theme = match get("MATTERLESS_THEME").as_deref() {
            None => Theme::Dark,
            Some(t) => [("dark", Theme::Dark), ("light", Theme::Light), ("denim", Theme::Denim), ("sapphire", Theme::Sapphire), ("quartz", Theme::Quartz), ("indigo", Theme::Indigo), ("onyx", Theme::Onyx), ("custom", Theme::Custom)]
                .iter()
                .find(|(n, _)| *n == t)
                .map(|(_, v)| *v)
                .ok_or_else(|| format!("MATTERLESS_THEME is dark, light, denim, sapphire, quartz, indigo, onyx or custom, not {t:?}"))?,
        };
        let hover = match get("MATTERLESS_SCREENSHOT_HOVER") {
            None => None,
            Some(s) => {
                let (x, y) = s.split_once(',').ok_or("MATTERLESS_SCREENSHOT_HOVER is X,Y")?;
                let n = |t: &str| t.trim().parse::<f32>().ok().filter(|v| (0.0..=4000.0).contains(v)).ok_or("MATTERLESS_SCREENSHOT_HOVER: X,Y in points");
                Some((n(x)?, n(y)?))
            }
        };
        let scale = match get("MATTERLESS_SCREENSHOT_SCALE") {
            None => 1.0,
            Some(s) => s.trim().parse::<f32>().ok().filter(|v| (1.0..=3.0).contains(v)).ok_or("MATTERLESS_SCREENSHOT_SCALE: 1 to 3")?,
        };
        Ok(Some(Shot { path, scene, size, theme, hover, scale }))
    }
}

/// The demo's state, held by the app: the screenshot asked for (if any) and how far the run is.
pub struct Run {
    pub shot: Option<Shot>,
    scene: &'static str,
    /// Where the fixtures (and later the scene's own answers) are sent.
    pub tx: Option<std::sync::mpsc::SyncSender<Evt>>,
    frames: u32,
    asked: bool,
}

/// Tests: the app in demo mode showing `scene`, its fixtures still in the queue (the first frames apply them).
#[cfg(test)]
pub fn app(ctx: &egui::Context, scene: &'static str) -> crate::App {
    crate::App::new(ctx.clone(), Default::default(), Some(Run::for_scene(scene)))
}

/// Tests: one frame of the main window at the size of the design, 1280 x 800.
#[cfg(test)]
pub fn frame(app: &mut crate::App, events: Vec<egui::Event>) {
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))), events, ..Default::default() };
    app.ctx.clone().run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear(); // (egui panics if they are dropped unhandled)
}

/// Tests: four frames (`events` in the first), and the drawn icons with their places in the last.
#[cfg(test)]
pub fn frames(app: &mut crate::App, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
    let mut events = Some(events);
    for _ in 0..4 {
        crate::icons::SEEN.with(|s| s.borrow_mut().clear());
        frame(app, events.take().unwrap_or_default());
    }
    crate::icons::SEEN.with(|s| s.borrow().clone())
}

/// Frames to let the layout settle before the scene is set up (in two steps, a few frames apart), and again before the picture is taken.
const SETTLE: u32 = 6;

impl Run {
    /// `Some` when demo mode is on (`MATTERLESS_DEMO` set and not `0`, or a screenshot asked for) and this build has it (cargo feature `demo`,
    /// and always in tests); a release build ignores all of these variables. A bad screenshot variable is a hard stop.
    pub fn from_env() -> Option<Run> {
        Self::parse_env(|k| std::env::var(k).ok())
    }

    fn parse_env(get: impl Fn(&str) -> Option<String>) -> Option<Run> {
        let shot = Shot::parse(&get).unwrap_or_else(|e| {
            eprintln!("matterless: {e}");
            std::process::exit(2)
        });
        let demo = get("MATTERLESS_DEMO").is_some_and(|v| !v.is_empty() && v != "0");
        if !(demo || shot.is_some()) {
            return None;
        }
        crate::store::set_demo();
        let scene = shot.as_ref().map_or("main", |s| s.scene);
        Some(Run { shot, scene, tx: None, frames: 0, asked: false })
    }

    /// A demo run of one scene without a screenshot or any environment (for tests). Switches the config and keychain off like `from_env`, for
    /// the calling thread only (the flag is thread-local and one-way, see `store::set_demo`).
    #[cfg(test)]
    pub fn for_scene(scene: &'static str) -> Run {
        crate::store::set_demo();
        Run { shot: None, scene, tx: None, frames: 0, asked: false }
    }

    /// The window's size when a screenshot asks for one.
    pub fn window_size(&self) -> Option<(f32, f32)> {
        self.shot.as_ref().map(|s| s.size)
    }

    pub fn scene(&self) -> &'static str {
        self.scene
    }

    /// Counts a frame; `Some(0)` and `Some(1)` are the two moments the scene's set-up is due.
    pub fn tick(&mut self) -> Option<u32> {
        self.frames += 1;
        [SETTLE + 1, SETTLE + 3].iter().position(|&f| f == self.frames).map(|i| i as u32)
    }

    /// Ask for the picture once the scene has settled; `true` while the run waits for it (frames keep coming until it is written).
    pub fn step(&mut self, ctx: &egui::Context) -> bool {
        let Some(shot) = &self.shot else { return false };
        if !self.asked && self.frames >= 3 * SETTLE && ctx.input(|i| i.time) > 1.5 {
            self.asked = true;
            let (path, scale, wide) = (shot.path.clone(), shot.scale, shot.size.0);
            ctx.request_screenshot(move |img| {
                let code = match write_png(&path, &img, wide, scale) {
                    Ok(()) => 0,
                    Err(e) => {
                        eprintln!("matterless: screenshot failed: {e}");
                        1
                    }
                };
                std::process::exit(code);
            });
        }
        ctx.request_repaint();
        true
    }
}

/// Writes the picture; scaled down to `scale` times the window's size in points when the screen has more pixels than that. Goes to a temp
/// file next to the target and is renamed over it; a target that is a link or not a regular file is refused.
fn write_png(path: &std::path::Path, img: &egui::ColorImage, points_wide: f32, scale: f32) -> Result<(), String> {
    if let Ok(m) = std::fs::symlink_metadata(path)
        && !m.file_type().is_file()
    {
        return Err(format!("{} exists and is not a regular file", path.display()));
    }
    let [w, h] = img.resolution();
    let rgba: Vec<u8> = img.pixels().iter().flat_map(|p| p.to_array()).collect();
    let mut out = image::RgbaImage::from_raw(w as u32, h as u32, rgba).ok_or("bad picture size")?;
    let native = (w as f32 / points_wide).max(1.0);
    if scale + 0.01 < native {
        let f = scale / native;
        out = image::imageops::resize(&out, ((w as f32 * f).round() as u32).max(1), ((h as f32 * f).round() as u32).max(1), image::imageops::FilterType::Lanczos3);
    }
    let tmp = path.with_extension(format!("tmp{}.png", std::process::id()));
    let done = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp).map_err(|e| e.to_string()).and_then(|f| {
        out.write_to(&mut std::io::BufWriter::new(f), image::ImageFormat::Png).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    });
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

// ---- the app side ----

/// The colours of `MATTERLESS_THEME=custom`: warm and light, with text a little too pale, so that Settings shows its warning.
const CUSTOM: &str = r##"{"sidebarBg":"#073642","sidebarText":"#eee8d5","sidebarTextHoverBg":"#0b4a5a","sidebarTeamBarBg":"#002b36","onlineIndicator":"#859900","awayIndicator":"#b58900","dndIndicator":"#dc322f","mentionBg":"#cb4b16","mentionColor":"#ffffff","centerChannelBg":"#fdf6e3","centerChannelColor":"#657b83","linkColor":"#0b66a0","buttonBg":"#0b66a0","buttonColor":"#ffffff","errorTextColor":"#dc322f","mentionHighlightBg":"#eee8d5"}"##;

impl crate::App {
    /// Called once from `App::new` in demo mode: the theme asked for, the open channel, and the signed-in fixtures (not for the login scenes).
    pub(crate) fn demo_start(&mut self, tx: std::sync::mpsc::SyncSender<Evt>) {
        let Some(run) = self.demo.as_mut() else { return };
        let scene = run.scene();
        self.settings.show_latex = Some(scene == "latex");
        if let Some(s) = &run.shot {
            self.settings.theme = s.theme;
            self.settings.custom_theme = (s.theme == Theme::Custom).then(|| serde_json::from_str(CUSTOM).expect("the fixture is a theme"));
        }
        match scene {
            "login" => {}
            "splash" => {
                self.login.url = "chat.example.com".into();
                self.boot = crate::boot::Boot::new(true); // the real splash: a saved sign-in is being restored
            }
            _ => {
                self.last.channels.insert(team_id().into(), MAIN.into());
                self.burn.members.insert(MAIN.into(), 4); // as many as the details window lists
                self.pics.files.insert(CHART.into(), crate::PicState::Loading); // (a picture nobody asked for is dropped)
                for e in events(scene) {
                    tx.try_send(e).expect("the queue holds the fixtures");
                }
            }
        }
        run.tx = Some(tx);
    }

    /// The scene `name` opens a sidebar menu by itself (`rowmenu`, `dmmenu`: a row's; `catmenu`, `catmenu2`: a section title's).
    pub(crate) fn demo_opens(&self, name: &str) -> bool {
        self.demo.as_ref().is_some_and(|d| d.scene() == name)
    }

    /// Once per frame, after the window is drawn: the scene's set-up and the screenshot. `true`: the run still needs frames.
    pub(crate) fn demo_tick(&mut self, ctx: &egui::Context) -> bool {
        let Some(run) = self.demo.as_mut() else { return false };
        let (stage, scene, tx) = (run.tick(), run.scene(), run.tx.clone());
        let send = |e: Evt| {
            if let Some(t) = &tx {
                let _ = t.try_send(e);
            }
        };
        match (scene, stage) {
            ("settings", Some(0)) => self.settings_open = Some(crate::settings::Tab::default()),
            ("emojis", Some(0)) => self.open_emoji_manage(),
            ("format" | "emojis", Some(1)) => {
                send(Evt::AdminAccess(Ok(crate::admin::Access::from_roles(&["system_admin".to_string()], &json!([])))));
                // (now: a picture is only taken once the message has asked for it)
                send(Evt::Picture(Key::Emoji("e-duck".into()), Ok(chart())));
                send(Evt::Picture(Key::Emoji("e-ship".into()), Ok(team_icon())));
            }
            ("setsidebar", Some(0)) => self.settings_open = Some(crate::settings::Tab::Sidebar),
            ("setnotify", Some(0)) => self.settings_open = Some(crate::settings::Tab::Notifications),
            ("setadvanced", Some(0)) => self.settings_open = Some(crate::settings::Tab::Advanced),
            ("saved", Some(0)) => {
                self.open_saved();
                send(Evt::SavedList { team: team_id().into(), page: 0, result: Ok(saved_posts()) });
            }
            ("admin" | "adminusers", Some(0)) => send(Evt::AdminAccess(Ok(crate::admin::Access::from_roles(&["system_admin".to_string()], &json!([]))))),
            ("admin" | "adminusers", Some(1)) => self.demo_admin("users"),
            ("adminuser", Some(0)) => send(Evt::AdminAccess(Ok(crate::admin::Access::from_roles(&["system_admin".to_string()], &json!([]))))),
            ("adminuser", Some(1)) => self.demo_admin("user"),
            ("adminteams", Some(0)) => send(Evt::AdminAccess(Ok(crate::admin::Access::from_roles(&["system_admin".to_string()], &json!([]))))),
            ("adminteams", Some(1)) => self.demo_admin("teams"),
            ("adminchannels", Some(0)) => send(Evt::AdminAccess(Ok(crate::admin::Access::from_roles(&["system_admin".to_string()], &json!([]))))),
            ("adminchannels", Some(1)) => self.demo_admin("channels"),
            ("adminteam", Some(0)) => send(Evt::AdminAccess(Ok(crate::admin::Access::from_roles(&["system_admin".to_string()], &json!([]))))),
            ("adminteam", Some(1)) => self.demo_admin("team"),
            ("adminchannel", Some(0)) => send(Evt::AdminAccess(Ok(crate::admin::Access::from_roles(&["system_admin".to_string()], &json!([]))))),
            ("adminchannel", Some(1)) => self.demo_admin("channel"),
            ("adminhooks", Some(0)) => send(Evt::AdminAccess(Ok(crate::admin::Access::from_roles(&["system_admin".to_string()], &json!([]))))),
            ("adminhooks", Some(1)) => self.demo_admin("incoming_hooks"),
            ("adminoutgoing", Some(0)) => send(Evt::AdminAccess(Ok(crate::admin::Access::from_roles(&["system_admin".to_string()], &json!([]))))),
            ("adminoutgoing", Some(1)) => self.demo_admin("outgoing_hooks"),
            ("admincommand", Some(0)) => send(Evt::AdminAccess(Ok(crate::admin::Access::from_roles(&["system_admin".to_string()], &json!([]))))),
            ("admincommand", Some(1)) => self.demo_admin("commands"),
            ("adminbots" | "adminoauth" | "adminplugins", Some(0)) => send(Evt::AdminAccess(Ok(crate::admin::Access::from_roles(&["system_admin".to_string()], &json!([]))))),
            ("adminbots", Some(1)) => self.demo_admin("bots"),
            ("adminoauth", Some(1)) => self.demo_admin("oauth_apps"),
            ("adminplugins", Some(1)) => self.demo_admin("plugins"),
            ("adminconfig" | "adminsettings" | "admincustom", Some(0)) => send(Evt::AdminAccess(Ok(crate::admin::Access::from_roles(&["system_admin".to_string()], &json!([]))))),
            ("adminconfig", Some(1)) => self.demo_admin("smtp"),
            ("admincustom", Some(1)) => self.demo_admin("customization"),
            ("adminsettings", Some(1)) => self.demo_admin("all_settings"),
            ("adminedition", Some(0)) => send(Evt::AdminAccess(Ok(crate::admin::Access::from_roles(&["system_admin".to_string()], &json!([]))))),
            ("adminedition", Some(1)) => self.demo_admin("edition"),
            ("adminstats" | "adminworkspace", Some(0)) => send(Evt::AdminAccess(Ok(crate::admin::Access::from_roles(&["system_admin".to_string()], &json!([]))))),
            ("adminstats", Some(1)) => self.demo_admin("site_stats"),
            ("adminworkspace", Some(1)) => self.demo_admin("workspace"),
            ("adminteamstats", Some(0)) => send(Evt::AdminAccess(Ok(crate::admin::Access::from_roles(&["system_admin".to_string()], &json!([]))))),
            ("adminteamstats", Some(1)) => self.demo_admin("team_stats"),
            ("adminlogs" | "adminpermissions", Some(0)) => send(Evt::AdminAccess(Ok(crate::admin::Access::from_roles(&["system_admin".to_string()], &json!([]))))),
            ("adminlogs", Some(1)) => self.demo_admin("logs"),
            ("adminpermissions", Some(1)) => self.demo_admin("permissions"),
            ("thread", Some(0)) => self.open_thread(ROOT.into()),
            ("thread", Some(1)) => send(Evt::ThreadPosts(ROOT.into(), crate::api::THREAD_CAP, crate::api::ThreadFetch { posts: thread_posts(), ..Default::default() })),
            ("bookmarks", Some(0)) => self.demo_bookmarks(false),
            ("bookmarkedit", Some(0)) => self.demo_bookmarks(true),
            ("switcher", Some(0)) => self.switcher = Some(crate::Switcher::default()),
            ("dm", Some(0)) => self.demo_dm(true),
            ("dm2", Some(0)) => self.demo_dm(false),
            ("priority2", Some(0)) => {
                self.burn.burns.insert("q-4".into(), crate::priority::Deadline::after_ms((7 * 60 + 20) * 1000));
                // (the event queue sealed it: the demo opens it by hand)
                if let Some(p) = self.posts.iter_mut().find(|p| p.id == "q-4") {
                    p.message = "The vault passphrase is on the sticky note, bottom drawer.".into();
                }
                // the author's view: the channel has 4 members, the server clock agrees with this one, and the deadlines are relative to now
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0));
                (self.burn.skew, self.burn.members, self.burn.asked) = (Some(0), [(MAIN.to_string(), 4)].into(), [(MAIN.to_string(), std::time::Instant::now())].into());
                for (id, unread, all) in [("q-6", (6 * 24 + 18) * 3_600_000, 0), ("q-7", 0, 4 * 60_000 + 32_000)] {
                    if let Some(p) = self.posts.iter_mut().find(|p| p.id == id) {
                        (p.props.expire_at, p.metadata.expire_at) = (if unread > 0 { now + unread } else { 0 }, if all > 0 { now + all } else { 0 });
                    }
                }
            }
            ("priority", Some(0)) => {
                self.send.opts = crate::priority::SendOpts { channel: MAIN.into(), prio: crate::priority::Prio { level: crate::priority::Level::Urgent, ack: true, persistent: true }, burn: true };
                self.draft = "Production deploy starts in ten minutes, please stay off main.".into();
                ctx.data_mut(|d| d.insert_temp(egui::Id::NULL.with("demo_open_priority"), true));
            }
            ("update", Some(0)) => (self.update.active, self.update.found) = (true, Some(demo_offer())),
            ("scheduled", Some(0)) => {
                (self.caps.scheduled, self.caps.weekly) = (true, true);
                self.sched_side(crate::scheduled::Side::Toggle);
                self.sched_sync();
                self.draft = "Release notes go out tomorrow morning.".into();
                send(Evt::Sched(crate::scheduled::demo_list(team_id())));
            }
            ("scheduled", Some(1)) => self.open_schedule(MAIN.into(), String::new()),
            ("picker", Some(0)) => self.picker = Some((crate::PickFor::Box { thread: false }, String::new(), true)),
            (s, st) if st.is_some_and(|i| i < 2) => self.demo_dialog(s, st.unwrap_or(0) == 1, &send),
            _ => {}
        }
        if stage == Some(0) && self.demo.as_ref().is_some_and(|d| d.shot.is_none()) && self.status.is_empty() {
            self.status = "Demo mode: no server".into(); // (commands are dropped)
        }
        self.demo.as_mut().is_some_and(|d| d.step(ctx))
    }
}

/// The newer version the update scenes announce.
fn demo_offer() -> update_core::Offer {
    let asset = update_core::Asset { os: "macos".into(), arch: "aarch64".into(), kind: "dmg".into(), url: "https://github.com/tjdownes/matterless/releases/download/v0.5.0/matterless-0.5.0-arm64.dmg".into(), sha256: "ab".repeat(32), size: 30_000_000 };
    update_core::Offer { version: "0.5.0".into(), notes: "Read receipts.\nDelete for everyone.\nFaster start-up.".into(), asset }
}

impl crate::App {
    /// The dialog scenes of the design audit: stage 0 opens the window, stage 1 answers its request with fixtures.
    fn demo_dialog(&mut self, scene: &str, answer: bool, _send: &dyn Fn(Evt)) {
        let person = |id: &str, first: &str, last: &str| Me { id: uid(id), username: id.into(), first_name: first.into(), last_name: last.into(), nickname: "Archie".into(), position: "Staff engineer".into(), email: format!("{id}@example.com"), timezone: crate::profile::Zone { zone: crate::dates::zone("Europe/Paris"), ..Default::default() }, admin: id == "ann", ..Default::default() };
        let team = team_id().to_string();
        let ann = person("ann", "Ann", "Archer");
        match (scene, answer) {
            ("about", false) => self.about = true,
            ("aboutupdate", false) => {
                self.about = true;
                self.update.active = true;
                (self.update.last_check, self.update.found) = (crate::update::now() - 3 * 3600, Some(demo_offer()));
                self.update.line = "matterless 0.5.0 is available.".into();
            }
            ("confirmburn", false) => self.edit.confirm = Some(("q-6".into(), None)),
            ("confirm", false) => self.edit.confirm = self.posts.iter().find(|p| !p.message.is_empty()).map(|p| (p.id.clone(), None)),
            ("archive", false) => self.ask_leave("c-design".into(), "design".into(), false, true),
            ("leavechan", false) => self.ask_leave("c-design".into(), "design".into(), true, false),
            ("create", false) => self.demo_chans("create"),
            ("createtaken", false) => self.demo_chans("taken"),
            ("createcat", false) => {
                let cat = |id: &str, kind: &str, name: &str| json!({"id": format!("{id:x<26}"), "type": kind, "display_name": name, "channel_ids": []});
                *self.cats.list = crate::categories::parse(&json!([cat("catfav", "favorites", "Favorites"), cat("catchan", "channels", "Channels"), cat("catproj", "custom", "Projects"), cat("catdm", "direct_messages", "Direct Messages")]));
                self.demo_chans("cat");
            }
            ("archived", false) => self.demo_chans("archived"),
            ("browse", false) => self.open_chans(),
            ("browse", true) => {
                let list: Vec<_> = channels().into_iter().filter(|c| c.kind == "O").take(6).enumerate().map(|(i, mut c)| { if i > 1 { c.id = format!("x-{}", c.id); } c.purpose = format!("Everything about {}", c.display_name); c }).collect();
                let (seq, win) = self.chan.dlg.as_ref().map_or((0, 0), |d| (d.seq, d.win));
                let counts = list.iter().enumerate().map(|(i, c)| (c.id.clone(), 3 + 7 * i as i64)).collect();
                self.on_browse(team, String::new(), 0, seq, Ok(list));
                self.on_chan_counts(win, counts);
            }
            ("details", false) => self.open_details(),
            ("details", true) => self.demo_details(vec![ann, person("bob", "Bob", "Baker"), person("cy", "Cy", "Cole"), person("dee", "Dee", "Dalton")]),
            ("card" | "cardadd", false) => self.open_profile(uid("ann")),
            ("card" | "cardadd", true) => {
                self.on_profile(uid("ann"), Ok(ann));
                self.on_may_add_to(&team, Ok(self.channels.iter().map(|c| (c.id.clone(), (true, true))).collect()));
                if scene == "cardadd" {
                    self.demo_card_add();
                }
            }
            ("myprofile", false) => self.open_my_profile(),
            ("security", false) => self.open_security(),
            ("status", false) => self.open_cstat_dialog(),
            ("notif", false) => self.open_notif_dialog(MAIN.into()),
            ("notif", true) => self.on_notify_loaded(MAIN.into(), Ok(Default::default())),
            ("search", false) => self.find.open = Some(Default::default()),
            ("files" | "fileslist" | "filespick", false) => self.open_files(),
            ("files" | "fileslist" | "filespick", true) => {
                const DAY: i64 = 24 * 60 * MIN;
                let files = [
                    ("f1", "image.png", 1_258_291, "ivy", 0, true), ("f2", "EAFBC7F8-CCB5-4341-AD9F-0C2D61B7A9E4.jpeg", 612_352, "ann", 2, true), ("f3", "release-notes.pdf", 2_411_008, "bob", 3, false),
                    ("f4", "image.png", 88_064, "tj", 5, true), ("f5", "standup-recording.m4a", 5_242_880, "cy", 6, false), ("f6", "benchmarks.csv", 9_216, "ann", 6, false),
                    ("f7", "demo-walkthrough.mp4", 48_234_496, "bob", 9, false), ("f8", "whiteboard.jpg", 303_104, "ivy", 12, true), ("f9", "installer.dmg", 91_226_112, "lee", 20, false),
                    ("f10", "roadmap-2027.pptx", 3_145_728, "ann", 31, false), ("f11", "logo-draft.png", 149_504, "tj", 45, true), ("f12", "screenshot 2025-11-02 at 10.19.44.png", 259_072, "cy", 420, true),
                ];
                for (n, f) in files.iter().enumerate().filter(|(_, f)| f.5) {
                    let mut p = if n % 2 == 0 { chart() } else { team_icon() };
                    p.data.as_chunks_mut::<4>().0.iter_mut().for_each(|c| c.rotate_left(n % 3)); // (the same two pictures in other colours)
                    for key in [Key::Tile(f.0.into()), Key::Thumb(f.0.into())] {
                        self.pics.tiles.insert(key.clone(), (crate::PicState::Loading, 0));
                        self.on_picture(key, Ok(crate::media::Rgba { width: p.width, height: p.height, data: p.data.clone() }));
                    }
                }
                self.demo_files(files.map(|(id, name, size, user, days, thumb)| crate::files::Row { id: id.into(), post: "p-9".into(), raw_name: name.into(), name: name.into(), size, user_id: uid(user), create_at: BASE - days * DAY - 40 * MIN, thumb, video: name.ends_with(".mp4") }).into());
                self.demo_files_look(scene == "fileslist", if scene == "filespick" { &["f1", "f4", "f8"] } else { &[] });
            }
            ("pdf" | "pdfzoom", false) => {
                self.media.viewer = Some(crate::api::FileInfo { id: "f-report".into(), name: "q4-report.pdf".into(), size: 1_204_511, ..Default::default() });
                self.demo_pdf(scene == "pdfzoom");
            }
            ("audio", false) => self.media.player = Some(crate::player::Player::demo(&crate::api::FileInfo { id: "f-song".into(), name: "standup-recording.m4a".into(), size: 2_310_144, ..Default::default() }, 154_000)),
            ("threads", false) => self.open_threads(),
            ("threads", true) => {
                let row = |id: &str, author: &str, text: &str, replies, unread| crate::threads::Row { id: id.into(), channel: MAIN.into(), author: uid(author), text: text.into(), replies, last_reply_at: BASE / 1000, unread, mentions: 0 };
                self.demo_threads(crate::threads::Page { rows: vec![row("p-thread", "ann", "Can we get this into the next release?", 6, 2), row("p-t2", "bob", "Rebased on main, CI is running.", 3, 0)], total_unread: 2, total_mentions: 0, listed: 2 });
            }
            ("pinned", false) => self.open_pinned(),
            ("pinned", true) => self.on_pinned_list(MAIN.into(), Ok(saved_posts())),
            ("jointeam", false) => self.open_join_team(),
            ("jointeam", true) => self.on_team_browse(Ok(vec![crate::teams::JoinRow { id: "t-lab".into(), title: "Research Lab".into(), about: "Open to everyone".into() }, crate::teams::JoinRow { id: "t-eng".into(), title: "Platform".into(), about: String::new() }])),
            ("leaveteam", false) => self.ask_leave_team(1),
            ("link", false) => self.links.ask = Some(("example.com/docs".into(), "https://login.example.net/docs?ref=chat".into())),
            ("confirmread", false) => self.rows.confirm_read = Some(("Channels".into(), (0..25).map(|i| format!("c{i}")).collect(), 25)),
            ("catnew", false) => self.demo_cat(false),
            ("teammenu", false) => drop(self.team_state.admin.insert(team, true)),
            ("createteam" | "inviteteam" | "addpeople" | "teamsettings" | "teamaccess" | "teammembers", a) => self.demo_team(scene, a),
            _ => {}
        }
    }
}

// ---- fixtures ----

/// People: (id suffix, username, first name, presence).
const PEOPLE: [(&str, &str, &str, &str); 12] = [
    ("ann", "ann", "Ann", "online"),
    ("bob", "bob", "Bob", "away"),
    ("cy", "cy", "Cy", "dnd"),
    ("dee", "dee", "Dee", "online"),
    ("eli", "eli", "Eli", "offline"),
    ("fay", "fay", "Fay", "online"),
    ("gus", "gus", "Gus", "away"),
    ("hal", "hal", "Hal", "offline"),
    ("ivy", "ivy", "Ivy", "online"),
    ("jo", "jo", "Jo", "dnd"),
    ("kai", "kai", "Kai", "offline"),
    ("lee", "lee", "Lee", "online"),
];

fn uid(s: &str) -> String {
    format!("u-{s}")
}

pub fn me() -> Me {
    serde_json::from_value(json!({"id": ME, "username": "tj", "first_name": "TJ", "last_name": "Downes", "email": "tj@example.com", "position": "Maintainer"})).unwrap()
}

pub fn teams() -> Vec<Team> {
    vec![
        serde_json::from_value(json!({"id": "t-america", "name": TEAM, "display_name": "Team America", "last_team_icon_update": 1})).unwrap(),
        serde_json::from_value(json!({"id": "t-ops", "name": "ops", "display_name": "Operations"})).unwrap(),
    ]
}

pub fn team_id() -> &'static str {
    "t-america"
}

/// (id, kind, name, display name, messages in total)
fn channel_table() -> Vec<(String, &'static str, String, String, i64)> {
    let o = [
        ("town-square", "Town Square", 480), ("off-topic", "Off-Topic", 120), ("announcements", "Announcements", 40), ("engineering", "Engineering", 900),
        ("design", "Design", 310), ("frontend", "Frontend", 260), ("backend", "Backend", 240), ("devops", "DevOps", 150), ("releases", "Releases", 90),
        ("support", "Support", 700), ("sales", "Sales", 200), ("marketing", "Marketing", 180), ("random", "Random", 650), ("watercooler", "Watercooler", 330),
        ("book-club", "Book Club", 75), ("music", "Music", 140), ("photography", "Photography", 60), ("running", "Running", 95),
    ];
    let p = [("incident-response", "Incident Response", 66), ("leadership", "Leadership", 210), ("security-team", "Security Team", 130), ("finance", "Finance", 85), ("board-prep", "Board Prep", 30)];
    let mut v = vec![];
    for (n, d, t) in o {
        v.push((format!("c-{n}"), "O", n.to_string(), d.to_string(), t));
    }
    for (n, d, t) in p {
        v.push((format!("c-{n}"), "P", n.to_string(), d.to_string(), t));
    }
    for (i, (s, _, _, _)) in PEOPLE.iter().take(10).enumerate() {
        v.push((format!("d-{s}"), "D", format!("{ME}__{}", uid(s)), String::new(), 20 + i as i64 * 7));
    }
    v.push(("g-1".into(), "G", "g1hash".into(), "ann, bob, cy".into(), 44));
    v.push(("g-2".into(), "G", "g2hash".into(), "dee, eli, fay, gus".into(), 12));
    v
}

pub fn channels() -> Vec<Channel> {
    channel_table()
        .into_iter()
        .enumerate()
        .map(|(i, (id, kind, name, display, total))| {
            let (header, purpose) = if id == MAIN { ("Release 0.6 on Friday | [Build status](https://ci.example.com/) | on call: ann", "Everything about building the app: designs, reviews and releases. Questions from other teams are welcome.") } else { ("", "") };
            serde_json::from_value(json!({"id": id, "type": kind, "name": name, "display_name": display, "total_msg_count": total, "last_post_at": BASE - i as i64 * 7 * MIN, "header": header, "purpose": purpose})).unwrap()
        })
        .collect()
}

/// Read marks: channel id -> (messages unread, mentions); `muted` channels only count mentions.
const UNREAD: [(&str, i64, i64); 7] = [("c-releases", 3, 1), ("c-support", 12, 0), ("d-ann", 2, 2), ("g-1", 5, 0), ("c-incident-response", 4, 2), ("c-design", 1, 0), ("c-random", 9, 0)];

pub fn members() -> Vec<Member> {
    let table = channel_table();
    table
        .iter()
        .map(|(id, _, _, _, total)| {
            let (unread, mentions) = UNREAD.iter().find(|u| u.0 == id).map_or((0, 0), |u| (u.1, u.2));
            let muted = id == "c-random";
            serde_json::from_value(json!({"channel_id": id, "msg_count": total - unread, "mention_count": mentions, "notify_props": {"mark_unread": if muted { "mention" } else { "all" }}})).unwrap()
        })
        .collect()
}

pub fn favorites() -> Vec<String> {
    ["c-engineering", "c-design", "c-leadership", "d-ann"].map(String::from).into()
}

pub fn statuses() -> Vec<(String, String, Option<i64>)> {
    let mut v: Vec<_> = PEOPLE.iter().map(|(s, _, _, st)| (uid(s), st.to_string(), None)).collect();
    v.push((ME.into(), "online".into(), None));
    v
}

pub fn names() -> Vec<(String, String)> {
    let mut v: Vec<_> = PEOPLE.iter().map(|(s, n, _, _)| (uid(s), n.to_string())).collect();
    v.push((ME.into(), "tj".into()));
    v
}

fn post(id: &str, channel: &str, user: &str, at_min: i64, msg: &str, extra: Value) -> Value {
    let mut p = json!({"id": id, "channel_id": channel, "user_id": uid(user), "create_at": BASE + at_min * MIN, "message": msg});
    if let (Some(o), Some(e)) = (p.as_object_mut(), extra.as_object()) {
        o.extend(e.clone());
    }
    p
}

const FILLER: [&str; 14] = [
    "Looks good to me.", "I'll take a look after lunch.", "Can we get this into the next release?", "Merged. Thanks!", "Rebased on main, CI is running.", "Anyone seen the flaky test in `net::resume`?",
    "Yes, it fails about one run in twenty.", "Pushed a fix, please re-run.", "That did it.", "Nice, the startup time dropped by a third.", "Lunch at noon?", "On my way.", "Reviewing now.", "Ship it.",
];

/// About 40 varied posts for the main channel, oldest first (two days, so there is a day divider).
fn main_posts() -> Vec<Value> {
    let c = MAIN;
    let long = "Quick write-up of what we learned from the resume work. The session token is kept in the keychain and nothing else is, so a restart has to ask the server who we are before any channel can be drawn. \
        That round trip used to block the first frame; now the window opens at once with the last layout and fills in when the answer arrives. The remaining cost is the first channel list, which on a large team is a few hundred rows, \
        so we only lay out what is visible and keep the heights of the rest from the last frame. If you see the list jump while scrolling, tell me which channel it was.";
    let mut v = vec![
        json!({"id": "p-join", "channel_id": c, "user_id": uid("lee"), "create_at": BASE - 1500 * MIN, "message": "lee joined the channel.", "type": "system_join_channel", "props": {"username": "lee"}}),
        post("p-1", c, "ann", -1490, "Morning all. Standup notes are in the thread below.", json!({})),
        post("p-2", c, "bob", -1480, "**Release 0.4** is cut. Highlights:\n\n- faster startup\n- a *new* sidebar\n- `Cmd+K` switcher\n\nSee the [changelog](https://example.com/changelog) for the rest.", json!({"metadata": {"reactions": [{"user_id": uid("ann"), "post_id": "p-2", "emoji_name": "tada"}, {"user_id": uid("cy"), "post_id": "p-2", "emoji_name": "tada"}, {"user_id": ME, "post_id": "p-2", "emoji_name": "+1"}]}})),
        post("p-3", c, "cy", -1470, "Here is the fix:\n\n```rust\nfn resume(token: &str) -> Result<Session, Error> {\n    let s = client.get(\"/users/me\").bearer(token).send()?;\n    Ok(Session::from(s))\n}\n```", json!({})),
        post("p-4", c, "dee", -1460, "Timings from this morning:\n\n| Step | Before | After |\n|---|---|---|\n| Window up | 410 ms | 90 ms |\n| First channel | 1.2 s | 0.6 s |\n| Full list | 2.8 s | 1.1 s |", json!({})),
        post("p-5", c, "eli", -1440, long, json!({})),
        post("p-6", c, "fay", -1430, "🎉🎉🎉", json!({"metadata": {"reactions": [{"user_id": uid("eli"), "post_id": "p-6", "emoji_name": "rocket"}]}})),
        json!({"id": "p-header", "channel_id": c, "user_id": uid("ann"), "create_at": BASE - 1425 * MIN, "message": "@ann updated the channel header to: Release notes and standups", "type": "system_header_change", "props": {"username": "ann", "new_header": "Release notes and standups"}}),
        post("p-7", c, "gus", -1420, "@tj can you review #214 when you have a minute? Also cc @ann, and see ~design for the mockups.", json!({})),
        post("p-8", c, "hal", -1410, "Have you seen this? https://example.com/blog/zero-copy-parsing", json!({"metadata": {"embeds": [{"type": "opengraph", "url": "https://example.com/blog/zero-copy-parsing", "data": {"site_name": "Example Engineering", "title": "Zero-copy parsing in practice", "description": "How we cut allocations in the hot path by borrowing from the input buffer instead of copying it, and what it cost in lifetimes."}}]}})),
        post("p-9", c, "ivy", -1400, "Throughput after the change (640x360):", json!({"metadata": {"files": [{"id": CHART, "name": "throughput.png", "size": 48211, "mime_type": "image/png", "width": 640, "height": 360, "has_preview_image": true}]}})),
        post("p-10", c, "jo", -1390, "Design review is at 3. The agenda is in the pinned post.", json!({"is_pinned": true})),
        post("p-11", c, "lee", -1380, "I wrote the report and attached it. Comments welcome.", json!({"metadata": {"files": [{"id": "f-report", "name": "q4-report.pdf", "size": 1_204_511, "mime_type": "application/pdf"}]}})),
        post(ROOT, c, "ann", -1370, "Proposal: we freeze the sidebar layout for this release and only fix bugs. Thoughts?", json!({"reply_count": 3})),
    ];
    // today
    let today = [
        ("ann", "Morning! Anyone around?"), ("bob", "Here."), ("cy", "Same, coffee first."), ("dee", FILLER[0]), ("eli", FILLER[1]), ("tj", FILLER[2]), ("fay", FILLER[3]), ("gus", FILLER[4]), ("hal", FILLER[5]),
        ("ivy", FILLER[6]), ("jo", FILLER[7]), ("lee", FILLER[8]), ("ann", FILLER[9]), ("tj", "I will cut the release branch at noon."), ("bob", FILLER[10]), ("cy", FILLER[11]), ("dee", FILLER[12]), ("eli", FILLER[13]),
        ("tj", "Edited: the branch is cut."), ("fay", "Thanks everyone, that was a good week."), ("gus", "Typing indicators next, then notifications."),
        ("hal", "Does the dark theme get the same contrast pass?"), ("ivy", "Yes, both themes, checked against the palette."), ("jo", "I will review the light one on Monday."), ("lee", "Thanks, that covers it."),
        ("ann", "Reminder: demo at 4."), ("bob", "Will the screenshots be in the docs?"), ("tj", "That is the plan."), ("cy", "Great."),
    ];
    for (i, (u, m)) in today.iter().enumerate() {
        let mut extra = json!({});
        if *m == "Edited: the branch is cut." {
            extra = json!({"edit_at": BASE + (i as i64 * 3) * MIN + 2 * MIN});
        }
        v.push(post(&format!("p-t{i}"), c, u, i as i64 * 3, m, extra));
    }
    v
}

/// The replies of the demo thread.
pub fn thread_posts() -> Vec<Post> {
    let c = MAIN;
    let mut v = vec![post(ROOT, c, "ann", -1370, "Proposal: we freeze the sidebar layout for this release and only fix bugs. Thoughts?", json!({"reply_count": 3}))];
    for (i, (u, m)) in [("bob", "+1 from me, the icon row still needs a pass first."), ("cy", "Agreed. I can do the pass today."), ("tj", "Fine by me. Freeze starts when the pass lands.")].iter().enumerate() {
        let mut p = post(&format!("p-r{i}"), c, u, -1360 + i as i64 * 4, m, json!({"root_id": ROOT}));
        p["root_id"] = json!(ROOT);
        v.push(p);
    }
    v.into_iter().map(|p| serde_json::from_value(p).unwrap()).collect()
}

pub fn posts() -> Vec<Post> {
    main_posts().into_iter().map(|p| serde_json::from_value(p).unwrap()).collect()
}

/// The "priority2" scene: labelled messages, one waiting for my acknowledgement, a burn-on-read message to open, one open, and my own.
fn priority_posts() -> Vec<Post> {
    let c = MAIN;
    let v = [
        post("q-1", c, "ann", -40, "Heads up: the staging database is read-only until the migration finishes.", json!({"metadata": {"priority": {"priority": "important", "requested_ack": false}}})),
        post("q-2", c, "bob", -30, "The release branch is frozen. Do not merge anything without asking me first.", json!({"metadata": {"priority": {"priority": "urgent", "requested_ack": true, "persistent_notifications": true}, "acknowledgements": [{"user_id": uid("ann"), "post_id": "q-2"}, {"user_id": uid("cy"), "post_id": "q-2"}]}})),
        post("q-3", c, "cy", -20, "", json!({"type": "burn_on_read"})),
        post("q-4", c, "dee", -15, "The vault passphrase is on the sticky note, bottom drawer.", json!({"type": "burn_on_read"})),
        post("q-5", c, "tj", -10, "Please confirm you saw the maintenance window.", json!({"metadata": {"priority": {"priority": "", "requested_ack": true}, "acknowledgements": [{"user_id": uid("eli"), "post_id": "q-5"}]}})),
        post("q-6", c, "tj", -5, "My own burn-on-read message.", json!({"type": "burn_on_read", "metadata": {"recipients": [uid("ann")]}})),
        post("q-7", c, "tj", -3, "Everyone has opened this one.", json!({"type": "burn_on_read", "metadata": {"recipients": [uid("ann"), uid("bob"), uid("cy")]}})),
    ];
    v.into_iter().map(|p| serde_json::from_value(p).unwrap()).collect()
}

/// The "latex" scene: formulas in blocks and in text, one with a mistake, and prices that are none.
fn latex_posts() -> Vec<Post> {
    let c = MAIN;
    let v = [
        post("l-1", c, "ann", -40, "The roots of $ax^2 + bx + c = 0$ for $a \\neq 0$:\n\n```latex\nx = \\frac{-b \\pm \\sqrt{b^2-4ac}}{2a}\n```\nand the area is $\\frac{1}{2}ab$, not $\\sqrt[3]{x_i}$ or $\\sum_{i=1}^n i$, for every side.", json!({})),
        post("l-2", c, "bob", -30, "> quoted\n> ```tex\n> \\left(\\begin{array}{c:c} a & b \\\\ \\hdashline c & d \\end{array}\\right) \\xrightarrow{\\;f\\;} \\left\\{\\begin{aligned} u &= \\color{red}{1} \\\\ v &= \\overbrace{x+y}^{n} \\end{aligned}\\right.\n> ```", json!({})),
        post("l-3", c, "cy", -20, "```latex\nf(x) = \\int_{-\\infty}^{\\infty} \\hat f(\\xi)\\,e^{2 \\pi i \\xi x} \\,d\\xi + \\sum_{n=0}^{\\infty} \\frac{f^{(n)}(a)}{n!}(x-a)^n + \\prod_{k=1}^{N} \\left(1 + \\frac{x_k}{y_k}\\right) + \\oint_C \\mathbf{F} \\cdot d\\mathbf{r} + \\iint_D \\left( \\frac{\\partial Q}{\\partial x} - \\frac{\\partial P}{\\partial y} \\right) dA\n```", json!({})),
        post("l-4", c, "dee", -10, "A mistake stays as typed:\n```latex\n\\frac{1}{\n```\nIt costs $5 today and $10 tomorrow. Here $x$ is **bold $y^2$**.", json!({})),
    ];
    v.into_iter().map(|p| serde_json::from_value(p).unwrap()).collect()
}

/// Formatting the other scenes do not have (`format`): headings, lists and tasks, a quote, a wide table, the server's own emoji, a fold.
fn format_posts() -> Vec<Post> {
    let c = MAIN;
    let code: String = (1..=30).map(|n| format!("step_{n}(); // number {n}\n")).collect();
    let v = [
        post("m-1", c, "ann", -50, &format!("A long one, folded:\n\n```rust\n{code}```\nand the end."), json!({})),
        post("m-2", c, "bob", -40, "## Release checklist\n- [x] changelog\n- [ ] screenshots, with a line that is long enough to wrap when the window is narrow, so that its second line shows where it starts\n- [ ] tag\n    1. sign it\n    2. push it\n\n> Nothing ships on a **Friday**.\n> ~~Never~~ Hardly ever.", json!({})),
        post("m-3", c, "cy", -30, "| Platform | Status | Who | Notes |\n|:--|:-:|--:|---|\n| macOS | :shipit: | ann | signed, `arm64` only |\n| Windows | open | bob | waits for a [certificate](https://example.com/) |\n| Linux | **done** | cy | .deb and AppImage |", json!({})),
        post("m-4", c, "dee", -20, "Our own emoji in a line :shipit: beside :tada: and at the end :partyduck:", json!({"metadata": {"reactions": [{"user_id": uid("eli"), "post_id": "m-4", "emoji_name": "partyduck"}, {"user_id": ME, "post_id": "m-4", "emoji_name": "shipit"}]}})),
        post("m-5", c, "eli", -10, ":partyduck: :shipit:", json!({})),
    ];
    v.into_iter().map(|p| serde_json::from_value(p).unwrap()).collect()
}

/// A few messages of other channels for the Saved window.
pub fn saved_posts() -> Vec<Post> {
    let v = [
        post("p-s1", "c-design", "jo", -3000, "The spacing scale is 4, 8, 12, 16, 24. Anything else needs a reason.", json!({})),
        post("p-s2", "c-releases", "bob", -2000, "Release checklist:\n\n1. Hostile review of the diff\n2. Changelog and docs\n3. Tag and sign", json!({})),
        post("p-s3", MAIN, "ivy", -1400, "Throughput after the change (640x360):", json!({})),
    ];
    v.into_iter().map(|p| serde_json::from_value(p).unwrap()).collect()
}

/// A generated 96x96 team icon: a diagonal gradient with a white star-ish diamond.
pub fn team_icon() -> Rgba {
    let w = 96usize;
    let mut data = vec![255u8; w * w * 4];
    for y in 0..w {
        for x in 0..w {
            let i = (y * w + x) * 4;
            let diamond = x.abs_diff(48) + y.abs_diff(48) < 26;
            let (r, g, b) = if diamond { (255, 255, 255) } else { (200 - (y * 90 / w) as u8, 40 + (x * 60 / w) as u8, 70 + (x * 120 / w) as u8) };
            data[i..i + 3].copy_from_slice(&[r, g, b]);
        }
    }
    Rgba { width: w, height: w, data }
}

/// A generated 640x360 chart (so no file is needed): a gradient with a few bars.
pub fn chart() -> Rgba {
    let (w, h) = (640usize, 360usize);
    let mut data = vec![255u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            let bar = (x / 64) % 2 == 0 && x % 64 > 8 && y > h - 40 - (x / 64) * 28 && y < h - 20;
            let (r, g, b) = if bar { (70, 130, 220) } else { (24 + (y * 30 / h) as u8, 30 + (x * 24 / w) as u8, 48 + (y * 40 / h) as u8) };
            data[i..i + 3].copy_from_slice(&[r, g, b]);
        }
    }
    Rgba { width: w, height: h, data }
}

/// Everything the app needs to look like a signed-in session, in the order the worker would send it.
pub fn events(scene: &str) -> Vec<Evt> {
    let emoji = |id: &str, name: &str, by: &str| crate::custom_emoji::Emoji { id: id.into(), name: name.into(), creator_id: uid(by) };
    vec![
        Evt::Me(me()),
        Evt::Teams(teams()),
        Evt::TeamsOrderRead(Some(String::new())),
        Evt::Caps(crate::priority::Caps::parse(&json!({"PostPriority": "true", "PostAcknowledgements": "true", "AllowPersistentNotifications": "true", "PersistentNotificationIntervalMinutes": "5", "EnableBurnOnRead": "true", "FeatureFlagBurnOnRead": "true", "BurnOnReadDurationSeconds": "600", "EnableConfirmNotificationsToChannel": "true", "EnableLatex": "true", "EnableInlineLatex": "true"}))),
        Evt::Names(names()),
        Evt::Channels(team_id().into(), channels()),
        Evt::Members(team_id().into(), members(), std::time::Instant::now()),
        Evt::Favs(Ok(favorites())),
        Evt::Statuses(statuses()),
        Evt::Flags(Ok(vec!["p-s1".into(), "p-s2".into(), "p-s3".into()])),
        Evt::Picture(Key::Picture(CHART.into()), Ok(chart())),
        Evt::Picture(Key::TeamIcon("t-america".into(), 1), Ok(team_icon())),
        Evt::CustomEmoji(Ok(if matches!(scene, "format" | "emojis") { vec![emoji("e-duck", "partyduck", "ann"), emoji("e-ship", "shipit", "tj"), emoji("e-long", "a_very_long_emoji_name_that_somebody_thought_was_a_good_idea_64ch", "bob")] } else { vec![] })),
        // the "rich" scenes end the channel at the first posts, so the code, table, card and picture are in view instead of scrolled away
        Evt::Posts(MAIN.into(), if matches!(scene, "priority2" | "confirmburn") { priority_posts() } else if scene == "latex" { latex_posts() } else if matches!(scene, "format" | "emojis") { format_posts() } else { posts().into_iter().take(match scene { "rich" => 8, "rich2" => 10, "rich3" => 14, _ => usize::MAX }).collect() }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[cfg(unix)]
    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
    }

    #[test]
    #[cfg(unix)] // the test paths are Unix-style
    fn screenshot_variables_are_checked() {
        assert_eq!(Shot::parse(env(&[])), Ok(None));
        let p = [("MATTERLESS_SCREENSHOT", "/tmp/a.png")];
        let s = Shot::parse(env(&p)).unwrap().unwrap();
        assert_eq!((s.scene, s.size, s.theme, s.hover, s.scale), ("main", (1280.0, 800.0), Theme::Dark, None, 1.0));
        let all = [("MATTERLESS_SCREENSHOT", "/tmp/a.png"), ("MATTERLESS_SCREENSHOT_SCENE", "settings"), ("MATTERLESS_SCREENSHOT_SIZE", "900x600"), ("MATTERLESS_THEME", "light"), ("MATTERLESS_SCREENSHOT_HOVER", "30,70"), ("MATTERLESS_SCREENSHOT_SCALE", "2")];
        let s = Shot::parse(env(&all)).unwrap().unwrap();
        assert_eq!((s.scene, s.size, s.theme, s.hover, s.scale), ("settings", (900.0, 600.0), Theme::Light, Some((30.0, 70.0)), 2.0));
        for bad in [("MATTERLESS_SCREENSHOT", "rel.png"), ("MATTERLESS_SCREENSHOT", "/tmp/a.jpg"), ("MATTERLESS_SCREENSHOT", "/tmp/png")] {
            assert!(Shot::parse(env(&[bad])).is_err(), "{bad:?}");
        }
        for bad in [("MATTERLESS_SCREENSHOT_SCENE", "nope"), ("MATTERLESS_SCREENSHOT_SIZE", "10x10"), ("MATTERLESS_SCREENSHOT_SIZE", "big"), ("MATTERLESS_THEME", "pink"), ("MATTERLESS_SCREENSHOT_HOVER", "a,b"), ("MATTERLESS_SCREENSHOT_SCALE", "9")] {
            assert!(Shot::parse(env(&[p[0], bad])).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn fixtures_are_consistent() {
        let ch = channels();
        assert!(ch.len() >= 25);
        let ids: HashSet<_> = ch.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids.len(), ch.len(), "channel ids are unique");
        assert!(ids.contains(MAIN));
        for kind in ["O", "P", "D", "G"] {
            assert!(ch.iter().any(|c| c.kind == kind), "no channel of kind {kind}");
        }
        assert_eq!(ch.iter().filter(|c| c.kind == "D").count(), 10);
        assert_eq!(ch.iter().filter(|c| c.kind == "G").count(), 2);
        let who: HashSet<_> = statuses().into_iter().map(|s| s.1).collect();
        assert_eq!(who.len(), 4, "every presence is there: {who:?}");
        assert!(members().iter().all(|m| ids.contains(m.channel_id.as_str())));
        assert!(favorites().iter().all(|f| ids.contains(f.as_str())));
        let p = posts();
        assert!(p.len() >= 35 && p.windows(2).all(|w| w[0].create_at <= w[1].create_at));
        assert!(p.iter().any(|p| p.message.contains("```")) && p.iter().any(|p| p.message.contains("|---|")));
        assert!(p.iter().any(|p| !p.metadata.embeds.is_empty()), "a link preview card");
        assert!(p.iter().any(|p| !p.metadata.files.is_empty()) && p.iter().any(|p| !p.metadata.reactions.is_empty()));
        assert!(p.iter().any(|p| p.reply_count == 3 && p.id == ROOT) && thread_posts().len() == 4);
        let c = chart();
        assert_eq!(c.data.len(), c.width * c.height * 4);
    }

    #[test]
    fn dm_names_name_the_other_person() {
        for c in channels().iter().filter(|c| c.kind == "D") {
            let (a, b) = c.name.split_once("__").unwrap();
            assert_eq!(a, ME);
            assert!(names().iter().any(|n| n.0 == b), "{b} has a name");
        }
    }
}
