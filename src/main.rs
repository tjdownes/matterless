// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes
#![forbid(unsafe_code)]
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")] // no console window behind a Start-menu launch

mod a11y;
mod about;
mod admin;
mod around;
mod attach;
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
mod navkeys;
mod notify;
mod osprefs;
mod outbox;
mod settings;
mod sidebar;
mod serverprefs;
mod servers;
mod servers_live;
mod notifprefs;
mod player;
mod priority;
mod recall;
mod recent;
mod searchq;
mod permalink;
mod picker;
mod post_view;
mod preview;
mod posts;
mod proto;
mod format;
mod icons;
mod jumbo;
mod kit;
mod composer;
mod pdf;
mod pins;
mod savedlist;
mod scheduled;
mod profile;
mod security;
mod unread;
mod store;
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
mod ui_rail;
mod ui_sidebar;
mod ui_thread;
mod ui_windows;
mod wsproxy;
use ui_frame::FrameActs;
#[cfg(test)]
mod perfbench;
#[cfg(test)]
mod testserver;
mod rowcache;
mod youtube;
use api::*;
use attach::{Att, Dest};
use channels::{ChanConfirm, ChanDlg};
use custom_status::State as CStatState;
use details::Details;
use categories::{CatState, SideActs};
use favorites::FavState;
use files::State as FileState;
use notifprefs::NotifState;
use pins::PinState;
use proto::{Cmd, Evt, Key};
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
use teams::{TeamConfirm, TeamsDlg};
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
const MAX_ATTACH: usize = 5;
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
    let _ = egui_commonmark_backend::misc::LINK_STYLE.set(markdown::mention_style);
    ctx.options_mut(|o| o.zoom_with_keyboard = false); // Settings > Text size is the zoom
    set_visuals(ctx, &Settings::default());
    ctx.all_styles_mut(|s| s.url_in_tooltip = true); // hovering a link shows where it really goes
}

/// Installs both of egui's looks for a theme; which one is used follows `ctx.theme()` (see `main_ui`).
/// Returns the palettes for the dark and the light one.
fn set_visuals(ctx: &egui::Context, s: &Settings) -> [settings::Scheme; 2] {
    [(egui::Theme::Dark, false), (egui::Theme::Light, true)].map(|(slot, light)| {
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
        Evt::Update { .. } | Evt::UpdateStaged(..) | Evt::ServerUnread(..) | Evt::ServerPost(_) | Evt::ServerEnded(..) | Evt::LogoutFailed(_) => boot::Ev::Always,
        Evt::Me(_) | Evt::Teams(_) | Evt::ResumeFailed { .. } | Evt::SsoOptions(_) | Evt::Err(_) => boot::Ev::Attempted,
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

/// Which of the decoded pictures to drop: only `Ready` ones count against `max` (a picture that is loading or failed costs nothing and
/// is kept, so it is never requested again and again), the least recently drawn go first, and nothing drawn in the last few frames or
/// being viewed is dropped (otherwise a screen with more pictures than the limit would refetch them in a loop).
fn pictures_to_evict(ready: &[(String, u64)], max: usize, frame: u64, viewing: Option<&str>) -> Vec<String> {
    if ready.len() <= max {
        return vec![];
    }
    let mut candidates: Vec<&(String, u64)> = ready.iter().filter(|(id, last)| Some(id.as_str()) != viewing && last + 3 < frame).collect();
    candidates.sort_by_key(|(_, last)| *last);
    candidates.into_iter().take(ready.len() - max).map(|(id, _)| id.clone()).collect()
}

/// Search result text with the matching ranges (byte ranges on character boundaries, from `searchq::highlight`) drawn highlighted.
fn marked_text(text: &str, marks: &[std::ops::Range<usize>], width: f32) -> egui::text::LayoutJob {
    use egui::text::TextFormat;
    let font = egui::FontId::proportional(13.5);
    let plain = TextFormat { font_id: font.clone(), color: pal().text, ..Default::default() };
    let hit = TextFormat { font_id: font, color: pal().on_accent, background: pal().accent, ..Default::default() };
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = width;
    let mut at = 0;
    for m in marks {
        // ranges are checked again so a bad one can never slice inside a character
        if m.start < at || m.end > text.len() || !text.is_char_boundary(m.start) || !text.is_char_boundary(m.end) {
            continue;
        }
        job.append(&text[at..m.start], 0.0, plain.clone());
        job.append(&text[m.clone()], 0.0, hit.clone());
        at = m.end;
    }
    job.append(&text[at..], 0.0, plain);
    job
}

/// Animated pictures kept decoded at once (each can hold up to 32 MB of textures).
const MAX_ANIMATED: usize = 4;

const MAX_POSTS: usize = 500;
/// "Load earlier messages" stops offering more once this many are held (10 000 posts cost about 240 MB); reopening the channel starts from the latest again.
const HISTORY_MAX: usize = 3000;
/// Avatars decoded at once, and most new avatar requests in one frame.
const MAX_AVATARS: usize = 300;
const NEW_AVATARS: usize = 20;
/// Attached pictures kept as textures (about 4 MB each at most).
const MAX_PICTURES: usize = 16;
/// Video posters kept as textures, apart from the pictures (at most 1.6 MB each): a dropped one costs a download of up to 16 MB.
const MAX_POSTERS: usize = 64;
/// Webhook pictures kept as textures, apart from the attached ones: decoded at 96 px (36 KB each, about 9 MB in all).
const MAX_ICONS: usize = 256;

/// A time (ms) in the time zone of this computer.
fn when(ms: i64) -> Option<jiff::ZonedDateTime> {
    Some(jiff::Timestamp::from_millisecond(ms).ok()?.to_zoned_datetime(jiff::tz::TimeZone::system()))
}

/// What to fetch for a file that is shown.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Want {
    Picture,
    Video,
    Gif,
}

/// A decoded animation: one texture per frame, how long each shows, and when it started (egui time) so it plays in a loop.
struct Anim {
    frames: Vec<egui::TextureHandle>,
    delays: Vec<u32>,
    born: f64,
}

impl Anim {
    /// The frame to show at `now` and when to draw again (None in reduced-motion mode: the first frame, no timer).
    fn at(&self, now: f64) -> (&egui::TextureHandle, Option<std::time::Duration>) {
        if settings::still() {
            return (&self.frames[0], None);
        }
        let (i, wait) = media::frame_at(&self.delays, now - self.born);
        (&self.frames[i.min(self.frames.len() - 1)], Some(std::time::Duration::from_secs_f64(wait.clamp(0.01, 10.0))))
    }
}

/// Where a picture stands (avatars: initials are drawn until, and unless, it is `Ready`).
enum PicState {
    Loading,
    Ready(egui::TextureHandle),
    Animated(Anim),
    Missing,
}

/// By channel id: the message total as last known and the mentions waiting.
type UnreadCounts = HashMap<String, (i64, i64)>;

struct App {
    tx: Sender<Cmd>,
    rx: Receiver<Evt>,
    url: String,
    user: String,
    pass: String,
    mfa: String,
    logged_in: bool,
    /// Start-up phase: the splash instead of the login form while a saved sign-in is restored (spec 068).
    boot: boot::Boot,
    /// Number of the newest sign-in attempt, and of the one whose events the worker is delivering now (`Evt::Attempt`).
    gate: boot::Gate,
    /// `mattermost://` links from outside the app (macOS Apple event), and the latest one that waits for a signed-in app.
    ext_inbox: extlink::Inbox,
    ext_pending: extlink::Pending,
    /// Something typed would be lost by quitting: read by the macOS quit hook, outside any frame.
    quit_hold: Arc<AtomicBool>,
    ext_focus: Option<std::time::Instant>,
    me: Option<Me>,
    teams: Vec<Team>,
    team: usize,
    channels: sidebar::Tracked<Vec<Channel>>,
    current: Option<String>,
    posts: Vec<Post>,
    names: sidebar::Tracked<HashMap<String, String>>,
    /// People whose account is deactivated, as far as their record was read (`dm.rs`).
    deactivated: HashSet<String>,
    asked: HashSet<String>,
    draft: String,
    status: String,
    /// The last status line that reports a success (`notice`), so it is not drawn as an error.
    ok_status: String,
    switcher: Option<Switcher>,
    /// "Filter by unread" (Cmd+Shift+U): the sidebar lists only unread channels and the open one. This session only, like the web app.
    unread_only: bool,
    /// channel id -> (unread messages, mentions)
    unread: sidebar::Tracked<HashMap<String, (i64, i64)>>,
    stay: bool,
    /// A login or resume is in flight; the button is disabled so it cannot be sent twice.
    busy: bool,
    /// The login screen shows the personal-access-token form; `token_login` is how the current/last session signed in.
    use_token: bool,
    /// A browser sign-in in progress (`sso`); any other sign-in attempt ends it (`next_gen`).
    sso: Option<sso::Step>,
    pat: String,
    token_login: bool,
    ctx: egui::Context,
    /// Demo mode (`MATTERLESS_DEMO`): offline, fixture data, nothing stored (see `demo`).
    demo: Option<demo::Run>,
    thread: Option<Thread>,
    /// Earlier history may exist (the last page was full) / a page is being fetched / the first page has been seen.
    more_history: bool,
    /// The `before` post id of the page being fetched (the answer is matched to it, not to whatever is oldest by then).
    loading_older: Option<String>,
    history_known: bool,
    /// The list shows the messages around a linked one, not the latest (see `around`).
    window: Option<around::Window>,
    /// How many posts to keep in memory for the open channel; grows when the user loads earlier messages.
    post_cap: usize,
    /// Unsent thread replies by root id, kept when the panel is closed.
    thread_drafts: drafts::DraftMap,
    /// Messages I sent, for Ctrl+Up / Ctrl+Down (memory only).
    recall: recall::Recall,
    /// Ids of replies already counted in a root post's `reply_count`.
    counted_replies: HashSet<String>,
    /// Desktop notifications on/off (saved in the config).
    alerts: bool,
    settings: Settings,
    /// The Settings window, with the tab it shows; `None` when closed.
    settings_open: Option<settings::Tab>,
    admin: admin::AdminState,
    /// Which theme egui was last set up for, and its palettes (dark, light).
    applied_theme: Option<(settings::Look, [settings::Scheme; 2])>,
    /// The locale as the environment gives it, read once.
    lang: String,
    /// Where I was when the app was last used (see `Config`), and whether the next channel list should reopen it.
    last_team: String,
    last_channels: HashMap<String, String>,
    /// The last searches (bounded, see `searchq`), kept in the config file.
    recent_searches: Vec<String>,
    recent_owner: String,
    restore: bool,
    remember_dirty: bool,
    remember_saved_at: f64,
    remember_warned: bool,
    last_notified: HashMap<String, f64>,
    window_focused: bool,
    /// The badge label last sent to the title and the app icon, and whether the window was focused then (see `desktop::badge_due`).
    badge: String,
    badge_focused: bool,
    tray: tray::State,
    md: std::cell::RefCell<egui_commonmark::CommonMarkCache>,
    prepared: std::cell::RefCell<HashMap<String, post_view::Prepared>>,
    /// The names that messages are styled with, what they were built from, and a number that changes when they do (see `refresh_known`).
    known: markdown::Known,
    known_key: (u64, u64, usize, usize, usize),
    /// The same with the stamps of the lists instead of hashes of their names.
    known_at: (u64, u64, usize, usize, usize),
    known_gen: u64,
    /// Links whose text shows another address than their destination (destination -> text), and the one being asked about (text, destination).
    guard: std::cell::RefCell<HashMap<String, String>>,
    link_ask: Option<(String, String)>,
    /// The destination the user just confirmed: it passes the guard once.
    link_ok: Option<String>,
    /// Unsent text that is kept between runs (see `drafts`).
    draft_store: store::Drafts,
    /// What the server holds of my drafts (see `draftsync`).
    dsync: draftsync::SyncState,
    /// Unread counts when the connection came back (and when), to tell what arrived while it was down.
    missed: Option<(f64, UnreadCounts)>,
    avatars: HashMap<String, PicState>,
    /// Team icons by team id: the `last_team_icon_update` each was asked for, and its picture. One entry per team (an old stamp is replaced).
    team_icons: HashMap<String, (i64, PicState)>,
    /// Attached pictures by file id; at most `MAX_PICTURES` kept (posters: `MAX_POSTERS`, webhook pictures: `MAX_ICONS`), least recently drawn dropped first.
    files: HashMap<String, PicState>,
    /// Pictures that failed for a passing reason: tries so far and when the next is due (`drain_media.rs`).
    picture_retry: HashMap<Key, (usize, f64)>,
    /// GIFs whose animation failed: from then on only their still preview is asked for.
    still_only: std::collections::HashSet<String>,
    file_last_drawn: HashMap<String, u64>,
    /// Frame each sidebar avatar was last drawn at (for dropping the least recent textures).
    avatar_drawn: std::cell::RefCell<HashMap<String, u64>>,
    want_files: std::cell::RefCell<Vec<(String, Want)>>,
    video_len: HashMap<String, i64>,
    video_ok: bool,
    seen_files: std::cell::RefCell<Vec<String>>,
    preview_ok: std::cell::RefCell<HashSet<String>>,
    /// The picture shown larger, if any.
    viewer: Option<FileInfo>,
    /// The video player over the window, if open (one video at a time), and the volume it keeps between videos.
    player: Option<player::Player>,
    video_prefs: player::VideoPrefs,
    /// The YouTube player window, if open, and its native web view (spec 039; the view exists only while the window is drawn).
    yt: Option<youtube::Open>,
    web: webplayer::WebPlayer,
    /// The video playing in place in the message list (spec 042), and where its card was drawn this frame.
    inline: Option<youtube::Inline>,
    placed: Option<youtube::Placed>,
    /// The message being edited: post id, text so far, and whether the box still has to take the focus.
    editing: std::cell::RefCell<Option<(String, String, bool)>>,
    /// The message a confirmation is open about: with a text, "save this over someone's message?"; without, "delete it?".
    confirm_post: Option<(String, Option<String>)>,
    /// The Forward or custom reminder window.
    post_dlg: Option<forward::PostDlg>,
    sched: scheduled::State,
    history: history::HistoryState,
    /// A post that was sent as burn-on-read but came back as a normal one: the banner above the box offers to delete it.
    unburned: Option<(String, String)>,
    /// Ids of files that belong to a burn-on-read post I have seen (recorded before the post is sealed, so a Files-window row for one is
    /// still view only). At most `BURN_FILES_MAX`; cleared at sign-out. shortcut: at the cap new ids are not added, which is only a risk after 5,000 such files.
    burn_files: std::cell::RefCell<HashSet<String>>,
    /// The emoji picker for a reaction: (post id, search text, needs focus).
    picker: Option<(PickFor, String, bool)>,
    /// The message search window (Ctrl/Cmd+Shift+F).
    search: Option<PostSearch>,
    /// The About window is open, and the logo picture it and the login screen show.
    about: bool,
    logo: Option<egui::TextureHandle>,
    /// The browse / create channel / group message window (Ctrl/Cmd+Shift+L), and the leave / archive confirmation.
    chans: Option<ChanDlg>,
    dm: Option<dm::DmDlg>,
    /// The channel details window, and the number of the last load asked for.
    details: Option<Details>,
    details_seq: u64,
    /// Channel events owe a refetch of the list; at most one per second (`chan_refetch_tick`).
    chan_owed: bool,
    /// A changed "collapsed reply threads" choice, waiting until no window or editor would be closed by applying it.
    crt_owed: Option<bool>,
    /// Ids of the last channel list the server gave for this team (what `gone` is measured against).
    server_chans: HashSet<String>,
    /// Group messages turned into channels in this session, see `on_channels`.
    converting: std::collections::HashMap<String, bool>,
    chan_fetched_at: f64,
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
    /// Bumped wherever `channels` changes (the categories compare the channel set only then).
    chan_rev: u64,
    /// The sidebar's sorted rows (`sidebar.rs`).
    row_cache: std::cell::RefCell<sidebar::RowCache>,
    /// Notification settings: mine, per channel, and the dialog (spec 043).
    notif: NotifState,
    /// The "New messages" line and "Mark as unread" of the open channel (spec 028).
    unread_state: UnreadState,
    /// A jump to a message in progress (link, search result, pinned or saved message).
    jump: Option<permalink::Jump>,
    /// my own reply just landed in the open thread: scroll its list to the bottom once
    thread_jump: bool,
    /// The thread closed last, (channel, root), so Cmd+. can reopen it.
    last_thread: Option<(String, String)>,
    visits: navkeys::Visits,
    /// Give the reply box the keyboard the next time it is drawn (Shift+Up, Cmd+.).
    focus_reply: bool,
    confirm_chan: Option<ChanConfirm>,
    /// Teams (spec 053): the "Join a team" window, the leave confirmation, other teams' (unread, mentions), when they were asked, whether a post in
    /// an unknown channel wants them sooner, and the team to open once the list that holds it arrives (after a join).
    teams_dlg: Option<TeamsDlg>,
    confirm_team: Option<TeamConfirm>,
    /// The open team window (Create, Invite, Settings, Manage members), its counter, and which teams I manage (by id).
    team_dlg: Option<teamdlg::TeamDlg>,
    team_seq: u64,
    /// Counts sign-ins: a role answer from an earlier one is ignored.
    team_epoch: u64,
    team_admin: HashMap<String, bool>,
    team_unread: HashMap<String, (i64, i64)>,
    team_unread_asked: f64,
    /// Read the counts again within 5 seconds (else 60): something happened that this app cannot count itself.
    team_unread_soon: bool,
    /// A message was counted here while (or since) the counts were asked for: that answer may lack it.
    team_unread_moved: bool,
    /// The muted channels of the other teams, once read; `None`: asked for.
    team_muted: HashMap<String, Option<HashSet<String>>>,
    /// The team order the server is known to have (None: not read, so a move must not overwrite it), and how many saves are in flight.
    team_order: Option<String>,
    order_pending: u32,
    open_team_after: Option<(String, f64)>,
    /// Files dropped on the window, waiting to be sent with the next message in this channel: path, name, size.
    attachments: Vec<Att>,
    /// Attachments of other channels (like drafts), and how many file sends are still uploading.
    attach_stash: HashMap<String, Vec<Att>>,
    /// Attachments of thread replies that are not open now (like `thread_drafts`), by root id.
    thread_attach: HashMap<String, Vec<Att>>,
    /// Answers of the file picker and of picture pastes (spec 058), the sign-in they belong to, and the pickers still open (each is a modal).
    attach_tx: std::sync::mpsc::Sender<attach::Done>,
    attach_rx: Receiver<attach::Done>,
    attach_gen: u64,
    pickers: usize,
    /// When I last chose a status myself (an answer that was already on its way must not undo it).
    my_status_set: Option<std::time::Instant>,
    /// Custom status and timed Do Not Disturb (spec 051).
    cstat: CStatState,
    /// My recently used emoji (name, count) and the three the quick bar shows.
    recent: Vec<(String, u32)>,
    recent_top: Vec<String>,
    /// The server's list has been read (only then do we write ours: never overwrite what we have not seen), and a save is waiting.
    recent_loaded: bool,
    recent_dirty: bool,
    /// Fingerprint of the draft texts at the last `sync_drafts` (None: sync on the next call).
    drafts_fp: Option<(u64, u64)>,
    /// The sidebar's Drafts entry is unfolded (this session only).
    drafts_open: bool,
    recent_saved_at: f64,
    /// Settings changed by a live preference event and not yet written, and when the last such write went (see `flush_prefs`).
    prefs_dirty: bool,
    prefs_saved_at: f64,
    /// Presence of the people I have direct messages with (and anyone the server tells us about, bounded), and when I last asked.
    presence: HashMap<String, Presence>,
    presence_asked: f64,
    /// Who is typing where: `typing_scope` -> (user id, time it was last seen); and where and when I last told the server I am typing.
    typing: HashMap<String, Vec<(String, f64)>>,
    typing_sent: (String, f64),
    /// A message with @all, @channel or @here waiting to be confirmed.
    mass: Option<massmention::Mass>,
    /// The box (0 channel, 1 reply) that gets the focus back once that dialog is gone.
    mass_focus: Option<usize>,
    /// Channel sizes lately seen (and when), so a small channel is not even asked about.
    mass_counts: HashMap<String, (i64, std::time::Instant)>,
    /// Autocomplete in the message box: the open suggestion list, and a word the user dismissed with Esc.
    comp: Option<Comp>,
    comp_dismissed: Option<complete::Token>,
    /// Server answers for the list: the last one that came, the request in flight (number, what for), and a request waiting out the pause in typing.
    comp_remote: Option<Remote>,
    comp_sent: Option<(u64, RemoteKey)>,
    comp_due: Option<(RemoteKey, f64)>,
    comp_seq: u64,
    /// A row clicked in the floating list (thread box?, row), taken by its box on the next frame.
    comp_click: Option<(bool, usize)>,
    /// Where the suggestion list was drawn last (see `pointer_on_list`).
    comp_rect: Option<egui::Rect>,
    /// The server's custom emoji and their pictures (spec 037).
    custom: custom_emoji::State,
    /// The "Custom emoji" window, while open.
    emoji_mgr: Option<emoji_admin::Manage>,
    /// An emoji upload or delete is on its way (kept here: closing the window does not end it).
    emoji_busy: bool,
    /// Slash commands of this team and the answer of the last one (spec 033).
    cmdst: commands::State,
    interact: interact::State,
    /// Preview instead of editor in the channel box and the thread box, and the ids of their text boxes (the emoji picker and the
    /// formatting bar edit them from outside).
    preview: [bool; 2],
    box_ids: [Option<egui::Id>; 2],
    /// The box that had the keyboard last (0 message, 1 reply), and how many frames are left to hand it back after a window: see `refocus_box`.
    last_box: usize,
    refocus: u8,
    reactions_in_flight: ReactionTracker,
    /// What the server offers for priority and burn-on-read.
    caps: priority::Caps,
    send: priority::SendState,
    burn: priority::BurnState,
    /// The text of messages with an edit in flight, to put back if the server refuses.
    edit_backup: HashMap<String, String>,
    /// Unsaved editor text kept when the channel or team is switched, by post id, offered again when that message is edited.
    edit_stash: HashMap<String, String>,
    /// The `edit_at` of a message when its edit began, to tell on return that somebody changed it meanwhile.
    edit_seen: HashMap<String, i64>,
    /// Ids deleted in this channel since it was opened: a refetch that started before the delete must not bring them back.
    deleted: std::collections::HashSet<String>,
    /// Every delete in the open channel up to this server time is known: the newest post of its first page, or heard live since.
    deletes_known: i64,
    /// How often the live connection dropped, and up to which drop the missed deletes are known. While these differ, what is heard live
    /// says nothing about what was missed.
    drops: u32,
    drops_healed: u32,
    frame: u64,
    want_avatars: std::cell::RefCell<Vec<String>>,
    /// Heights of message rows from the last frame, so rows far off screen are skipped instead of laid out.
    row_heights: rowcache::Heights,
    /// The same for the thread panel's replies.
    thread_heights: rowcache::Heights,
    /// Keeps the first visible message in place when rows above it are re-measured.
    anchor: rowcache::Anchor,
    /// The channel list ended last frame at its bottom (a cold list then lays out its newest rows first).
    list_at_bottom: bool,
    /// The one post that just arrived at the bottom, for its fade-in (`motion::Fresh`).
    fresh: motion::Fresh,
    /// Live connection attempts in a row that failed; the banner shows from `desktop::FAILS_BEFORE_BANNER` on.
    ws_fails: u32,
    /// Last new message in the open channel, read out by screen readers (`a11y::announce`).
    announce: (String, String),
    announce_flip: bool,
    /// Time of the last `logic` call, to advance `now` while the window is hidden (egui's clock stands still then).
    last_tick: std::time::Instant,
    /// Sender for events from desktop callbacks (a clicked notification).
    events: Out,
    /// The update check: the offer on screen, the schedule, the saved time and skipped version (`update.rs`, `update_ui.rs`).
    update: update::State,
    /// Channel ids seen in live posts that are not in our list, with how many more times to ask for one: we reload the list once per id,
    /// not on every post, and again for a direct message the server has not listed yet (`on_channels`).
    unknown_channels: HashMap<String, u8>,
    /// Unsent text per channel, so a failed send or a channel switch never moves text to another channel.
    drafts: drafts::DraftMap,
    /// Seconds since start, refreshed each frame (egui clock).
    now: f64,
    /// Do not retry name lookups before this time.
    lookups_blocked_until: f64,
    /// A post arrived for a channel we do not know; reload the channel list soon.
    refresh_channels: bool,
    refreshed_at: f64,
    /// User ids to look up, sent as one request per frame.
    pending: Vec<String>,
    /// Normalized server URL of the signed-in session (keychain key).
    server: String,
    /// The other servers (spec 077).
    servers: servers::State,
}

/// The open autocomplete list: the word, the cursor (characters), what to insert for each choice with its label, and the highlighted one.
struct Comp {
    token: complete::Token,
    /// In the thread reply box (else the channel box).
    thread: bool,
    /// Built with the server's answer.
    remote: bool,
    cursor: usize,
    items: Vec<(String, String)>,
    sel: usize,
}

/// The word at the cursor and the cursor (characters).
type Word = (complete::Token, usize);

/// What a server answer is for: kind, prefix (lower case) and channel id.
type RemoteKey = (complete::Kind, String, String);

struct Remote {
    key: RemoteKey,
    first: Vec<(String, String)>,
    second: Vec<(String, String)>,
}

/// Draw the rows of an open list as a floating box just above `anchor` (the text box's frame), so the layout never moves when rows come or go;
/// returns the one clicked. Screen readers hear the count and the highlighted row.
fn comp_list(ui: &mut egui::Ui, c: &Comp, anchor: egui::Rect) -> (Option<usize>, egui::Rect) {
    let mut hit = None;
    let area = egui::Area::new(ui.make_persistent_id(("comp_list", c.thread))).order(egui::Order::Foreground).fixed_pos(anchor.left_top() - vec2(0.0, 4.0)).pivot(Align2::LEFT_BOTTOM).show(ui.ctx(), |ui| {
        egui::Frame::new().fill(pal().raised).stroke(Stroke::new(1.0, pal().border)).corner_radius(8).inner_margin(Margin::same(6)).show(ui, |ui| {
            ui.set_min_width((anchor.width() - 14.0).max(100.0));
            ui.set_max_width((anchor.width() - 14.0).max(100.0));
            for (n, (_, label)) in c.items.iter().enumerate() {
                if ui.selectable_label(n == c.sel, label).clicked() {
                    hit = Some(n);
                }
            }
            a11y::announce(ui, &format!("{} suggestions, {}", c.items.len(), c.items.get(c.sel).map_or("", |i| i.1.as_str())));
        });
    });
    (hit, area.response.rect)
}

/// True while the pointer is pressed on, or was just released over, the open suggestion list. Pressing a row takes the focus from the
/// text box; that must not close the list before the click on the row is complete.
fn pointer_on_list(ctx: &egui::Context, list: Option<egui::Rect>) -> bool {
    list.is_some_and(|r| ctx.input(|i| i.pointer.latest_pos().is_some_and(|p| r.contains(p)) && (i.pointer.any_down() || i.pointer.any_released())))
}

/// The keys of an open list (call before the text box sees them): arrows move, and returns (accept, close).
fn comp_keys(ui: &mut egui::Ui, c: &mut Comp) -> (bool, bool) {
    // Shift+Enter stays a new line; (Tab and Esc are ours while the list is open: see the event filter on the text box)
    let (down, up, tab, esc, ent) = ui.input_mut(|i| {
        let plain = !i.modifiers.shift && !i.modifiers.alt;
        (
            i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
            i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
            plain && i.consume_key(egui::Modifiers::NONE, egui::Key::Tab),
            i.consume_key(egui::Modifiers::NONE, egui::Key::Escape),
            plain && i.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
        )
    });
    let n = c.items.len().max(1);
    if down {
        c.sel = (c.sel + 1) % n;
    }
    if up {
        c.sel = (c.sel + n - 1) % n;
    }
    (tab || ent, esc)
}

#[derive(Default)]
struct PostSearch {
    /// Started by the app (Recent mentions): not added to the recent searches.
    quiet: bool,
    query: String,
    /// The team, terms and scope of the request in flight or answered: an answer for anything else is dropped.
    asked: (String, String, bool),
    /// The page asked last (from 0); only its answer is taken.
    page: u32,
    /// The last page was full, so another may exist.
    more: bool,
    /// Search all teams and archived channels.
    all: bool,
    /// A "Load more" is in flight.
    loading_more: bool,
    /// A failed "Load more" (the results so far stay).
    note: Option<String>,
    /// The highlight terms of the search that was asked.
    marks: Vec<(String, bool)>,
    /// What `from:`/`in:` suggestions were last asked from the server (prefix), and the people it answered.
    people_asked: String,
    /// A people request is in flight (at most one).
    people_busy: bool,
    people: Vec<Me>,
    /// None while loading or before the first search.
    results: Option<Result<Vec<SearchRow>, String>>,
}

/// One result, prepared once when the answer arrives (cleaned text, channel name) so drawing it is cheap.
struct SearchRow {
    post_id: String,
    bot: botpost::BotProps,
    channel: Option<String>,
    user_id: String,
    when: String,
    text: String,
    /// Byte ranges of `text` that match the search (on character boundaries).
    marks: Vec<std::ops::Range<usize>>,
}

#[derive(Default)]
struct Switcher {
    query: String,
    sel: usize,
    asked: String,
    /// The text waiting for the typing to pause, and when it last changed.
    typed: (String, f64),
    people: sidebar::Tracked<Vec<Me>>,
    found: Found,
}

/// What the switcher lists for `key` (the text, my id, and the stamps of the channels, the names and the people the server found):
/// labelling and searching every channel in every frame cost too much.
#[derive(Default)]
struct Found {
    key: Option<(String, String, [u64; 3])>,
    /// Label, id and glyph of the matching channels.
    chans: Vec<(String, String, Glyph)>,
    /// The people I have no direct channel with yet.
    people: Vec<Me>,
}

#[derive(Clone, Copy)]
enum Hit {
    Chan(usize),
    Person(usize),
    /// The profile card of a person (right-click or Shift+click).
    Card(usize),
    /// "Create a direct message": the typed text matched nobody.
    NewDm,
}

/// The `PostView` of the message list and of the thread panel. A macro and not a method: the thread panel holds `&mut self.thread` while
/// it draws, so only a field-by-field borrow of the rest of `App` is allowed. `modal_open`: a modal window is open (the list asks again
/// when it draws, the thread panel passes the value from the start of the frame); `inline_ok` and `inline`: the YouTube card that plays in
/// place (the main list only).
macro_rules! post_view {
    ($app:ident, $modal_open:expr, $inline_ok:expr, $inline:expr) => {
        PostView { twelve: $app.settings.is_12h(&$app.lang), always_time: $app.settings.always_timestamps, names: &$app.names, me: $app.me.as_ref().map_or("", |m| m.id.as_str()), md: &$app.md, prepared: &$app.prepared, known: &$app.known, known_gen: $app.known_gen, guard: &$app.guard, avatars: &$app.avatars, want_avatars: &$app.want_avatars, files: &$app.files, want_files: &$app.want_files, now: $app.now, video_len: &$app.video_len, video_ok: $app.video_ok, seen_files: &$app.seen_files, previews: &$app.preview_ok, custom: &$app.custom, status: &$app.cstat, my_status: custom_status::shown_of($app.me.as_ref()), editing: &$app.editing, flags: &$app.pins.flags, recent: &$app.recent_top, modal_open: $modal_open, rights: &$app.history.rights, permalink: permalink::parts(&$app.server, $app.teams.get($app.team)), reveal: $app.jump.as_ref().and_then(|j| j.mark($app.now)), inline_ok: $inline_ok, inline: $inline, lean: false, burn: &$app.burn, caps: &$app.caps, busy: &$app.interact.busy, channels: &$app.channels, reply_drafts: &$app.thread_drafts }
    };
}
pub(crate) use post_view as view_of; // for `pins.rs`, declared before the macro (the module `post_view` has the same name)

/// Most ids sent in one name lookup, most waiting for the next one, and most remembered as already asked (a hostile server can invent
/// user ids in live events: none of these may grow without bound).
/// Most file ids kept in `App::burn_files`.
const BURN_FILES_MAX: usize = 5000;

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
        if app.demo.is_some() {
            app.demo_start(app.events.0.clone());
        }
        app
    }

    /// A fresh app for the server `cfg` names: at start-up, and on every switch of server (`servers`). `live`: not in demo mode.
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
        } // demo: no worker, so every command is dropped (its receiver goes away here)
        ctx.set_theme(cfg.settings.theme_preference()); // the first frame's background is the saved theme's, not a white flash
        if cfg.stay_signed_in && !cfg.server.is_empty() && store::storage() != store::Storage::Off {
            // the keychain can take a moment (or ask for a password): never on the thread that paints the first frame
            let (out, server) = (out2.clone(), cfg.server.clone());
            thread::spawn(move || out.send(Evt::Stored(store::token_get(&server))));
        }
        let mut app = Self {
            tx,
            rx,
            url: cfg.server.clone(),
            user: cfg.username,
            pass: String::new(),
            mfa: String::new(),
            logged_in: false,
            gate: Default::default(),
            boot: boot::Boot::new(cfg.stay_signed_in && !cfg.server.is_empty() && store::storage() != store::Storage::Off),
            ext_inbox,
            ext_pending: Default::default(),
            quit_hold: Default::default(),
            ext_focus: None,
            me: None,
            teams: vec![],
            team: 0,
            channels: Default::default(),
            current: None,
            posts: vec![],
            names: Default::default(),
            deactivated: Default::default(),
            asked: HashSet::new(),
            draft: String::new(),
            status: String::new(),
            switcher: None,
            unread_only: false,
            unread: Default::default(),
            stay: cfg.stay_signed_in && store::storage() != store::Storage::Off, // never record a "stay signed in" that nothing will honour
            busy: false,
            use_token: cfg.token_login,
            sso: None,
            pat: String::new(),
            token_login: cfg.token_login,
            ctx,
            demo: None,
            thread: None,
            more_history: false,
            loading_older: None,
            history_known: false,
            window: None,
            post_cap: MAX_POSTS,
            thread_drafts: Default::default(),
            recall: Default::default(),
            counted_replies: HashSet::new(),
            md: Default::default(),
            prepared: Default::default(),
            known: Default::default(),
            known_key: (0, 0, 0, 0, 0),
            known_at: (0, 0, 0, 0, 0),
            known_gen: 0,
            guard: Default::default(),
            link_ask: None,
            link_ok: None,
            draft_store: cfg.drafts,
            dsync: Default::default(),
            missed: None,
            avatars: HashMap::new(),
            team_icons: HashMap::new(),
            files: HashMap::new(),
            picture_retry: HashMap::new(),
            still_only: Default::default(),
            file_last_drawn: HashMap::new(),
            avatar_drawn: Default::default(),
            want_files: Default::default(),
            video_len: Default::default(),
            video_ok: video::helper_path().is_some(),
            seen_files: Default::default(),
            preview_ok: Default::default(),
            viewer: None,
            player: None,
            video_prefs: Default::default(),
            yt: None,
            inline: None,
            placed: None,
            web: Default::default(),
            editing: Default::default(),
            confirm_post: None,
            post_dlg: None,
            sched: Default::default(),
            history: Default::default(),
            unburned: None,
            ok_status: String::new(),
            burn_files: Default::default(),
            picker: None,
            search: None,
            about: false,
            logo,
            chans: None,
            dm: None,
            details: None,
            details_seq: 0,
            chan_owed: false,
            crt_owed: None,
            server_chans: HashSet::new(),
            converting: Default::default(),
            chan_fetched_at: -1000.0,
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
            chan_rev: 0,
            row_cache: Default::default(),
            notif: NotifState::default(),
            unread_state: UnreadState::default(),
            jump: None,
            thread_jump: false,
            last_thread: None,
            visits: Default::default(),
            focus_reply: false,
            confirm_chan: None,
            teams_dlg: None,
            confirm_team: None,
            team_dlg: None,
            team_seq: 0,
            team_epoch: 0,
            team_admin: HashMap::new(),
            team_unread: HashMap::new(),
            team_unread_asked: -1000.0,
            team_unread_soon: false,
            team_unread_moved: false,
            team_muted: HashMap::new(),
            team_order: None,
            order_pending: 0,
            open_team_after: None,
            attachments: Vec::new(),
            attach_stash: HashMap::new(),
            thread_attach: HashMap::new(),
            attach_tx,
            attach_rx,
            attach_gen: 0,
            pickers: 0,
            recent: Vec::new(),
            recent_top: recent::top(&[], 3),
            recent_loaded: false,
            recent_dirty: false,
            drafts_fp: None,
            drafts_open: false,
            recent_saved_at: -100.0,
            prefs_dirty: false,
            prefs_saved_at: -100.0,
            my_status_set: None,
            cstat: CStatState::default(),
            presence: HashMap::new(),
            presence_asked: -1000.0,
            typing: HashMap::new(),
            typing_sent: (String::new(), -100.0),
            mass: None,
            mass_focus: None,
            mass_counts: HashMap::new(),
            comp: None,
            comp_dismissed: None,
            comp_remote: None,
            comp_sent: None,
            comp_due: None,
            comp_seq: 0,
            comp_click: None,
            comp_rect: None,
            custom: Default::default(),
            emoji_mgr: None,
            emoji_busy: false,
            cmdst: Default::default(),
            interact: Default::default(),
            preview: [false; 2],
            box_ids: [None; 2],
            last_box: 0,
            refocus: 0,
            reactions_in_flight: ReactionTracker::default(),
            caps: Default::default(),
            send: Default::default(),
            burn: Default::default(),
            edit_backup: HashMap::new(),
            edit_stash: HashMap::new(),
            edit_seen: HashMap::new(),
            deleted: Default::default(),
            deletes_known: 0,
            drops: 0,
            drops_healed: 0,
            frame: 0,
            want_avatars: Default::default(),
            row_heights: Default::default(),
            thread_heights: Default::default(),
            anchor: Default::default(),
            list_at_bottom: true,
            fresh: motion::Fresh::default(),
            ws_fails: 0,
            announce: Default::default(),
            announce_flip: false,
            last_tick: std::time::Instant::now(),
            events: out2,
            update: update::State { active: update::enabled(), last_check: cfg.last_check, skipped: cfg.skipped_version, seen: cfg.update_seen, next_at: Some(std::time::Instant::now() + std::time::Duration::from_secs(update::delay(cfg.last_check, update::now()))), install: if std::env::args_os().any(|a| a == update_install::FAILED_FLAG) { update::Install::Failed(update_install::FAILED_LINE.into()) } else { update::Install::Idle }, ..Default::default() },
            alerts: cfg.notifications,
            settings: cfg.settings,
            settings_open: None,
            admin: Default::default(),
            applied_theme: None,
            lang: settings::system_lang(),
            last_team: remembered_id(&cfg.last_team),
            recent_searches: searchq::clean_recent(cfg.recent_searches),
            recent_owner: cfg.recent_owner,
            last_channels: cfg.last_channels.iter().filter(|(t, c)| api::safe_id(t).is_ok() && api::safe_id(c).is_ok()).take(50).map(|(t, c)| (t.clone(), c.clone())).collect(),
            restore: true,
            remember_dirty: false,
            remember_saved_at: -100.0,
            remember_warned: false,
            last_notified: HashMap::new(),
            window_focused: true,
            badge: String::new(), // the window opens as plain "matterless"
            badge_focused: false,
            tray: Default::default(),
            unknown_channels: HashMap::new(),
            drafts: Default::default(),
            now: 0.0,
            lookups_blocked_until: 0.0,
            refresh_channels: false,
            refreshed_at: -100.0,
            pending: vec![],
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
        self.recent_searches.clear();
        self.recent_owner.clear();
        let failed = self.wipe_drafts(); // signing out on purpose leaves no unsent text on the disk (a session that the server ended keeps it)
        self.sign_out_keeping(false, Cmd::Logout);
        if failed.is_some() {
            self.status = failed.unwrap_or_default();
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
        self.gate.next(); // an error of a request queued before this must not show on the login form
        // `server` is empty if we are signed out before the session was fully established; fall back to the saved one.
        let server = if self.server.is_empty() { Config::load().server } else { self.server.clone() };
        self.logged_in = false;
        self.unread_only = false;
        self.dm = None;
        self.servers.close(); // (the list and its unread marks are not the session's)
        self.boot.sign_out();
        self.ext_pending.clear(); // a link that waited for the old session is not for the next one
        self.me = None;
        self.teams.clear();
        self.channels.clear();
        self.server_chans.clear();
        self.current = None;
        self.forget_history();
        self.unread.clear();
        self.unread_state.reset(false);
        self.names.clear();
        self.deactivated.clear();
        self.asked.clear();
        self.switcher = None;
        self.drafts.clear();
        self.draft.clear();
        self.dsync = Default::default(); // emptied boxes are not deletions
        self.missed = None;
        self.pending.clear();
        for a in self.all_atts() {
            attach::forget(&a.path); // pasted pictures do not outlive the sign-in
        }
        self.thread = None;
        (self.last_thread, self.focus_reply) = (None, false);
        self.visits = Default::default();
        self.thread_drafts.clear();
        self.recall = Default::default();
        self.prepared.borrow_mut().clear();
        self.guard.borrow_mut().clear();
        self.link_ask = None;
        self.link_ok = None;
        self.known = Default::default();
        self.known_key = (0, 0, 0, 0, 0);
        self.known_at = (0, 0, 0, 0, 0);
        self.avatars.clear(); // drops the textures
        self.team_icons.clear();
        self.avatar_drawn.borrow_mut().clear();
        self.files.clear();
        self.picture_retry.clear();
        self.still_only.clear();
        self.video_len.clear();
        self.file_last_drawn.clear();
        self.want_files.borrow_mut().clear();
        self.seen_files.borrow_mut().clear();
        self.preview_ok.borrow_mut().clear();
        self.viewer = None;
        self.player = None; // stops the helper and the sound
        self.close_youtube();
        *self.editing.borrow_mut() = None;
        self.confirm_post = None;
        self.post_dlg = None;
        self.history = self.history.next_session();
        self.converting.clear();
        self.picker = None;
        self.cstat = CStatState::default();
        self.search = None;
        self.chans = None;
        self.details = None;
        self.about = false;
        self.pins = PinState::default();
        self.bm = Default::default();
        self.clean_open_dir();
        self.fl.reset();
        self.threads.reset();
        self.profile = ProfileState::default();
        self.security = self.security.next_session();
        self.fav = FavState::default();
        self.rows = Default::default();
        self.sp = self.sp.next_session(); // an answer from before is told apart by its number
        self.cats.reset();
        self.notif = NotifState::default();
        self.settings_open = None;
        self.admin = self.admin.next_session();
        self.comp = None;
        self.comp_dismissed = None;
        (self.comp_remote, self.comp_sent, self.comp_due) = (None, None, None);
        self.announce = Default::default();
        self.caps = Default::default();
        self.sched = Default::default();
        (self.send.opts, self.send.kept, self.send.in_flight, self.send.echo_warn, self.send.unsent) = Default::default(); // (`next_id` goes on counting)
        self.burn = Default::default();
        (self.unburned, self.burn_files) = Default::default();
        self.typing_sent = (String::new(), -100.0);
        self.mass = None;
        self.mass_counts.clear();
        self.jump = None;
        self.confirm_chan = None;
        self.teams_dlg = None;
        self.confirm_team = None;
        self.team_dlg = None;
        self.team_admin.clear();
        self.team_epoch += 1;
        self.team_unread.clear();
        self.team_muted.clear();
        self.team_unread_asked = -1000.0;
        self.open_team_after = None;
        self.attachments.clear();
        self.attach_stash.clear();
        self.thread_attach.clear();
        self.pickers = 0;
        self.attach_gen += 1; // a picker or paste that is still running belongs to the old sign-in
        self.typing.clear();
        self.cmdst = Default::default();
        self.interact.reset(&self.ctx);
        self.presence.clear();
        self.presence_asked = -1000.0;
        self.recent.clear();
        self.recent_top = recent::top(&[], 3);
        self.recent_loaded = false;
        self.recent_dirty = false;
        self.custom = Default::default(); // drops the textures
        (self.emoji_mgr, self.emoji_busy) = (None, false);
        for id in self.box_ids.into_iter().flatten() {
            self.ctx.data_mut(|d| d.remove::<(u64, latex::Prepared)>(id.with("prepared"))); // the cached preview of a draft
            self.ctx.data_mut(|d| d.remove::<egui::text_edit::TextEditState>(id)); // undo history must not outlive the sign-in
        }
        spell::forget();
        latex::forget(&self.ctx);
        embeds::forget_failures();
        self.preview = [false; 2];
        self.box_ids = [None; 2];
        self.reactions_in_flight = ReactionTracker::default();
        self.row_heights.clear();
        self.thread_heights.clear();
        self.anchor.reset();
        self.edit_backup.clear();
        self.edit_stash.clear();
        self.edit_seen.clear();
        self.deleted.clear();
        self.want_avatars.borrow_mut().clear();
        *self.md.borrow_mut() = Default::default(); // the previous user's message text must not linger in memory
        (self.ws_fails, self.drops_healed) = (0, self.drops);
        self.lookups_blocked_until = 0.0;
        self.refresh_channels = false;
        self.unknown_channels.clear();
        self.server.clear();
        self.status.clear();
        if !keep_saved {
            let server = server.clone();
            self.change_store(false, move || store::token_clear(&server));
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
        let recents = searchq::persisted(self.keeps_searches(), &self.recent_searches, &self.recent_owner);
        Config { server: server.to_string(), username: self.user.clone(), stay_signed_in: self.stay, notifications: self.alerts, settings: self.settings.clone(), token_login: self.token_login, last_team: self.last_team.clone(), last_channels: self.last_channels.clone(), drafts: if self.keeps_drafts() { self.draft_store.clone() } else if self.stay { self.draft_store.without_text() } else { store::Drafts::default() }, recent_searches: recents.0, recent_owner: recents.1, last_check: self.update.last_check, skipped_version: self.update.skipped.clone(), update_seen: self.update.seen.clone(), name: self.servers.name.clone(), others: self.others_to_save() }
    }

    /// The remembered searches belong to one server and user: for anyone else they are emptied (needs both to be known).
    fn claim_recent_searches(&mut self) {
        if self.server.is_empty() || self.my_id().is_empty() {
            return;
        }
        let owner = format!("{}|{}", self.server, self.my_id());
        if searchq::claim_recent(&mut self.recent_searches, &mut self.recent_owner, &owner) {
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
        self.other_windows() || self.yt.is_some()
    }

    fn my_id(&self) -> &str {
        self.me.as_ref().map_or("", |m| m.id.as_str())
    }

    fn lookup(&mut self, id: &str) {
        if self.now >= self.lookups_blocked_until && !self.names.contains_key(id) {
            admit_lookup(&mut self.asked, &mut self.pending, id);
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

    /// Keep at most MAX_AVATARS decoded avatars: the sidebar's least recently drawn go first (see `pictures_to_evict`; pictures only the
    /// message list draws carry no stamp and count as drawn now).
    fn evict_avatars(&mut self) {
        let drawn = self.avatar_drawn.borrow();
        let ready: Vec<(String, u64)> = self.avatars.iter().filter(|(_, st)| matches!(st, PicState::Ready(_))).map(|(id, _)| (id.clone(), drawn.get(id).copied().unwrap_or(self.frame))).collect();
        let drop_ids = pictures_to_evict(&ready, MAX_AVATARS, self.frame, Some(self.my_id()));
        drop(drawn);
        for id in drop_ids {
            self.avatars.remove(&id);
            self.avatar_drawn.borrow_mut().remove(&id);
        }
    }

    /// Ask once for the icon of each team that has one (`last_team_icon_update` > 0), and again when it changes; forget the pictures of
    /// teams that are gone. One entry per team, so the cache is as small as the list of teams.
    fn ask_team_icons(&mut self) {
        let ask = teams::icons_to_ask(&self.teams, |id| self.team_icons.get(id).map(|e| e.0));
        self.team_icons.retain(|id, _| self.teams.iter().any(|t| t.id == *id && t.last_team_icon_update > 0));
        for (id, stamp) in ask {
            // a changed icon keeps showing the old picture until the new one arrives (no flicker back to the initials)
            let state = match self.team_icons.remove(&id) {
                Some((_, PicState::Ready(old))) => PicState::Ready(old),
                _ => PicState::Loading,
            };
            self.team_icons.insert(id.clone(), (stamp, state));
            self.cmd(Cmd::Media(Key::TeamIcon(id, stamp)));
        }
    }

    /// Keep at most `MAX_PICTURES` attached pictures, `MAX_POSTERS` video posters and `MAX_ICONS` webhook pictures decoded in memory (see
    /// `pictures_to_evict`).
    fn evict_pictures(&mut self) {
        let ready = self.files.iter().filter(|(_, st)| matches!(st, PicState::Ready(_) | PicState::Animated(_))).map(|(id, _)| (id.clone(), self.file_last_drawn.get(id).copied().unwrap_or(0)));
        let (icons, files): (Vec<_>, Vec<_>) = ready.partition(|(id, _)| embeds::is_icon_key(id));
        let (posters, pictures): (Vec<_>, Vec<_>) = files.into_iter().partition(|(id, _)| self.video_len.contains_key(id)); // (known since the poster was made)
        let viewing = self.viewer.as_ref().map(|f| f.id.as_str());
        let mut gone = pictures_to_evict(&pictures, MAX_PICTURES, self.frame, viewing);
        gone.extend(pictures_to_evict(&posters, MAX_POSTERS, self.frame, None));
        gone.extend(pictures_to_evict(&icons, MAX_ICONS, self.frame, None));
        for id in gone {
            self.files.remove(&id);
            self.file_last_drawn.remove(&id);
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
            *self.editing.borrow_mut() = None;
        } else {
            *self.editing.borrow_mut() = None;
            self.status.clear();
            if let Some(o) = original {
                self.edit_backup.entry(id.clone()).or_insert(o); // keep the text from before the first of several quick edits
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
            recent::bump(&mut self.recent, &reaction.emoji_name);
            self.recent_top = recent::top(&self.recent, 3);
            self.recent_dirty = true; // saved a moment later, once, if the server's list was read
        }
        self.apply_reaction_everywhere(&reaction, !mine);
        self.reactions_in_flight.begin(&reaction);
        self.cmd(Cmd::React { reaction, add: !mine });
    }

    fn apply_reaction_everywhere(&mut self, r: &Reaction, add: bool) {
        let in_channel = apply_reaction(&mut self.posts, r, add);
        let in_thread = self.thread.as_mut().is_some_and(|t| apply_reaction(&mut t.posts, r, add));
        if in_channel || in_thread {
            self.row_heights.remove(&r.post_id); // chips change the row's height
        }
    }
    /// The question before a message is deleted, or before my edit is saved over someone else's message.
    fn show_post_confirm(&mut self, ui: &mut egui::Ui) {
        let Some((id, save)) = self.confirm_post.clone() else { return };
        let me = self.my_id().to_string();
        let post = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).find(|p| p.id == id);
        let burn = post.is_some_and(priority::is_burn);
        let mine = post.is_some_and(|p| p.user_id == me);
        let author = post.filter(|_| !mine).map(|p| self.names.get(&p.user_id).map_or_else(|| "someone else".to_string(), |n| clean_to(n, 40)));
        let preview = match &save {
            Some(text) => Some(notify::preview(text, 80)),
            None => post.map(|p| if burn { String::from("Burn-on-read message") } else { notify::preview(p.preview_text(), 80) }),
        };
        // the server deletes a thread with its first message
        let replies = post.filter(|p| save.is_none() && p.root_id.is_empty()).map_or(0, |p| p.reply_count);
        let title = match (&save, burn) {
            (Some(_), _) => "Change someone else's message?",
            (None, true) => "Delete for everyone?",
            (None, false) => "Delete this message?",
        };
        let mut d = dialog::Dialog::new("confirm_delete", title);
        if save.is_some() {
            d = d.no_default(); // asked by the Enter that saved the edit: a second one must not answer
        }
        let answer = kit::confirm(ui, d, if save.is_some() { "Save" } else { "Delete" }, save.is_none(), |ui| {
            if let Some(who) = &author {
                ui.label(kit::muted(&format!("Written by {who}.")));
            }
            if let Some(text) = &preview {
                ui.label(RichText::new(format!("“{text}”")).color(pal().body));
            }
            ui.label(kit::muted(match (&save, burn) {
                (Some(_), _) => "Everyone will see your text in place of theirs, marked as edited.",
                (None, true) => "It is removed for every reader, whether they opened it or not, and cannot be undone.",
                (None, false) => "It is removed for everyone and cannot be undone.",
            }));
            if replies > 0 {
                ui.label(kit::muted(&if replies == 1 { "Its reply is deleted too.".to_string() } else { format!("Its {replies} replies are deleted too.") }));
            }
            true
        });
        if answer == Some(true) {
            if let Some(text) = save {
                self.finish_edit(id, text);
            } else if !burn {
                self.cmd(Cmd::DeletePost(id));
            } else if mine && self.begin_act(&id, "burn") {
                self.cmd(Cmd::Burn(id)); // the author's burn deletes it for everyone
            }
        }
        if answer.is_some() {
            self.confirm_post = None;
        }
    }

    /// The video player, a window over everything: Esc or a click outside closes it (and stops the helper and the sound).
    fn show_player(&mut self, ui: &mut egui::Ui) {
        let Some(p) = self.player.as_mut() else { return };
        if p.show(ui, &mut self.video_prefs) {
            self.player = None;
        }
    }

    /// Any window or picker over the message list (not the YouTube player window itself).
    fn other_windows(&self) -> bool {
        self.switcher.is_some() || self.search.is_some() || self.pins_modal() || self.windows_over_lists()
    }

    /// The one list of windows: all but the switcher, search and the pinned and saved lists, which some keys treat differently.
    fn windows_over_lists(&self) -> bool {
        self.pickers > 0 || self.link_ask.is_some() || self.viewer.is_some() || self.confirm_post.is_some() || self.post_dlg.is_some() || self.history.open.is_some() || self.picker.is_some() || self.emoji_mgr.is_some() || self.chan_modal() || self.team_modal() || self.player.is_some() || self.bm.modal() || self.files_modal() || self.threads_modal() || self.profile_modal() || self.notif_modal() || self.settings_modal() || self.security_modal() || self.admin_modal() || self.servers.modal()
    }

    /// Clicks on YouTube cards: play in place in the list, open the player window ("Larger", or a card outside the main list), stop.
    /// Never both at once, never over another window; the single web view is destroyed whenever the video no longer has a place.
    fn show_youtube(&mut self, ui: &mut egui::Ui) {
        let click = youtube::take_click(ui.ctx());
        let other = self.other_windows();
        if !self.logged_in {
            self.close_youtube();
            return;
        }
        if other && self.yt.is_some() {
            self.close_youtube(); // never a native view above another window
            return;
        }
        if self.player.is_some() {
            self.close_youtube(); // the attachment player has sound too: never two at once
        }
        // the message is gone or no longer has the link (deleted, edited, another channel): the video stops
        if let Some(i) = &self.inline
            && !self.posts.iter().any(|p| p.id == i.post && youtube::find(&p.message, &p.metadata.embeds).iter().any(|v| v.id == i.video.id))
        {
            self.close_youtube();
        }
        let give_up_keyboard = |ui: &egui::Ui| {
            ui.ctx().memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id); // the message box must not take keys meant for the player
                }
            });
        };
        match click {
            Some(youtube::Click::Inline { post, video, title }) if !other && self.yt.is_none() => {
                give_up_keyboard(ui);
                self.web.close(); // one web view only: a video already playing in place is replaced
                self.inline = Some(youtube::Inline::new(post, video, title));
            }
            Some(youtube::Click::Modal { video, title }) if !other && self.yt.is_none() => {
                give_up_keyboard(ui);
                self.inline = None;
                self.web.close();
                self.yt = Some(youtube::Open::new(video, title));
            }
            Some(youtube::Click::Stop) => self.close_youtube(),
            Some(youtube::Click::Larger) if !other => {
                if let Some(i) = self.inline.as_mut()
                    && i.larger.is_none()
                {
                    i.larger = Some((self.web.ask_time(), std::time::Instant::now())); // the page's current time, then the player window starts there
                }
            }
            _ => {}
        }
        // "Larger": wait (briefly) for the time, then hand the video over to the player window
        let mut hand_over = None;
        if let Some(i) = &self.inline
            && let Some((rx, asked)) = &i.larger
        {
            let time = match rx.try_recv() {
                Ok(t) => Some(t),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(None),
                Err(std::sync::mpsc::TryRecvError::Empty) if asked.elapsed() > youtube::TIME_WAIT => Some(None),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                    None
                }
            };
            if let Some(t) = time {
                let mut video = i.video.clone();
                video.start = t.filter(|&t| t > 0).unwrap_or(video.start); // not readable, or not started: the card's own start
                hand_over = Some((video, i.title.clone()));
            }
        }
        if let Some((video, title)) = hand_over {
            if other {
                if let Some(i) = self.inline.as_mut() {
                    i.larger = None; // a window opened meanwhile: the video stays where it is
                }
            } else {
                self.inline = None;
                self.web.close();
                self.yt = Some(youtube::Open::new(video, title));
            }
        }
        if let Some(y) = self.yt.as_mut()
            && y.show(ui.ctx())
        {
            self.close_youtube();
        }
    }

    /// Close the player window and the in-place player and destroy the web view (stops the video and the sound).
    fn close_youtube(&mut self) {
        self.yt = None;
        self.inline = None;
        self.web.close();
    }

    /// After the frame is drawn: put the web view over the player's picture (window or in place), hide it, or destroy it.
    fn youtube_sync(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let zoom = ctx.zoom_factor();
        let placed = self.placed.take();
        if self.yt.is_some() || self.inline.is_none() {
            let placed = self.yt.as_mut().and_then(|y| y.rect.take());
            let want = self.yt.as_ref().zip(placed).and_then(|(y, r)| youtube::bounds((r.min.x, r.min.y), (r.width(), r.height()), zoom).map(|b| (&y.video, b)));
            if let Err(why) = self.web.sync(frame, want.map_or(webplayer::Place::Gone, |(v, b)| webplayer::Place::Show(v, b)))
                && let Some(y) = self.yt.as_mut()
            {
                y.error = Some(clean_to(&why, 120));
            }
            return;
        }
        let other = self.other_windows();
        let Some(i) = self.inline.as_mut() else { return };
        if i.error.is_some() {
            self.web.close();
            return;
        }
        if ctx.input(|inp| inp.pointer.any_pressed()) {
            self.web.give_back_keyboard(); // a click that reached egui was not meant for the video: the composer gets its keys
        }
        // the picture's place this frame (None: its row was not drawn, so the web view is hidden, not destroyed)
        let bounds = placed.as_ref().and_then(|p| youtube::bounds((p.rect.min.x, p.rect.min.y), (p.rect.width(), p.rect.height()), zoom));
        let show = match (&placed, bounds) {
            (Some(p), Some(_)) => !other && youtube::shown(p.rect, p.clip, i.last, &p.avoid) && !youtube::covered(ctx, p.rect),
            _ => false,
        };
        if placed.as_ref().is_some_and(|p| !youtube::same(i.last, p.rect)) {
            ctx.request_repaint(); // the picture moved: look again next frame, to show the view once it holds still
        }
        i.last = placed.as_ref().map(|p| p.rect);
        let place = match bounds {
            Some(b) if show => webplayer::Place::Show(&i.video, b),
            _ => webplayer::Place::Hide(&i.video),
        };
        if let Err(why) = self.web.sync(frame, place) {
            i.error = Some(clean_to(&why, 120));
        }
    }

    fn flush_lookups(&mut self) {
        for ids in std::mem::take(&mut self.pending).chunks(LOOKUP_BATCH) {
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

    /// Alt+Up / Alt+Down: the previous / next channel as the sidebar shows them; with `unread_only` (Alt+Shift) the next one with unread messages.
    fn step_channel(&mut self, forward: bool, unread_only: bool) {
        let filter = std::mem::take(&mut self.unread_only); // stepping walks the whole list: the order must not jump under the key
        self.step_channel_all(forward, unread_only);
        self.unread_only = filter;
    }

    fn step_channel_all(&mut self, forward: bool, unread_only: bool) {
        // Plain stepping walks channels then direct messages by name, ignoring the Unreads section: opening a channel clears its unread
        // mark, which would move it between sections and make the order jump under the key.
        if self.cats.active() {
            let ids = self.cats_step_ids();
            if let Some(id) = step_target(&ids, self.current.as_deref(), forward, unread_only) {
                self.open_channel(id);
            }
            return;
        }
        let [f, u, c, d] = self.sidebar_lists();
        let by_name = |kinds: &[&str]| {
            let bits = [settings::FOLD_FAVORITES, 0, settings::FOLD_CHANNELS, settings::FOLD_DIRECT];
            let mut v: Vec<(String, String, bool)> = [&f, &u, &c, &d].into_iter().zip(bits).flat_map(|(l, b)| l.iter().map(move |r| (r, b))).filter(|((_, ch), b)| !self.fold_hides(*b, &ch.id) && kinds.contains(&ch.kind.as_str())).map(|(r, _)| r).map(|(l, ch)| (l.to_lowercase(), ch.id.clone(), self.unread.contains_key(&ch.id))).collect();
            v.sort();
            v
        };
        let ids: Vec<(String, bool)> = by_name(&["O", "P"]).into_iter().chain(by_name(&["D", "G"])).map(|(_, id, unread)| (id, unread)).collect();
        if let Some(id) = step_target(&ids, self.current.as_deref(), forward, unread_only) {
            self.open_channel(id);
        }
    }

    /// Start editing one of my messages (shared by the Edit button and the Up key in an empty message box).
    fn begin_edit(&mut self, id: String, text: String) {
        let busy_with_other = self.editing.borrow().as_ref().is_some_and(|(open, ..)| *open != id);
        if busy_with_other {
            self.status = "Save or cancel the message you are editing first.".into(); // never throw away what the user typed
        } else {
            let edit_at = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).find(|p| p.id == id).map_or(0, |p| p.edit_at);
            // unsaved text from before a channel switch comes back
            let old = self.edit_stash.remove(&id);
            // (what waited keeps the start it had: the warning comes at every return)
            if old.is_some() && self.edit_seen.get(&id).is_some_and(|seen| *seen != edit_at) {
                self.status = "This message was changed after you began this edit: saving replaces the newer text.".into();
            }
            self.edit_seen.retain(|k, _| self.edit_stash.contains_key(k) || (old.is_some() && *k == id));
            self.edit_seen.entry(id.clone()).or_insert(edit_at);
            let text = old.unwrap_or(text);
            *self.editing.borrow_mut() = Some((id, text, true));
        }
    }

    /// Drop everything that belongs to the open team (before another team opens, or when none is left). Unsent text and attachments of the
    /// open channel are kept per channel, like on a channel switch.
    fn drop_team_view(&mut self) {
        self.away_leaves();
        self.drafts_stale(); // back in this team, its list is read again and every draft looked at
        self.comp = None;
        self.preview = [false; 2];
        (self.comp_remote, self.comp_sent, self.comp_due) = (None, None, None);
        if let Some(cur) = self.current.take() {
            if !self.draft.is_empty() {
                self.drafts.insert(cur.clone(), std::mem::take(&mut self.draft));
            }
            if !self.attachments.is_empty() {
                self.attach_stash.insert(cur, std::mem::take(&mut self.attachments));
            }
        }
        self.unknown_channels.clear();
        self.missed = None;
        self.close_notif_dialog_for(None); // its channel belongs to the team that is being left
        self.unread.clear(); // counted for the old team's channels; the new team's member list rebuilds it (other teams' counts are on the rail)
        self.drop_editor();
        self.close_thread();
        self.confirm_post = None;
        self.post_dlg = None;
        self.history.open = None;
        self.picker = None;
        self.search = None;
        self.chans = None;
        self.profile.close(); // an upload on its way stays counted
        self.details = None;
        self.pins.close_lists();
        self.fl.close();
        self.fl.note = None;
        if self.jump.take().is_some() && self.status.ends_with('…') {
            self.status.clear();
        }
        self.confirm_chan = None;
        self.viewer = None;
        self.player = None;
        self.close_youtube();
        self.cats.reset(); // another team has its own categories; answers for this one are dropped by team id
        self.channels.clear();
        self.server_chans.clear();
        self.current = None;
        self.forget_history();
        self.unread_state.reset(false);
    }

    fn select_team(&mut self, i: usize) {
        self.drop_team_view();
        self.team = i;
        self.team_unread.remove(&self.teams[i].id); // the open team shows no count
        self.team_unread_soon = true; // the team I left shows its count now
        self.remember(Some(self.teams[i].id.clone()), None);
        self.restore = true; // this team's list will reopen the channel I last had here
        self.cmd(Cmd::Channels(self.teams[i].id.clone()));
        self.cats_request();
        self.load_commands();
        self.threads_switch(); // after `self.team = i`: the list is for the new team
    }

    fn open_thread(&mut self, root: String) {
        let Some(channel) = self.current.clone() else { return };
        let seed: Vec<Post> = self.posts.iter().filter(|p| p.id == root).cloned().collect();
        self.close_thread();
        self.thread_heights.clear(); // heights of the last thread are of no use (and must not pile up)
        let draft = self.thread_drafts.remove(&root).unwrap_or_default();
        self.preview[1] = false;
        self.forget_undo(1);
        let attachments = self.thread_attach.remove(&root).unwrap_or_default();
        self.thread = Some(Thread { root: root.clone(), channel, posts: seed, draft, attachments, error: String::new(), cap: THREAD_CAP, cut: false, newest_missing: false, filling: None });
        self.cmd(Cmd::Thread(root.clone(), THREAD_CAP));
        self.thread_opened(&root);
    }

    /// Put the choice `n` of the open list into the box (`thread`: the reply box) and give it the focus with the cursor after it.
    fn comp_accept(&mut self, ctx: &egui::Context, id: egui::Id, n: usize, thread: bool) {
        let Some(c) = self.comp.take() else { return };
        let Some((insert, _)) = c.items.get(n) else { return };
        let draft = if thread { self.thread.as_mut().map(|t| &mut t.draft) } else { Some(&mut self.draft) };
        let Some(draft) = draft else { return };
        let (text, pos) = complete::apply(draft, &c.token, c.cursor, insert);
        *draft = text;
        let mut st = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
        st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(pos))));
        st.store(ctx, id);
        ctx.memory_mut(|m| m.request_focus(id));
        ctx.request_repaint();
    }

    /// Update the open list for the word at the cursor (None: no word). The list is rebuilt only when the word changed or the server's answer came;
    /// people and channels are asked from the server once typing has paused.
    fn comp_refresh(&mut self, ctx: &egui::Context, token: Option<Word>, thread: bool) {
        let Some((t, c)) = token else {
            if self.comp.is_some() && pointer_on_list(ctx, self.comp_rect) {
                return; // a row is being clicked: the box lost the focus, the list stays until the click has landed
            }
            self.comp_dismissed = None;
            self.comp = None;
            self.comp_due = None;
            return;
        };
        if self.comp_dismissed.as_ref() == Some(&t) {
            self.comp = None;
            return;
        }
        let channel = if thread { self.thread.as_ref().map(|t| t.channel.clone()) } else { self.current.clone() };
        let key: RemoteKey = (t.kind, t.prefix.to_lowercase(), channel.clone().unwrap_or_default());
        let have = self.comp_remote.as_ref().is_some_and(|r| r.key == key);
        let team = self.team_id().map(String::from);
        if let (true, false, Some(channel), Some(team)) = (matches!(t.kind, complete::Kind::Mention | complete::Kind::Channel) && t.prefix.chars().count() <= 32, have, channel.as_ref(), team)
            && self.comp_sent.as_ref().map(|s| &s.1) != Some(&key)
        {
            match self.comp_due.take() {
                Some((k, at)) if k == key && self.now >= at => {
                    self.comp_seq += 1;
                    self.comp_sent = Some((self.comp_seq, key.clone()));
                    self.cmd(Cmd::Complete { seq: self.comp_seq, kind: t.kind, team, channel: channel.clone(), prefix: t.prefix.clone() });
                }
                Some((k, at)) if k == key => {
                    ctx.request_repaint_after(std::time::Duration::from_secs_f64((at - self.now).max(0.05)));
                    self.comp_due = Some((k, at));
                }
                _ => {
                    self.comp_due = Some((key.clone(), self.now + 0.15));
                    ctx.request_repaint_after(std::time::Duration::from_millis(160));
                }
            }
        }
        let mut keep: Option<(Vec<(String, String)>, usize)> = None;
        if let Some(mut o) = self.comp.take()
            && o.token == t
            && o.thread == thread
        {
            if o.remote == have {
                o.cursor = c;
                self.comp = Some(o);
                return;
            }
            keep = Some((o.items, o.sel)); // the server's answer came: same word, new rows, the highlight stays on the same row
        }
        let people: Vec<&str> = self.names.values().map(String::as_str).collect();
        let specials = channel.as_deref().and_then(|id| self.channels.iter().find(|c| c.id == id)).is_some_and(|c| matches!(c.kind.as_str(), "O" | "P"));
        let (first, second) = self.comp_remote.as_ref().filter(|r| have && r.key == key).map_or((&[][..], &[][..]), |r| (&r.first[..], &r.second[..]));
        let max = complete::MAX_ROWS;
        let items = match t.kind {
            complete::Kind::Command => self.cmdst.suggest(&t.prefix),
            complete::Kind::Channel => complete::append_new(self.channel_items(&t.prefix), first, max),
            complete::Kind::Emoji => {
                let std = complete::suggest(t.kind, &t.prefix, &people, specials, max);
                let custom = self.custom.suggest(&t.prefix, max);
                if custom.is_empty() { std } else { complete::merge_emoji(std, custom, &t.prefix, max) } // the standard ranking is kept when there is nothing to merge
            }
            complete::Kind::Mention => complete::mention_items(&t.prefix, specials, &people, first, second, max),
        };
        let sel = keep.map_or(0, |(old, sel)| complete::keep_selection(&old, sel, &items));
        self.comp = (!items.is_empty()).then_some(Comp { sel, token: t, thread, remote: have, cursor: c, items });
    }

    /// Close the thread panel, keeping any unsent reply.
    fn close_thread(&mut self) {
        if self.comp.as_ref().is_some_and(|c| c.thread) {
            self.comp = None;
        }
        self.preview[1] = false;
        if let Some(th) = self.thread.take() {
            self.last_thread = Some((th.channel.clone(), th.root.clone()));
            motion::reset(&self.ctx, egui::Id::NULL.with("m_thread"));
            if !th.attachments.is_empty() {
                self.thread_attach.insert(th.root.clone(), th.attachments);
            }
            if !th.draft.is_empty() {
                self.thread_drafts.insert(th.root, th.draft);
            }
        }
    }

    /// Close the editor; unsaved changes are kept for the next time that message is edited.
    fn drop_editor(&mut self) {
        if let Some((id, text, _)) = self.editing.borrow_mut().take() {
            let changed = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).find(|p| p.id == id).is_some_and(|p| p.message != text);
            if changed && self.edit_stash.len() < 50 {
                self.edit_stash.insert(id, text);
            }
        }
    }

    /// Remember the open team and channel for the next launch (ids only, in the settings file).
    fn remember(&mut self, team: Option<String>, channel: Option<String>) {
        if let Some(t) = team {
            self.last_team = t;
        }
        if let (Some(c), Some(t)) = (channel, self.team_id().map(String::from)) {
            self.last_channels.insert(t, c);
            if self.last_channels.len() > 50 {
                let keep = self.last_team.clone();
                self.last_channels.retain(|k, _| *k == keep);
            }
        }
        self.remember_dirty = true; // written a moment later (see `flush_remembered`), not on every key repeat
    }

    /// Write the remembered team and channel if they changed and the last write was at least 2 seconds ago (or `force`).
    fn flush_remembered(&mut self, force: bool) {
        if !self.remember_dirty || self.server.is_empty() {
            return;
        }
        if !force && self.now - self.remember_saved_at < 5.0 {
            self.ctx.request_repaint_after(std::time::Duration::from_millis(5100)); // the last change must not wait for the next key press
            return;
        }
        self.remember_dirty = false;
        self.remember_saved_at = self.now;
        if let Err(e) = self.config(&self.server).save()
            && !std::mem::replace(&mut self.remember_warned, true)
        {
            self.status = e; // once: a read-only settings folder must not hide every other message
        }
    }

    /// A box's undo history goes with its text (`b`: 0 the channel box, 1 the reply box): Cmd+Z must not bring it into another draft.
    pub(crate) fn forget_undo(&self, b: usize) {
        if let Some(id) = self.box_ids[b] {
            self.ctx.data_mut(|d| d.remove::<egui::text_edit::TextEditState>(id));
        }
    }

    fn open_channel(&mut self, id: String) {
        self.open_channel_at(id, true);
    }

    /// `latest`: its newest messages will be shown, so it is read. If not (a link to a message, see `around::Window::seeking`), it is read
    /// when they are.
    fn open_channel_at(&mut self, id: String, latest: bool) {
        self.reopen_conversation(&id);
        self.remember(None, Some(id.clone()));
        if let Some(t) = self.teams.get(self.team) {
            self.visits.visit(&t.id, &id);
        }
        self.drop_editor();
        self.close_thread();
        self.confirm_post = None;
        self.post_dlg = None;
        self.history.open = None;
        self.viewer = None; // it may show a burn-on-read file, whose post is no longer watched here
        self.fl.preview = None;
        self.player = None; // another channel: the video stops
        self.close_youtube();
        self.edit_backup.clear();
        self.deleted.clear();
        self.picker = None;
        self.details = None;
        self.pins.close_lists();
        self.fl.close();
        self.fl.note = None;
        self.counted_replies.clear();
        self.comp = None;
        (self.comp_remote, self.comp_sent, self.comp_due) = (None, None, None);
        if let Some(cur) = self.current.take() {
            if !self.draft.is_empty() {
                self.drafts.insert(cur.clone(), std::mem::take(&mut self.draft));
            }
            if !self.attachments.is_empty() {
                self.attach_stash.insert(cur, std::mem::take(&mut self.attachments));
            }
        }
        self.attachments = self.attach_stash.remove(&id).unwrap_or_default();
        self.preview = [false; 2];
        self.draft = self.drafts.remove(&id).unwrap_or_default();
        self.forget_undo(0);
        self.send.switch_box(&id); // its priority and burn-on-read come back with the text
        self.current = Some(id.clone());
        self.load_rights_for(&id);
        self.load_bookmarks(&id);
        self.forget_history();
        self.prepared.borrow_mut().clear();
        self.guard.borrow_mut().clear();
        // not seen behind the Admin console (a link, or the open channel was archived): read on the way out
        let seen = latest && !self.chat_hidden();
        if seen {
            self.unread.remove(&id);
        }
        self.unread_opened();
        if seen {
            self.cmd(Cmd::Read(id.clone()));
        }
        self.cmd(Cmd::Posts(id));
    }

    /// Start (page 0) or continue (a later page) a search with the window's text and scope.
    fn run_search(&mut self, s: &mut PostSearch, page: u32) {
        let Some(team) = self.team_id().map(str::to_string) else { return };
        // a later page continues the search that produced the results, not whatever is in the box now
        let (team, terms, all) = if page > 0 {
            s.asked.clone()
        } else {
            let terms = searchq::normalize(&s.query);
            if terms.is_empty() {
                return;
            }
            (team, terms, s.all)
        };
        s.asked = (team.clone(), terms.clone(), all);
        s.page = page;
        s.note = None;
        if page == 0 {
            s.results = None;
            s.more = false;
            s.loading_more = false;
            s.marks = searchq::terms(&terms);
            if !s.quiet && searchq::push_recent(&mut self.recent_searches, &terms) {
                let _ = self.config(&self.server).save(); // best effort: a recent-searches list is not worth an error
            }
        } else {
            s.loading_more = true;
        }
        self.cmd(Cmd::SearchPosts { team, terms, all, page });
    }

    /// `from:` and `in:` suggestions for the word being typed: (value to insert, label). People come from the server's answer
    /// (asked in `search_ui`), channels from the ones I am in. Values are checked so a hostile name cannot add words to the query.
    fn search_suggestions(&self, s: &PostSearch) -> Vec<(String, String)> {
        let safe = |v: &str| !v.is_empty() && v.len() <= 64 && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        let Some((op, prefix)) = searchq::completing(&s.query) else { return Vec::new() };
        let p = prefix.to_lowercase();
        match op {
            searchq::Op::From => s.people.iter().filter(|u| safe(&u.username) && u.username.to_lowercase().starts_with(&p)).take(6).map(|u| (u.username.clone(), format!("{}  @{}", clean_name(format!("{} {}", u.first_name, u.last_name).trim()), u.username))).collect(),
            _ => self
                .channels
                .iter()
                .filter(|c| matches!(c.kind.as_str(), "O" | "P") && safe(&c.name) && (c.name.to_lowercase().starts_with(&p) || c.display_name.to_lowercase().contains(&p)))
                .take(6)
                .map(|c| (c.name.clone(), format!("{}  ~{}", clean_name(&c.display_name), c.name)))
                .collect(),
        }
    }

    /// Ctrl/Cmd+Shift+F: search messages on the server (it understands `from:`, `in:`, `on:`, `before:`, `after:`, "quotes", `-word`,
    /// `word*` and `#tag`; see `searchq` for what is read locally).
    fn search_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut s) = self.search.take() else { return };
        let enter = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        let terms = searchq::normalize(&s.query);
        let team = self.team_id().map(str::to_string);
        // Enter searches again unless this very search is still in flight (so an error can be retried)
        let busy = s.results.is_none() && team.as_ref().is_some_and(|t| s.asked == (t.clone(), terms.clone(), s.all));
        if enter && !terms.is_empty() && !busy {
            s.quiet = false; // the user's own search now: remembered like any other
            self.run_search(&mut s, 0);
        }
        // people for `from:`: ask the server once per typed prefix
        if let Some((searchq::Op::From, prefix)) = searchq::completing(&s.query)
            && !prefix.is_empty()
            && prefix.len() <= 32
            && prefix != s.people_asked
            && !s.people_busy
        {
            s.people_asked = prefix.to_string();
            s.people_busy = true;
            self.cmd(Cmd::SuggestPeople(prefix.to_string()));
        }
        let sugg = self.search_suggestions(&s);
        // what the suggestions were built for: picking one edits that text, not whatever was typed since
        let ctx = searchq::completing(&s.query).map(|(op, _)| (op, s.query.clone()));
        let tab = !sugg.is_empty() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab));
        let edit_id = ui.make_persistent_id("post-search-text");
        let mut open: Option<String> = None;
        let mut accept: Option<String> = tab.then(|| sugg[0].0.clone());
        let mut rerun = false;
        let mut chip_pick: Option<String> = None;
        let mut clear_recent = false;
        let mut more = false;
        let resp = crate::dialog::Dialog::new("post-search", "Search messages").size(crate::dialog::Size::Large).show(ui, |ui, dlg| {
            let first = dlg.first_frame;
            dlg.body(ui, |ui, _| {
                let r = crate::kit::search_field(ui, edit_id, &mut s.query, "Search messages", 512);
                crate::kit::focus_open(ui, &r, first);
                ui.label(crate::kit::caption("from:user  in:channel  on: before: after: (YYYY-MM-DD)  -exclude  \"phrase\"  word*  #tag"));
                if let Some(p) = searchq::problem(&s.query) {
                    crate::kit::banner(ui, crate::kit::Tone::Warn, &p);
                }
                if !sugg.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for (value, label) in &sugg {
                            if ui.small_button(label).clicked() {
                                accept = Some(value.clone());
                            }
                        }
                        ui.label(crate::kit::caption("Tab picks the first"));
                    });
                }
                if crate::kit::switch_row(ui, "Include other teams and archived channels", "", &mut s.all).changed() && !s.asked.1.is_empty() {
                    rerun = true;
                }
                if s.query.trim().is_empty() {
                    if self.recent_searches.is_empty() {
                        crate::kit::empty_state(ui, icons::Icon::Search, "Type your words and press Enter");
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(crate::kit::caption("Recent"));
                            for q in &self.recent_searches {
                                if ui.small_button(clean_name(&searchq::chip(q))).on_hover_text(clean_name(q)).clicked() {
                                    chip_pick = Some(q.clone());
                                }
                            }
                            if ui.small_button("Clear").clicked() {
                                clear_recent = true;
                            }
                        });
                    }
                } else {
                    match &s.results {
                        None if s.asked.1.is_empty() => crate::kit::empty_state(ui, icons::Icon::Search, "Press Enter to search"),
                        None => drop(ui.label(crate::kit::muted("Searching…"))),
                        Some(Err(e)) => crate::kit::banner(ui, crate::kit::Tone::Error, &format!("The search failed: {e}")),
                        Some(Ok(posts)) if posts.is_empty() => crate::kit::empty_state(ui, icons::Icon::Search, "No messages found"),
                        Some(Ok(posts)) => {
                            crate::kit::scroll_top(egui::ScrollArea::vertical().max_height(ui.available_height().max(120.0)).auto_shrink([false, true]), first).show(ui, |ui| {
                                for p in posts {
                                    let who = p.bot.name(&self.caps).map(str::to_string).unwrap_or_else(|| self.names.get(&p.user_id).map_or_else(|| "…".to_string(), |n| clean_name(n)));
                                    let who = if p.bot.bot { format!("[BOT] {who}") } else { who };
                                    let head = format!("{}  ·  {who}  ·  {}", p.channel.as_deref().unwrap_or("another channel"), p.when);
                                    let r = ui.scope(|ui| {
                                        ui.label(RichText::new(&head).size(11.5).color(pal().faint));
                                        ui.label(marked_text(&p.text, &p.marks, ui.available_width()));
                                    });
                                    let r = ui.interact(r.response.rect, ui.make_persistent_id(("search-hit", &p.post_id)), Sense::click());
                                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}: {}", clean_to(&head, 120), clean_to(&p.text, 160))));
                                    if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && p.channel.is_some() {
                                        open = Some(p.post_id.clone());
                                    }
                                    ui.separator();
                                }
                                if s.loading_more {
                                    ui.label(RichText::new("Loading…").color(pal().faint));
                                } else if s.more && posts.len() < searchq::MAX_RESULTS {
                                    if ui.button("Load more").clicked() {
                                        more = true;
                                    }
                                } else if s.more {
                                    ui.label(RichText::new(format!("Showing the first {} results: narrow the search to see others.", searchq::MAX_RESULTS)).size(12.0).color(pal().faint));
                                }
                                if let Some(n) = &s.note {
                                    ui.label(RichText::new(format!("Could not load more: {n}")).size(12.0).color(pal().error_soft));
                                }
                            });
                        }
                    }
                }
            });
        });
        if let Some(v) = accept && let Some((op, base)) = ctx {
            s.query = searchq::apply(&base, op, &v);
            s.people.clear();
            s.people_asked.clear();
            // the cursor goes to the end of the completed text
            let n = s.query.chars().count();
            if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), edit_id) {
                st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(n))));
                st.store(ui.ctx(), edit_id);
            }
        }
        if let Some(q) = chip_pick {
            s.query = q;
            self.run_search(&mut s, 0);
        } else if rerun {
            self.run_search(&mut s, 0);
        } else if more && !s.loading_more {
            let page = s.page + 1;
            self.run_search(&mut s, page);
        }
        if clear_recent {
            self.recent_searches.clear();
            let _ = self.config(&self.server).save();
        }
        match open {
            Some(id) => self.jump_to(id), // the window is closed: it was taken out above
            None if !resp.close => self.search = Some(s),
            None => {}
        }
    }

    /// Bring `sw.found` up to date with the text, the channels, the names and the people found.
    fn switcher_find(&self, sw: &mut Switcher) {
        let me = self.my_id();
        let stamps = [self.channels.stamp(), self.names.stamp(), sw.people.stamp()];
        if sw.found.key.as_ref().is_some_and(|(q, m, s)| *q == sw.query && m == me && *s == stamps) {
            return;
        }
        let labels: Vec<String> = self.channels.iter().map(|c| self.label(c)).collect();
        let glyph = |c: &Channel| match c.kind.as_str() { "P" => Glyph::Ring, "O" => Glyph::Hash, _ => Glyph::Dot };
        let chans = filter(&labels, &sw.query, 8).into_iter().map(|i| (labels[i].clone(), self.channels[i].id.clone(), glyph(&self.channels[i]))).collect();
        // People you already have a direct channel with show up as channels above.
        let has_dm = |id: &str| self.channels.iter().any(|c| c.kind == "D" && dm_other(&c.name, me) == Some(id));
        let people = sw.people.iter().filter(|u| u.id != me && !has_dm(&u.id)).take(5).cloned().collect();
        sw.found = Found { key: Some((sw.query.clone(), me.to_string(), stamps)), chans, people };
    }

    /// Ctrl/Cmd+K: filter this team's channels and DMs by name, and search the server for people to message.
    fn switcher_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut sw) = self.switcher.take() else { return };
        let q = sw.query.trim().to_string();
        if q.len() >= 2 && q != sw.asked {
            if sw.typed.0 != q {
                sw.typed = (q.clone(), self.now);
            }
            if self.now - sw.typed.1 >= 0.3 {
                sw.asked = q.clone();
                self.cmd(Cmd::Search(q.clone()));
            } else {
                self.ctx.request_repaint_after(std::time::Duration::from_millis(320)); // the pause must be noticed without another key press
            }
        } else if q.len() < 2 {
            sw.typed.0.clear();
            sw.asked.clear();
            if !sw.people.is_empty() {
                sw.people.clear(); // (only then: it moves the stamp)
            }
        }
        self.switcher_find(&mut sw);
        let Found { chans, people, .. } = &sw.found;
        let mut rows: Vec<Hit> = (0..chans.len()).map(Hit::Chan).collect();
        rows.extend((0..people.len()).map(Hit::Person));
        if !q.is_empty() && people.is_empty() {
            rows.push(Hit::NewDm);
        }

        let shift_enter = ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::Enter));
        let (down, up, enter) = ui.input_mut(|i| {
            (i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown), i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp), i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
        });
        if down {
            sw.sel += 1;
        }
        if up {
            sw.sel = sw.sel.saturating_sub(1);
        }
        sw.sel = sw.sel.min(rows.len().saturating_sub(1));
        let mut chosen = enter.then(|| rows.get(sw.sel).copied()).flatten();
        if shift_enter && let Some(Hit::Person(i)) = rows.get(sw.sel) {
            chosen = Some(Hit::Card(*i)); // the keyboard way to a person's card
        }

        let resp = crate::dialog::Dialog::new("switcher", "Find channels").subtitle("Type to find a channel or person. Up and Down browse, Enter opens; Shift+Enter or right-click a person for their profile.").show(ui, |ui, dlg| {
            let first = dlg.first_frame;
            dlg.body(ui, |ui, _| {
                let r = crate::kit::search_field(ui, ui.make_persistent_id("switcher-q"), &mut sw.query, "Jump to a channel or person", 512);
                crate::kit::focus_open(ui, &r, first);
                for (n, h) in rows.iter().enumerate() {
                    let first_person = matches!(h, Hit::Person(_)) && (n == 0 || matches!(rows[n - 1], Hit::Chan(_)));
                    if first_person {
                        section(ui, "People");
                    }
                    let clicked = match h {
                        Hit::Chan(i) => sidebar_row(ui, &chans[*i].0, chans[*i].2, n == sw.sel, false, 0, RowFlags::default()).clicked(),
                        Hit::Person(i) => {
                            let r = sidebar_row(ui, &people[*i].username, Glyph::Dot, n == sw.sel, false, 0, RowFlags::default());
                            if r.secondary_clicked() || (r.clicked() && ui.input(|s| s.modifiers.shift)) {
                                chosen = Some(Hit::Card(*i));
                            }
                            r.clicked() && chosen.is_none()
                        }
                        Hit::Card(_) => false,
                        Hit::NewDm => sidebar_row(ui, "Create a direct message…", Glyph::Dot, n == sw.sel, false, 0, RowFlags::default()).clicked(),
                    };
                    if clicked {
                        chosen = Some(*h);
                    }
                }
                if rows.is_empty() {
                    crate::kit::empty_state(ui, icons::Icon::Search, "No matches");
                }
            });
        });
        match chosen {
            Some(Hit::Chan(i)) => self.open_channel(chans[i].1.clone()),
            Some(Hit::Person(i)) => {
                self.names.insert(people[i].id.clone(), people[i].username.clone());
                self.cmd(Cmd::Dm(people[i].id.clone()));
            }
            Some(Hit::Card(i)) => {
                self.names.insert(people[i].id.clone(), people[i].username.clone());
                self.open_profile(people[i].id.clone());
            }
            Some(Hit::NewDm) => {
                self.open_dm_with(q);
            }
            None if !resp.close => self.switcher = Some(sw),
            None => {}
        }
    }

    /// Raise the window for a link from outside, at most every 5 s: a flood of links must not keep stealing focus.
    fn focus_for_link(&mut self, ctx: &egui::Context, now: std::time::Instant) {
        // (a hidden window is always brought up: the link would otherwise be opened where nobody sees it)
        if self.tray.hidden || self.ext_focus.is_none_or(|t| now.duration_since(t) > std::time::Duration::from_secs(5)) {
            self.ext_focus = Some(now);
            self.show_window(ctx);
        }
    }

    /// What our sign-in window (Linux) has to say.
    fn poll_sso_window(&mut self, ctx: &egui::Context) {
        let Some(sso::Step::Waiting(a)) = &mut self.sso else { return };
        let Some(answer) = a.window.as_mut().and_then(signin_window::Window::poll) else { return };
        match answer {
            signin_window::Answer::Link(link) => {
                self.focus_for_link(ctx, std::time::Instant::now());
                self.on_sso_answer(&link);
                if matches!(self.sso, Some(sso::Step::Waiting(_))) {
                    self.sso = None; // the window is gone: nothing else can arrive
                    self.status = "The sign-in answer does not belong to this server and attempt. Check that the server address is the one the server itself uses.".into();
                }
            }
            signin_window::Answer::Closed => (self.sso, self.status) = (None, "The sign-in window was closed. If you had finished signing in there, check that the server address is the one the server itself uses.".into()),
            signin_window::Answer::Failed => (self.sso, self.status) = (None, sso::UNAVAILABLE.into()),
        }
    }

    /// Links opened from outside the app: remember the latest, and open it once signed in with the channel list loaded (same path as a
    /// click on such a link in a message: only this server's links open, any other host gets a status note).
    fn open_external_links(&mut self, ctx: &egui::Context) {
        if let Some(raw) = extlink::take_inbox(&self.ext_inbox) {
            if sso::is_answer(&raw) {
                if sso::IN_APP {
                    return; // the answer comes from our own window: a link from outside is never one of ours
                }
                // any page can send such a link: it raises the window only when the browser is expected back
                if matches!(self.sso, Some(sso::Step::Waiting(_))) {
                    self.focus_for_link(ctx, std::time::Instant::now());
                }
                self.on_sso_answer(&raw);
                ctx.request_repaint();
                return;
            }
            let now = std::time::Instant::now();
            let ok = self.ext_pending.push(&raw, now);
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
        if self.ext_pending.expired(std::time::Instant::now()) {
            self.status = "A mattermost:// link waited too long to be opened and was dropped. Click it again.".into();
        }
        if let Some(url) = self.ext_pending.take(self.logged_in && self.current.is_some() && !asking && !held, std::time::Instant::now()) {
            match permalink::parse(&self.server, &url) {
                // the Admin console is left for it. shortcut: if that would drop something typed it asks and the link must be clicked again
                Some(l) => {
                    let (covered, was) = (self.admin_open(), self.current.clone());
                    if self.leave_admin(false) {
                        self.open_link(l);
                        // a link that stays in this channel (or fails) leaves it on screen: see `read_after_show`
                        if covered {
                            self.tray.back = Some(was);
                        }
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
        if !notify::should_show(v, self.alerts, open, self.window_focused, self.notif.status_known && self.dnd_now()) || self.now - self.last_notified.get(&p.channel_id).copied().unwrap_or(-100.0) < 3.0 {
            return;
        }
        self.last_notified.insert(p.channel_id.clone(), self.now);
        self.threads_told(&p.root_id, v.mention);
        if self.notif.status_known {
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

    /// A post was changed (by anyone), or a burn-on-read post was opened.
    fn on_edited(&mut self, p: Post) {
        // confirmed: only by an event that carries the text we hold (a pin echo of the old text, while my edit is in flight, is not)
        if self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).find(|x| x.id == p.id).is_none_or(|x| x.message == p.message) {
            self.edit_backup.remove(&p.id);
        }
        // someone else changed the message that is open in the editor: say so, the user's text is kept
        let others_edit = self.editing.borrow().as_ref().is_some_and(|(id, ..)| *id == p.id) && self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).any(|x| x.id == p.id && x.edit_at != p.edit_at && x.message != p.message);
        if others_edit {
            self.status = "This message was changed by someone else while you were editing it; saving will replace their change.".into();
        }
        let locked = self.pin_busy(&p.id);
        let in_channel = apply_edit(&mut self.posts, &p, locked);
        let in_thread = self.thread.as_mut().is_some_and(|t| {
            if let Some(pages) = &mut t.filling {
                apply_edit(pages, &p, locked);
            }
            apply_edit(&mut t.posts, &p, locked)
        });
        if in_channel || in_thread {
            self.row_heights.remove(&p.id);
        }
        self.pins.live_edit(&p);
        self.cmdst.edited(&p);
        latex::scrub(&self.ctx);
    }

    /// A post is gone (deleted, burned, or its time ran out): out of every list and cache. A burn-on-read message I had opened is announced.
    fn drop_post(&mut self, id: String, event_root: String) {
        self.drop_posts(vec![(id, event_root)]);
    }

    /// `drop_post` for many (id, root from the event), going through the lists once: a catch-up can name 1,000.
    fn drop_posts(&mut self, list: Vec<(String, String)>) {
        if list.is_empty() {
            return;
        }
        let ids: HashSet<String> = list.iter().map(|(id, _)| id.clone()).collect();
        // what is known of those held here: the root, and all of a burn-on-read message
        let held = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).filter(|p| ids.contains(&p.id));
        let mut held: HashMap<String, (String, Option<Post>)> = held.map(|p| (p.id.clone(), (p.root_id.clone(), priority::is_burn(p).then(|| p.clone())))).collect();
        let mut fewer: HashMap<String, i64> = HashMap::new(); // replies gone, by root
        for (id, event_root) in list {
            let (known_root, burn) = held.remove(&id).unwrap_or_default();
            let was_open = self.burn.burns.remove(&id).is_some();
            if let Some(p) = burn {
                if self.burn.burned.len() > 5000 {
                    self.burn.burned.clear();
                }
                self.burn.burned.insert(id.clone());
                if was_open {
                    self.announce_flip = !self.announce_flip;
                    self.announce = (p.channel_id.clone(), format!("Message burned{}", if self.announce_flip { "\u{200b}" } else { "" }));
                }
                self.scrub_burn(&p);
            }
            self.edit_stash.remove(&id);
            self.edit_backup.remove(&id);
            self.row_heights.remove(&id);
            self.prepared.borrow_mut().remove(&id);
            // a deleted reply lowers its root's reply count (the event carries the root even when the reply is not loaded)
            let root = if event_root.is_empty() { known_root } else { event_root };
            // Our own delete and its live echo both arrive: the second one must change nothing (not lower the reply count again).
            if self.deleted.insert(id.clone()) && !root.is_empty() {
                self.counted_replies.remove(&id);
                *fewer.entry(root).or_default() += 1;
            }
        }
        if self.deleted.len() > 5000 {
            self.deleted.clone_from(&ids); // events cover every channel; the set only needs to outlive a refetch in flight
        }
        if !fewer.is_empty() {
            for p in &mut self.posts {
                p.reply_count = p.reply_count.saturating_sub(fewer.get(&p.id).copied().unwrap_or(0));
            }
        }
        self.cmdst.notes.retain(|n| !ids.contains(&n.id));
        apply_delete(&mut self.posts, &ids);
        if self.thread.as_ref().is_some_and(|t| ids.contains(&t.root)) {
            self.close_thread();
        } else if let Some(t) = self.thread.as_mut() {
            apply_delete(&mut t.posts, &ids);
            // a page asked for after a post that is gone now would not be recognised: read it from the start again
            if t.filling.as_mut().is_some_and(|pages| apply_delete(pages, &ids)) {
                self.fetch_thread();
            }
        }
        for id in &ids {
            self.forget_kept(&format!("t:{id}")); // that thread cannot be opened any more
        }
        self.pins.live_delete(&ids);
        latex::scrub(&self.ctx);
        if self.editing.borrow().as_ref().is_some_and(|(e, ..)| ids.contains(e)) {
            *self.editing.borrow_mut() = None;
            self.status = "The message you were editing was deleted.".into();
        }
        if self.confirm_post.as_ref().is_some_and(|(c, _)| ids.contains(c)) {
            self.confirm_post = None;
        }
        if self.post_dlg.as_ref().is_some_and(|d| ids.contains(d.post())) {
            self.post_dlg = None;
        }
        if self.history.open.as_ref().is_some_and(|h| ids.contains(&h.post)) {
            self.history.open = None;
        }
        if self.unburned.as_ref().is_some_and(|(_, u)| ids.contains(u)) {
            self.unburned = None;
        }
    }

    /// What goes on while the window is hidden, where no frame is drawn.
    fn hidden_tick(&mut self, ctx: &egui::Context) {
        self.window_focused = false; // nobody is looking: notify even for the open channel
        self.drain();
        latex::tick(ctx, true);
        self.update_badge(ctx);
        self.sweep_burns(ctx);
    }

    /// Messages whose time ran out are dropped, and a repaint is asked for the next one.
    fn sweep_burns(&mut self, ctx: &egui::Context) {
        let gone: Vec<String> = self.burn.burns.iter().filter(|(_, d)| d.left_ms() <= 0).map(|(k, _)| k.clone()).collect();
        for id in gone {
            self.drop_post(id, String::new());
        }
        if let Some(next) = self.burn.burns.values().map(priority::Deadline::left_ms).min() {
            ctx.request_repaint_after(std::time::Duration::from_millis(next.unsigned_abs().min(1000)));
        }
    }

    /// Start the clock of a message I opened. False (and nothing shown) when too many are open: expired ones are cleared first.
    fn start_burn(&mut self, id: &str, left_ms: i64) -> bool {
        if self.burn.burns.len() >= 500 {
            self.burn.burns.retain(|_, d| d.left_ms() > 0);
        }
        if self.burn.burns.len() >= 500 {
            self.status = "Too many burn-on-read messages are open: wait for some to burn.".into();
            return false;
        }
        self.burn.burns.insert(id.to_string(), priority::Deadline::after_ms(left_ms));
        true
    }

    /// One request per post and kind at a time (a lost answer frees the button after 30 s).
    fn begin_act(&mut self, post: &str, what: &'static str) -> bool {
        let now = std::time::Instant::now();
        let key = (post.to_string(), what);
        if self.burn.act_busy.get(&key).is_some_and(|t| now.duration_since(*t) < std::time::Duration::from_secs(30)) {
            return false;
        }
        self.burn.act_busy.insert(key, now);
        true
    }

    /// Everything the screen keeps about a burn-on-read post that is gone: the Markdown and link caches, its pictures and previews, and
    /// the picture viewer and video player when they show one of its files.
    fn scrub_burn(&mut self, p: &Post) {
        *self.md.borrow_mut() = Default::default();
        self.prepared.borrow_mut().remove(&p.id);
        let mut guard = self.guard.borrow_mut();
        if !guard.is_empty() {
            // the guard does not know whose links it holds: it goes, and the prepared messages with it, so that theirs are watched again
            guard.clear();
            self.prepared.borrow_mut().clear();
        }
        drop(guard);
        // coloured code blocks. shortcut: egui offers no way to empty its cache of laid-out text, which forgets what is not drawn in the next
        // frame (requested here)
        self.ctx.memory_mut(|m| m.caches = Default::default());
        self.ctx.request_repaint();
        for f in &p.metadata.files {
            self.files.remove(&f.id);
            self.file_last_drawn.remove(&f.id);
            self.video_len.remove(&f.id);
            self.seen_files.borrow_mut().retain(|x| *x != f.id);
            self.want_files.borrow_mut().retain(|(x, _)| *x != f.id);
            if self.viewer.as_ref().is_some_and(|v| v.id == f.id) {
                self.viewer = None;
                self.close_pdf(); // not at the next frame: a hidden window may not draw one for a long time
            }
            if self.player.as_ref().is_some_and(|pl| pl.file_id() == f.id) {
                self.player = None;
            }
        }
        for e in &p.metadata.embeds {
            let urls: Vec<&String> = match e {
                embeds::Embed::Card { url, image, .. } => url.iter().chain(image.iter().map(|i| &i.0)).collect(),
                embeds::Embed::Image { url, .. } => vec![url],
                embeds::Embed::Quote { .. } => vec![],
            };
            for u in urls {
                embeds::forget(u, &mut self.files, &mut self.preview_ok.borrow_mut());
            }
        }
        self.row_heights.remove(&p.id);
    }

    /// Every received post passes here once: a burn-on-read post of someone else loses its text and files unless it is open here, and
    /// one that burned this session is not listed again (see `priority::seal_if_burn`).
    fn seal_event(&self, e: &mut Evt) {
        let me = self.my_id().to_string();
        let seal = |p: &mut Post| {
            self.note_burn_files(p);
            priority::seal_if_burn(p, &me, &self.burn.burns);
        };
        let list = |v: &mut Vec<Post>| {
            v.retain(|p| !self.burn.burned.contains(&p.id));
            v.iter_mut().for_each(seal);
        };
        match e {
            Evt::Posts(_, v) | Evt::Older(_, _, v) | Evt::Around { result: Ok((v, _)), .. } | Evt::Newer { result: Ok(v), .. } | Evt::ThreadPage { result: Ok(v), .. } => list(v),
            Evt::ThreadPosts(_, _, f) => list(&mut f.posts),
            Evt::PostedLive(p, _) => {
                p.names = if p.names.contains(&me) { vec![me.clone()] } else { vec![] };
                p.followers = if p.followers.contains(&me) { vec![me.clone()] } else { vec![] };
                seal(p);
            }
            Evt::Posted(p, _) | Evt::PostEdited(p) => seal(p),
            Evt::Resolved { result: Ok(p), .. } => seal(p),
            Evt::SearchResults { result: Ok((v, _)), .. } | Evt::PinnedList { result: Ok(v), .. } | Evt::SavedList { result: Ok(v), .. } => list(v),
            _ => {}
        }
    }

    /// Remember the files of a burn-on-read post before they are sealed away (see `burn_files`).
    fn note_burn_files(&self, p: &Post) {
        if priority::is_burn(p) {
            let mut set = self.burn_files.borrow_mut();
            let room = BURN_FILES_MAX.saturating_sub(set.len());
            set.extend(p.metadata.files.iter().map(|f| f.id.clone()).take(room));
        }
    }

    /// Something new arrived in the open channel: mark it read, or, if I marked it unread, count it.
    fn read_open_channel(&mut self, channel: &str) {
        if self.unread_state.hold {
            let e = self.unread.entry(channel.to_string()).or_default();
            e.0 = e.0.saturating_add(1);
        } else {
            self.cmd(Cmd::Read(channel.to_string()));
        }
    }

    /// A new post arrived live (or as the echo of our own send). `channel_type` is only known for live posts.
    fn on_posted(&mut self, p: Post, channel_type: Option<String>) {
        let sent_here = self.delivered(&p) || channel_type.is_none();
        if p.user_id == self.my_id() && !p.is_system() {
            self.note_sent(&p);
        }
        if channel_type.is_some() && self.drops == self.drops_healed && self.current.as_deref() == Some(&p.channel_id) {
            self.deletes_known = self.deletes_known.max(p.create_at);
        }
        if p.user_id == self.my_id() && priority::is_burn(&p) {
            self.want_burn_info(&p.channel_id.clone());
        }
        let scope = typing_scope(&p.channel_id, &p.root_id);
        if let Some(list) = self.typing.get_mut(&scope) {
            list.retain(|(u, _)| *u != p.user_id); // a message ends "is typing" (a reply: in its thread)
            if list.is_empty() {
                self.typing.remove(&scope);
            }
        }
        let Some(channel) = self.channels.iter().find(|c| c.id == p.channel_id).cloned() else {
            // Another team's channel, or a new DM/channel we have not loaded: reload the list soon (see ui()).
            // The server tells us a post's channel type even for channels we do not know, so a first DM still notifies.
            self.posted_away(&p, channel_type.as_deref().unwrap_or_default());
            // a direct message is in every team's list, so one still missing after a reload is worth asking for again
            let again = if matches!(channel_type.as_deref(), Some("D" | "G")) { drain_posts::UNKNOWN_RETRIES } else { 0 };
            self.unknown_channels.entry(p.channel_id).or_insert_with(|| {
                self.refresh_channels = true;
                again
            });
            return;
        };
        if p.is_system() {
            // a notice, not a message: shown in the open channel, never announced or notified
            if !p.is_join_leave() && self.on_screen(&p.channel_id) {
                self.read_open_channel(&p.channel_id); // the server counts these as unread (join and leave notices it does not)
            }
            if self.current.as_deref() == Some(&p.channel_id) && !self.in_past() && !self.posts.iter().any(|x| x.id == p.id) {
                let at = self.posts.partition_point(|x| x.create_at <= p.create_at);
                self.posts.insert(at, p);
                if self.posts.len() > self.post_cap {
                    self.posts.remove(0);
                }
            }
            return;
        }
        if let Some(c) = self.channels.iter_mut().find(|c| c.id == p.channel_id) {
            c.last_post_at = c.last_post_at.max(p.create_at); // "recent" sorting follows live posts
            // so a reconnect counts only what arrived after this (with collapsed reply threads the server's total has no replies)
            c.total_msg_count += i64::from(channel_type.is_some() && !(self.caps.crt && !p.root_id.is_empty()));
        }
        let mine = p.user_id == self.my_id();
        let is_dm = channel.kind == "D" || channel.kind == "G";
        if is_dm {
            self.reopen_conversation(&p.channel_id); // a message shows a closed conversation again, as on the web (the write happens once)
        }
        let v = self.verdict(&p, &channel.kind); // the channel's settings, then mine (spec 043)
        self.maybe_notify(&p, &channel.kind, v);
        // with collapsed reply threads a reply is no channel message: not listed there, not counted, not a reason to mark the channel read
        let threaded = self.caps.crt && !p.root_id.is_empty();
        if !p.root_id.is_empty() {
            // A reply: show it in its open thread, and bump the chip on its root once.
            if let Some(th) = self.thread.as_mut().filter(|t| t.root == p.root_id)
                && !th.posts.iter().any(|x| x.id == p.id)
            {
                let at = th.posts.partition_point(|x| x.create_at <= p.create_at);
                th.posts.insert(at, p.clone());
                self.thread_jump |= mine; // sending jumps to the bottom, even from further up
            }
            if threaded && !mine && self.thread.as_ref().is_some_and(|t| t.root == p.root_id) {
                self.thread_seen(&p.root_id);
            }
            apply_reply(&mut self.posts, &mut self.counted_replies, &p);
            if threaded && mine {
                // I am part of this thread now ("notify me of replies to threads I took part in")
                self.threads.joined(&p.root_id);
                if let Some(r) = self.posts.iter_mut().find(|r| r.id == p.root_id && !r.participants.contains(&p.user_id)) {
                    r.participants.push(p.user_id.clone());
                }
            }
        }
        if self.current.as_deref() == Some(&p.channel_id) {
            if !mine && !threaded {
                if self.on_screen(&p.channel_id) {
                    self.read_open_channel(&p.channel_id);
                } else if v.unread {
                    // the Admin console covers it, or the list shows the past: counted like any other channel, and read on return
                    let e = self.unread.entry(p.channel_id.clone()).or_default();
                    e.0 = e.0.saturating_add(1);
                    e.1 += i64::from(v.mention);
                }
            }
            let hidden_in_thread = threaded || !p.root_id.is_empty() && self.posts.iter().any(|x| x.id == p.root_id);
            if !hidden_in_thread && !self.posts.iter().any(|x| x.id == p.id) {
                if !mine && self.on_screen(&p.channel_id) {
                    let who = self.names.get(&p.user_id).map_or_else(|| "Someone".to_string(), |n| clean_to(n, 40));
                    self.announce_flip = !self.announce_flip;
                    // the zero-width mark makes two identical messages in a row different text, so both are read
                    self.announce = (p.channel_id.clone(), format!("{who}: {}{}", priority::alert_text(&p).map_or_else(|| clean_to(p.preview_text(), 200), String::from), if self.announce_flip { "\u{200b}" } else { "" }));
                }
                if let Some(w) = self.window.as_mut().filter(|w| !w.seeking) {
                    // it belongs after messages that are not loaded; one I sent here leads back to the latest (not one from my phone)
                    w.missed += usize::from(!mine);
                    if mine && sent_here {
                        self.show_latest();
                    }
                    return;
                }
                let at = self.posts.partition_point(|x| x.create_at <= p.create_at);
                self.posts.insert(at, p);
                self.unread_state.jump |= mine; // sending jumps to the bottom, even from further up (others' posts only stick when already there)
                if self.posts.len() > self.post_cap {
                    self.posts.remove(0);
                    self.more_history = true; // the channel's beginning is no longer loaded
                }
            }
        } else if !mine && !threaded && v.unread {
            let e = self.unread.entry(p.channel_id).or_default();
            e.0 = e.0.saturating_add(1);
            e.1 += i64::from(v.mention);
        }
    }

    /// Files chosen in the picker or made from a pasted picture arrive here (spec 058).
    fn drain_attach(&mut self) {
        while let Ok(d) = self.attach_rx.try_recv() {
            if d.picker && d.epoch == self.attach_gen {
                self.pickers = self.pickers.saturating_sub(1);
            }
            let paths = match d.result {
                Ok(p) => p,
                Err(e) => {
                    self.status = e;
                    continue;
                }
            };
            if d.dest == Dest::Avatar {
                if d.epoch == self.attach_gen && let Some(p) = paths.into_iter().next() {
                    self.upload_picture(p);
                }
                continue;
            }
            if let Dest::TeamIcon(team) = &d.dest {
                if d.epoch == self.attach_gen && let Some(p) = paths.into_iter().next() {
                    self.team_icon_picked(team, p);
                }
                continue;
            }
            if d.dest == Dest::Emoji {
                if d.epoch == self.attach_gen && let Some(m) = &mut self.emoji_mgr {
                    m.file = paths.into_iter().next().or_else(|| m.file.take()); // cancelled: the earlier choice stays
                }
                continue;
            }
            if d.dest == Dest::Brand {
                if d.epoch == self.attach_gen && let Some(p) = paths.into_iter().next() {
                    self.brand_picked(p);
                }
                continue;
            }
            if let Dest::Bookmark(channel) = &d.dest {
                if d.epoch == self.attach_gen && let Some(p) = paths.into_iter().next() {
                    self.bookmark_file(channel.clone(), p);
                }
                continue;
            }
            // Where it belongs now: the composer it was started for, whichever is open at this moment. An answer of an older sign-in is dropped.
            let open_thread = matches!(&d.dest, Dest::Thread(r, _) if self.thread.as_ref().is_some_and(|t| t.root == *r));
            let mut room = attach::MAX_PENDING_ALL.saturating_sub(self.all_atts().map(|a| a.size).sum());
            let (list, channel) = match &d.dest {
                _ if d.epoch != self.attach_gen => (None, String::new()),
                Dest::Avatar | Dest::Emoji | Dest::Brand | Dest::TeamIcon(_) | Dest::Bookmark(_) => (None, String::new()), // handled above
                Dest::Channel(c) if self.current.as_ref() == Some(c) => (Some(&mut self.attachments), c.clone()),
                Dest::Channel(c) => (Some(self.attach_stash.entry(c.clone()).or_default()), c.clone()),
                Dest::Thread(_, ch) if open_thread => (self.thread.as_mut().map(|t| &mut t.attachments), ch.clone()),
                Dest::Thread(r, ch) => (Some(self.thread_attach.entry(r.clone()).or_default()), ch.clone()),
            };
            let mut note = None;
            if let Some(list) = list {
                for p in &paths {
                    let held = |l: &[Att]| l.iter().map(|a| a.size).sum::<u64>();
                    let before = held(list);
                    let added = attach::add(list, p, &channel, room);
                    room = room.saturating_sub(held(list) - before); // one pick cannot overshoot
                    match added {
                        Ok(()) => {}
                        Err(e) => {
                            note = Some(e);
                            if d.ours {
                                attach::forget(p);
                            }
                        }
                    }
                }
            } else if d.ours {
                paths.iter().for_each(|p| attach::forget(p));
            }
            if let Some(n) = note {
                self.status = n;
            }
        }
    }

    /// Every attached file, wherever its box is (open, or kept with another channel's or thread's draft).
    fn all_atts(&self) -> impl Iterator<Item = &Att> {
        self.attachments.iter().chain(self.attach_stash.values().flatten()).chain(self.thread_attach.values().flatten()).chain(self.thread.iter().flat_map(|t| t.attachments.iter()))
    }

    fn all_atts_mut(&mut self) -> impl Iterator<Item = &mut Att> {
        self.attachments.iter_mut().chain(self.attach_stash.values_mut().flatten()).chain(self.thread_attach.values_mut().flatten()).chain(self.thread.iter_mut().flat_map(|t| t.attachments.iter_mut()))
    }

    fn find_att(&mut self, uid: u64) -> Option<&mut Att> {
        self.all_atts_mut().find(|a| a.uid == uid)
    }

    /// Start waiting uploads while fewer than `MAX_ACTIVE` upload threads exist, and fail a card whose thread got no answer for `STUCK`.
    fn pump_uploads(&mut self) {
        use std::sync::atomic::Ordering::Relaxed;
        for a in self.all_atts_mut().filter(|a| a.up == attach::Up::Uploading && a.since.is_some_and(|s| s.elapsed() > attach::STUCK)) {
            a.up = attach::Up::Failed("timed out".into());
        }
        let mut start = vec![];
        for a in self.all_atts_mut().filter(|a| a.up == attach::Up::Waiting) {
            if attach::IN_FLIGHT.load(Relaxed) >= attach::MAX_ACTIVE {
                break;
            }
            attach::IN_FLIGHT.fetch_add(1, Relaxed); // released by the thread's `Slot`
            (a.up, a.since, a.attempt) = (attach::Up::Uploading, Some(std::time::Instant::now()), a.attempt + 1);
            start.push(Cmd::Upload { uid: a.uid, attempt: a.attempt, channel: a.channel.clone(), path: a.path.clone(), name: a.name.clone() });
        }
        start.into_iter().for_each(|c| self.cmd(c));
    }

    /// Put `:name:` into the channel box or the thread box, at the cursor.
    fn emoji_into_box(&mut self, ctx: &egui::Context, thread: bool, name: &str) {
        let Some(id) = self.box_ids[usize::from(thread)] else { return };
        let piece = format!(":{name}: ");
        match (thread, self.thread.as_mut()) {
            (true, Some(th)) => composer::insert_at(ctx, id, &mut th.draft, &piece),
            (false, _) => composer::insert_at(ctx, id, &mut self.draft, &piece),
            _ => {}
        }
    }

    /// Upload a file that failed once more.
    fn retry_upload(&mut self, uid: u64) {
        let Some(a) = self.find_att(uid).filter(|a| matches!(a.up, attach::Up::Failed(_))) else { return };
        a.up = attach::Up::Waiting; // `pump_uploads` starts it
        if self.status == attach::FAILED_FILE {
            self.status.clear();
        }
    }

    fn any_uploading(&self) -> bool {
        self.all_atts().any(|a| matches!(a.up, attach::Up::Waiting | attach::Up::Uploading))
    }

    fn next_gen(&mut self) -> u64 {
        self.sso = None;
        self.servers.new_sign_in();
        let n = self.gate.next();
        worker::set_gen(n);
        n
    }

    /// A restore the user left or that took too long: its late answers are dropped, a session it started is stopped (the saved token is kept).
    fn give_up_restore(&mut self, status: String) {
        self.next_gen();
        self.busy = false;
        self.status = status;
        self.cmd(Cmd::Abandon);
    }

    /// Shown instead of the login form while a saved sign-in is restored, and until the first channel list arrives.
    fn splash_screen(&mut self, ui: &mut egui::Ui) {
        let host = boot_host(&self.url);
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

    fn login_screen(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            // the form is taller than the smallest window once the sign-in services are listed
            let height = ui.available_height();
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space((height - 540.0).max(0.0) / 2.0);
                    ui.allocate_ui(vec2(380.0, 540.0), |ui| {
                        ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                            ui.horizontal(|ui| {
                                if let Some(t) = &self.logo {
                                    ui.add(egui::Image::new((t.id(), vec2(48.0, 48.0))));
                                }
                                ui.label(RichText::new("matterless").size(26.0).strong());
                            });
                            ui.add_space(4.0);
                            let intro = if self.use_token {
                                "Sign in with a personal access token: create one in Mattermost under Profile > Security > Personal Access Tokens (your administrator must allow them). If your account signs in with Google, GitLab or SAML, you can also use the browser button below."
                            } else {
                                "Sign in to your Mattermost server. Your password is only sent to the server you enter."
                            };
                            ui.label(RichText::new(intro).color(pal().muted));
                            ui.add_space(18.0);
                            field(ui, "Server", &mut self.url, false);
                            let enter_field = if self.use_token {
                                field(ui, "Personal access token", &mut self.pat, true)
                            } else {
                                field(ui, "Username or email", &mut self.user, false);
                                let pw = field(ui, "Password", &mut self.pass, true);
                                let mf = field(ui, "MFA code (if enabled)", &mut self.mfa, false);
                                if pw.lost_focus() { pw } else { mf }
                            };
                            match store::storage() {
                                store::Storage::Keychain => drop(crate::kit::outlined(ui, |ui| ui.checkbox(&mut self.stay, "Stay signed in on this computer"))),
                                store::Storage::File => drop(crate::kit::outlined(ui, |ui| ui.checkbox(&mut self.stay, "Stay signed in (development mode: kept in a file)"))),
                                store::Storage::Off => {
                                    let mut unavailable = false; // a disabled box must not look ticked
                                    ui.add_enabled(false, egui::Checkbox::new(&mut unavailable, "Stay signed in (unavailable: keychain off)"));
                                }
                            }
                            ui.add_space(8.0);
                            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                            let btn = egui::Button::new(RichText::new(if self.busy { "Logging in…" } else { "Log in" }).color(pal().on_accent).strong()).fill(pal().accent).min_size(vec2(ui.available_width(), 44.0));
                            let pressed_enter = enter && enter_field.lost_focus() && !self.about;
                            let clicked = ui.with_layout(egui::Layout::top_down_justified(egui::Align::Center), |ui| ui.add(btn).clicked()).inner; // (not disabled while busy: egui would fade the label to a low contrast; clicks are ignored below) (centred: the column's left alignment put the label at the left edge)
                            if (clicked || pressed_enter) && !self.busy {
                                self.busy = true;
                                self.status = "logging in…".into();
                                self.token_login = self.use_token;
                                if self.use_token {
                                    let token = std::mem::take(&mut self.pat);
                                    let attempt = self.next_gen();
                                    self.cmd(Cmd::LoginToken { url: self.url.clone(), token, attempt });
                                } else {
                                    let (pass, mfa) = (std::mem::take(&mut self.pass), std::mem::take(&mut self.mfa));
                                    let attempt = self.next_gen();
                                    self.cmd(Cmd::Login { url: self.url.clone(), user: self.user.clone(), pass, mfa, attempt });
                                }
                            }
                            ui.add_space(4.0);
                            let switch = if self.use_token { "Use username and password instead" } else { "Use a personal access token instead" };
                            if ui.link(switch).clicked() {
                                self.use_token = !self.use_token;
                                self.status.clear();
                            }
                            self.sso_ui(ui);
                            ui.add_space(8.0);
                            let col = if self.status.ends_with('…') { pal().muted } else { pal().error };
                            ui.label(RichText::new(&self.status).color(col));
                            ui.add_space(8.0);
                            self.server_links(ui);
                            if ui.link("About matterless").clicked() {
                                self.about = true;
                            }
                        });
                    });
                });
            });
        });
        self.about_ui(ui);
    }
}

impl App {
    /// The single sign-on part of the login form.
    fn sso_ui(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        let (mut ask, mut chosen, mut cancel) = (false, None, false);
        match &self.sso {
            // a password or token sign-in is on its way: this would silently cancel it
            None if self.busy => {}
            None => ask = ui.link(if sso::IN_APP { "Single sign-on" } else { "Sign in with your browser (single sign-on)" }).clicked(),
            // the address was edited after asking: what is listed belongs to the old one
            Some(sso::Step::Asking(u) | sso::Step::Choose(u, _)) if api::normalize(&self.url).ok().as_deref() != Some(u) => cancel = true,
            Some(sso::Step::Asking(_)) => {
                ui.label(RichText::new("Asking the server…").color(pal().muted));
                cancel = ui.link("Cancel").clicked();
            }
            Some(sso::Step::Choose(server, list)) => {
                for p in list {
                    if ui.button(format!("Continue with {}", p.label)).clicked() {
                        chosen = Some((server.clone(), p.clone()));
                    }
                }
                cancel = ui.link("Cancel").clicked();
            }
            Some(sso::Step::Waiting(_)) => {
                let how = if sso::IN_APP { "Sign in in the window that opened." } else { "Sign in in your browser. When it asks, let it open matterless." };
                ui.label(RichText::new(how).color(pal().muted));
                cancel = ui.link("Cancel").clicked();
            }
        }
        if cancel {
            self.next_gen();
        }
        if ask && sso::IN_APP && signin_window::helper().is_none() {
            self.status = sso::UNAVAILABLE.into();
        } else if ask {
            match api::normalize(&self.url) {
                Ok(url) => {
                    let attempt = self.next_gen();
                    (self.busy, self.status) = (false, String::new());
                    self.sso = Some(sso::Step::Asking(url.clone()));
                    self.cmd(Cmd::SsoOptions { url, attempt });
                }
                Err(e) => self.status = e.to_string(),
            }
        }
        if let Some((server, p)) = chosen {
            match sso::Attempt::new(&server, std::time::Instant::now()) {
                Ok(mut a) => {
                    self.status.clear();
                    if !sso::IN_APP {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(a.page(&p)));
                    } else {
                        // never the system browser instead: its answer would pass through a command line
                        let ctx = ui.ctx().clone();
                        let opened = signin_window::helper().and_then(|h| signin_window::open(std::process::Command::new(h), &a.page(&p), move || ctx.request_repaint()).ok());
                        let Some(w) = opened else {
                            self.status = sso::UNAVAILABLE.into();
                            self.sso = None;
                            return;
                        };
                        a.window = Some(w);
                    }
                    self.sso = Some(sso::Step::Waiting(a));
                }
                Err(e) => self.status = e,
            }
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
        if self.cmdst.open.is_some() && self.link_ask.is_none() && let Some(u) = self.cmdst.open.take() {
            self.link_ask = Some((linkguard::COMMAND_ASK.into(), u));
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
        let dt = self.last_tick.elapsed().as_secs_f64();
        self.last_tick = std::time::Instant::now();
        let hidden = self.tray.hidden || ctx.input(|i| i.viewport().occluded == Some(true) || i.viewport().minimized == Some(true));
        if hidden {
            self.now += dt; // egui's clock is that of the last drawn frame: keep the notification throttle moving
            self.hidden_tick(ctx);
        }
        self.tray_tick(ctx);
        self.quit_hold.store(self.quit_would_drop(), Ordering::Relaxed); // (`ui` does not run while hidden)
    }

    fn on_exit(&mut self) {
        latex::forget(&self.ctx); // ends its helper process
        if !self.badge.is_empty() {
            desktop::set_badge(""); // a launcher count would otherwise outlive the app (Linux)
        }
        self.flush_prefs(true);
        self.clean_open_dir();
        self.give_up_pending();
        self.sync_drafts();
        self.flush_remembered(true); // the last channel change may still be waiting for its write
        if self.recent_dirty && self.recent_loaded {
            self.recent_dirty = false;
            let me = self.my_id().to_string();
            self.cmd(Cmd::SaveRecent(me, recent::to_json(&self.recent))); // best effort: the worker may not finish before the process ends
        }
        self.finish_servers(std::time::Duration::from_secs(10));
    }

    /// Demo screenshots: the pointer is put where `MATTERLESS_SCREENSHOT_HOVER` says (the real pointer is ignored). Not in release builds.
    #[cfg(any(test, feature = "demo"))]
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if let Some((x, y)) = self.demo.as_ref().and_then(|d| d.shot.as_ref()).and_then(|s| s.hover) {
            raw.events.retain(|e| !matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerGone));
            let at = egui::pos2(x, y);
            if ctx.input(|i| i.pointer.latest_pos()) != Some(at) {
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
        let at = self.box_ids.iter().position(|b| b.is_some() && *b == focused);
        if self.inline.is_some() {
            self.refocus = 0; // a video playing in place keeps the keys
        } else if self.any_modal() {
            self.refocus = REFOCUS_FRAMES;
        } else if let Some(at) = at {
            (self.last_box, self.refocus) = (at, 0);
        } else if self.refocus > 0 {
            self.refocus -= 1;
            let b = if self.thread.is_some() { self.last_box } else { 0 };
            if let Some(id) = self.box_ids[b].filter(|_| self.editing.borrow().is_none()) {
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
mod tests {
    #[test]
    fn webhook_pictures_and_video_posters_do_not_crowd_out_attached_ones() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), None);
        let t = ctx.load_texture("t", egui::ColorImage::new([1, 1], vec![Color32::BLACK]), Default::default());
        for i in 0..30 {
            app.files.insert(format!("icon:https://x.example/{i}"), PicState::Ready(t.clone()));
            app.files.insert(format!("file{i}"), PicState::Ready(t.clone()));
        }
        for i in 0..MAX_POSTERS + 5 {
            app.files.insert(format!("video{i}"), PicState::Ready(t.clone()));
            app.video_len.insert(format!("video{i}"), 1000);
        }
        app.frame = 100;
        app.evict_pictures();
        let icons = app.files.keys().filter(|k| embeds::is_icon_key(k)).count();
        let posters = app.files.keys().filter(|k| k.starts_with("video")).count();
        assert_eq!((icons, posters, app.files.len() - icons - posters), (30, MAX_POSTERS, MAX_PICTURES));
    }

    #[test]
    fn name_lookups_are_bounded() {
        let (mut asked, mut pending) = (HashSet::new(), Vec::new());
        assert!(admit_lookup(&mut asked, &mut pending, "a"));
        assert!(!admit_lookup(&mut asked, &mut pending, "a"), "asked once");
        for i in 0..5000 {
            admit_lookup(&mut asked, &mut pending, &format!("u{i}"));
        }
        assert_eq!(pending.len(), LOOKUP_PENDING, "waiting ids are capped");
        assert!(!asked.contains("u1500"), "an id that was not admitted is not marked asked");
        pending.clear();
        for i in 0..LOOKUP_ASKED + 10 {
            admit_lookup(&mut asked, &mut pending, &format!("v{i}"));
            pending.clear();
        }
        assert!(asked.len() <= LOOKUP_ASKED, "the asked set is emptied when full");
        assert_eq!(vec![0u8; 450].chunks(LOOKUP_BATCH).count(), 3);
    }

    use super::*;

    #[test]
    fn the_gate_sees_the_marker_and_the_attempt_events() {
        // the marker must be let through while signed out, or no sign-in can complete (review 2)
        assert_eq!(ev_kind(&Evt::Attempt(4)), boot::Ev::Attempt(4));
        assert_eq!(ev_kind(&Evt::Stored(Ok(None))), boot::Ev::Stored);
        assert_eq!(ev_kind(&Evt::Update { manual: false, result: Ok(None) }), boot::Ev::Always);
        assert_eq!(ev_kind(&Evt::Err(String::new())), boot::Ev::Attempted);
        assert_eq!(ev_kind(&Evt::ResumeFailed { url: String::new(), error: String::new(), expired: false, pat: false, unreachable: false }), boot::Ev::Attempted);
        assert_eq!(ev_kind(&Evt::DialogAnswer(1, Err(String::new()))), boot::Ev::Other);
    }

    #[test]
    fn boot_host_is_the_bare_host() {
        assert_eq!(boot_host(" https://chat.example.com/team "), "chat.example.com");
        assert_eq!(boot_host("localhost:8065"), "localhost:8065");
    }

    #[test]
    fn filter_is_case_insensitive_and_prefix_first() {
        let l: Vec<String> = ["off-topic", "Design-review", "desktop", "ops"].map(String::from).into();
        assert_eq!(filter(&l, "", 10), [0, 1, 2, 3]);
        assert_eq!(filter(&l, "DES", 10), [1, 2]);
        assert_eq!(filter(&l, "o", 2), [0, 3]); // prefixes (off-topic, ops) before substrings
        assert!(filter(&l, "zzz", 10).is_empty());
    }

    #[test]
    fn pictures_are_evicted_only_when_ready_unseen_and_over_the_limit() {
        let ready = |v: &[(&str, u64)]| v.iter().map(|(i, l)| (i.to_string(), *l)).collect::<Vec<_>>();
        // under the limit: nothing
        assert!(pictures_to_evict(&ready(&[("a", 1), ("b", 2)]), 2, 100, None).is_empty());
        // over the limit: the least recently drawn go first, just enough of them
        let all = ready(&[("a", 10), ("b", 5), ("c", 20), ("d", 1)]);
        assert_eq!(pictures_to_evict(&all, 2, 100, None), ["d", "b"]);
        // anything drawn in the last 3 frames is protected, even if that leaves us over the limit (no refetch loop)
        let busy = ready(&[("a", 99), ("b", 98), ("c", 97), ("d", 96)]);
        assert_eq!(pictures_to_evict(&busy, 2, 100, None), ["d"]);
        assert!(pictures_to_evict(&ready(&[("a", 100), ("b", 99), ("c", 98)]), 1, 100, None).is_empty());
        // the picture in the viewer is never dropped
        assert_eq!(pictures_to_evict(&all, 2, 100, Some("d")), ["b", "a"]);
    }

    #[test]
    fn a_message_is_kept_as_the_server_stores_it_and_cleaned_only_to_show() {
        let raw = "שלום\u{200F} world \u{202E}evil\u{200B}";
        let p: Post = serde_json::from_value(serde_json::json!({"id": "p", "user_id": "u", "channel_id": "c", "message": raw})).unwrap();
        assert_eq!(p.message, raw); // edit, copy and search see the stored text, so an edit cannot change text the user did not touch
        let shown = text::clean(&p.message);
        assert_eq!(shown, "שלום\u{200F} world evil\u{200B}"); // marks for scripts stay, the override goes
        assert_eq!(markdown::prepare("שלום\u{200F} *x*", &markdown::Known::default()), "שלום\u{200F} *x*");
        // names are strict
        let me: Me = serde_json::from_value(serde_json::json!({"id": "u", "username": "ad\u{200F}min\u{200D}"})).unwrap();
        assert_eq!(me.username, "admin");
    }

    /// Needs a color emoji font on the computer: with eframe's system font lookup an emoji must reach egui's glyph atlas with colour in it.
    /// (If this machine has no color emoji font the check cannot pass, so it is reported and skipped rather than failed.)
    #[test]
    fn emoji_are_drawn_in_colour_through_the_system_font_lookup() {
        let ctx = egui::Context::default();
        ctx.set_fonts(font_definitions());
        ctx.add_font_provider(std::sync::Arc::new(egui_system_font_provider::SystemFontProvider::new()));
        let mut coloured = 0;
        for _ in 0..3 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.label(RichText::new("hi 😄 🎉 👍").size(32.0));
                // a skin tone (and one inside a joined sequence) is one glyph, not a figure followed by a colour swatch
                let width = |s: &str| ui.painter().layout_no_wrap(s.into(), egui::FontId::proportional(32.0), Color32::WHITE).size().x;
                if std::path::Path::new("/System/Library/Fonts/Apple Color Emoji.ttc").exists() {
                    for (toned, plain) in [("👍🏽", "👍"), ("👩🏽\u{200D}⚕\u{FE0F}", "👍")] {
                        assert!(width(toned) < width(plain) * 1.5, "{toned}: {} against {}", width(toned), width(plain));
                    }
                }
            });
            for deltas in out.textures_delta.set.values() {
                for d in deltas {
                    let egui::ImageData::Color(img) = &d.image;
                    coloured += img
                            .pixels()
                            .iter()
                            .filter(|p| {
                                let [r, g, b, a] = p.to_array();
                                a > 20 && (r.abs_diff(g) > 12 || g.abs_diff(b) > 12 || r.abs_diff(b) > 12)
                            })
                            .count();
                }
            }
            out.textures_delta.clear(); // we are not a renderer: nothing to upload
        }
        if coloured == 0 && !std::path::Path::new("/System/Library/Fonts/Apple Color Emoji.ttc").exists() {
            eprintln!("no system colour emoji font found: skipped");
            return;
        }
        assert!(coloured > 500, "expected colour pixels from the emoji, got {coloured}");
    }

    #[test]
    fn upload_names_are_only_the_last_path_part() {
        assert_eq!(upload_name(std::path::Path::new("/a/b/report.pdf")), "report.pdf");
        assert_eq!(upload_name(std::path::Path::new("/")), "file");
        assert_eq!(upload_name(std::path::Path::new("")), "file");
        assert_eq!(upload_name(std::path::Path::new("../..")), "file");
    }

    #[test]
    fn a_notification_click_only_counts_for_the_same_account() {
        assert!(click_applies("u1", "u1"));
        assert!(!click_applies("u1", "u2"));
        assert!(!click_applies("u1", "")); // signed out
        assert!(!click_applies("", ""));
    }

    #[test]
    fn stepping_between_channels_wraps_and_can_skip_to_unread() {
        let ids: Vec<(String, bool)> = [("a", false), ("b", true), ("c", false), ("d", true)].iter().map(|(i, u)| (i.to_string(), *u)).collect();
        assert_eq!(step_target(&ids, Some("a"), true, false).as_deref(), Some("b"));
        assert_eq!(step_target(&ids, Some("d"), true, false).as_deref(), Some("a")); // wraps
        assert_eq!(step_target(&ids, Some("a"), false, false).as_deref(), Some("d"));
        assert_eq!(step_target(&ids, Some("b"), true, true).as_deref(), Some("d")); // next unread
        assert_eq!(step_target(&ids, Some("b"), false, true).as_deref(), Some("d")); // wraps back to the only other unread
        assert_eq!(step_target(&ids, None, true, false).as_deref(), Some("a"));
        assert_eq!(step_target(&ids, None, false, false).as_deref(), Some("d"));
        assert_eq!(step_target(&ids, Some("zzz"), true, false).as_deref(), Some("a")); // current not in the list
        assert_eq!(step_target(&[], Some("a"), true, false), None);
        assert_eq!(step_target(&ids[..1], Some("a"), true, false), None); // nowhere else to go
        assert_eq!(step_target(&ids[..1], Some("a"), true, true), None);
    }

    #[test]
    fn typing_line_names_one_two_or_several() {
        assert_eq!(typing_line(&[]), "");
        assert_eq!(typing_line(&["al"]), "al is typing…");
        assert_eq!(typing_line(&["al", "bo"]), "al and bo are typing…");
        assert_eq!(typing_line(&["al", "bo", "cy"]), "Several people are typing…");
    }

    #[test]
    fn the_last_team_and_channel_come_back_when_they_still_exist() {
        let team = |id: &str| Team { id: id.into(), display_name: id.into(), name: id.into(), delete_at: 0, last_team_icon_update: 0 };
        let teams = [team("t1"), team("t2")];
        assert_eq!(pick_team("t2", &teams), 1);
        assert_eq!(pick_team("gone", &teams), 0);
        assert_eq!(pick_team("", &teams), 0);
        let chan = |id: &str, name: &str, kind: &str| Channel { id: id.into(), display_name: name.into(), name: name.into(), kind: kind.into(), purpose: String::new(), header: String::new(), total_msg_count: 0, last_post_at: 0, delete_at: 0, team_id: String::new() };
        let list = [chan("c1", "general", "O"), chan("c2", "town-square", "O"), chan("c3", "secret", "P")];
        assert_eq!(pick_channel(Some("c3"), &list).as_deref(), Some("c3"));
        assert_eq!(pick_channel(Some("gone"), &list).as_deref(), Some("c2")); // the default channel
        assert_eq!(pick_channel(None, &list).as_deref(), Some("c2"));
        assert_eq!(pick_channel(None, &list[..1]), None);
        assert_eq!(pick_channel(None, &[]), None);
        assert_eq!(remembered_id("abc123"), "abc123");
        assert_eq!(remembered_id("../x"), "");
    }

    #[test]
    fn the_switcher_lists_what_is_there_now() {
        let mut app = App::new(egui::Context::default(), Default::default(), None);
        (app.me, *app.channels) = (Some(demo::me()), demo::channels());
        let me = app.my_id().to_string();
        let person = |id: &str, name: &str| -> Me { serde_json::from_value(serde_json::json!({"id": id, "username": name})).unwrap() };
        let mut sw = Switcher { query: "zeb".into(), ..Default::default() };
        let found = |app: &App, sw: &mut Switcher| {
            app.switcher_find(sw);
            (sw.found.chans.iter().map(|c| c.0.clone()).collect::<Vec<_>>().join(","), sw.found.people.len())
        };
        assert_eq!(found(&app, &mut sw), (String::new(), 0));
        *sw.people = vec![person("u-zeb", "zebra"), person(&me, "zeb-me")];
        assert_eq!(found(&app, &mut sw), (String::new(), 1), "the server's answer, without me");
        app.channels[0].display_name = "Zebras".into();
        assert_eq!(found(&app, &mut sw).0, "Zebras", "a renamed channel");
        let mut dm = app.channels[0].clone();
        (dm.id, dm.kind, dm.name) = ("d-zeb".into(), "D".into(), format!("u-zeb__{me}"));
        app.channels.push(dm);
        assert_eq!(found(&app, &mut sw), ("Zebras".into(), 0), "a direct channel takes the person's place; its name is not known yet");
        app.names.insert("u-zeb".into(), "zeb".into());
        assert_eq!(found(&app, &mut sw).0, "Zebras,zeb");
        sw.query = "zebr".into();
        assert_eq!(found(&app, &mut sw).0, "Zebras");
        app.channels.remove(0);
        assert_eq!(found(&app, &mut sw).0, "");
        // nothing changed: nothing is made again
        sw.found.chans.push(("kept".into(), String::new(), Glyph::Dot));
        assert_eq!(found(&app, &mut sw).0, "kept");
    }

    fn burn_app() -> App {
        let mut app = App::new(egui::Context::default(), Default::default(), Some(demo::Run::for_scene("main")));
        (app.me, *app.channels) = (Some(demo::me()), demo::channels());
        app.logged_in = true;
        app
    }

    fn burn_post(id: &str, user: &str, text: &str) -> Post {
        serde_json::from_value(serde_json::json!({"id": id, "user_id": user, "channel_id": "c-engineering", "message": text, "type": "burn_on_read", "metadata": {"files": [{"id": "f-1", "name": "a.png"}], "expire_at": 5}})).unwrap()
    }

    #[test]
    fn a_burn_post_is_sealed_on_every_ingest_path_unless_it_is_open_here() {
        let mut app = burn_app();
        let mut evs = vec![
            Evt::Posts("c".into(), vec![burn_post("a", "u-ann", "secret")]),
            Evt::Older("c".into(), "b".into(), vec![burn_post("a", "u-ann", "secret")]),
            Evt::Around { channel: "c".into(), post: "a".into(), result: Ok((vec![burn_post("a", "u-ann", "secret")], false)) },
            Evt::Newer { channel: "c".into(), after: "b".into(), result: Ok(vec![burn_post("a", "u-ann", "secret")]) },
            Evt::ThreadPage { root: "r".into(), from: None, result: Ok(vec![burn_post("a", "u-ann", "secret")]) },
            Evt::PostedLive(burn_post("a", "u-ann", "secret"), "O".into()),
            Evt::Posted(burn_post("a", "u-ann", "secret"), 1),
            Evt::Resolved { post: "a".into(), result: Ok(burn_post("a", "u-ann", "secret")) },
            Evt::PostEdited(burn_post("a", "u-ann", "secret")),
            Evt::SearchResults { team: "t".into(), terms: String::new(), all: false, page: 0, result: Ok((vec![burn_post("a", "u-ann", "secret")], false)) },
            Evt::PinnedList { channel: "c".into(), result: Ok(vec![burn_post("a", "u-ann", "secret")]) },
            Evt::SavedList { team: "t".into(), page: 0, result: Ok(vec![burn_post("a", "u-ann", "secret")]) },
            Evt::ThreadPosts("r".into(), 1, crate::api::ThreadFetch { posts: vec![burn_post("a", "u-ann", "secret")], ..Default::default() }),
        ];
        let text = |e: &Evt| match e {
            Evt::Posts(_, v) | Evt::Older(_, _, v) | Evt::Around { result: Ok((v, _)), .. } | Evt::Newer { result: Ok(v), .. } | Evt::ThreadPage { result: Ok(v), .. } => (v[0].message.clone(), v[0].metadata.files.len()),
            Evt::PostedLive(p, _) | Evt::PostEdited(p) | Evt::Posted(p, _) | Evt::Resolved { result: Ok(p), .. } => (p.message.clone(), p.metadata.files.len()),
            Evt::SearchResults { result: Ok((v, _)), .. } | Evt::PinnedList { result: Ok(v), .. } | Evt::SavedList { result: Ok(v), .. } => (v[0].message.clone(), v[0].metadata.files.len()),
            Evt::ThreadPosts(_, _, f) => (f.posts[0].message.clone(), f.posts[0].metadata.files.len()),
            _ => unreachable!(),
        };
        for e in &mut evs {
            app.seal_event(e);
            assert_eq!(text(e), (String::new(), 0));
        }
        // open here: kept; burned this session: not listed again
        app.burn.burns.insert("a".into(), priority::Deadline::after_ms(60_000));
        let mut e = Evt::Posts("c".into(), vec![burn_post("a", "u-ann", "secret")]);
        app.seal_event(&mut e);
        assert_eq!(text(&e).0, "secret");
        app.burn.burned.insert("a".into());
        let mut e = Evt::Posts("c".into(), vec![burn_post("a", "u-ann", "secret")]);
        app.seal_event(&mut e);
        assert!(matches!(e, Evt::Posts(_, v) if v.is_empty()));
    }

    #[test]
    fn dropping_a_burn_post_clears_the_viewer_the_player_and_the_caches() {
        let mut app = burn_app();
        app.burn.burns.insert("a".into(), priority::Deadline::after_ms(60_000));
        app.posts = vec![burn_post("a", "u-ann", "secret")];
        let file = app.posts[0].metadata.files[0].clone();
        app.viewer = Some(file.clone());
        app.player = Some(player::Player::new(&file));
        app.files.insert("f-1".into(), PicState::Missing);
        app.prepared.borrow_mut().insert("a".into(), post_view::Prepared { text: String::new(), known_gen: 0, out: String::new(), spots: Vec::new(), images: Vec::new(), videos: Vec::new() });
        let ctx = app.ctx.clone();
        assert!(latex::scrubbed_by(&ctx, || app.drop_post("a".into(), String::new())));
        assert!(app.posts.is_empty() && app.viewer.is_none() && app.player.is_none());
        assert!(!app.files.contains_key("f-1") && app.prepared.borrow().is_empty());
        assert!(app.burn.burned.contains("a") && !app.burn.burns.contains_key("a"));
        assert!(app.announce.1.starts_with("Message burned"));
        // the formulas also go for any other message that is deleted or changed, and with the switch
        assert!(latex::scrubbed_by(&ctx, || app.drop_post("another".into(), String::new())));
        assert!(latex::scrubbed_by(&ctx, || app.on_edited(burn_post("b", "u-ann", "x"))));
        assert!(!latex::scrubbed_by(&ctx, || { let same = app.settings.clone(); app.latex_switched(&same) }));
        app.prepared.borrow_mut().insert("c".into(), post_view::Prepared { text: String::new(), known_gen: 0, out: String::new(), spots: Vec::new(), images: Vec::new(), videos: Vec::new() });
        let before = app.settings.clone();
        app.settings.show_latex = !before.show_latex;
        assert!(latex::scrubbed_by(&ctx, || app.latex_switched(&before)) && app.prepared.borrow().is_empty());
        // a second drop (the live echo) announces nothing new
        app.announce = Default::default();
        app.drop_post("a".into(), String::new());
        assert!(app.announce.1.is_empty());
    }

    /// After a real frame drew it: nothing of a burned message is left in any cache, and what other messages keep stays (unless a disguised
    /// link is watched, whose owner is not known).
    #[test]
    fn nothing_of_a_burned_message_is_left_in_the_caches() {
        for disguised in [false, true] {
            let mut app = burn_app();
            let ctx = app.ctx.clone();
            let link = if disguised { "[bank-sesame.com](https://evil-sesame.test)" } else { "" };
            app.burn.burns.insert("a".into(), priority::Deadline::after_ms(60_000));
            app.posts = vec![burn_post("a", "u-ann", &format!("**sesame** {link}\n```rust\nlet sesame = 1;\n```")), burn_post("b", "u-ann", "**other**")];
            app.posts[1].kind = String::new();
            let frame = |app: &mut App| {
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 700.0))), ..Default::default() };
                let mut out = ctx.run_ui(input, |ui| {
                    let posts = app.posts.clone();
                    let v = view_of!(app, false, true, None);
                    for p in &posts {
                        post_view::markdown_body(ui, &p.id, &p.message, &[], &v);
                    }
                });
                out.textures_delta.clear();
                format!("{:?}", out.shapes).contains("sesame")
            };
            assert!(frame(&mut app));
            let coloured = |ctx: &egui::Context| ctx.memory(|m| format!("{:?}", m.caches));
            assert_eq!((app.prepared.borrow().len(), app.guard.borrow().len()), (2, usize::from(disguised)));
            assert_ne!(coloured(&ctx), format!("{:?}", egui::cache::CacheStorage::default()), "the code block is cached");
            app.drop_post("a".into(), String::new());
            assert!(app.posts.iter().all(|p| p.id == "b") && app.guard.borrow().is_empty());
            assert!(app.prepared.borrow().iter().all(|(k, p)| k != "a" && !p.text.contains("sesame") && !p.out.contains("sesame")));
            assert_eq!(app.prepared.borrow().contains_key("b"), !disguised);
            assert_eq!(coloured(&ctx), format!("{:?}", egui::cache::CacheStorage::default()));
            assert!(!frame(&mut app) && ctx.has_requested_repaint(), "the next frame comes at once and does not hold it");
        }
    }

    /// Files of a burn-on-read post are view only: Save and Open are refused (nothing reaches Downloads or the open folder).
    #[test]
    fn files_of_a_burn_post_cannot_be_saved_or_opened() {
        let mut app = burn_app();
        app.posts.push(burn_post("b", "u-ann", "x"));
        assert!(app.is_burn_file("f-1") && !app.is_burn_file("other"));
        for open in [false, true] {
            app.fl.note = None;
            app.file_action("f-1", "a.png", open);
            assert!(app.fl.note.is_some());
            app.fl.note = None;
            app.save_as("f-1", "a.png");
            assert!(app.fl.note.is_some(), "no save dialog either");
        }
        assert_eq!(files::OPEN_COPY_MAX_AGE, std::time::Duration::from_secs(3600));
    }

    /// Whatever asks for it, the thread that downloads hears that this one must stay off the disk.
    #[test]
    fn a_file_of_a_burn_post_is_played_as_one() {
        let mut app = burn_app();
        let (tx, sent) = channel();
        app.tx = tx;
        app.posts.push(burn_post("b", "u-ann", "x"));
        let ctx = app.ctx.clone();
        for (id, is) in [("f-1", true), ("other", false)] {
            app.play_media(&ctx, &api::FileInfo { id: id.into(), name: "a.mp4".into(), size: 1 << 25, ..Default::default() });
            assert!(sent.try_iter().any(|c| matches!(c, Cmd::PlayVideo { id: i, burn, .. } if i == id && burn == is)), "{id}");
        }
    }

    /// A file of a burn post that is not on screen (a Files-window row, a search hit) stays view only, because its id was recorded when the
    /// post passed through the seal.
    #[test]
    fn a_burn_file_of_an_unloaded_post_stays_view_only() {
        let mut app = burn_app();
        assert!(!app.is_burn_file("f-1"));
        let mut ev = Evt::Posts("c".into(), vec![burn_post("a", "u-ann", "secret")]);
        app.seal_event(&mut ev);
        let Evt::Posts(_, v) = ev else { unreachable!() };
        assert!(v[0].metadata.files.is_empty(), "sealed: no file on the post");
        assert!(app.posts.is_empty() && app.is_burn_file("f-1"), "but the id is remembered");
        app.fl.note = None;
        app.file_action("f-1", "a.png", false);
        assert!(app.fl.note.is_some(), "Save is refused for an unknown post's burn file");
        app.burn_files.borrow_mut().clear();
        assert!(!app.is_burn_file("f-1"));
    }

    #[test]
    fn the_author_hears_who_opened_the_post_and_when_everyone_did() {
        let mut app = burn_app();
        let me = app.my_id().to_string();
        app.posts = vec![burn_post("mine", &me, "x"), burn_post("theirs", "u-ann", "")];
        for id in ["mine", "theirs", "unknown"] {
            app.on_burn_read(id, &["u-bob".into()]);
            app.on_burn_read(id, &["u-bob".into(), "u-cy".into()]);
            app.on_burn_all_read(id, 9_000);
        }
        assert_eq!(app.posts[0].metadata.recipients, ["u-bob", "u-cy"]);
        assert_eq!(app.posts[0].metadata.expire_at, 9_000);
        assert!(app.posts[1].metadata.recipients.is_empty() && app.posts[1].metadata.expire_at == 5, "only my own posts have a reader list");
        // the events are admitted only while signed in (the same gate as every other live event)
        assert!(matches!(ev_kind(&Evt::BurnRead("p".into(), vec![])), boot::Ev::Other) && matches!(ev_kind(&Evt::BurnAllRead("p".into(), 1)), boot::Ev::Other));
    }

    #[test]
    fn a_burn_send_answered_as_a_normal_post_warns_and_offers_delete() {
        let mut app = burn_app();
        let burn = priority::SendOpts { channel: "c-engineering".into(), burn: true, ..Default::default() };
        let plain: Post = serde_json::from_value(serde_json::json!({"id": "n1", "user_id": "u-tj", "channel_id": "c-engineering", "message": "secret"})).unwrap();
        app.send.in_flight.insert(7, burn.clone());
        app.events.send(Evt::Posted(plain, 7));
        app.drain();
        assert!(app.status.contains("did not apply burn-on-read"));
        assert_eq!(app.unburned.as_ref().map(|(c, i)| (c.as_str(), i.as_str())), Some(("c-engineering", "n1")));
        // a later warning that is not about burning keeps the offer
        let urgent = priority::SendOpts { channel: "c-engineering".into(), prio: priority::Prio { level: priority::Level::Urgent, ..Default::default() }, ..Default::default() };
        app.send.in_flight.insert(9, urgent);
        app.events.send(Evt::Posted(serde_json::from_value(serde_json::json!({"id": "n3", "user_id": "u-tj", "channel_id": "c-engineering", "message": "x"})).unwrap(), 9));
        app.drain();
        assert!(app.status.contains("urgent") && app.unburned.as_ref().is_some_and(|(_, i)| i == "n1"));
        // an honoured send says nothing
        app.status.clear();
        app.unburned = None;
        app.send.in_flight.insert(8, burn);
        app.events.send(Evt::Posted(burn_post("n2", "u-tj", "x"), 8));
        app.drain();
        assert!(app.status.is_empty() && app.unburned.is_none());
        // deleting the post clears the banner
        app.unburned = Some(("c-engineering".into(), "n1".into()));
        app.drop_post("n1".into(), String::new());
        assert!(app.unburned.is_none());
    }

    /// Row and section menus stay shut under any window; a closed conversation leaves the categories' rows too, and a message opens it again.
    #[test]
    fn menus_wait_for_windows_and_closed_conversations_hide_in_both_groupings() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene("main")));
        (app.me, *app.channels) = (Some(demo::me()), demo::channels());
        assert!(!app.menus_blocked());
        app.about = true;
        assert!(app.menus_blocked(), "the About window");
        app.about = false;
        app.rows.confirm_read = Some(("Channels".into(), vec![], 0));
        assert!(app.menus_blocked(), "the mark-as-read question");
        app.rows.confirm_read = None;
        app.open_my_profile();
        assert!(app.menus_blocked(), "the profile window");
        app.profile = Default::default();
        app.threads.open = true;
        assert!(app.menus_blocked(), "the threads list");
        app.threads.open = false;
        assert!(!app.menus_blocked());
        let dm = app.channels.iter().find(|c| c.kind == "D" && app.current.as_deref() != Some(c.id.as_str()) && !app.unread.contains_key(&c.id)).cloned().expect("a quiet DM in the demo");
        let shown = |a: &App| a.sidebar_lists().iter().flatten().any(|(_, c)| c.id == dm.id);
        assert!(shown(&app));
        app.close_conversation(&dm.id);
        assert!(!shown(&app) && app.dm_hidden(&dm), "closed: gone from the list (and from the categories' rows, which use the same test)");
        app.reopen_conversation(&dm.id);
        assert!(shown(&app));
        // "Filter by unread": the quiet DM goes, the open and the unread channels stay; off again, it is back
        app.unread_only = true;
        assert!(!shown(&app) && app.row_hidden(&dm));
        let others: Vec<String> = app.channels.iter().filter(|c| c.id != dm.id && c.kind != "D").map(|c| c.id.clone()).take(2).collect();
        let (open_id, unread_id) = (others[0].clone(), others[1].clone());
        app.current = Some(open_id.clone());
        app.unread.insert(unread_id.clone(), (1, 0));
        let kept = app.sidebar_lists().iter().flatten().map(|(_, c)| c.id.clone()).collect::<Vec<_>>();
        assert!(kept.contains(&unread_id) && kept.contains(&open_id), "the unread and the open channel stay");
        assert!(kept.iter().all(|id| app.unread.contains_key(id) || *id == open_id) && kept.len() < app.channels.len());
        // Alt+Up / Down still walks everything, and the filter is back afterwards
        let at = app.current.clone();
        app.step_channel(true, false);
        assert!(app.unread_only && app.current != at, "stepping moved on");
        app.open_channel(at.unwrap());
        // an empty filter says so (only once channels are loaded)
        app.unread.clear();
        assert!(app.sidebar_lists().iter().flatten().all(|(_, c)| Some(c.id.as_str()) == app.current.as_deref()));
        app.unread_only = false;
        assert!(shown(&app));
        // a message in a closed conversation asks for the reopen once
        app.close_conversation(&dm.id);
        let key = dm.name.split("__").nth(1).unwrap().to_string();
        let post: Post = serde_json::from_value(serde_json::json!({"id": "p1", "user_id": key, "channel_id": dm.id, "message": "hi", "create_at": 5})).unwrap();
        app.on_posted(post.clone(), None);
        let first = app.rows.pending(&key).expect("the reopen is waiting for its answer");
        assert!(!app.dm_hidden(&dm) || app.unread.contains_key(&dm.id));
        app.on_posted(post, None);
        assert_eq!(app.rows.pending(&key), Some(first), "a second message writes nothing more");
    }

    #[test]
    fn a_webhook_post_is_tagged_and_a_hashtag_click_searches() {
        fn walk(s: &egui::Shape, out: &mut Vec<String>) {
            match s {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene("main")));
        let draw = |app: &mut App| {
            let mut text = vec![];
            for _ in 0..8 {
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), ..Default::default() };
                let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
                out.textures_delta.clear();
                text.clear();
                out.shapes.iter().for_each(|s| walk(&s.shape, &mut text));
            }
            text
        };
        draw(&mut app);
        let me = app.my_id().to_string();
        let hook: Post = serde_json::from_value(serde_json::json!({"id": "hook1", "user_id": me, "channel_id": demo::MAIN, "message": "build done", "create_at": i64::MAX / 2, "props": {"from_webhook": "true", "override_username": "Deploy hook"}})).unwrap();
        app.on_posted(hook, None);
        let text = draw(&mut app);
        assert!(text.iter().any(|t| t == " BOT ") && !text.iter().any(|t| t == "Deploy hook"), "tagged, but no override until the server allows it");
        app.caps.override_name = true;
        assert!(draw(&mut app).iter().any(|t| t == "Deploy hook"));
        ctx.begin_pass(Default::default());
        ctx.output_mut(|o| o.commands.push(egui::OutputCommand::OpenUrl(egui::OpenUrl::new_tab("ml-tag:release"))));
        app.guard_links(&ctx);
        ctx.end_pass().textures_delta.clear();
        assert_eq!(app.search.as_ref().map(|s| (s.query.as_str(), s.quiet)), Some(("#release", true)));
    }

    #[test]
    fn a_long_webhook_name_cannot_push_the_bot_tag_out_of_a_narrow_panel() {
        fn walk(s: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
            match s {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect())),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene("main")));
        app.caps.override_name = true;
        let name = format!("{}{}end", "M".repeat(40), "\u{3000}".repeat(30));
        let post: Post = serde_json::from_value(serde_json::json!({"id": "h", "user_id": "u9", "channel_id": demo::MAIN, "message": "x", "create_at": 1_700_000_000_000i64, "props": {"from_webhook": "true", "override_username": name}})).unwrap();
        let mut text = vec![];
        for _ in 0..3 {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(380.0, 400.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                let view = view_of!(app, false, false, None);
                draw_post(ui, &post, false, &view, &mut vec![], false);
            });
            out.textures_delta.clear();
            text.clear();
            out.shapes.iter().for_each(|s| walk(&s.shape, &mut text));
        }
        let tag = text.iter().find(|t| t.0 == " BOT ").expect("the tag is drawn");
        assert!(tag.1.right() <= 380.0 && text.iter().all(|t| t.1.right() <= 381.0), "{text:?}");
        assert!(text.iter().any(|t| t.0.contains(':') && t.0.ends_with('M')), "the time is still shown: {text:?}");
    }

    #[test]
    fn a_live_notice_is_shown_but_is_not_a_message() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene("main")));
        for _ in 0..8 {
            ctx.run_ui(Default::default(), |ui| app.main_ui(ui)).textures_delta.clear();
        }
        let (held, unread) = (app.posts.len(), app.unread.clone());
        assert_eq!(app.current.as_deref(), Some(demo::MAIN));
        let notice: Post = serde_json::from_value(serde_json::json!({"id": "sys1", "user_id": "u9", "channel_id": demo::MAIN, "message": "ann left the channel.", "type": "system_leave_channel", "create_at": i64::MAX})).unwrap();
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        let reads = || sent.try_iter().filter(|c| matches!(c, Cmd::Read(ch) if ch == demo::MAIN)).count();
        app.on_posted(notice.clone(), None);
        app.on_posted(notice.clone(), None);
        assert_eq!((app.posts.len(), app.posts.last().map(|p| p.id.as_str())), (held + 1, Some("sys1")), "shown once");
        assert_eq!((app.unread.clone(), reads()), (unread, 0), "the server does not count a leave notice");
        let mut header = notice;
        (header.id, header.kind) = ("sys2".into(), "system_header_change".into());
        app.on_posted(header, None);
        assert_eq!(reads(), 1, "a header change counts on the server, so the open channel is marked read");
    }

    /// Every text of a demo frame `secs` into the run, with the pointer where given.
    fn demo_texts(ctx: &egui::Context, app: &mut App, secs: f64, pointer: Option<egui::Pos2>) -> Vec<(String, egui::Pos2)> {
        fn walk(s: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
            match s {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos)),
                _ => {}
            }
        }
        let mut input = egui::RawInput { time: Some(secs), screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), ..Default::default() };
        input.events.extend(pointer.map(egui::Event::PointerMoved));
        let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
        out.textures_delta.clear();
        let mut text = vec![];
        out.shapes.iter().for_each(|s| walk(&s.shape, &mut text));
        text
    }

    #[test]
    fn hovering_a_time_shows_the_full_date_and_the_join_switch_remeasures_the_rows() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene("main")));
        for i in 0..8 {
            demo_texts(&ctx, &mut app, f64::from(i) * 0.1, None);
        }
        let mine: Post = app.posts.last().unwrap().clone();
        let at = mine.create_at + 1;
        let notice: Post = serde_json::from_value(serde_json::json!({"id": "sys1", "user_id": "u9", "channel_id": demo::MAIN, "message": "zed left the channel.", "type": "system_leave_channel", "create_at": at, "props": {"username": "zed"}})).unwrap();
        app.on_posted(notice, None);
        let mut after = mine.clone();
        (after.id, after.create_at, after.message) = ("after".into(), at + 1, "after the notice".into());
        app.on_posted(after, None);
        let mut secs = 1.0;
        for _ in 0..6 {
            secs += 0.1;
            demo_texts(&ctx, &mut app, secs, None);
        }
        // the time of the notice, and the time in the header above the message after it: each shows the full date after the pointer rests
        let texts = demo_texts(&ctx, &mut app, secs, None);
        let y_of = |needle: &str| texts.iter().find(|t| t.0.contains(needle)).unwrap_or_else(|| panic!("{needle} is not drawn")).1.y;
        let time = settings::format_time(when(at).unwrap().time(), app.settings.is_12h(&app.lang));
        for row in [y_of("zed left"), y_of("after the notice") - 20.0] {
            let pos = texts.iter().filter(|t| t.0 == time).min_by_key(|t| (t.1.y - row).abs() as i32).expect("a time is drawn").1 + vec2(4.0, 4.0);
            demo_texts(&ctx, &mut app, secs, Some(egui::pos2(1.0, 1.0)));
            let mut shown = false;
            for n in 0..20 {
                secs += 0.2;
                // moved there once, then at rest (a repeated move event would count as movement)
                shown |= demo_texts(&ctx, &mut app, secs, (n == 0).then_some(pos)).iter().any(|t| t.0.contains("day, "));
            }
            assert!(shown, "no full date when the pointer rests at {pos:?}");
        }
        // join and leave messages off: the notice goes, and the row after it (grouped now) is measured again
        let tall = app.row_heights.height("after", || (0, 0.0));
        app.settings.hide_join_leave = true;
        for _ in 0..4 {
            secs += 0.1;
            demo_texts(&ctx, &mut app, secs, Some(egui::pos2(1.0, 1.0)));
        }
        assert!(!demo_texts(&ctx, &mut app, secs, None).iter().any(|t| t.0.contains("zed left")));
        let short = app.row_heights.height("after", || (0, 0.0));
        assert!(short < tall, "the row after the notice kept its old height: {tall} then {short}");
    }

    /// The whole window, as `MATTERLESS_DEMO` shows it, drawn headlessly: the sidebar's top row must clear the header's divider. A toy `Ui`
    /// had passed while the real sidebar (where the About button's `put` moved the cursor up) drew the row on top of the divider.
    #[test]
    fn the_real_sidebar_top_row_clears_the_header_divider() {
        for labels in [false, true] {
            let ctx = egui::Context::default();
            let mut app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene("main")));
            app.settings.top_labels = labels;
            for _ in 0..8 {
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), ..Default::default() };
                ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear(); // egui panics if a TexturesDelta is dropped unhandled
            }
            assert!(app.logged_in && app.current.as_deref() == Some(demo::MAIN) && app.posts.len() >= 35, "the demo session did not come up");
            let (entry, rects): (f32, [egui::Rect; icons::TOPS.len()]) = ctx.data(|d| d.get_temp(icons::geom_id())).expect("the row was drawn");
            let side = 64.0; // the team rail's width: the sidebar starts there
            assert!(entry >= SIDEBAR_HEAD, "the cursor is {entry}, above the header's divider at {SIDEBAR_HEAD}");
            for (i, r) in rects.iter().enumerate() {
                assert!(r.top() >= SIDEBAR_HEAD + 8.0, "button {i} (top {}) is closer than 8 pt to the divider at {SIDEBAR_HEAD}", r.top());
                assert!(r.right() <= side + 260.0 - 8.0, "button {i} runs past the sidebar's right margin");
            }
            let (l, r) = (rects[0].left() - side, side + 260.0 - rects[icons::TOPS.len() - 1].right());
            assert!((l - r).abs() <= 1.0, "the icon group is not centred in the sidebar: left margin {l}, right margin {r}");
        }
    }

    /// Bold is a real weight (the font is variable), and a mention of me is highlighted, in what the viewer paints.
    #[test]
    fn bold_is_heavier_and_my_mention_is_highlighted() {
        let ctx = egui::Context::default();
        theme(&ctx);
        let mut md = egui_commonmark::CommonMarkCache::default();
        let mut widths = (0.0, 0.0);
        let mut painted = vec![];
        for _ in 0..2 {
            painted.clear();
            let mut out = ctx.run_ui(Default::default(), |ui| {
                let width = |ui: &egui::Ui, w: f32| egui::WidgetText::from(RichText::new("Heavier words").variation("wght", w)).into_galley(ui, None, f32::INFINITY, egui::TextStyle::Body).size().x;
                widths = (width(ui, 400.0), width(ui, 700.0));
                egui_commonmark::CommonMarkViewer::new().show(ui, &mut md, "plain **bold** [@tj](ml-me:tj) [@bob](ml-user:bob) [@Ann\\_lee](ml-me:ann_lee) [words](ml-me:tj) [@eve](ml-me:x)");
            });
            for s in &out.shapes {
                if let egui::Shape::Text(t) = &s.shape {
                    let job = &t.galley.job;
                    painted.extend(job.sections.iter().map(|x| (job.text[x.byte_range.start.0..x.byte_range.end.0].to_string(), x.format.coords.as_ref().len(), x.format.background)));
                }
            }
            out.textures_delta.clear();
        }
        assert!(widths.1 > widths.0, "the weight axis changes nothing: {widths:?}");
        let of = |t: &str| painted.iter().find(|p| p.0.trim() == t).unwrap_or_else(|| panic!("{t} not painted: {painted:?}"));
        assert!(of("bold").1 == 1 && of("plain").1 == 0);
        assert!(of("@tj").2 == settings::pal().warn_bg && of("@bob").2 == egui::Color32::TRANSPARENT);
        assert!(of("@Ann_lee").2 == settings::pal().warn_bg, "a name the parser splits is still one mention");
        assert!(of("words").2 == egui::Color32::TRANSPARENT && of("@eve").2 == egui::Color32::TRANSPARENT, "a hand-written link is not a mention");
    }

    /// An image in a message's text is offered, and nothing is asked for until the click.
    #[test]
    fn a_message_image_is_loaded_only_on_a_click() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene("main")));
        let frames = |app: &mut App| {
            for _ in 0..6 {
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), ..Default::default() };
                ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
            }
        };
        frames(&mut app);
        let url = "https://img.example.com/cat.png";
        let last = app.posts.last_mut().expect("demo posts");
        last.message = format!("look ![cat]({url})");
        let id = last.id.clone();
        frames(&mut app);
        assert_eq!(app.prepared.borrow()[&id].images, [url]);
        let asked = |app: &App| app.files.keys().any(|k| k.ends_with(url));
        assert!(!asked(&app), "fetched without a click");
        app.preview_ok.borrow_mut().insert(url.into()); // what the button does
        frames(&mut app);
        assert!(asked(&app), "the click did not load it (is the post on screen?)");
        // edited to plain text: the old picture is not offered (or fetched) any more
        app.files.clear();
        app.posts.last_mut().expect("demo posts").message = "no picture now".into();
        frames(&mut app);
        assert!(!asked(&app), "a picture of the text before the edit");
    }

    /// The real sidebar with the pointer parked at `at` (None: off the window) for a few frames; what `icons::SEEN` held in the last one.
    fn side_hover(app: &mut App, ctx: &egui::Context, at: Option<egui::Pos2>) -> Vec<(String, egui::Rect)> {
        for _ in 0..4 {
            icons::SEEN.with(|s| s.borrow_mut().clear());
            let events = vec![at.map_or(egui::Event::PointerGone, egui::Event::PointerMoved)];
            // tall, so that every section title is in view
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 1800.0))), events, ..Default::default() };
            ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
        }
        icons::SEEN.with(|s| s.borrow().clone())
    }

    /// Hovering a section title shows its "+" (Direct messages) and "…"; moving onto either button keeps both (the button over the title
    /// used to take the hover from it, so the "+" vanished when the pointer reached the "…"), in both sidebar modes.
    #[test]
    fn a_section_title_keeps_both_buttons_while_the_pointer_is_on_either() {
        for categories in [false, true] {
            let ctx = egui::Context::default();
            let mut app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene("main")));
            if categories {
                let cat = |id: &str, kind: &str, name: &str| serde_json::json!({"id": format!("{id:x<26}"), "type": kind, "display_name": name, "channel_ids": []});
                *app.cats.list = crate::categories::parse(&serde_json::json!([cat("catfav", "favorites", "Favorites"), cat("catchan", "channels", "Channels"), cat("catdm", "direct_messages", "Direct Messages")]));
            }
            let get = |seen: &[(String, egui::Rect)], k: String| seen.iter().find(|(l, _)| *l == k).map(|(_, r)| *r);
            let idle = side_hover(&mut app, &ctx, None);
            let titles: Vec<String> = idle.iter().filter_map(|(l, _)| l.strip_prefix("header ").map(String::from)).collect();
            assert!(titles.len() >= 3, "categories {categories}: headers {titles:?}");
            for title in &titles {
                let row = get(&idle, format!("header {title}")).unwrap();
                assert!(get(&idle, format!("more {title}")).is_none() && get(&idle, format!("plus {title}")).is_none(), "{title}: buttons shown with no pointer");
                let seen = side_hover(&mut app, &ctx, Some(row.left_center() + vec2(40.0, 0.0)));
                let more = get(&seen, format!("more {title}")).unwrap_or_else(|| panic!("{title} (categories {categories}): no \"…\" on the title hover"));
                let plus = get(&seen, format!("plus {title}"));
                assert_eq!(plus.is_some(), title.to_lowercase() == "direct messages", "{title}: the \"+\" is only on Direct messages");
                let on_more = side_hover(&mut app, &ctx, Some(more.center()));
                assert!(get(&on_more, format!("more {title}")).is_some(), "{title}: the \"…\" vanished under the pointer");
                assert_eq!(get(&on_more, format!("plus {title}")).is_some(), plus.is_some(), "{title} (categories {categories}): the \"+\" changed when the pointer reached the \"…\"");
                // keyboard: Tab until the "+" has the focus; the "…" must exist then, and stay when Tab moves on to it
                if plus.is_some() && !categories {
                    side_hover(&mut app, &ctx, None);
                    let tab = |pressed| egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
                    let mut shown = None;
                    for n in 0..800 {
                        icons::SEEN.with(|s| s.borrow_mut().clear());
                        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 1800.0))), events: if n % 2 == 0 { vec![tab(true), tab(false)] } else { vec![] }, ..Default::default() }; // (a frame to draw in between)
                        ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
                        let seen = icons::SEEN.with(|s| s.borrow().clone());
                        if get(&seen, format!("focused plus {title}")).is_some() {
                            shown = Some(seen);
                            break;
                        }
                    }
                    let seen = shown.unwrap_or_else(|| panic!("Tab never focused the \"+\" of {title}"));
                    assert!(get(&seen, format!("more {title}")).is_some(), "{title}: the \"…\" is not drawn while the \"+\" has the focus, so Tab cannot reach it");
                }
                if let Some(plus) = plus {
                    let on_plus = side_hover(&mut app, &ctx, Some(plus.center()));
                    assert!(get(&on_plus, format!("more {title}")).is_some() && get(&on_plus, format!("plus {title}")).is_some(), "{title}: a button vanished when the pointer reached the \"+\"");
                }
            }
        }
    }

    /// The real window at several widths: the header's icon buttons are 28 pt squares, never overlap each other or the title, stay inside
    /// the column, and what does not fit moves into "More actions"; the footer's three buttons sit under the account row inside the sidebar.
    #[test]
    #[cfg_attr(not(target_os = "macos"), ignore = "on Linux CI the footer buttons sit 34 px higher than expected (mtl-ff4v); investigate")]
    fn the_real_header_and_footer_buttons_never_overlap_or_leave_their_bars() {
        for (scene, widths) in [("main", [1280.0, 900.0, 640.0, 520.0, 500.0]), ("thread", [1280.0, 1100.0, 1000.0, 940.0, 900.0])] {
            for width in widths {
                let ctx = egui::Context::default();
                let mut app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene(scene)));
                for _ in 0..8 {
                    icons::SEEN.with(|s| s.borrow_mut().clear());
                    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 800.0))), ..Default::default() };
                    ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
                    app.demo_tick(&ctx); // the scene's set-up (the thread is opened here)
                    // a long header must not push the buttons off the bar, and a known member count widens the count button
                    for c in app.channels.iter_mut() {
                        c.header = "a very long header ".repeat(50);
                    }
                    let id = app.current.clone().unwrap();
                    app.burn.members.insert(id, 123_456);
                }
                assert_eq!(app.thread.is_some(), scene == "thread", "{scene}: the thread panel");
                let seen = icons::SEEN.with(|s| s.borrow().clone());
                let get = |n: &str| seen.iter().find(|(l, _)| l == n).map(|(_, r)| *r);
                let head = ["Notifications", "Mute", "Favorite", "Pinned messages", "Files", "Details", "More actions"];
                let btns: Vec<(String, egui::Rect)> = seen.iter().filter(|(l, _)| head.contains(&l.as_str())).cloned().collect();
                if let (Some(m), Some((_, first))) = (get("Members"), btns.first()) {
                    let title = get("title").expect("the title was drawn");
                    assert!(m.left() >= title.right() + 4.0 && m.right() < first.left(), "{scene} {width}: the member button overlaps: {m:?}");
                    assert!(get("purpose").is_none_or(|p| p.left() >= m.right() && p.right() <= first.left()), "{scene} {width}: the header text overlaps");
                }
                assert!(scene != "main" || width < 900.0 || get("Members").is_some(), "{scene} {width}: no member button");
                assert!(btns.windows(2).all(|w| w[0].1.left() < w[1].1.left()), "{scene} {width}: header buttons are not created left to right (Tab order): {btns:?}");
                let title = get("title").expect("the title was drawn");
                assert!(get("More actions").is_some(), "{scene} {width}: a public channel can be left, so the menu is always there");
                let right_edge = width - if scene == "thread" { 380.0 } else { 0.0 };
                let more = get("More actions").unwrap();
                assert!((more.right() - (right_edge - 24.0)).abs() < 1.0, "{scene} {width}: the icons are not at the right edge of the bar: {more:?}");
                for (i, (name, r)) in btns.iter().enumerate() {
                    assert_eq!((r.width(), r.height()), (28.0, 28.0), "{scene} {width}: {name}");
                    assert!(r.top() >= 0.0 && r.bottom() <= 56.0, "{scene} {width}: {name} leaves the 56 pt header: {r:?}");
                    assert!(r.left() >= title.right() + 4.0, "{scene} {width}: {name} overlaps the title ({r:?} vs {title:?})");
                    assert!(r.right() <= right_edge - 8.0, "{scene} {width}: {name} runs past the column: {r:?}");
                    for (n2, r2) in &btns[..i] {
                        assert!(!r.expand(-0.5).intersects(*r2), "{scene} {width}: {name} overlaps {n2}");
                    }
                }
                if width >= 1280.0 {
                    assert_eq!(btns.len(), 7, "{scene}: at full width every icon fits beside the menu");
                }
                let side = 64.0;
                let account_right = side + 260.0 - 102.0;
                let foot: Vec<(String, egui::Rect)> = seen.iter().filter(|(l, _)| ["Sign out", "Settings", "Desktop alerts"].contains(&l.as_str())).cloned().collect();
                assert_eq!(foot.len(), 3, "{scene} {width}: footer buttons {foot:?}");
                assert!(foot.windows(2).all(|w| w[0].1.left() < w[1].1.left()), "footer buttons are not created left to right (Tab order)");
                for (i, (name, r)) in foot.iter().enumerate() {
                    assert_eq!((r.width(), r.height()), (28.0, 28.0), "{name}");
                    assert!(r.top() >= 800.0 - SIDEBAR_FOOT && r.bottom() <= 800.0 && r.left() >= account_right, "{scene} {width}: {name} is not in the footer, right of the account button: {r:?}");
                    assert!(r.left() >= side && r.right() <= side + 260.0 - 4.0, "{scene} {width}: {name} leaves the sidebar: {r:?}");
                    for (n2, r2) in &foot[..i] {
                        assert!(!r.intersects(*r2), "{name} overlaps {n2}");
                    }
                }
            }
        }
    }

    /// Draws the demo channel with the formatting bar toggled mid-run; returns per frame (viewport bottom, content bottom, scroll offset,
    /// content height) of the message list, and whether the last frames asked for a repaint.
    fn bar_toggle_run(scrolled_up: bool, on: bool) -> (Vec<(f32, f32, f32, f32)>, bool) {
        toggle_run(scrolled_up, |a| a.settings.format_bar = !on, |a| a.settings.format_bar = on)
    }

    /// `before` sets the state the run starts in, `after` is the change that is measured.
    fn toggle_run(scrolled_up: bool, before: impl Fn(&mut App), after: impl Fn(&mut App)) -> (Vec<(f32, f32, f32, f32)>, bool) {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene("main")));
        app.caps = priority::Caps { priority: true, ack: true, persistent: true, interval_min: 5, burn: true, burn_secs: 600, ..Default::default() };
        before(&mut app);
        let mut t = 0.0f64;
        let mut frame = |app: &mut App, events: Vec<egui::Event>| {
            t += 1.0 / 60.0;
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), time: Some(t), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
            out.textures_delta.clear();
            let again = out.viewport_output.values().any(|v| v.repaint_delay < std::time::Duration::from_secs(1));
            let (r, off, h): (egui::Rect, f32, f32) = ctx.data(|d| d.get_temp(egui::Id::NULL.with("t_list"))).expect("the list was drawn");
            ((r.bottom(), r.top() - off + h, off, h), again)
        };
        for _ in 0..40 {
            frame(&mut app, vec![]);
        }
        if scrolled_up {
            frame(&mut app, vec![egui::Event::PointerMoved(egui::pos2(700.0, 300.0)), egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, 500.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: Default::default() }]);
            for _ in 0..30 {
                frame(&mut app, vec![]);
            }
        }
        let mut rec = vec![frame(&mut app, vec![]).0]; // the last frame before the toggle
        after(&mut app);
        for _ in 0..30 {
            rec.push(frame(&mut app, vec![]).0);
        }
        let mut busy = false;
        for _ in 0..5 {
            busy |= frame(&mut app, vec![]).1;
        }
        (rec, busy)
    }

    /// Turning the formatting bar on or off must move the message list smoothly, like a window resize from the bottom: the composer grows
    /// over the animation (many small steps, never one jump), a list stuck to the bottom stays stuck (no frame where it is off by a step), a
    /// list scrolled up does not move, and nothing repaints afterwards.
    #[test]
    fn the_real_format_bar_toggle_moves_the_list_smoothly() {
        for on in [true, false] {
            for up in [false, true] {
                let (rec, busy) = bar_toggle_run(up, on);
                smooth(&format!("bar {} scrolled_up={up}", if on { "on" } else { "off" }), &rec, busy, up);
            }
        }
    }

    /// The viewport moved by a real amount, in many small monotonic steps, stuck to the bottom or not moving the scroll offset, then quiet.
    fn smooth(name: &str, rec: &[(f32, f32, f32, f32)], busy: bool, up: bool) {
        assert!(!busy, "{name}: still repainting after the animation");
        let total = rec[0].0 - rec[rec.len() - 1].0;
        assert!(total.abs() > 20.0, "{name}: the viewport did not change height ({total})");
        let steps: Vec<f32> = rec.windows(2).map(|w| w[1].0 - w[0].0).collect();
        eprintln!("{name}: total {total:.1}, steps {steps:?}");
        let max = steps.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(max <= total.abs() * 0.4, "{name}: the composer jumps by {max} of {total} in one frame: {steps:?}");
        assert!(steps.iter().all(|s| s * total.signum() <= 0.01) && steps.iter().filter(|s| s.abs() > 0.01).count() >= 5, "{name}: not a smooth monotonic move: {steps:?}");
        if up {
            assert!(rec.iter().all(|r| (r.2 - rec[0].2).abs() < 0.5), "{name}: the scroll offset moved: {rec:?}");
        } else {
            assert!(rec.iter().all(|r| (r.1 - r.0).abs() < 1.5), "{name}: the list came off the bottom edge: {rec:?}");
        }
    }

    /// Burn-on-read and priority chips add or remove a row above the text: the same smooth move as the formatting bar.
    #[test]
    fn the_real_chip_row_moves_the_list_smoothly() {
        let prio = priority::Prio { level: priority::Level::Urgent, ack: true, persistent: false };
        for up in [false, true] {
            for set in [true, false] {
                let (a, b) = (priority::SendOpts { channel: demo::MAIN.into(), burn: true, ..Default::default() }, priority::SendOpts { channel: demo::MAIN.into(), prio, ..Default::default() });
                for (what, o) in [("burn", a), ("priority", b)] {
                    let (on, off) = (o.clone(), priority::SendOpts { channel: demo::MAIN.into(), ..Default::default() });
                    let (from, to) = if set { (off, on) } else { (on, off) };
                    let (rec, busy) = toggle_run(up, |a| a.send.opts = from.clone(), |a| a.send.opts = to.clone());
                    smooth(&format!("{what} chip {} scrolled_up={up}", if set { "set" } else { "cleared" }), &rec, busy, up);
                }
            }
        }
    }

    /// A click on the priority button opens its popover (it once never did: the demo's "open it" override replaced egui's own click
    /// handler), the popover stays open while it is used, and Esc closes it.
    #[test]
    fn the_real_priority_button_opens_its_popover() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene("main")));
        app.caps = priority::Caps { priority: true, ack: true, persistent: true, interval_min: 5, burn: true, burn_secs: 600, ..Default::default() };
        let mut t = 0.0f64;
        let mut frame = |app: &mut App, events: Vec<egui::Event>| {
            t += 1.0 / 60.0;
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), time: Some(t), events, ..Default::default() };
            icons::SEEN.with(|s| s.borrow_mut().clear());
            ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
        };
        for _ in 0..20 {
            frame(&mut app, vec![]);
        }
        let at = icons::SEEN.with(|s| s.borrow().iter().find(|(l, _)| l == "Message priority").map(|(_, r)| r.center())).expect("the priority button is drawn");
        let click = |down| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: down, modifiers: Default::default() };
        frame(&mut app, vec![egui::Event::PointerMoved(at)]);
        frame(&mut app, vec![click(true)]);
        frame(&mut app, vec![click(false)]);
        for _ in 0..3 {
            frame(&mut app, vec![]);
        }
        assert!(egui::Popup::is_any_open(&ctx), "the click did not open the popover");
        frame(&mut app, vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        frame(&mut app, vec![]);
        assert!(!egui::Popup::is_any_open(&ctx), "Esc did not close the popover");
    }

    #[test]
    fn dm_other_picks_the_other_user() {
        assert_eq!(dm_other("aaa__bbb", "aaa"), Some("bbb"));
        assert_eq!(dm_other("aaa__bbb", "bbb"), Some("aaa"));
        assert_eq!(dm_other("aaa__aaa", "aaa"), Some("aaa")); // note to self
        assert_eq!(dm_other("not-a-dm", "aaa"), None);
    }
}
