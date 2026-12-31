// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes
#![forbid(unsafe_code)]
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")] // no console window behind a Start-menu launch

mod a11y;
mod about;
mod admin;
mod around;
mod attach;
mod autocomplete;
mod away;
mod boot;
mod bookmarks;
mod botpost;
mod cards;
mod api;
mod channels;
mod details;
mod dialog;
mod audio;
mod commands;
mod custom_status;
mod complete;
mod embeds;
mod social;
mod spell;
mod signin_window;
mod sso;
mod custom_emoji;
mod custom_theme;
mod dates;
#[cfg_attr(not(any(test, feature = "demo")), path = "demo_off.rs")]
mod demo;
mod autostart;
mod desktop;
mod tray;
#[cfg(target_os = "linux")]
mod launcher;
#[cfg(target_os = "linux")]
mod wlidle;
mod dm;
mod emoji;
mod emoji_admin;
mod extlink;
#[cfg_attr(target_os = "macos", allow(dead_code))] // macOS has LaunchServices; the module is built there so its tests run
mod instance;
mod interact;
mod categories;
mod rowmenu;
mod favorites;
mod highlight;
mod helper;
mod helper_proto;
mod latex;
#[allow(dead_code)] // one half is for the helper
mod latex_proto;
mod history;
mod files;
mod forward;
mod markdown;
mod massmention;
mod media;
mod merge3;
mod motion;
mod mediathreads;
mod navigate;
mod navkeys;
mod notify;
mod offline;
mod offline_dir;
mod offline_key;
mod offline_ui;
mod osprefs;
mod outbox;
mod settings;
mod sidebar;
mod tether;
mod serverprefs;
mod servers;
mod servers_live;
mod missed;
mod notifprefs;
mod player;
mod priority;
mod recall;
mod recent;
mod search;
mod searchq;
mod permalink;
mod picker;
mod post_view;
mod preview;
mod posts;
mod proto;
mod format;
mod forms;
mod forms_ui;
mod icons;
mod jumbo;
mod kit;
mod composer;
mod pdf;
mod pdf_proto;
mod pdf_text;
mod pdf_view;
mod pics;
mod pins;
mod savedlist;
mod scheduled;
mod profile;
mod security;
mod unread;
mod store;
mod switcher;
mod sync;
mod teams;
mod teamadd;
mod teamdlg;
mod text;
mod linkguard;
mod drafts;
mod draftsync;
mod threads;
mod video;
#[allow(dead_code)] // one half is for the helper
mod video_proto;
mod widgets;
mod webplayer;
mod update;
mod userdirs;
mod update_download;
mod update_install;
mod update_key;
mod update_ui;
mod worker;
mod drain;
mod drain_media;
mod drain_misc;
mod drain_posts;
mod drain_session;
mod drain_windows;
mod ui_apply;
mod ui_center;
mod ui_compose;
mod ui_frame;
mod ui_login;
mod ui_rail;
mod ui_sidebar;
mod ui_thread;
mod ui_windows;
mod viewers;
mod wsproxy;
use ui_frame::FrameActs;
#[cfg(test)]
mod perfbench;
#[cfg(test)]
mod testhttp;
#[cfg(test)]
mod testserver;
mod rowcache;
mod youtube;
use api::*;
use attach::{Att, Dest};
use autocomplete::{Remote, Word, comp_keys, comp_list};
use custom_status::State as CStatState;
use details::Details;
use categories::{CatState, SideActs};
use favorites::FavState;
use files::State as FileState;
use notifprefs::NotifState;
use pics::{Anim, NEW_AVATARS, PicState, Want};
use pins::PinState;
use proto::{Cmd, Evt, Key};
use search::{PostSearch, SearchRow};
use post_view::{PostAction, PostView, clean_name, clean_to, draw_notice, draw_post, row_id, skip_row};
use posts::{ReactionTracker, apply_delete, apply_edit, apply_reaction, apply_reply, channel_posts, edit_failure_message, gap_survivors, merge_posts, oldest_id, reconcile, set_message};
use threads::ThreadsState;
use profile::ProfileState;
use unread::UnreadState;
use worker::{Out, worker};
use settings::{Settings, pal};
/// The channel header's icon button size and the room kept for the purpose beside the icons.
const HEADER_BTN: f32 = 28.0;
const HEADER_PURPOSE_MIN: f32 = 140.0;
use icons::Icon;
use sidebar::{Glyph, Presence, RowArt, RowFlags, SIDEBAR_FOOT, SIDEBAR_HEAD, section, sidebar_row};
use widgets::{avatar, avatar_at, avatar_color, avatar_texture, day_divider, field, initials, new_messages_line};
use store::Config;
use switcher::Switcher;
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Margin, RichText, Sense, Stroke, StrokeKind, vec2};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
};

/// Largest file we upload (the server has its own limit, 100 MB by default, and says so if it is lower).
const MAX_UPLOAD: u64 = 50 << 20;
/// At most this many files go with one message (the server's limit is 10).
const MAX_ATTACH: usize = 10;
/// What the emoji picker was opened for.
enum PickFor {
    /// The icon of the bookmark in the open dialog (`bookmarks.rs`).
    Bookmark,
    /// A reaction on this post.
    Reaction(String),
    /// The custom status window's emoji.
    Status,
    /// The text of the channel box or the thread box (spec 062).
    Box { thread: bool },
}

/// A file's name for the server: just the last path part, never a directory.
fn upload_name(p: &std::path::Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).filter(|n| !n.is_empty()).unwrap_or_else(|| "file".into())
}

/// The fonts: bundled Inter first, then whatever egui's built-in fallbacks and the operating system's font lookup (eframe's
/// `system_fonts`, which with epaint's `color_fonts` feature also finds the system's color emoji font) provide.
fn font_definitions() -> egui::FontDefinitions {
    // Inter is bundled (SIL OFL, see assets/Inter-LICENSE.txt); egui renders the variable font at its default weight.
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("inter".into(), std::sync::Arc::new(egui::FontData::from_static(include_bytes!("../assets/InterVariable.ttf"))));
    if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        f.insert(0, "inter".into());
    }
    fonts
}

fn theme(ctx: &egui::Context) {
    ctx.set_fonts(font_definitions());
    ctx.add_texture_loader(std::sync::Arc::new(custom_emoji::Loader)); // server emoji in message text
    let _ = egui_commonmark_backend::misc::HIGHLIGHT.set(highlight::job); // (only the first call counts)
    let _ = egui_commonmark_backend::misc::BLOCK.set(latex::block);
    let _ = egui_commonmark_backend::misc::HANG.set(latex::hang_of);
    let _ = egui_commonmark_backend::misc::LINK_STYLE.set(markdown::mention_style);
    ctx.options_mut(|o| o.zoom_with_keyboard = false); // Settings > Text size is the zoom
    set_visuals(ctx, &[Settings::default(), Settings::default()]);
    ctx.all_styles_mut(|s| s.url_in_tooltip = true); // hovering a link shows where it really goes
}

/// Installs both of egui's looks, for a dark and a light system (usually of the same theme); which one is used follows `ctx.theme()` (see
/// `main_ui`). Returns the palettes of the two.
fn set_visuals(ctx: &egui::Context, of: &[Settings; 2]) -> [settings::Scheme; 2] {
    [(egui::Theme::Dark, &of[0]), (egui::Theme::Light, &of[1])].map(|(slot, s)| {
        let light = match s.theme_preference() {
            egui::ThemePreference::System => slot == egui::Theme::Light,
            fixed => fixed == egui::ThemePreference::Light,
        };
        let scheme = s.scheme(light);
        ctx.set_visuals_of(slot, scheme.visuals(light));
        scheme
    })
}

/// How the drain loop's gate sees an event.
fn ev_kind(e: &Evt) -> boot::Ev {
    match e {
        Evt::Attempt(n) => boot::Ev::Attempt(*n),
        Evt::Stored(_) => boot::Ev::Stored,
        Evt::Update { .. } | Evt::UpdateStaged(..) | Evt::ServerUnread(..) | Evt::ServerPost(_) | Evt::ServerEnded(..) | Evt::ServerLost(..) | Evt::LogoutFailed(_) => boot::Ev::Always,
        Evt::Me(_) | Evt::Teams(_) | Evt::Offline { .. } | Evt::ResumeFailed { .. } | Evt::SsoOptions(_) | Evt::Err(_) => boot::Ev::Attempted,
        _ => boot::Ev::Other,
    }
}

/// The host part of a server address, for "Signing in to <host>…".
fn boot_host(url: &str) -> String {
    let u = url.trim().trim_start_matches("https://").trim_start_matches("http://");
    u.split('/').next().unwrap_or(u).to_string()
}

/// A direct channel is named "<id>__<id>"; return the id that isn't mine (mine if it's a note-to-self).
fn dm_other<'a>(name: &'a str, me: &'a str) -> Option<&'a str> {
    let mut ids = name.split("__");
    let (a, b) = (ids.next()?, ids.next()?);
    Some(if a == me { b } else { a })
}

/// Indexes of `labels` matching `query` (case-insensitive substring), prefix matches first, at most `limit`.
fn filter(labels: &[String], query: &str, limit: usize) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    let mut hits: Vec<usize> = (0..labels.len()).filter(|&i| labels[i].to_lowercase().contains(&q)).collect();
    hits.sort_by_key(|&i| !labels[i].to_lowercase().starts_with(&q));
    hits.truncate(limit);
    hits
}

/// How long "is typing" stays after the last sign of it (the server sends one about every 5 seconds while someone types).
const TYPING_SHOWN: f64 = 6.0;

/// "alice is typing…", "alice and bob are typing…", "Several people are typing…".
fn typing_line(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [a] => format!("{a} is typing…"),
        [a, b] => format!("{a} and {b} are typing…"),
        _ => "Several people are typing…".into(),
    }
}

/// A remembered id from the settings file, or empty if it is not a well-formed id.
fn remembered_id(s: &str) -> String {
    if api::safe_id(s).is_ok() { s.to_string() } else { String::new() }
}

/// The team to open at sign-in: the remembered one if I am still in it, else the first.
fn pick_team(last: &str, teams: &[Team]) -> usize {
    teams.iter().position(|t| t.id == last).unwrap_or(0)
}

/// The channel to open when a team's list arrives: the remembered one if it is still there, else "town-square" (as Mattermost does).
fn pick_channel(last: Option<&str>, channels: &[Channel]) -> Option<String> {
    last.and_then(|l| channels.iter().find(|c| c.id == l)).or_else(|| channels.iter().find(|c| c.kind == "O" && c.name == "town-square")).map(|c| c.id.clone())
}

/// Whether a notification click belongs to the account that is signed in now.
fn click_applies(clicked_user: &str, my_id: &str) -> bool {
    !my_id.is_empty() && clicked_user == my_id
}

/// The channel to switch to from `current` among `ids` (id, has unread) in sidebar order, wrapping around; None if there is nowhere to go.
fn step_target(ids: &[(String, bool)], current: Option<&str>, forward: bool, unread_only: bool) -> Option<String> {
    let n = ids.len();
    let at = current.and_then(|c| ids.iter().position(|(id, _)| id == c));
    (1..=n)
        .map(|k| match (at, forward) {
            (Some(i), true) => (i + k) % n,
            (Some(i), false) => (i + n - k % n) % n,
            (None, true) => k - 1,
            (None, false) => n - k,
        })
        .find(|&j| ids[j].0.as_str() != current.unwrap_or("") && (!unread_only || ids[j].1))
        .map(|j| ids[j].0.clone())
}


/// An open thread in the right-hand panel.
struct Thread {
    root: String,
    channel: String,
    posts: Vec<Post>,
    draft: String,
    /// Files waiting to go with the reply (spec 058).
    attachments: Vec<Att>,
    /// Shown in the panel when the thread could not be loaded.
    error: String,
    /// How many posts to keep when asking the server, and whether it left older replies out ("Load earlier replies" raises the cap).
    cap: usize,
    cut: bool,
    /// The fetch hit its page limit: the newest replies are not loaded.
    newest_missing: bool,
    /// The thread from its start, while it is read page by page (`permalink::fetch_thread`).
    filling: Option<Vec<Post>>,
}

const MAX_POSTS: usize = 500;
/// "Load earlier messages" stops offering more once this many are held (10 000 posts cost about 240 MB); reopening the channel starts from the latest again.
const HISTORY_MAX: usize = 3000;
/// A time (ms) in the time zone times are shown in.
fn when(ms: i64) -> Option<jiff::ZonedDateTime> {
    Some(jiff::Timestamp::from_millisecond(ms).ok()?.to_zoned_datetime(dates::here()))
}

/// By channel id: the message total as last known and the mentions waiting.
type UnreadCounts = HashMap<String, (i64, i64)>;

struct App {
    tx: Sender<Cmd>,
    rx: Receiver<Evt>,
    /// The sign-in form: what is typed in it, and an attempt on its way.
    login: ui_login::Form,
    logged_in: bool,
    /// Start-up phase: the splash instead of the login form while a saved sign-in is restored (spec 068).
    boot: boot::Boot,
    /// Number of the newest sign-in attempt, and of the one whose events the worker is delivering now (`Evt::Attempt`).
    gate: boot::Gate,
    /// Links from outside the app.
    ext: extlink::State,
    /// Something typed would be lost by quitting: read by the macOS quit hook, outside any frame.
    quit_hold: Arc<AtomicBool>,
    me: Option<Me>,
    teams: Vec<Team>,
    team: usize,
    channels: sidebar::Tracked<Vec<Channel>>,
    current: Option<String>,
    posts: Vec<Post>,
    names: sidebar::Tracked<HashMap<String, String>>,
    /// People whose account is deactivated, as far as their record was read (`dm.rs`).
    deactivated: HashSet<String>,
    /// User names to ask the server for.
    lookups: drain_misc::Lookups,
    draft: String,
    status: String,
    /// The last status line that reports a success (`notice`), so it is not drawn as an error.
    ok_status: String,
    switcher: Option<Switcher>,
    /// "Filter by unread" (Cmd+Shift+U): the sidebar lists only unread channels and the open one. This session only, like the web app.
    unread_only: bool,
    /// channel id -> (unread messages, mentions)
    unread: sidebar::Tracked<HashMap<String, (i64, i64)>>,
    token_login: bool,
    ctx: egui::Context,
    /// Demo mode (`MATTERLESS_DEMO`): offline, fixture data, nothing stored (see `demo`).
    demo: Option<demo::Run>,
    thread: Option<Thread>,
    /// What the message list holds of the open channel, and how it is laid out.
    list: around::List,
    /// The thread panel, beside the open thread itself (`App::thread`).
    panel: ui_thread::Panel,
    /// Messages I sent, for Ctrl+Up / Ctrl+Down (memory only).
    recall: recall::Recall,
    /// Desktop notifications on/off (saved in the config).
    alerts: bool,
    settings: Settings,
    /// The Settings window, with the tab it shows; `None` when closed.
    settings_open: Option<settings::Tab>,
    admin: admin::AdminState,
    /// Which theme egui was last set up for, and its palettes (dark, light).
    applied_theme: Option<([settings::Look; 2], [settings::Scheme; 2])>,
    /// The locale as the environment gives it, read once.
    lang: String,
    /// Where I was when the app was last used, and when that is saved.
    last: store::Last,
    /// The message search, and the last searches.
    find: search::State,
    last_notified: HashMap<String, f64>,
    window_focused: bool,
    /// The badge label last sent to the title and the app icon, and whether the window was focused then (see `desktop::badge_due`).
    badge: String,
    badge_focused: bool,
    tray: tray::State,
    md: std::cell::RefCell<egui_commonmark::CommonMarkCache>,
    prepared: std::cell::RefCell<HashMap<String, post_view::Prepared>>,
    /// How messages name people and channels, and the question before a link that hides where it goes.
    links: linkguard::Links,
    /// Unsent text, beside what is in the open box (`App::draft`).
    drafts: drafts::State,
    /// What the server holds of my drafts (see `draftsync`).
    dsync: draftsync::SyncState,
    /// To tell what arrived while the connection was down.
    missed: missed::Missed,
    /// The pictures held, and what this frame asks for.
    pics: pics::Pics,
    /// What plays or is shown larger: the picture viewer, the video player and the YouTube one.
    media: viewers::State,
    /// Editing messages: the open editor, and what is kept of others.
    edit: history::Edit,
    /// The Forward or custom reminder window.
    post_dlg: Option<forward::PostDlg>,
    sched: scheduled::State,
    history: history::HistoryState,
    /// The emoji picker for a reaction: (post id, search text, needs focus).
    picker: Option<(PickFor, String, bool)>,
    /// The About window is open, and the logo picture it and the login screen show.
    about: bool,
    logo: Option<egui::TextureHandle>,
    /// The list of channels: its windows, and when it is read again.
    chan: channels::State,
    dm: Option<dm::DmDlg>,
    /// The channel details window, and the number of the last load asked for.
    details: Option<Details>,
    details_seq: u64,
    /// A changed "collapsed reply threads" choice, waiting until no window or editor would be closed by applying it.
    crt_owed: Option<bool>,
    /// Pinned and saved messages: saved ids, the two list windows, requests in flight.
    pins: PinState,
    /// Channel bookmarks: the lists kept, the dialog.
    bm: bookmarks::State,
    /// Saving, opening and listing received files (spec 054).
    fl: FileState,
    /// Collapsed reply threads: the list window, unread count, follow states.
    threads: ThreadsState,
    profile: ProfileState,
    security: security::SecurityState,
    fav: FavState,
    rows: rowmenu::RowState,
    sp: serverprefs::PrefsState,
    cats: CatState,
    /// The sidebar's sorted rows (`sidebar.rs`).
    row_cache: std::cell::RefCell<sidebar::RowCache>,
    /// Notification settings: mine, per channel, and the dialog (spec 043).
    notif: NotifState,
    /// The "New messages" line and "Mark as unread" of the open channel (spec 028).
    unread_state: UnreadState,
    /// A jump to a message in progress (link, search result, pinned or saved message).
    jump: Option<permalink::Jump>,
    visits: navkeys::Visits,
    /// The windows of teams, and what is known of the teams that are not open.
    team_state: teams::State,
    /// The files waiting to go with messages (those of the open thread are in `Thread`).
    attach: attach::State,
    /// Answers of the file picker and of picture pastes (spec 058).
    attach_tx: std::sync::mpsc::Sender<attach::Done>,
    attach_rx: Receiver<attach::Done>,
    /// Who is there, and who is typing.
    who: drain_misc::Who,
    /// Custom status and timed Do Not Disturb (spec 051).
    cstat: CStatState,
    /// My recently used emoji.
    recent: recent::State,
    /// Settings changed by a live preference event and not yet written, and when the last such write went (see `flush_prefs`).
    prefs_dirty: bool,
    prefs_saved_at: f64,
    /// The question before a message to everybody.
    mass: massmention::State,
    /// The suggestion list of the message boxes.
    comp: autocomplete::State,
    /// The server's custom emoji and their pictures (spec 037).
    custom: custom_emoji::State,
    /// The "Custom emoji" window, while open.
    emoji_mgr: Option<emoji_admin::Manage>,
    /// An emoji upload or delete is on its way (kept here: closing the window does not end it).
    emoji_busy: bool,
    /// Slash commands of this team and the answer of the last one (spec 033).
    cmdst: commands::State,
    interact: interact::State,
    /// The two message boxes (0 the channel's, 1 the reply's) beside their text.
    boxes: composer::Boxes,
    reactions_in_flight: ReactionTracker,
    /// What the server offers for priority and burn-on-read.
    caps: priority::Caps,
    send: priority::SendState,
    burn: priority::BurnState,
    /// The saved copy of recent messages (spec 079).
    offline: offline_ui::State,
    /// What is known of deleted messages in the open channel.
    dels: drain_posts::Deletes,
    frame: u64,
    /// Live connection attempts in a row that failed; the banner shows from `desktop::FAILS_BEFORE_BANNER` on.
    ws_fails: u32,
    /// Last new message in the open channel, read out by screen readers (`a11y::announce`).
    announce: (String, String),
    announce_flip: bool,
    /// Time of the last `logic` call, to advance `now` while the window is hidden (egui's clock stands still then).
    last_tick: std::time::Instant,
    /// egui's time then: `unseen_tick`.
    last_tick_at: f64,
    /// Sender for events from desktop callbacks (a clicked notification).
    events: Out,
    /// The update check: the offer on screen, the schedule, the saved time and skipped version (`update.rs`, `update_ui.rs`).
    update: update::State,
    /// Seconds since start, refreshed each frame (egui clock).
    now: f64,
    /// Normalized server URL of the signed-in session (keychain key).
    server: String,
    /// The other servers (spec 077).
    servers: servers::State,
}

/// The `PostView` of the message list and of the thread panel. A macro and not a method: the thread panel holds `&mut self.thread` while
/// it draws, so only a field-by-field borrow of the rest of `App` is allowed. `modal_open`: a modal window is open (the list asks again
/// when it draws, the thread panel passes the value from the start of the frame); `inline_ok` and `inline`: the YouTube card that plays in
/// place (the main list only).
macro_rules! post_view {
    ($app:ident, $modal_open:expr, $inline_ok:expr, $inline:expr) => {
        PostView { twelve: $app.settings.is_12h(&$app.lang), always_time: $app.settings.always_timestamps, names: &$app.names, me: $app.me.as_ref().map_or("", |m| m.id.as_str()), md: &$app.md, prepared: &$app.prepared, known: &$app.links.known, known_gen: $app.links.known_gen, guard: &$app.links.guard, avatars: &$app.pics.avatars, want_avatars: &$app.pics.want_avatars, files: &$app.pics.files, want_files: &$app.pics.want_files, now: $app.now, video_len: &$app.pics.video_len, video_ok: $app.pics.video_ok, seen_files: &$app.pics.seen_files, previews: &$app.pics.preview_ok, custom: &$app.custom, status: &$app.cstat, my_status: custom_status::shown_of($app.me.as_ref()), editing: &$app.edit.open, flags: &$app.pins.flags, recent: &$app.recent.top, modal_open: $modal_open, rights: &$app.history.rights, permalink: permalink::parts(&$app.server, $app.teams.get($app.team)), reveal: $app.jump.as_ref().and_then(|j| j.mark($app.now)), inline_ok: $inline_ok, inline: $inline, lean: false, burn: &$app.burn, caps: &$app.caps, busy: &$app.interact.busy, channels: &$app.channels, reply_drafts: &$app.panel.drafts }
    };
}
pub(crate) use post_view as view_of; // for `pins.rs`, declared before the macro (the module `post_view` has the same name)

/// Most ids sent in one name lookup, most waiting for the next one, and most remembered as already asked (a hostile server can invent
/// user ids in live events: none of these may grow without bound).
/// Most file ids kept in `BurnState::files`.
const BURN_FILES_MAX: usize = 5000;
/// Most burn-on-read messages in `BurnState::opened` before no more of my own are added (500 opened ones always fit).
const OWN_BURNS_MAX: usize = 1000;

/// Longest status line kept (characters); server error text is cut shorter, at `api::ERR_MAX`.
const STATUS_MAX: usize = 600;
const LOOKUP_BATCH: usize = 200;
const LOOKUP_PENDING: usize = 1000;
const LOOKUP_ASKED: usize = 5000;

/// Note that `id` should be looked up: false when it already was asked, or when too many wait (it is then not marked asked, so a later
/// sighting retries). A full `asked` set is emptied (callers skip ids whose name is known).
fn admit_lookup(asked: &mut HashSet<String>, pending: &mut Vec<String>, id: &str) -> bool {
    if pending.len() >= LOOKUP_PENDING || asked.contains(id) {
        return false;
    }
    if asked.len() >= LOOKUP_ASKED {
        asked.clear();
    }
    asked.insert(id.to_string());
    pending.push(id.to_string());
    true
}

impl App {
    fn new(ctx: egui::Context, ext_inbox: extlink::Inbox, demo: Option<demo::Run>) -> Self {
        theme(&ctx);
        let mut app = Self::with_config(ctx, ext_inbox, Config::load(), demo.is_none());
        app.demo = demo;
        store::to_forget().iter().for_each(|s| app.forget_saved(s));
        if app.demo.is_some() {
            app.demo_start(app.events.0.clone());
        }
        app
    }

    /// A fresh app for the server `cfg` names: at start-up, and on every switch of server (`servers`). `live`: not in demo mode.
    /// (Over 100 lines because it names every field of `App`, one a line.)
    fn with_config(ctx: egui::Context, ext_inbox: extlink::Inbox, cfg: Config, live: bool) -> Self {
        let (ctx_tx, rx) = std::sync::mpsc::sync_channel(worker::EVT_QUEUE);
        let (tx, cmd_rx) = channel();
        let (attach_tx, attach_rx) = channel();
        let out = Out(ctx_tx, ctx.clone(), None);
        let out2 = out.clone();
        let logo = about::logo_image().map(|i| ctx.load_texture("logo", i, egui::TextureOptions::LINEAR));
        if live {
            attach::clean_stale(); // pasted pictures of an earlier run
            thread::spawn(move || worker(cmd_rx, out));
            thread::spawn(files::sweep_stale);
            offline_ui::tidy(&cfg, offline_key::settle);
        } // demo: no worker, so every command is dropped (its receiver goes away here)
        ctx.set_theme(cfg.settings.theme_preference()); // the first frame's background is the saved theme's, not a white flash
        if cfg.stay_signed_in && !cfg.server.is_empty() && store::storage() != store::Storage::Off {
            // the keychain can take a moment (or ask for a password): never on the thread that paints the first frame
            let (out, server, copies) = (out2.clone(), cfg.server.clone(), live && cfg.settings.offline_copy);
            thread::spawn(move || {
                let token = store::token_get(&server);
                if copies {
                    let _ = offline_key::settle(); // (`on_stored` asks whether there is a copy; a failure is told after the sign-in)
                }
                out.send(Evt::Stored(token));
            });
        }
        let mut app = Self {
            tx,
            rx,
            // never record a "stay signed in" that nothing will honour (`stay`)
            login: ui_login::Form { url: cfg.server.clone(), user: cfg.username, stay: cfg.stay_signed_in && store::storage() != store::Storage::Off, use_token: cfg.token_login, ..Default::default() },
            logged_in: false,
            gate: Default::default(),
            boot: boot::Boot::new(cfg.stay_signed_in && !cfg.server.is_empty() && store::storage() != store::Storage::Off),
            ext: extlink::State { inbox: ext_inbox, ..Default::default() },
            quit_hold: Default::default(),
            me: None,
            teams: vec![],
            team: 0,
            channels: Default::default(),
            current: None,
            posts: vec![],
            names: Default::default(),
            deactivated: Default::default(),
            lookups: Default::default(),
            draft: String::new(),
            status: String::new(),
            switcher: None,
            unread_only: false,
            unread: Default::default(),
            token_login: cfg.token_login,
            ctx,
            demo: None,
            thread: None,
            list: around::List { cap: MAX_POSTS, at_bottom: true, ..Default::default() },
            panel: Default::default(),
            recall: Default::default(),
            md: Default::default(),
            prepared: Default::default(),
            links: Default::default(),
            drafts: drafts::State { store: cfg.drafts, ..Default::default() },
            dsync: Default::default(),
            missed: Default::default(),
            pics: pics::Pics { video_ok: video::helper_path().is_some(), ..Default::default() },
            media: Default::default(),
            edit: Default::default(),
            post_dlg: None,
            sched: Default::default(),
            history: Default::default(),
            ok_status: String::new(),
            picker: None,
            find: search::State { recent: searchq::clean_recent(cfg.recent_searches), owner: cfg.recent_owner, ..Default::default() },
            about: false,
            logo,
            chan: channels::State { fetched_at: -1000.0, refreshed_at: -100.0, ..Default::default() },
            dm: None,
            details: None,
            details_seq: 0,
            crt_owed: None,
            pins: PinState::default(),
            bm: Default::default(),
            fl: FileState::default(),
            threads: ThreadsState::default(),
            profile: ProfileState::default(),
            security: Default::default(),
            fav: FavState::default(),
            rows: Default::default(),
            sp: Default::default(),
            cats: CatState::default(),
            row_cache: Default::default(),
            notif: NotifState::default(),
            unread_state: UnreadState::default(),
            jump: None,
            visits: Default::default(),
            team_state: teams::State { unread_asked: -1000.0, ..Default::default() },
            attach: Default::default(),
            attach_tx,
            attach_rx,
            recent: recent::State { top: recent::top(&[], 3), saved_at: -100.0, ..Default::default() },
            prefs_dirty: false,
            prefs_saved_at: -100.0,
            who: drain_misc::Who { presence_asked: -1000.0, typing_sent: (String::new(), -100.0), ..Default::default() },
            cstat: CStatState::default(),
            mass: Default::default(),
            comp: Default::default(),
            custom: Default::default(),
            emoji_mgr: None,
            emoji_busy: false,
            cmdst: Default::default(),
            interact: Default::default(),
            boxes: Default::default(),
            reactions_in_flight: ReactionTracker::default(),
            caps: Default::default(),
            send: Default::default(),
            burn: Default::default(),
            dels: Default::default(),
            offline: offline_ui::State { user: remembered_id(&cfg.offline_user), ..Default::default() },
            frame: 0,
            ws_fails: 0,
            announce: Default::default(),
            announce_flip: false,
            last_tick: std::time::Instant::now(),
            last_tick_at: -1.0,
            events: out2,
            update: update::State { active: update::enabled(), last_check: cfg.last_check, skipped: cfg.skipped_version, seen: cfg.update_seen, next_at: Some(std::time::Instant::now() + std::time::Duration::from_secs(update::delay(cfg.last_check, store::unix_now()))), install: if std::env::args_os().any(|a| a == update_install::FAILED_FLAG) { update::Install::Failed(update_install::FAILED_LINE.into()) } else { update::Install::Idle }, ..Default::default() },
            alerts: cfg.notifications,
            settings: cfg.settings,
            settings_open: None,
            admin: Default::default(),
            applied_theme: None,
            lang: settings::system_lang(),
            last: store::Last { team: remembered_id(&cfg.last_team), channels: cfg.last_channels.iter().filter(|(t, c)| api::safe_id(t).is_ok() && api::safe_id(c).is_ok()).take(50).map(|(t, c)| (t.clone(), c.clone())).collect(), restore: true, saved_at: -100.0, ..Default::default() },
            last_notified: HashMap::new(),
            window_focused: true,
            badge: String::new(), // the window opens as plain "matterless"
            badge_focused: false,
            tray: Default::default(),
            now: 0.0,
            server: String::new(),
            servers: servers::State::new(cfg.name, cfg.others),
        };
        if live && store::storage() != store::Storage::Off {
            app.servers.watch(&app.events);
        }
        app
    }

    fn sign_out(&mut self) {
        // an explicit sign-out forgets the search history too (before the save inside `wipe_drafts`, so the file loses it as well)
        self.find.recent.clear();
        self.find.owner.clear();
        let failed = self.wipe_drafts(); // signing out on purpose leaves no unsent text on the disk (a session that the server ended keeps it)
        self.sign_out_keeping(false, Cmd::Logout);
        if let Some(e) = failed {
            self.add_status(e);
        }
    }

    /// `keep_saved`: leave the saved sign-in in place (a personal access token that the server rejected may only be a hiccup, and
    /// Mattermost shows a token only once). `end`: `Logout`, or `Abandon` when the server says the session is over: nothing is left to revoke
    /// there, and should it be wrong, a good session is not ended.
    fn sign_out_keeping(&mut self, keep_saved: bool, end: Cmd) {
        self.flush_prefs(true);
        self.give_up_pending();
        self.sync_drafts(); // what is typed now is saved before the boxes are emptied below
        self.flush_remembered(true);
        self.cmd(end);
        for a in self.all_atts() {
            attach::forget(&a.path); // pasted pictures do not outlive the sign-in
        }
        // `server` is empty if we are signed out before the session was fully established; fall back to the saved one.
        let server = if self.server.is_empty() { Config::load().server } else { self.server.clone() };
        // (`stay_signed_in` would sign in again at once, with the saved token)
        let cfg = Config { stay_signed_in: false, offline_user: String::new(), ..self.config(&server) };
        let (url, stay) = (self.login.url.clone(), self.login.stay);
        self.start_over(cfg);
        (self.login.url, self.login.stay) = (url, stay); // the form as it was filled in
        self.wipe_copies(&server);
        if !keep_saved {
            self.forget_saved(&server);
        }
        if store::storage() == store::Storage::Off {
            // With the keychain off an old saved sign-in (from a normal run) cannot be cleared here, so make sure a later normal launch
            // does not silently resume it: the settings say "not staying signed in" from now on.
            if let Err(e) = self.config(&server).save() {
                self.status = e;
            }
        }
        // the server can end a session while the window is in the tray: the login form must be seen
        if self.tray.hidden {
            self.show_window(&self.ctx.clone());
        }
    }

    fn cmd(&self, c: Cmd) {
        let _ = self.tx.send(c); // (in demo mode nobody listens: the command is dropped)
    }

    fn config(&self, server: &str) -> Config {
        let recents = searchq::persisted(self.keeps_searches(), &self.find.recent, &self.find.owner);
        Config { server: server.to_string(), username: self.login.user.clone(), stay_signed_in: self.login.stay, notifications: self.alerts, settings: self.settings.clone(), token_login: self.token_login, last_team: self.last.team.clone(), last_channels: self.last.channels.clone(), drafts: if self.keeps_drafts() { self.drafts.store.clone() } else if self.login.stay { self.drafts.store.without_text() } else { store::Drafts::default() }, recent_searches: recents.0, recent_owner: recents.1, offline_user: self.offline.user.clone(), last_check: self.update.last_check, skipped_version: self.update.skipped.clone(), update_seen: self.update.seen.clone(), name: self.servers.name.clone(), others: self.others_to_save() }
    }

    /// The remembered searches belong to one server and user: for anyone else they are emptied (needs both to be known).
    fn claim_recent_searches(&mut self) {
        if self.server.is_empty() || self.my_id().is_empty() {
            return;
        }
        let owner = format!("{}|{}", self.server, self.my_id());
        if searchq::claim_recent(&mut self.find.recent, &mut self.find.owner, &owner) {
            let _ = self.config(&self.server).save();
        }
    }

    /// Say that something worked.
    pub(crate) fn notice(&mut self, text: impl Into<String>) {
        self.ok_status = text.into();
        self.status.clone_from(&self.ok_status);
    }

    /// Whether a modal window is open: keys and clicks belong to it, not to the message boxes and lists behind it.
    pub(crate) fn any_modal(&self) -> bool {
        self.other_windows() || self.media.yt.is_some()
    }

    fn my_id(&self) -> &str {
        self.me.as_ref().map_or("", |m| m.id.as_str())
    }

    fn lookup(&mut self, id: &str) {
        if self.now >= self.lookups.blocked_until && !self.names.contains_key(id) {
            admit_lookup(&mut self.lookups.asked, &mut self.lookups.pending, id);
        }
    }

    /// Direct-message labels need the other person's name; ask for any that are missing (also retries after a failed lookup).
    fn lookup_dm_names(&mut self) {
        let me = self.my_id().to_string();
        let missing: Vec<String> = self.channels.iter().filter(|c| c.kind == "D").filter_map(|c| dm_other(&c.name, &me)).filter(|id| !self.names.contains_key(*id)).map(String::from).collect();
        for id in missing {
            self.lookup(&id);
        }
    }

    /// The Save of the editor: send the edit if it changed, close it if it did not, refuse an empty one (that is what Delete is for).
    /// The new text is shown at once (the old text is kept to put back if the server refuses), so the message cannot be edited again
    /// from stale text while the request is in flight.
    fn finish_edit(&mut self, id: String, text: String) {
        let original = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).find(|p| p.id == id).map(|p| p.message.clone());
        if text.trim().is_empty() {
            self.status = "A message cannot be empty. Use Delete to remove it.".into();
        } else if original.as_deref() == Some(text.as_str()) {
            *self.edit.open.borrow_mut() = None;
        } else {
            *self.edit.open.borrow_mut() = None;
            self.status.clear();
            if let Some(o) = original {
                self.edit.backup.entry(id.clone()).or_insert(o); // keep the text from before the first of several quick edits
            }
            set_message(&mut self.posts, &id, &text);
            if let Some(t) = self.thread.as_mut() {
                set_message(&mut t.posts, &id, &text);
            }
            self.cmd(Cmd::EditPost { id, message: text });
        }
    }

    /// Add my reaction, or take it back if I already reacted with that emoji. Shown at once, undone if the server refuses.
    fn toggle_reaction(&mut self, post: String, emoji: String) {
        let me = self.my_id().to_string();
        let mine = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).find(|p| p.id == post).is_some_and(|p| p.metadata.reactions.iter().any(|r| r.user_id == me && r.emoji_name == emoji));
        let reaction = Reaction { user_id: me.clone(), post_id: post, emoji_name: emoji };
        if !mine {
            recent::bump(&mut self.recent.list, &reaction.emoji_name);
            self.recent.top = recent::top(&self.recent.list, 3);
            self.recent.dirty = true; // saved a moment later, once, if the server's list was read
        }
        self.apply_reaction_everywhere(&reaction, !mine);
        self.reactions_in_flight.begin(&reaction);
        self.cmd(Cmd::React { reaction, add: !mine });
    }

    fn apply_reaction_everywhere(&mut self, r: &Reaction, add: bool) {
        let in_channel = apply_reaction(&mut self.posts, r, add);
        let in_thread = self.thread.as_mut().is_some_and(|t| apply_reaction(&mut t.posts, r, add));
        if in_channel || in_thread {
            self.list.heights.remove(&r.post_id); // chips change the row's height
        }
    }

    /// Any window or picker over the message list (not the YouTube player window itself).
    fn other_windows(&self) -> bool {
        self.switcher.is_some() || self.find.open.is_some() || self.pins_modal() || self.windows_over_lists()
    }

    /// The one list of windows: all but the switcher, search and the pinned and saved lists, which some keys treat differently.
    fn windows_over_lists(&self) -> bool {
        self.attach.pickers > 0 || self.links.ask.is_some() || self.media.viewer.is_some() || self.edit.confirm.is_some() || self.post_dlg.is_some() || self.history.open.is_some() || self.picker.is_some() || self.emoji_mgr.is_some() || self.chan_modal() || self.team_modal() || self.media.player.is_some() || self.bm.modal() || self.files_modal() || self.threads_modal() || self.profile_modal() || self.notif_modal() || self.settings_modal() || self.security_modal() || self.admin_modal() || self.servers.modal()
    }

    fn flush_lookups(&mut self) {
        for ids in std::mem::take(&mut self.lookups.pending).chunks(LOOKUP_BATCH) {
            self.cmd(Cmd::Users(ids.to_vec()));
        }
    }

    fn team_id(&self) -> Option<&str> {
        self.teams.get(self.team).map(|t| t.id.as_str())
    }

    fn label(&self, c: &Channel) -> String {
        if c.kind == "D"
            && let Some(id) = dm_other(&c.name, self.my_id()) {
                return self.names.get(id).cloned().unwrap_or_else(|| "…".into());
            }
        if c.display_name.is_empty() { c.name.clone() } else { c.display_name.clone() }
    }

    /// Start editing one of my messages (shared by the Edit button and the Up key in an empty message box).
    fn begin_edit(&mut self, id: String, text: String) {
        if self.offline.holds(&id) {
            self.status = "This is a saved copy: a message can be edited once the connection is back.".into(); // (its text says what was left out)
            return;
        }
        let busy_with_other = self.edit.open.borrow().as_ref().is_some_and(|(open, ..)| *open != id);
        if busy_with_other {
            self.status = "Save or cancel the message you are editing first.".into(); // never throw away what the user typed
        } else {
            let edit_at = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).find(|p| p.id == id).map_or(0, |p| p.edit_at);
            // unsaved text from before a channel switch comes back
            let old = self.edit.stash.remove(&id);
            // (what waited keeps the start it had: the warning comes at every return)
            if old.is_some() && self.edit.seen.get(&id).is_some_and(|seen| *seen != edit_at) {
                self.status = "This message was changed after you began this edit: saving replaces the newer text.".into();
            }
            self.edit.seen.retain(|k, _| self.edit.stash.contains_key(k) || (old.is_some() && *k == id));
            self.edit.seen.entry(id.clone()).or_insert(edit_at);
            let text = old.unwrap_or(text);
            *self.edit.open.borrow_mut() = Some((id, text, true));
        }
    }

    /// A box's undo history goes with its text (`b`: 0 the channel box, 1 the reply box): Cmd+Z must not bring it into another draft.
    pub(crate) fn forget_undo(&self, b: usize) {
        if let Some(id) = self.boxes.ids[b] {
            self.ctx.data_mut(|d| d.remove::<egui::text_edit::TextEditState>(id));
        }
    }

    /// Raise the window for a link from outside, at most every 5 s: a flood of links must not keep stealing focus.
    fn focus_for_link(&mut self, ctx: &egui::Context, now: std::time::Instant) {
        // (a hidden window is always brought up: the link would otherwise be opened where nobody sees it)
        if self.tray.hidden || self.ext.focus.is_none_or(|t| now.duration_since(t) > std::time::Duration::from_secs(5)) {
            self.ext.focus = Some(now);
            self.show_window(ctx);
        }
    }

    /// Links opened from outside the app: remember the latest, and open it once signed in with the channel list loaded (same path as a
    /// click on such a link in a message: only this server's links open, any other host gets a status note).
    fn open_external_links(&mut self, ctx: &egui::Context) {
        if let Some(raw) = extlink::take_inbox(&self.ext.inbox) {
            if sso::is_answer(&raw) {
                if sso::IN_APP {
                    return; // the answer comes from our own window: a link from outside is never one of ours
                }
                // any page can send such a link: it raises the window only when the browser is expected back
                if matches!(self.login.sso, Some(sso::Step::Waiting(_))) {
                    self.focus_for_link(ctx, std::time::Instant::now());
                }
                self.on_sso_answer(&raw);
                ctx.request_repaint();
                return;
            }
            let now = std::time::Instant::now();
            let ok = self.ext.pending.push(&raw, now);
            store::debug(|| format!("external link {}", if ok { "queued" } else { "rejected" }));
            if !ok {
                self.status = "That mattermost:// link is too long or not valid.".into();
            } else {
                self.focus_for_link(ctx, now);
            }
        }
        // while a join or a switch is being asked about, a link from outside waits: the question must not change under the pointer
        let asking = self.jump.as_ref().is_some_and(permalink::Jump::asking);
        // nor under a question of the Admin console's (or another window over it), where it could only be dropped
        let held = self.chat_hidden() && self.over_admin();
        if self.ext.pending.expired(std::time::Instant::now()) {
            self.status = "A mattermost:// link waited too long to be opened and was dropped. Click it again.".into();
        }
        if let Some(url) = self.ext.pending.take(self.logged_in && self.current.is_some() && !asking && !held, std::time::Instant::now()) {
            match permalink::parse(&self.server, &url) {
                // the Admin console is left for it. shortcut: if that would drop something typed it asks and the link must be clicked again
                Some(l) => {
                    let (covered, was) = (self.admin_open(), self.current.clone());
                    if self.leave_admin(false) {
                        // a link that stays in this channel (or fails) leaves it on screen: see `read_after_show`. Set first: a channel the
                        // link opens while the window is not active says itself that it waits (`read_later`).
                        if covered {
                            self.tray.back = Some(was);
                        }
                        self.open_link(l);
                    }
                }
                None => match permalink::elsewhere(&self.servers.others, &url) {
                    Some(e) if self.leave_admin(false) => self.ask_elsewhere(e),
                    Some(_) => {} // (the console asks first)
                    None => self.status = permalink::foreign_note(&self.server, &url),
                },
            }
            store::debug(|| "external link handled".into());
            ctx.request_repaint();
        }
    }

    /// Keep the window title and the app icon badge in step with the unread counts (cleared at sign-out, which empties `unread`). Sent only
    /// when the label changes, and again (icon only) when the window regains focus, in case the first try was lost (no taskbar button yet,
    /// Explorer restarted); a quiet frame costs one pass over the unread map and no string.
    fn update_badge(&mut self, ctx: &egui::Context) {
        let (mut mentions, mut unread) = if self.logged_in { (self.unread.values().map(|u| u.1).sum::<i64>(), self.unread.len()) } else { (0, 0) };
        if self.logged_in && self.caps.crt {
            // replies are in no channel's counts: the threads bring their own
            let (m, any) = self.threads.waiting();
            (mentions, unread) = (mentions.saturating_add(m), unread + usize::from(any));
        }
        // the other servers count too, signed in here or not
        let (any, m) = self.servers.total();
        (mentions, unread) = (mentions.saturating_add(m), unread + usize::from(any));
        let label = desktop::badge_label(mentions, unread);
        let regained = self.window_focused && !self.badge_focused;
        self.badge_focused = self.window_focused;
        if desktop::badge_due(&self.badge, &label, regained) {
            if label != self.badge {
                ctx.send_viewport_cmd(egui::ViewportCommand::Title(desktop::window_title(&label)));
                self.badge = label.clone();
            }
            desktop::set_badge(&label);
        }
    }

    /// Raise a desktop notification for `p` if the rules say so (see `notify::decide`), at most once per channel every 3 s.
    fn maybe_notify(&mut self, p: &Post, kind: &str, v: notify::Verdict) {
        // collapsed reply threads: a reply is only on screen if its thread is
        let open = if self.caps.crt && !p.root_id.is_empty() {
            !self.chat_hidden() && self.current.as_deref() == Some(&p.channel_id) && self.thread.as_ref().is_some_and(|t| t.root == p.root_id)
        } else {
            self.on_screen(&p.channel_id)
        };
        if !notify::should_show(v, self.alerts, open, self.window_focused, self.missed.status_known && self.dnd_now()) || self.now - self.last_notified.get(&p.channel_id).copied().unwrap_or(-100.0) < 3.0 {
            return;
        }
        self.last_notified.insert(p.channel_id.clone(), self.now);
        if self.missed.status_known {
            self.show_post(p, kind);
        } else {
            self.hold_post(p, kind); // the connection just came back: Do Not Disturb may have been switched on meanwhile
        }
    }

    fn show_post(&mut self, p: &Post, kind: &str) {
        let who = match self.names.get(&p.user_id) {
            Some(n) => n.clone(),
            None => {
                self.lookup(&p.user_id); // the next message from them will carry a name
                "Someone".to_string()
            }
        };
        let title = match self.channels.iter().find(|c| c.id == p.channel_id) {
            Some(c) if !matches!(kind, "D" | "G") => format!("{who} in # {}", self.label(c)),
            _ => self.away_title(&p.channel_id).map_or(who.clone(), |place| format!("{who} in # {place}")),
        };
        let (out, channel, user, root) = (self.events.clone(), p.channel_id.clone(), self.my_id().to_string(), p.root_id.clone());
        notify::show(title, priority::alert_text(p).map_or_else(|| notify::preview(p.preview_text(), 120), String::from), self.settings.sound, move || out.send(Evt::OpenChannel { user, channel, root }));
    }

    /// The window is active: focused and not minimised. While it is not, nothing is read.
    fn see_window(&mut self, ctx: &egui::Context) {
        self.window_focused = ctx.input(|i| i.focused && i.viewport().minimized != Some(true));
    }

    /// What goes on while no frame is drawn: the window is hidden, or the system does not ask for one and does not say why (Wayland, for a
    /// covered window). eframe then calls `logic` outside a pass, where egui's clock stands still. The events must be read there too, or the
    /// threads that wait for room in a full queue would wait until the window is seen again.
    fn unseen_tick(&mut self, ctx: &egui::Context) {
        let dt = self.last_tick.elapsed().as_secs_f64();
        self.last_tick = std::time::Instant::now();
        let (hidden, at) = ctx.input(|i| (i.viewport().occluded == Some(true) || i.viewport().minimized == Some(true), i.time));
        let hidden = hidden || self.tray.hidden;
        // (a second pass of a drawn frame, after `request_discard`, has the time of the first)
        let undrawn = std::mem::replace(&mut self.last_tick_at, at) == at && ctx.current_pass_index() == 0;
        // withheld with nothing to say why: it counts as covered (`chat_hidden`) until a frame is drawn
        self.tray.withheld = undrawn && (!hidden || self.tray.withheld);
        if !hidden && !undrawn {
            self.see_window(ctx); // before `tray_tick` reads what waited for this
            return;
        }
        self.now += dt; // egui's clock is that of the last drawn frame: keep the notification throttle moving
        let newest = |a: &App| (a.posts.last().map(|p| p.id.clone()), a.thread.as_ref().and_then(|t| Some((t.root.clone(), t.posts.last()?.id.clone()))));
        let before = newest(self);
        self.hidden_tick(ctx);
        if self.tray.withheld && !self.admin_open() && newest(self) != before {
            self.tray.back = Some(self.current.clone()); // read by `read_after_show`, once a frame is drawn
        }
    }

    fn hidden_tick(&mut self, ctx: &egui::Context) {
        self.window_focused = false; // nobody is looking: read nothing, and notify even for the open channel
        self.drain();
        latex::tick(ctx, true);
        self.update_badge(ctx);
        self.sweep_burns(ctx);
    }

    /// Put `:name:` into the channel box or the thread box, at the cursor.
    fn emoji_into_box(&mut self, ctx: &egui::Context, thread: bool, name: &str) {
        let Some(id) = self.boxes.ids[usize::from(thread)] else { return };
        let piece = format!(":{name}: ");
        match (thread, self.thread.as_mut()) {
            (true, Some(th)) => composer::insert_at(ctx, id, &mut th.draft, &piece),
            (false, _) => composer::insert_at(ctx, id, &mut self.draft, &piece),
            _ => {}
        }
    }

    fn next_gen(&mut self) -> u64 {
        self.login.sso = None;
        self.servers.new_sign_in();
        let n = self.gate.next();
        worker::set_gen(n);
        n
    }

    /// A restore the user left or that took too long: its late answers are dropped, a session it started is stopped (the saved token is kept).
    fn give_up_restore(&mut self, status: String) {
        self.next_gen();
        self.login.busy = false;
        self.status = status;
        self.cmd(Cmd::Abandon);
    }

    /// Shown instead of the login form while a saved sign-in is restored, and until the first channel list arrives.
    fn splash_screen(&mut self, ui: &mut egui::Ui) {
        let host = boot_host(&self.login.url);
        let mut cancel = false;
        egui::CentralPanel::default().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() - 190.0).max(0.0) / 2.0);
                if let Some(t) = &self.logo {
                    ui.add(egui::Image::new((t.id(), vec2(64.0, 64.0))));
                }
                ui.label(RichText::new("matterless").size(26.0).strong());
                ui.add_space(14.0);
                if !motion::reduced() {
                    ui.add(egui::Spinner::new().size(18.0).color(pal().muted));
                }
                ui.add_space(8.0);
                let r = ui.label(RichText::new(format!("Signing in to {host}…")).color(pal().muted));
                a11y::live(&r, ui.ctx(), egui::accesskit::Live::Polite);
                if self.boot.can_cancel(self.now) {
                    ui.add_space(10.0);
                    cancel = ui.link("Use a different account").clicked();
                }
            });
        });
        // the link appears and the loading wait ends by the clock, not by input
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        if cancel {
            self.boot.cancel();
            self.give_up_restore(String::new());
        }
    }

}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        notify::set_repaint(ui.ctx());
        away::note_input(ui.ctx());
        if self.demo.is_none() {
            osprefs::follow(ui.ctx());
        }
        self.main_ui(ui);
        self.quit_hold.store(self.quit_would_drop(), Ordering::Relaxed);
        self.demo_tick(ui.ctx());
        if let Some(w) = self.custom.take_repaint() {
            ui.ctx().request_repaint_after(w); // an animated custom emoji is on screen: draw its next frame
        }
        self.youtube_sync(ui.ctx(), frame);
        for l in permalink::take_links(ui.ctx(), &self.server) {
            self.open_link(l); // links into this server open here, before the filter below sees them
        }
        self.guard_links(ui.ctx()); // @name opens a card; a link that hides its address is asked about
        if let Some(note) = permalink::take_foreign(ui.ctx(), &self.server) {
            self.status = note;
        }
        // a command's answer pointed at a web page (https, checked): the user is asked first, like for a link that hides its address
        if self.cmdst.open.is_some() && self.links.ask.is_none() && let Some(u) = self.cmdst.open.take() {
            self.links.ask = Some((linkguard::COMMAND_ASK.into(), u));
            ui.ctx().request_repaint(); // the modal must show now, not at the next input
        }
        markdown::filter_open_url(ui.ctx()); // message links may only open web pages
    }

    /// Runs before every frame, and alone (no egui pass) while the window is hidden, minimised or covered: the worker wakes egui with
    /// `request_repaint` for every event, so this is where live events are applied then and the Dock badge and notifications keep up.
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        desktop::remember_window(frame);
        self.servers_tick();
        self.server_click(ctx);
        self.leave_for_link();
        // The one place every status text passes before it is drawn: whatever its source (a server's words included), it is a clean, short line.
        if self.status.len() > STATUS_MAX || text::dirty(&self.status) || self.status.contains(['\n', '\r', '\t']) {
            self.status = clean_to(&self.status, STATUS_MAX);
        }
        self.close_guard(ctx);
        self.open_external_links(ctx);
        self.poll_sso_window(ctx);
        self.update_tick(ctx);
        self.unseen_tick(ctx);
        self.tray_tick(ctx);
        self.quit_hold.store(self.quit_would_drop(), Ordering::Relaxed); // (`ui` does not run while hidden)
    }

    fn on_exit(&mut self) {
        self.clean_open_dir(); // first: a save has the rest of the exit to clean up after itself
        latex::forget(&self.ctx); // ends its helper process
        if !self.badge.is_empty() {
            desktop::set_badge(""); // a launcher count would otherwise outlive the app (Linux)
        }
        self.flush_prefs(true);
        self.give_up_pending();
        self.sync_drafts();
        self.flush_remembered(true); // the last channel change may still be waiting for its write
        self.finish_copies();
        offline::run(); // the process ends next: wait for what was started
        if self.recent.dirty && self.recent.loaded {
            self.recent.dirty = false;
            let me = self.my_id().to_string();
            self.cmd(Cmd::SaveRecent(me, recent::to_json(&self.recent.list))); // best effort: the worker may not finish before the process ends
        }
        self.finish_servers(std::time::Duration::from_secs(10));
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        // Windows, after start (likely the first focus event is lost; not confirmed): egui draws no text cursor and nothing is read until the
        // window is left and come back to, so the window's own answer counts.
        if raw.viewports.get(&raw.viewport_id).and_then(|v| v.focused) == Some(true) {
            raw.focused = true;
        }
        // Demo screenshots: the pointer is put where `MATTERLESS_SCREENSHOT_HOVER` says (the real pointer is ignored). Not in release builds.
        #[cfg(any(test, feature = "demo"))]
        if let Some((x, y)) = self.demo.as_ref().and_then(|d| d.shot.as_ref()).and_then(|s| s.hover) {
            raw.events.retain(|e| !matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerGone));
            let at = egui::pos2(x, y);
            if _ctx.input(|i| i.pointer.latest_pos()) != Some(at) {
                raw.events.push(egui::Event::PointerMoved(at)); // once: a tooltip waits until the pointer rests
            }
        }
    }

    /// Only the window's size and position are remembered between runs, never the interface state.
    fn persist_egui_memory(&self) -> bool {
        false
    }
}

impl App {
    /// One frame. The order is the layout order of egui (rail, sidebar, thread, header, message box, message list), then what the panels
    /// asked for is applied; see `FrameActs`.
    fn main_ui(&mut self, ui: &mut egui::Ui) {
        self.frame_start(ui);
        if self.boot.splash() {
            return self.splash_screen(ui);
        }
        if !self.logged_in {
            return self.login_screen(ui);
        }
        let esc_taken = self.esc_taken(ui.ctx());
        let admin_escape = self.admin_takes_escape(ui.ctx());
        self.shortcuts(ui);
        self.banners(ui);
        let mut fa = FrameActs::default();
        self.rail(ui, &mut fa);
        if self.admin_open() {
            self.admin_frame(ui, &mut fa);
        } else {
            self.chat_frame(ui, &mut fa);
        }
        self.apply_post_actions(&mut fa);
        self.apply_requests(ui, &mut fa);
        self.media_requests(ui, &mut fa);
        self.windows_early(ui);
        if !self.apply_acts(ui, &mut fa) {
            return; // signed out
        }
        self.windows_late(ui);
        self.escape_keys(ui, esc_taken);
        if admin_escape && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.admin_escape();
        }
        self.refocus_box(ui.ctx());
    }

    /// The Admin console's screen. A team picked (or another act) on the rail leaves it first; kept back while it asks about unsaved input.
    fn admin_frame(&mut self, ui: &mut egui::Ui, fa: &mut FrameActs) {
        fa.any_modal = self.any_modal();
        a11y::keep_focus(ui.ctx(), ui.layer_id());
        let to = fa.pick_team.or(fa.team_menu_act.as_ref().map(|a| a.0));
        if to.is_some()
            && !self.leave_admin(fa.pick_team.is_none_or(|i| i == self.team))
        {
            (fa.pick_team, fa.team_menu_act) = (None, None);
        }
        if self.admin_open() {
            self.admin_screen(ui);
        }
    }

    /// The channel list, the thread, the header, the message box and the messages.
    fn chat_frame(&mut self, ui: &mut egui::Ui, fa: &mut FrameActs) {
        self.sidebar(ui, fa);
        fa.any_modal = self.any_modal();
        self.paste_files(ui, fa.any_modal);
        self.thread_panel(ui, fa);
        self.channel_header(ui, fa);
        if let Some(file) = fa.add_bookmark.take() {
            self.add_bookmark(ui.ctx(), file);
        }
        self.bookmarks_bar(ui);
        let send = self.compose_panel(ui, fa);
        self.after_compose(ui, fa, send);
        self.center_panel(ui, fa);
    }

    /// The keyboard goes back to the box it came from when the last window closes (egui leaves it nowhere). Asked for a few frames: the
    /// closed window's layer still counts as modal for egui on the first ones.
    fn refocus_box(&mut self, ctx: &egui::Context) {
        let focused = ctx.memory(|m| m.focused());
        let at = self.boxes.ids.iter().position(|b| b.is_some() && *b == focused);
        if self.media.inline.is_some() {
            self.boxes.refocus = 0; // a video playing in place keeps the keys
        } else if self.any_modal() || self.admin_open() {
            self.boxes.refocus = REFOCUS_FRAMES;
        } else if let Some(at) = at {
            (self.boxes.last, self.boxes.refocus) = (at, 0);
        } else if self.boxes.refocus > 0 {
            self.boxes.refocus -= 1;
            let b = if self.thread.is_some() { self.boxes.last } else { 0 };
            if let Some(id) = self.boxes.ids[b].filter(|_| self.edit.open.borrow().is_none()) {
                ctx.memory_mut(|m| m.request_focus(id));
                ctx.request_repaint();
            }
        }
    }
}

/// Frames `refocus_box` keeps trying after a window closed.
const REFOCUS_FRAMES: u8 = 3;

fn main() -> eframe::Result {
    // Asked by the updater of the version it is about to replace: say which version this is and do nothing else.
    if std::env::args_os().nth(1).is_some_and(|a| a == update_install::SELF_CHECK) {
        println!("{}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let demo = demo::Run::from_env();
    let size = demo.as_ref().and_then(demo::Run::window_size).map_or([1280.0, 800.0], <[f32; 2]>::from);
    let mut viewport = egui::ViewportBuilder::default().with_inner_size(size).with_min_inner_size(osprefs::MIN_WINDOW.min(size.into()));
    if let Some(icon) = about::window_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    // Demo mode keeps the window's size and place out of the real settings: eframe's own file goes to a private folder in the temp folder.
    let demo_dir = demo.is_some().then(|| files::make_open_dir().unwrap_or_else(|e| panic!("matterless: no private folder for the demo: {e}")));
    let opts = if let Some(dir) = &demo_dir {
        eframe::NativeOptions { viewport, persist_window: false, persistence_path: Some(dir.join("state.ron")), ..Default::default() }
    } else {
        eframe::NativeOptions { viewport, persist_window: true, ..Default::default() }
    };
    // Before the event loop exists: a launch by link delivers its Apple event right after start-up, long before the first frame. The URLs
    // wait in a one-link slot; the window's context (for waking an idle app) is known later.
    let ext_inbox = extlink::Inbox::default();
    let wake = Arc::new(std::sync::OnceLock::<egui::Context>::new());
    let signals = Arc::new(tray::Signals::default());
    // Windows and Linux: the link comes on the command line, and a second launch hands it to the running instance and exits (src/instance.rs).
    // A demo run never takes part, so screenshots do not collide with the real app.
    #[cfg(not(target_os = "macos"))]
    let _instance = {
        let link = std::env::args_os().skip(1).find_map(|a| a.to_str().and_then(extlink::accept));
        let guard = if demo.is_some() {
            None
        } else {
            let (inbox, wake2, signals) = (ext_inbox.clone(), wake.clone(), signals.clone());
            match instance::start(link.as_deref(), move |m| {
                // a link that arrives before the window exists waits in the slot; only the raise needs the context
                if let Some(u) = &m {
                    extlink::offer(&inbox, u.clone()); // the UI thread raises the window when it takes the link
                }
                if let Some(ctx) = wake2.get() {
                    signals.show(ctx);
                }
            }) {
                instance::Start::Delivered => return Ok(()),
                instance::Start::Primary(g) => Some(g),
                instance::Start::Alone => None,
            }
        };
        if let Some(u) = link {
            extlink::offer(&ext_inbox, u);
        }
        guard
    };
    // macOS: the open-URL Apple event
    #[cfg(target_os = "macos")]
    {
        let (inbox, wake2) = (ext_inbox.clone(), wake.clone());
        #[allow(clippy::disallowed_methods)] // the one place (this process only: the system-wide handler is what the installed app's Info.plist says)
        url_handler::install(move |u| {
            store::debug(|| format!("open-URL event received ({} bytes)", u.len()));
            extlink::offer(&inbox, u);
            if let Some(ctx) = wake2.get() {
                ctx.request_repaint(); // wakes an idle (or hidden) app so `logic` runs
            }
        });
    }
    // only the instance that goes on to run (a second launch has returned above)
    if demo.is_none() {
        update_install::startup();
    }
    let run = eframe::run_native(
        "matterless",
        opts,
        Box::new(move |cc| {
            let _ = wake.set(cc.egui_ctx.clone());
            let mut app = App::new(cc.egui_ctx.clone(), ext_inbox, demo);
            app.tray.signals = signals.clone();
            // macOS: Cmd+Q and the Dock's Quit bypass the window's close request, so they are turned into one while something would be lost
            #[cfg(target_os = "macos")]
            {
                let (hold, ctx, quit) = (app.quit_hold.clone(), cc.egui_ctx.clone(), signals.clone());
                url_handler::hold_quit(move || {
                    let held = hold.load(Ordering::Relaxed);
                    if held {
                        quit.quit(&ctx);
                    }
                    held
                });
                // a click on the Dock icon brings back a window that was closed to the menu bar
                let ctx = cc.egui_ctx.clone();
                url_handler::on_reopen(move || signals.show(&ctx));
            }
            Ok(Box::new(app))
        }),
    );
    if let Some(dir) = demo_dir {
        let _ = std::fs::remove_dir_all(dir); // eframe's own state file of a demo run is not kept
    }
    // "Restart to update": the new instance must find the single-instance lock free
    #[cfg(not(target_os = "macos"))]
    drop(_instance);
    update_install::finish();
    run
}

#[cfg(test)]
mod tests;
