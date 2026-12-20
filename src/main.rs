// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

mod a11y;
mod about;
mod admin;
mod attach;
mod boot;
mod api;
mod channels;
mod details;
mod dialog;
mod audio;
mod commands;
mod custom_status;
mod complete;
mod embeds;
mod custom_emoji;
mod demo;
mod desktop;
mod dm;
mod emoji;
mod extlink;
mod categories;
mod rowmenu;
mod favorites;
mod files;
mod markdown;
mod media;
mod motion;
mod mediathreads;
mod notify;
mod settings;
mod sidebar;
mod serverprefs;
mod notifprefs;
mod player;
mod priority;
mod recent;
mod searchq;
mod permalink;
mod picker;
mod post_view;
mod posts;
mod proto;
mod format;
mod icons;
mod jumbo;
mod kit;
mod composer;
mod pins;
mod savedlist;
mod profile;
mod unread;
mod store;
mod teams;
mod teamdlg;
mod text;
mod linkguard;
mod drafts;
mod threads;
mod video;
#[path = "video_proto.rs"]
mod video_proto;
mod widgets;
mod webplayer;
mod worker;
#[cfg(test)]
mod perfbench;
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
use post_view::{PostAction, PostView, clean_name, clean_to, draw_post};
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
use chrono::{Local, TimeZone};
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Margin, RichText, Sense, Stroke, StrokeKind, vec2};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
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
    // both looks are installed once; which one is used follows `ctx.theme()` (see `main_ui`)
    ctx.options_mut(|o| o.zoom_with_keyboard = false); // Settings > Text size is the zoom
    ctx.set_visuals_of(egui::Theme::Dark, settings::visuals(false));
    ctx.set_visuals_of(egui::Theme::Light, settings::visuals(true));
    ctx.all_styles_mut(|s| s.url_in_tooltip = true); // hovering a link shows where it really goes
}

/// How the drain loop's gate sees an event.
fn ev_kind(e: &Evt) -> boot::Ev {
    match e {
        Evt::Attempt(n) => boot::Ev::Attempt(*n),
        Evt::Stored(_) => boot::Ev::Stored,
        Evt::Me(_) | Evt::Teams(_) | Evt::ResumeFailed { .. } | Evt::Err(_) => boot::Ev::Attempted,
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

fn when(ms: i64) -> Option<chrono::DateTime<Local>> {
    Local.timestamp_millis_opt(ms).single()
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
    ext_focus: Option<std::time::Instant>,
    me: Option<Me>,
    teams: Vec<Team>,
    team: usize,
    channels: Vec<Channel>,
    current: Option<String>,
    posts: Vec<Post>,
    names: HashMap<String, String>,
    asked: HashSet<String>,
    draft: String,
    status: String,
    switcher: Option<Switcher>,
    /// channel id -> (unread messages, mentions)
    unread: HashMap<String, (i64, i64)>,
    stay: bool,
    /// A login or resume is in flight; the button is disabled so it cannot be sent twice.
    busy: bool,
    /// The login screen shows the personal-access-token form; `token_login` is how the current/last session signed in.
    use_token: bool,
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
    /// How many posts to keep in memory for the open channel; grows when the user loads earlier messages.
    post_cap: usize,
    /// Unsent thread replies by root id, kept when the panel is closed.
    thread_drafts: HashMap<String, String>,
    /// Ids of replies already counted in a root post's `reply_count`.
    counted_replies: HashSet<String>,
    /// Desktop notifications on/off (saved in the config).
    alerts: bool,
    settings: Settings,
    /// The Settings window, with the tab it shows; `None` when closed.
    settings_open: Option<settings::Tab>,
    admin: admin::AdminState,
    /// Which palette egui was last set up for.
    applied_theme: Option<settings::Theme>,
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
    title: String,
    md: std::cell::RefCell<egui_commonmark::CommonMarkCache>,
    prepared: std::cell::RefCell<HashMap<String, (String, u64, String)>>,
    /// The names that messages are styled with, what they were built from, and a number that changes when they do (see `refresh_known`).
    known: markdown::Known,
    known_key: (u64, u64, usize, usize, usize),
    known_gen: u64,
    /// Links whose text shows another address than their destination (destination -> text), and the one being asked about (text, destination).
    guard: std::cell::RefCell<HashMap<String, String>>,
    link_ask: Option<(String, String)>,
    /// The destination the user just confirmed: it passes the guard once.
    link_ok: Option<String>,
    /// Unsent text that is kept between runs (see `drafts`).
    draft_store: store::Drafts,
    avatars: HashMap<String, PicState>,
    /// Team icons by team id: the `last_team_icon_update` each was asked for, and its picture. One entry per team (an old stamp is replaced).
    team_icons: HashMap<String, (i64, PicState)>,
    /// Attached pictures by file id; at most `MAX_PICTURES` kept, least recently drawn dropped first.
    files: HashMap<String, PicState>,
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
    /// The message being edited (post id, text so far), and the message waiting for a delete confirmation.
    editing: std::cell::RefCell<Option<(String, String, bool)>>,
    confirm_delete: Option<String>,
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
    chan_fetched_at: f64,
    /// Pinned and saved messages: saved ids, the two list windows, requests in flight.
    pins: PinState,
    /// Saving, opening and listing received files (spec 054).
    fl: FileState,
    /// Collapsed reply threads: the list window, unread count, follow states.
    threads: ThreadsState,
    profile: ProfileState,
    fav: FavState,
    rows: rowmenu::RowState,
    sp: serverprefs::PrefsState,
    cats: CatState,
    /// Bumped wherever `channels` changes (the categories compare the channel set only then).
    chan_rev: u64,
    /// Notification settings: mine, per channel, and the dialog (spec 043).
    notif: NotifState,
    /// The "New messages" line and "Mark as unread" of the open channel (spec 028).
    unread_state: UnreadState,
    /// A jump to a message in progress (link, search result, pinned or saved message).
    jump: Option<permalink::Jump>,
    /// my own reply just landed in the open thread: scroll its list to the bottom once
    thread_jump: bool,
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
    team_unread_soon: bool,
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
    drafts_fp: Option<u64>,
    recent_saved_at: f64,
    /// Settings changed by a live preference event and not yet written, and when the last such write went (see `flush_prefs`).
    prefs_dirty: bool,
    prefs_saved_at: f64,
    /// Presence of the people I have direct messages with (and anyone the server tells us about, bounded), and when I last asked.
    presence: HashMap<String, Presence>,
    presence_asked: f64,
    /// Who is typing where: channel id -> (user id, time it was last seen); and where and when I last told the server I am typing.
    typing: HashMap<String, Vec<(String, f64)>>,
    typing_sent: (String, f64),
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
    /// Slash commands of this team and the answer of the last one (spec 033).
    cmdst: commands::State,
    /// Preview instead of editor in the channel box and the thread box, and the ids of their text boxes (the emoji picker and the
    /// formatting bar edit them from outside).
    preview: [bool; 2],
    box_ids: [Option<egui::Id>; 2],
    reactions_in_flight: ReactionTracker,
    /// What the server offers for priority and burn-on-read, what the channel box will send with its text, and what the last send carried
    /// (put back when the send fails, so a burn-on-read message is never quietly sent as a plain one).
    caps: priority::Caps,
    send_opts: priority::SendOpts,
    /// Sends not yet answered: the channel and the settings of each, by send number (so each failure restores exactly its own).
    in_flight_opts: HashMap<u64, (String, priority::SendOpts, std::time::Instant)>,
    next_send_id: u64,
    /// Burn-on-read messages burned or timed out this session: a refetch must not show them again.
    burned: HashSet<String>,
    /// Settings of sends that failed, per channel: they come back when that channel's box is shown again.
    parked_opts: HashMap<String, priority::SendOpts>,
    /// Burn-on-read messages I opened here: when each burns for me (a local monotonic deadline), and the posts whose acknowledge / reveal /
    /// burn request is still out (a second click is ignored).
    burns: HashMap<String, priority::Deadline>,
    act_busy: HashMap<(String, &'static str), std::time::Instant>,
    /// The text of messages with an edit in flight, to put back if the server refuses.
    edit_backup: HashMap<String, String>,
    /// Unsaved editor text kept when the channel or team is switched, by post id, offered again when that message is edited.
    edit_stash: HashMap<String, String>,
    /// Ids deleted in this channel since it was opened: a refetch that started before the delete must not bring them back.
    deleted: std::collections::HashSet<String>,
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
    /// What the Dock badge shows now (so it is only set when it changes).
    badge_counts: (i64, usize),
    /// Time of the last `logic` call, to advance `now` while the window is hidden (egui's clock stands still then).
    last_tick: std::time::Instant,
    /// Sender for events from desktop callbacks (a clicked notification).
    events: Out,
    /// Channel ids seen in live posts that are not in our list (other teams); we reload the list once per id, not on every post.
    unknown_channels: HashSet<String>,
    /// Unsent text per channel, so a failed send or a channel switch never moves text to another channel.
    drafts: HashMap<String, String>,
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
    people: Vec<Me>,
}

#[derive(Clone, Copy)]
enum Hit {
    Chan(usize),
    Person(usize),
    /// "Create a direct message": the typed text matched nobody.
    NewDm,
}

/// The `PostView` of the message list and of the thread panel. A macro and not a method: the thread panel holds `&mut self.thread` while
/// it draws, so only a field-by-field borrow of the rest of `App` is allowed. `modal_open`: a modal window is open (the list asks again
/// when it draws, the thread panel passes the value from the start of the frame); `inline_ok` and `inline`: the YouTube card that plays in
/// place (the main list only).
macro_rules! post_view {
    ($app:ident, $modal_open:expr, $inline_ok:expr, $inline:expr) => {
        PostView { twelve: $app.settings.is_12h(&$app.lang), always_time: $app.settings.always_timestamps, names: &$app.names, me: $app.me.as_ref().map_or("", |m| m.id.as_str()), md: &$app.md, prepared: &$app.prepared, known: &$app.known, known_gen: $app.known_gen, guard: &$app.guard, avatars: &$app.avatars, want_avatars: &$app.want_avatars, files: &$app.files, want_files: &$app.want_files, now: $app.now, video_len: &$app.video_len, video_ok: $app.video_ok, seen_files: &$app.seen_files, previews: &$app.preview_ok, custom: &$app.custom, editing: &$app.editing, flags: &$app.pins.flags, recent: &$app.recent_top, modal_open: $modal_open, permalink: permalink::parts(&$app.server, $app.teams.get($app.team)), reveal: $app.jump.as_ref().and_then(|j| j.mark($app.now)), inline_ok: $inline_ok, inline: $inline, lean: false, burns: &$app.burns }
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
        let (ctx_tx, rx) = std::sync::mpsc::sync_channel(worker::EVT_QUEUE);
        let (tx, cmd_rx) = channel();
        let (attach_tx, attach_rx) = channel();
        let demo_tx = ctx_tx.clone();
        let out = Out(ctx_tx, ctx.clone(), None);
        let out2 = out.clone();
        let logo = about::logo_image().map(|i| ctx.load_texture("logo", i, egui::TextureOptions::LINEAR));
        if demo.is_none() {
            attach::clean_stale(); // pasted pictures of an earlier run
            thread::spawn(move || worker(cmd_rx, out));
            thread::spawn(files::sweep_stale);
        } // demo: no worker, so every command is dropped (its receiver goes away here)
        let cfg = Config::load();
        ctx.set_theme(cfg.settings.theme.preference()); // the first frame's background is the saved theme's, not a white flash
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
            ext_focus: None,
            me: None,
            teams: vec![],
            team: 0,
            channels: vec![],
            current: None,
            posts: vec![],
            names: HashMap::new(),
            asked: HashSet::new(),
            draft: String::new(),
            status: String::new(),
            switcher: None,
            unread: HashMap::new(),
            stay: cfg.stay_signed_in && store::storage() != store::Storage::Off, // never record a "stay signed in" that nothing will honour
            busy: false,
            use_token: cfg.token_login,
            pat: String::new(),
            token_login: cfg.token_login,
            ctx,
            demo,
            thread: None,
            more_history: false,
            loading_older: None,
            history_known: false,
            post_cap: MAX_POSTS,
            thread_drafts: HashMap::new(),
            counted_replies: HashSet::new(),
            md: Default::default(),
            prepared: Default::default(),
            known: Default::default(),
            known_key: (0, 0, 0, 0, 0),
            known_gen: 0,
            guard: Default::default(),
            link_ask: None,
            link_ok: None,
            draft_store: cfg.drafts,
            avatars: HashMap::new(),
            team_icons: HashMap::new(),
            files: HashMap::new(),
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
            confirm_delete: None,
            unburned: None,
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
            chan_fetched_at: -1000.0,
            pins: PinState::default(),
            fl: FileState::default(),
            threads: ThreadsState::default(),
            profile: ProfileState::default(),
            fav: FavState::default(),
            rows: Default::default(),
            sp: Default::default(),
            cats: CatState::default(),
            chan_rev: 0,
            notif: NotifState::default(),
            unread_state: UnreadState::default(),
            jump: None,
            thread_jump: false,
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
            recent_saved_at: -100.0,
            prefs_dirty: false,
            prefs_saved_at: -100.0,
            my_status_set: None,
            cstat: CStatState::default(),
            presence: HashMap::new(),
            presence_asked: -1000.0,
            typing: HashMap::new(),
            typing_sent: (String::new(), -100.0),
            comp: None,
            comp_dismissed: None,
            comp_remote: None,
            comp_sent: None,
            comp_due: None,
            comp_seq: 0,
            comp_click: None,
            comp_rect: None,
            custom: Default::default(),
            cmdst: Default::default(),
            preview: [false; 2],
            box_ids: [None; 2],
            reactions_in_flight: ReactionTracker::default(),
            caps: Default::default(),
            send_opts: Default::default(),
            in_flight_opts: HashMap::new(),
            parked_opts: HashMap::new(),
            burns: HashMap::new(),
            act_busy: HashMap::new(),
            next_send_id: 0,
            burned: HashSet::new(),
            edit_backup: HashMap::new(),
            edit_stash: HashMap::new(),
            deleted: Default::default(),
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
            badge_counts: (0, 0),
            last_tick: std::time::Instant::now(),
            events: out2,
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
            title: String::new(),
            unknown_channels: HashSet::new(),
            drafts: HashMap::new(),
            now: 0.0,
            lookups_blocked_until: 0.0,
            refresh_channels: false,
            refreshed_at: -100.0,
            pending: vec![],
            server: String::new(),
        };
        if app.demo.is_some() {
            app.demo_start(demo_tx);
        }
        app
    }

    fn sign_out(&mut self) {
        // an explicit sign-out forgets the search history too (before the save inside `wipe_drafts`, so the file loses it as well)
        self.recent_searches.clear();
        self.recent_owner.clear();
        let failed = self.wipe_drafts(); // signing out on purpose leaves no unsent text on the disk (a session that the server ended keeps it)
        self.sign_out_keeping(false);
        if failed.is_some() {
            self.status = failed.unwrap_or_default();
        }
    }

    /// `keep_saved`: leave the saved sign-in in place (a personal access token that the server rejected may only be a hiccup, and
    /// Mattermost shows a token only once).
    fn sign_out_keeping(&mut self, keep_saved: bool) {
        self.flush_prefs(true);
        self.sync_drafts(); // what is typed now is saved before the boxes are emptied below
        self.flush_remembered(true);
        self.cmd(Cmd::Logout);
        // `server` is empty if we are signed out before the session was fully established; fall back to the saved one.
        let server = if self.server.is_empty() { Config::load().server } else { self.server.clone() };
        self.logged_in = false;
        self.dm = None;
        self.boot.sign_out();
        self.ext_pending.clear(); // a link that waited for the old session is not for the next one
        self.me = None;
        self.teams.clear();
        self.channels.clear();
        self.current = None;
        self.posts.clear();
        self.unread.clear();
        self.unread_state.reset(false);
        self.names.clear();
        self.asked.clear();
        self.switcher = None;
        self.drafts.clear();
        self.draft.clear();
        self.pending.clear();
        for a in self.all_atts() {
            attach::forget(&a.path); // pasted pictures do not outlive the sign-in
        }
        self.thread = None;
        self.thread_drafts.clear();
        self.prepared.borrow_mut().clear();
        self.guard.borrow_mut().clear();
        self.link_ask = None;
        self.link_ok = None;
        self.known = Default::default();
        self.known_key = (0, 0, 0, 0, 0);
        self.avatars.clear(); // drops the textures
        self.team_icons.clear();
        self.avatar_drawn.borrow_mut().clear();
        self.files.clear();
        self.video_len.clear();
        self.file_last_drawn.clear();
        self.want_files.borrow_mut().clear();
        self.seen_files.borrow_mut().clear();
        self.preview_ok.borrow_mut().clear();
        self.viewer = None;
        self.player = None; // stops the helper and the sound
        self.close_youtube();
        *self.editing.borrow_mut() = None;
        self.confirm_delete = None;
        self.picker = None;
        self.cstat = CStatState::default();
        self.search = None;
        self.chans = None;
        self.details = None;
        self.about = false;
        self.pins = PinState::default();
        self.clean_open_dir();
        self.fl.reset();
        self.threads.reset();
        self.profile = ProfileState::default();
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
        (self.caps, self.send_opts) = Default::default();
        (self.in_flight_opts, self.parked_opts, self.burns, self.act_busy, self.burned, self.unburned, self.burn_files) = Default::default();
        self.typing_sent = (String::new(), -100.0);
        self.jump = None;
        self.confirm_chan = None;
        self.teams_dlg = None;
        self.confirm_team = None;
        self.team_dlg = None;
        self.team_admin.clear();
        self.team_epoch += 1;
        self.team_unread.clear();
        self.team_unread_asked = -1000.0;
        self.open_team_after = None;
        self.attachments.clear();
        self.attach_stash.clear();
        self.thread_attach.clear();
        self.pickers = 0;
        self.attach_gen += 1; // a picker or paste that is still running belongs to the old sign-in
        self.typing.clear();
        self.cmdst = Default::default();
        self.presence.clear();
        self.presence_asked = -1000.0;
        self.recent.clear();
        self.recent_top = recent::top(&[], 3);
        self.recent_loaded = false;
        self.recent_dirty = false;
        self.custom = Default::default(); // drops the textures
        for id in self.box_ids.into_iter().flatten() {
            self.ctx.data_mut(|d| d.remove::<(u64, String)>(id.with("prepared"))); // the cached preview of a draft
        }
        self.preview = [false; 2];
        self.box_ids = [None; 2];
        self.reactions_in_flight = ReactionTracker::default();
        self.row_heights.clear();
        self.thread_heights.clear();
        self.anchor.reset();
        self.edit_backup.clear();
        self.edit_stash.clear();
        self.deleted.clear();
        self.want_avatars.borrow_mut().clear();
        *self.md.borrow_mut() = Default::default(); // the previous user's message text must not linger in memory
        self.ws_fails = 0;
        self.lookups_blocked_until = 0.0;
        self.refresh_channels = false;
        self.unknown_channels.clear();
        self.server.clear();
        self.status = if keep_saved { String::new() } else { store::token_clear(&server).err().unwrap_or_default() };
        if store::storage() == store::Storage::Off {
            // With the keychain off an old saved sign-in (from a normal run) cannot be cleared here, so make sure a later normal launch
            // does not silently resume it: the settings say "not staying signed in" from now on.
            if let Err(e) = self.config(&server).save() {
                self.status = e;
            }
        }
    }

    fn cmd(&self, c: Cmd) {
        let _ = self.tx.send(c); // (in demo mode nobody listens: the command is dropped)
    }

    fn config(&self, server: &str) -> Config {
        let recents = searchq::persisted(self.keeps_drafts(), &self.recent_searches, &self.recent_owner);
        Config { server: server.to_string(), username: self.user.clone(), stay_signed_in: self.stay, notifications: self.alerts, settings: self.settings, token_login: self.token_login, last_team: self.last_team.clone(), last_channels: self.last_channels.clone(), drafts: if self.keeps_drafts() { self.draft_store.clone() } else { store::Drafts::default() }, recent_searches: recents.0, recent_owner: recents.1 }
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

    /// Whether a modal window is open: keys and clicks belong to it, not to the message boxes and lists behind it.
    pub(crate) fn any_modal(&self) -> bool {
        self.pickers > 0 || self.link_ask.is_some() || self.switcher.is_some() || self.viewer.is_some() || self.confirm_delete.is_some() || self.picker.is_some() || self.search.is_some() || self.chan_modal() || self.team_modal() || self.player.is_some() || self.yt.is_some() || self.pins_modal() || self.files_modal() || self.threads_modal() || self.profile_modal() || self.notif_modal() || self.settings_modal() || self.admin_modal()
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

    /// Keep at most `MAX_PICTURES` decoded pictures in memory (see `pictures_to_evict`).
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

    fn evict_pictures(&mut self) {
        let ready: Vec<(String, u64)> = self.files.iter().filter(|(_, st)| matches!(st, PicState::Ready(_) | PicState::Animated(_))).map(|(id, _)| (id.clone(), self.file_last_drawn.get(id).copied().unwrap_or(0))).collect();
        let viewing = self.viewer.as_ref().map(|f| f.id.as_str());
        for id in pictures_to_evict(&ready, MAX_PICTURES, self.frame, viewing) {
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
    fn show_delete_confirm(&mut self, ui: &mut egui::Ui) {
        let Some(id) = self.confirm_delete.clone() else { return };
        let mut decision = None;
        let out = dialog::Dialog::new("confirm_delete", "Delete this message?").actions().show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| {
                let preview = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).find(|p| p.id == id).map(|p| if priority::is_burn(p) { String::from("Burn-on-read message") } else { notify::preview(&p.message, 80) });
                if let Some(text) = preview {
                    ui.label(RichText::new(format!("“{text}”")).color(pal().body));
                }
                ui.label(kit::muted("It is removed for everyone and cannot be undone."));
            });
            dlg.footer(ui, |ui| {
                if kit::danger(ui, "Delete", true) {
                    decision = Some(true);
                }
                if kit::secondary(ui, "Cancel", true) {
                    decision = Some(false);
                }
            });
        });
        match decision {
            Some(true) => {
                self.cmd(Cmd::DeletePost(id));
                self.confirm_delete = None;
            }
            Some(false) => self.confirm_delete = None,
            None if out.close => self.confirm_delete = None,
            None => {}
        }
    }

    /// The larger view of a picture: a window over everything, Esc or a click outside closes it.
    fn show_viewer(&mut self, ui: &mut egui::Ui) {
        let Some(f) = self.viewer.clone() else { return };
        let screen = ui.ctx().content_rect().size();
        let (mut act, mut show, mut dismiss): (Option<bool>, bool, bool) = (None, false, false);
        let resp = crate::motion::modal(ui.ctx(), ui.make_persistent_id("picture_viewer"))
            .frame(egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border)).corner_radius(12).inner_margin(Margin::same(12)))
            .show(ui.ctx(), |ui| {
                match self.files.get(&f.id) {
                    Some(PicState::Ready(_) | PicState::Animated(_)) => {
                        let now = self.now;
                        let t = match self.files.get(&f.id) {
                            Some(PicState::Animated(a)) => {
                                let (t, wait) = a.at(now);
                                if let Some(wait) = wait {
                                    ui.ctx().request_repaint_after(wait);
                                }
                                t
                            }
                            Some(PicState::Ready(t)) => t,
                            _ => return,
                        };
                        let natural = t.resolution_vec2();
                        // fit the window, enlarging a small picture by at most 2x
                        let scale = ((screen.x * 0.8) / natural.x.max(1.0)).min((screen.y * 0.75) / natural.y.max(1.0)).clamp(0.01, 2.0);
                        ui.add(egui::Image::new((t.id(), natural)).fit_to_exact_size(natural * scale).corner_radius(8));
                        ui.label(RichText::new(format!("{} ({})", clean_name(&f.name), media::human_size(f.size))).color(pal().muted));
                    }
                    Some(PicState::Missing) => {
                        ui.label(RichText::new("This picture could not be loaded.").color(pal().muted));
                    }
                    _ => {
                        ui.label(RichText::new("Loading picture…").color(pal().muted));
                    }
                }
                ui.horizontal(|ui| {
                    if self.is_burn_file(&f.id) {
                        return; // view only
                    }
                    if ui.button("Save").on_hover_text("Save to your Downloads folder").clicked() {
                        act = Some(false);
                    }
                    if files::can_open(&f.name) && ui.button("Open").on_hover_text("Open with the program your system uses for it").clicked() {
                        act = Some(true);
                    }
                });
                (show, dismiss) = files::note_row(&self.fl.note, ui);
            });
        if let Some(open) = act {
            self.file_action(&f.id, &f.name, open);
        }
        self.note_clicks(show, dismiss);
        if resp.should_close() {
            self.viewer = None;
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
        self.pickers > 0 || self.link_ask.is_some() || self.switcher.is_some() || self.viewer.is_some() || self.confirm_delete.is_some() || self.picker.is_some() || self.search.is_some() || self.chan_modal() || self.player.is_some() || self.pins_modal() || self.files_modal() || self.threads_modal() || self.profile_modal() || self.notif_modal() || self.settings_modal() || self.admin_modal()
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
            let text = self.edit_stash.remove(&id).unwrap_or(text); // unsaved text from before a channel switch comes back
            *self.editing.borrow_mut() = Some((id, text, true));
        }
    }

    /// Drop everything that belongs to the open team (before another team opens, or when none is left). Unsent text and attachments of the
    /// open channel are kept per channel, like on a channel switch.
    fn drop_team_view(&mut self) {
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
        self.close_notif_dialog_for(None); // its channel belongs to the team that is being left
        self.unread.clear(); // counted for the old team's channels; the new team's member list rebuilds it (other teams' counts are on the rail)
        self.drop_editor();
        self.close_thread();
        self.confirm_delete = None;
        self.picker = None;
        self.search = None;
        self.chans = None;
        self.profile = ProfileState::default();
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
        self.current = None;
        self.posts.clear();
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
        let attachments = self.thread_attach.remove(&root).unwrap_or_default();
        self.thread = Some(Thread { root: root.clone(), channel, posts: seed, draft, attachments, error: String::new(), cap: THREAD_CAP, cut: false, newest_missing: false });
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
                    self.comp_due = Some((k, at));
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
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

    fn open_channel(&mut self, id: String) {
        self.reopen_conversation(&id);
        self.remember(None, Some(id.clone()));
        self.drop_editor();
        self.close_thread();
        self.confirm_delete = None;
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
        self.current = Some(id.clone());
        self.posts.clear();
        self.row_heights.clear();
        self.anchor.reset();
        self.list_at_bottom = true;
        self.prepared.borrow_mut().clear();
        self.guard.borrow_mut().clear();
        self.more_history = false;
        self.loading_older = None;
        self.history_known = false;
        self.post_cap = MAX_POSTS;
        self.unread.remove(&id);
        self.unread_opened();
        self.cmd(Cmd::Read(id.clone()));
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
            if searchq::push_recent(&mut self.recent_searches, &terms) {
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
                                    let who = self.names.get(&p.user_id).map_or_else(|| "…".to_string(), |n| clean_name(n));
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

    /// Ctrl/Cmd+K: filter this team's channels and DMs by name, and search the server for people to message.
    fn switcher_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut sw) = self.switcher.take() else { return };
        let me = self.my_id().to_string();
        let items: Vec<(String, String, Glyph)> = self
            .channels
            .iter()
            .map(|c| (self.label(c), c.id.clone(), match c.kind.as_str() { "P" => Glyph::Ring, "O" => Glyph::Hash, _ => Glyph::Dot }))
            .collect();
        let labels: Vec<String> = items.iter().map(|i| i.0.clone()).collect();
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
            sw.people.clear();
        }
        // People you already have a direct channel with show up as channels above.
        let has_dm = |id: &str| self.channels.iter().any(|c| c.kind == "D" && dm_other(&c.name, &me) == Some(id));
        let people: Vec<Me> = sw.people.iter().filter(|u| u.id != me && !has_dm(&u.id)).take(5).cloned().collect();
        let mut rows: Vec<Hit> = filter(&labels, &sw.query, 8).into_iter().map(Hit::Chan).collect();
        rows.extend((0..people.len()).map(Hit::Person));
        if !q.is_empty() && people.is_empty() {
            rows.push(Hit::NewDm);
        }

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

        let resp = crate::dialog::Dialog::new("switcher", "Find channels").subtitle("Type to find a channel or person. Up and Down browse, Enter opens.").show(ui, |ui, dlg| {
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
                        Hit::Chan(i) => sidebar_row(ui, &items[*i].0, items[*i].2, n == sw.sel, false, 0, RowFlags::default()).clicked(),
                        Hit::Person(i) => sidebar_row(ui, &people[*i].username, Glyph::Dot, n == sw.sel, false, 0, RowFlags::default()).clicked(),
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
            Some(Hit::Chan(i)) => self.open_channel(items[i].1.clone()),
            Some(Hit::Person(i)) => {
                self.names.insert(people[i].id.clone(), people[i].username.clone());
                self.cmd(Cmd::Dm(people[i].id.clone()));
            }
            Some(Hit::NewDm) => {
                self.open_dm_with(q);
            }
            None if !resp.close => self.switcher = Some(sw),
            None => {}
        }
    }

    /// Links opened from outside the app: remember the latest, and open it once signed in with the channel list loaded (same path as a
    /// click on such a link in a message: only this server's links open, any other host gets a status note).
    fn open_external_links(&mut self, ctx: &egui::Context) {
        let debug = std::env::var_os("MATTERLESS_DEBUG").is_some();
        if let Some(raw) = extlink::take_inbox(&self.ext_inbox) {
            let now = std::time::Instant::now();
            let ok = self.ext_pending.push(&raw, now);
            if debug {
                eprintln!("[matterless] external link {}", if ok { "queued" } else { "rejected" });
            }
            if !ok {
                self.status = "That mattermost:// link is too long or not valid.".into();
            } else if self.ext_focus.is_none_or(|t| now.duration_since(t) > std::time::Duration::from_secs(5)) {
                self.ext_focus = Some(now); // a flood of links must not keep stealing focus
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        }
        if let Some(url) = self.ext_pending.take(self.logged_in && self.current.is_some(), std::time::Instant::now()) {
            match permalink::parse(&self.server, &url) {
                Some(l) => self.open_link(l),
                None => self.status = permalink::foreign_note(&self.server, &url),
            }
            if debug {
                eprintln!("[matterless] external link handled");
            }
            ctx.request_repaint();
        }
    }

    /// Keep the Dock badge in step with the unread counts (cleared at sign-out, which empties `unread`).
    fn update_badge(&mut self) {
        let counts = if self.logged_in { (self.unread.values().map(|u| u.1).sum::<i64>(), self.unread.len()) } else { (0, 0) };
        if counts != self.badge_counts {
            self.badge_counts = counts;
            desktop::set_badge(&desktop::badge_label(counts.0, counts.1));
        }
    }

    /// Raise a desktop notification for `p` if the rules say so (see `notify::decide`), at most once per channel every 3 s.
    fn maybe_notify(&mut self, p: &Post, channel: Option<&Channel>, is_dm: bool, v: notify::Verdict) {
        let open = self.current.as_deref() == Some(&p.channel_id);
        if !notify::should_show(v, self.alerts, open, self.window_focused, self.dnd_now()) || self.now - self.last_notified.get(&p.channel_id).copied().unwrap_or(-100.0) < 3.0 {
            return;
        }
        self.last_notified.insert(p.channel_id.clone(), self.now);
        let who = match self.names.get(&p.user_id) {
            Some(n) => n.clone(),
            None => {
                self.lookup(&p.user_id); // the next message from them will carry a name
                "Someone".to_string()
            }
        };
        let title = match channel {
            Some(c) if !is_dm => format!("{who} in # {}", self.label(c)),
            _ => who,
        };
        let (out, channel, user) = (self.events.clone(), p.channel_id.clone(), self.my_id().to_string());
        notify::show(title, priority::alert_text(p).map_or_else(|| notify::preview(&p.message, 120), String::from), self.settings.sound, move || out.send(Evt::OpenChannel { user, channel }));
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
        let in_thread = self.thread.as_mut().is_some_and(|t| apply_edit(&mut t.posts, &p, locked));
        if in_channel || in_thread {
            self.row_heights.remove(&p.id);
        }
        self.pins.live_edit(&p);
    }

    /// A post is gone (deleted, burned, or its time ran out): out of every list and cache. A burn-on-read message I had opened is announced.
    fn drop_post(&mut self, id: String, event_root: String) {
        let gone = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).find(|p| p.id == id).cloned();
        let was_open = self.burns.remove(&id).is_some();
        if let Some(p) = gone.filter(priority::is_burn) {
            if self.burned.len() > 5000 {
                self.burned.clear();
            }
            self.burned.insert(id.clone());
            if was_open {
                self.announce_flip = !self.announce_flip;
                self.announce = (p.channel_id.clone(), format!("Message burned{}", if self.announce_flip { "\u{200b}" } else { "" }));
            }
            self.scrub_burn(&p);
        }
        // Our own delete and its live echo both arrive: the second one must change nothing (not lower the reply count again).
        let first_time = self.deleted.insert(id.clone());
        if self.deleted.len() > 5000 {
            self.deleted.clear(); // events cover every channel; the set only needs to outlive a refetch in flight
            self.deleted.insert(id.clone());
        }
        self.edit_backup.remove(&id);
        // a deleted reply lowers its root's reply count (the event carries the root even when the reply is not loaded)
        let known_root = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).find(|p| p.id == id).map(|p| p.root_id.clone());
        let root = if event_root.is_empty() { known_root.unwrap_or_default() } else { event_root };
        if first_time && !root.is_empty() {
            self.counted_replies.remove(&id);
            if let Some(r) = self.posts.iter_mut().find(|p| p.id == root) {
                r.reply_count = r.reply_count.saturating_sub(1);
            }
        }
        apply_delete(&mut self.posts, &id);
        if self.thread.as_ref().is_some_and(|t| t.root == id) {
            self.close_thread();
        } else if let Some(t) = self.thread.as_mut() {
            apply_delete(&mut t.posts, &id);
        }
        self.row_heights.remove(&id);
        self.pins.live_delete(&id);
        self.prepared.borrow_mut().remove(&id);
        if self.editing.borrow().as_ref().is_some_and(|(e, ..)| *e == id) {
            *self.editing.borrow_mut() = None;
            self.status = "The message you were editing was deleted.".into();
        }
        if self.confirm_delete.as_deref() == Some(id.as_str()) {
            self.confirm_delete = None;
        }
        if self.unburned.as_ref().is_some_and(|(_, u)| *u == id) {
            self.unburned = None;
        }
    }

    /// Messages whose time ran out are dropped, and a repaint is asked for the next one.
    fn sweep_burns(&mut self, ctx: &egui::Context) {
        let gone: Vec<String> = self.burns.iter().filter(|(_, d)| d.left_ms() <= 0).map(|(k, _)| k.clone()).collect();
        for id in gone {
            self.drop_post(id, String::new());
        }
        if let Some(next) = self.burns.values().map(priority::Deadline::left_ms).min() {
            ctx.request_repaint_after(std::time::Duration::from_millis(next.unsigned_abs().min(1000)));
        }
    }

    /// Start the clock of a message I opened. False (and nothing shown) when too many are open: expired ones are cleared first.
    fn start_burn(&mut self, id: &str, left_ms: i64) -> bool {
        if self.burns.len() >= 500 {
            self.burns.retain(|_, d| d.left_ms() > 0);
        }
        if self.burns.len() >= 500 {
            self.status = "Too many burn-on-read messages are open: wait for some to burn.".into();
            return false;
        }
        self.burns.insert(id.to_string(), priority::Deadline::after_ms(left_ms));
        true
    }

    /// One request per post and kind at a time (a lost answer frees the button after 30 s).
    fn begin_act(&mut self, post: &str, what: &'static str) -> bool {
        let now = std::time::Instant::now();
        let key = (post.to_string(), what);
        if self.act_busy.get(&key).is_some_and(|t| now.duration_since(*t) < std::time::Duration::from_secs(30)) {
            return false;
        }
        self.act_busy.insert(key, now);
        true
    }

    /// Everything the screen keeps about a burn-on-read post that is gone: the Markdown and link caches, its pictures and previews, and
    /// the picture viewer and video player when they show one of its files.
    fn scrub_burn(&mut self, p: &Post) {
        *self.md.borrow_mut() = Default::default();
        self.prepared.borrow_mut().clear();
        self.guard.borrow_mut().clear();
        for f in &p.metadata.files {
            self.files.remove(&f.id);
            self.file_last_drawn.remove(&f.id);
            self.video_len.remove(&f.id);
            self.seen_files.borrow_mut().retain(|x| *x != f.id);
            self.want_files.borrow_mut().retain(|(x, _)| *x != f.id);
            if self.viewer.as_ref().is_some_and(|v| v.id == f.id) {
                self.viewer = None;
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
            priority::seal_if_burn(p, &me, &self.burns);
        };
        let list = |v: &mut Vec<Post>| {
            v.retain(|p| !self.burned.contains(&p.id));
            v.iter_mut().for_each(seal);
        };
        match e {
            Evt::Posts(_, v) | Evt::Older(_, _, v) => list(v),
            Evt::ThreadPosts(_, _, f) => list(&mut f.posts),
            Evt::Posted(p, _) | Evt::PostedLive(p, _) | Evt::PostEdited(p) => seal(p),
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

    /// A new post arrived live (or as the echo of our own send). `channel_type` is only known for live posts.
    fn on_posted(&mut self, p: Post, channel_type: Option<String>) {
        if let Some(list) = self.typing.get_mut(&p.channel_id) {
            list.retain(|(u, _)| *u != p.user_id); // a message ends "is typing"
            if list.is_empty() {
                self.typing.remove(&p.channel_id);
            }
        }
        let Some(channel) = self.channels.iter().find(|c| c.id == p.channel_id).cloned() else {
            // Another team's channel, or a new DM/channel we have not loaded: reload the list soon (see ui()).
            // The server tells us a post's channel type even for channels we do not know, so a first DM still notifies.
            if matches!(channel_type.as_deref(), Some("D" | "G")) && !p.is_system() {
                let v = self.verdict(&p, true);
                self.maybe_notify(&p, None, true, v);
            }
            self.team_unread_soon |= !matches!(channel_type.as_deref(), Some("D" | "G")) && p.user_id != self.my_id(); // maybe another team's post
            self.refresh_channels |= self.unknown_channels.insert(p.channel_id);
            return;
        };
        if p.is_system() {
            return; // joins/leaves are not messages
        }
        if let Some(c) = self.channels.iter_mut().find(|c| c.id == p.channel_id) {
            c.last_post_at = c.last_post_at.max(p.create_at); // "recent" sorting follows live posts
        }
        let mine = p.user_id == self.my_id();
        let is_dm = channel.kind == "D" || channel.kind == "G";
        if is_dm {
            self.reopen_conversation(&p.channel_id); // a message shows a closed conversation again, as on the web (the write happens once)
        }
        let v = self.verdict(&p, is_dm); // the channel's settings, then mine (spec 043)
        self.maybe_notify(&p, Some(&channel), is_dm, v);
        if !p.root_id.is_empty() {
            // A reply: show it in its open thread, and bump the chip on its root once.
            if let Some(th) = self.thread.as_mut().filter(|t| t.root == p.root_id)
                && !th.posts.iter().any(|x| x.id == p.id)
            {
                let at = th.posts.partition_point(|x| x.create_at <= p.create_at);
                th.posts.insert(at, p.clone());
                self.thread_jump |= mine; // sending jumps to the bottom, even from further up
            }
            apply_reply(&mut self.posts, &mut self.counted_replies, &p);
        }
        if self.current.as_deref() == Some(&p.channel_id) {
            if !mine {
                if self.unread_state.hold {
                    let e = self.unread.entry(p.channel_id.clone()).or_default(); // marked unread by me: it stays unread, and grows
                    e.0 = e.0.saturating_add(1);
                } else {
                    self.cmd(Cmd::Read(p.channel_id.clone()));
                }
            }
            let hidden_in_thread = !p.root_id.is_empty() && self.posts.iter().any(|x| x.id == p.root_id);
            if !hidden_in_thread && !self.posts.iter().any(|x| x.id == p.id) {
                if !mine {
                    let who = self.names.get(&p.user_id).map_or_else(|| "Someone".to_string(), |n| clean_to(n, 40));
                    self.announce_flip = !self.announce_flip;
                    // the zero-width mark makes two identical messages in a row different text, so both are read
                    self.announce = (p.channel_id.clone(), format!("{who}: {}{}", priority::alert_text(&p).map_or_else(|| clean_to(&p.message, 200), String::from), if self.announce_flip { "\u{200b}" } else { "" }));
                }
                let at = self.posts.partition_point(|x| x.create_at <= p.create_at);
                self.posts.insert(at, p);
                self.unread_state.jump |= mine; // sending jumps to the bottom, even from further up (others' posts only stick when already there)
                if self.posts.len() > self.post_cap {
                    self.posts.remove(0);
                }
            }
        } else if !mine && v.unread {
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
            // Where it belongs now: the composer it was started for, whichever is open at this moment. An answer of an older sign-in is dropped.
            let open_thread = matches!(&d.dest, Dest::Thread(r, _) if self.thread.as_ref().is_some_and(|t| t.root == *r));
            let mut room = attach::MAX_PENDING_ALL.saturating_sub(self.all_atts().map(|a| a.size).sum());
            let (list, channel) = match &d.dest {
                _ if d.epoch != self.attach_gen => (None, String::new()),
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

    fn drain(&mut self) {
        self.drain_attach();
        self.pump_uploads();
        while let Ok(mut e) = self.rx.try_recv() {
            self.seal_event(&mut e);
            // Late events from a session that was just signed out must not repopulate the UI.
            // Late events of a session that was signed out, and of a sign-in the user gave up on or replaced, are dropped.
            if !self.gate.admit(self.logged_in, ev_kind(&e)) {
                continue;
            }
            match e {
                Evt::Session { server, token } => {
                    let mut problems = vec![];
                    let old = Config::load().server;
                    if !old.is_empty() && old != server {
                        problems.extend(store::token_clear(&old).err()); // do not leave the previous server's token behind
                    }
                    problems.extend(self.config(&server).save().err());
                    let r = if self.stay { store::token_set(&server, &token, self.token_login) } else { store::token_clear(&server) };
                    problems.extend(r.err());
                    if !problems.is_empty() {
                        self.status = problems.join("; ");
                    }
                    self.server = server;
                    self.claim_recent_searches();
                    self.restore_drafts(); // before the first channel opens: it takes its draft from here
                }
                Evt::Attempt(_) => {} // recorded by `gate.admit`
                Evt::Stored(r) => {
                    if self.boot.phase() != boot::Phase::Restoring {
                        continue; // the user already chose the form
                    }
                    match r {
                        Ok(Some((token, pat))) => {
                            self.busy = true;
                            self.status = "signing in…".into();
                            self.use_token = pat;
                            self.token_login = pat;
                            let attempt = self.next_gen();
                            self.boot.resume_sent();
                            self.cmd(Cmd::Resume { url: self.url.clone(), token, pat, attempt });
                        }
                        Ok(None) => self.boot.stored(false),
                        Err(e) => {
                            self.status = e;
                            self.boot.failed();
                        }
                    }
                }
                Evt::ResumeFailed { url, error, expired, pat, unreachable } => {
                    self.busy = false;
                    self.boot.failed();
                    if expired && pat {
                        // A personal access token does not expire: 401 means revoked, tokens switched off, or a proxy hiccup.
                        // Keep it (Mattermost shows a token only once); entering a new one replaces it.
                        self.status = "Your personal access token was rejected: it may have been revoked, or your administrator turned tokens off. Enter a new one to sign in.".into();
                    } else if expired {
                        self.status = store::token_clear(&url).err().unwrap_or_else(|| "Your session expired. Please log in again.".into());
                    } else {
                        // the saved sign-in is kept
                        let what = if unreachable { "reach" } else { "sign in to" };
                        self.status = format!("Could not {what} {}: {error}", boot_host(&url));
                    }
                }
                Evt::SendFailed { channel, root, msg, files, error, send_id } => {
                    if let Some((_, o, _)) = self.in_flight_opts.remove(&send_id) {
                        if self.current.as_deref() == Some(&channel) && !self.send_opts.is_set() {
                            self.send_opts = o;
                        } else {
                            if self.parked_opts.len() > 64 {
                                self.parked_opts.clear();
                            }
                            self.parked_opts.insert(channel.clone(), o); // comes back when that channel's box is shown
                        }
                    }
                    // Files that were going with it come back too (a root-less send is a channel message; for another channel they wait with its draft).
                    let mut skipped = 0;
                    if !files.is_empty() {
                        let list = if !root.is_empty() {
                            match self.thread.as_mut() {
                                Some(th) if th.root == root => &mut th.attachments,
                                _ => self.thread_attach.entry(root.clone()).or_default(), // the thread was closed: they wait for it
                            }
                        } else if self.current.as_deref() == Some(&channel) {
                            &mut self.attachments
                        } else {
                            self.attach_stash.entry(channel.clone()).or_default()
                        };
                        // they are on the server already (their ids are kept): sending again posts them without a new upload
                        for f in files {
                            if list.len() >= MAX_ATTACH || list.iter().any(|x| x.uid == f.uid || x.path == f.path) {
                                skipped += 1;
                                attach::forget(&f.path);
                            } else {
                                list.push(f);
                            }
                        }
                    }
                    // Put the text back where it was written; if something new was typed there already, keep both.
                    let draft = match self.thread.as_mut() {
                        Some(th) if !root.is_empty() && th.root == root => Some(&mut th.draft),
                        _ if !root.is_empty() => None, // the thread was closed meanwhile
                        _ if self.current.as_deref() == Some(&channel) => Some(&mut self.draft),
                        _ => Some(self.drafts.entry(channel).or_default()),
                    };
                    match draft {
                        Some(d) => {
                            *d = if d.is_empty() { msg } else { format!("{msg}\n{d}") };
                            self.status = format!("Message not sent: {error}");
                            if skipped > 0 {
                                self.status.push_str(&format!(" ({skipped} file(s) could not be put back.)"));
                            }
                        }
                        None => self.status = format!("Reply not sent: {error}. Your text was: {msg}"),
                    }
                }
                Evt::Resync => {
                    self.threads_stale();
                    self.cmd(Cmd::TeamsRefresh);
                    self.team_unread_asked = -1000.0;
                    self.cats_request();
                    self.presence_asked = -1000.0; // events may have been missed: ask again now
                    if let Some(t) = self.team_id().map(String::from) {
                        self.cmd(Cmd::Channels(t));
                    }
                    if let Some(ch) = self.current.clone() {
                        self.auto_read(&ch);
                        self.cmd(Cmd::Posts(ch));
                    }
                    if let Some(th) = &self.thread {
                        self.cmd(Cmd::Thread(th.root.clone(), th.cap));
                    }
                }
                Evt::Retry(n) => self.ws_fails = n,
                Evt::OpenChannel { user, channel } => {
                    // A click on a notification of an earlier sign-in (another account) must do nothing.
                    if click_applies(&user, self.my_id()) && self.channels.iter().any(|c| c.id == channel) {
                        if self.current.as_deref() != Some(&channel) {
                            // a window with edits in it (details, delete, picker, files, notification settings, settings) is not thrown away by a click elsewhere
                            if self.chan_modal() || self.files_modal() || self.notif_modal() || self.settings_modal() || self.admin_modal() || self.confirm_delete.is_some() || self.picker.is_some() {
                                self.status = "A notification was clicked: close this window first to open that channel.".into();
                            } else {
                                self.open_channel(channel);
                            }
                        }
                        self.ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                        self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    }
                }
                Evt::SessionEnded => {
                    let pat = self.token_login;
                    let kept = pat && self.stay && store::storage() != store::Storage::Off; // is there a saved token that we are keeping?
                    self.sign_out_keeping(pat);
                    let note = if kept {
                        "The server rejected your personal access token. It is still saved; enter a new one to replace it."
                    } else if pat {
                        "The server rejected your personal access token. Enter a new one to sign in."
                    } else {
                        "The server ended your session. Please log in again."
                    };
                    self.status = if self.status.is_empty() { note.into() } else { format!("{note} ({})", self.status) };
                }
                Evt::EmojiAnim(id, a) if self.logged_in => {
                    let delays: Vec<u32> = a.frames.iter().map(|f| f.1).collect();
                    let frames = a.frames.into_iter().enumerate().map(|(n, (p, _))| self.ctx.load_texture(format!("emoji-{id}-{n}"), egui::ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.data), egui::TextureOptions::LINEAR)).collect();
                    self.custom.on_animation(id, frames, delays);
                }
                Evt::EmojiAnim(..) => {}
                Evt::Animation(id, anim) => match anim {
                    Ok(mut a) if a.frames.len() == 1 => {
                        // a one-frame GIF is just a picture: no repaint timer
                        let (p, _) = a.frames.remove(0);
                        let t = self.ctx.load_texture(format!("file-{id}"), egui::ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.data), egui::TextureOptions::LINEAR);
                        self.files.insert(id, PicState::Ready(t));
                    }
                    Ok(a) if !a.frames.is_empty() => {
                        // animated pictures are heavy (up to 32 MB of textures each): keep at most a few
                        let viewing = self.viewer.as_ref().map(|f| f.id.clone());
                        let mut animated: Vec<(u64, String)> = self.files.iter().filter(|(_, s)| matches!(s, PicState::Animated(_))).map(|(k, _)| (self.file_last_drawn.get(k).copied().unwrap_or(0), k.clone())).collect();
                        animated.sort();
                        while animated.len() >= MAX_ANIMATED {
                            let (_, k) = animated.remove(0);
                            if viewing.as_deref() != Some(k.as_str()) {
                                self.files.remove(&k);
                                self.file_last_drawn.remove(&k);
                            }
                        }
                        let delays = a.frames.iter().map(|f| f.1).collect();
                        let frames = a
                            .frames
                            .into_iter()
                            .enumerate()
                            .map(|(n, (p, _))| self.ctx.load_texture(format!("file-{id}-{n}"), egui::ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.data), egui::TextureOptions::LINEAR))
                            .collect();
                        self.files.insert(id, PicState::Animated(Anim { frames, delays, born: self.now }));
                    }
                    other => {
                        // too big, odd or refused: show the server's still preview as before, and say why
                        let why = other.err().unwrap_or_else(|| "no frames".into());
                        self.status = format!("An animated picture could not be shown ({}), showing the still one instead.", clean_to(&why, 120));
                        self.files.insert(id.clone(), PicState::Loading);
                        self.cmd(Cmd::Media(Key::Picture(id)));
                    }
                },
                Evt::Picture(key, picture) => {
                    let texture = |name: String, p: media::Rgba, ctx: &egui::Context| ctx.load_texture(name, egui::ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.data), egui::TextureOptions::LINEAR);
                    match key {
                        Key::Avatar(id) => {
                            let state = picture.map_or(PicState::Missing, |p| PicState::Ready(texture(format!("avatar-{id}"), p, &self.ctx)));
                            self.avatars.insert(id, state);
                        }
                        Key::TeamIcon(id, stamp) => {
                            // an answer for an icon that has changed again since is dropped
                            if self.teams.iter().any(|t| t.id == id && t.last_team_icon_update == stamp) {
                                let state = picture.map_or(PicState::Missing, |p| PicState::Ready(texture(format!("team-{id}-{stamp}"), p, &self.ctx)));
                                self.team_icons.insert(id, (stamp, state));
                            }
                        }
                        Key::Emoji(id) if self.logged_in => {
                            let t = picture.map(|p| texture(format!("emoji-{id}"), p, &self.ctx));
                            self.custom.on_picture(id, t);
                        }
                        Key::Emoji(_) => {}
                        Key::Picture(id) | Key::Video(id) | Key::Gif(id) => {
                            let state = picture.map_or(PicState::Missing, |p| PicState::Ready(texture(format!("file-{id}"), p, &self.ctx)));
                            self.files.insert(id, state);
                        }
                    }
                }
                Evt::VideoBytes(id, bytes) => {
                    if let Some(p) = self.player.as_mut().filter(|p| p.file_id() == id) {
                        p.on_bytes(&self.ctx, bytes);
                    }
                }
                Evt::CustomEmoji(r) if self.logged_in => self.custom.set_list(r),
                Evt::CustomEmoji(_) => {}
                Evt::VideoLength(id, ms) => {
                    self.video_len.insert(id, ms);
                }
                Evt::PostEdited(p) => self.on_edited(p),
                Evt::PostDeleted(id, event_root) => self.drop_post(id, event_root),
                Evt::ReactionChanged(add, r) => self.apply_reaction_everywhere(&r, add),
                Evt::Recent(l) if self.logged_in => {
                    self.recent_loaded = true;
                    // what I used in this session before the answer came is kept on top
                    let mut merged = l;
                    for (n, _) in self.recent.iter().rev() {
                        recent::bump(&mut merged, n);
                    }
                    self.recent_dirty |= !self.recent.is_empty(); // what I used before the answer came is saved too
                    self.recent = merged;
                    self.recent_top = recent::top(&self.recent, 3);
                }
                Evt::Recent(_) => {}
                Evt::StatusFailed(e) => {
                    self.status = format!("Could not change your status: {e}");
                    self.my_status_set = None;
                    self.presence_asked = -1000.0; // ask now so the dot shows the real one
                }
                Evt::UserProps(id, c) => self.on_user_props(id, c),
                Evt::CustomDone { result, set } => self.on_custom_result(result, set),
                Evt::Statuses(list) => {
                    let mine_recent = self.my_status_set.is_some_and(|t| t.elapsed().as_secs() < 5);
                    let me = self.my_id().to_string();
                    let list: Vec<_> = list.into_iter().filter(|(u, _, _)| !(mine_recent && *u == me)).collect(); // an older answer must not undo my click
                    let polled = list.len() > 1; // a poll answer (more than one person) is always kept; single live changes are bounded
                    for (user, status, end) in list {
                        if user == me {
                            self.cstat.dnd_until = custom_status::dnd_end_after(&status, end); // the server's word: never a stale end
                        }
                        if polled || self.presence.len() < 2000 || self.presence.contains_key(&user) {
                            self.presence.insert(user, Presence::parse(&status));
                        }
                    }
                }
                Evt::Typing(channel, user, arrived) => {
                    // stamped with when it arrived (not when the window got around to drawing it), and forgotten when stale
                    let age = arrived.elapsed().as_secs_f64();
                    if user != self.my_id() && age < TYPING_SHOWN {
                        let now = self.now;
                        self.typing.retain(|_, l| {
                            l.retain(|(_, t)| now - t < TYPING_SHOWN);
                            !l.is_empty()
                        });
                        if self.typing.contains_key(&channel) || self.typing.len() < 200 {
                            if !self.names.contains_key(&user) {
                                self.lookup(&user);
                            }
                            let list = self.typing.entry(channel).or_default();
                            list.retain(|(u, _)| *u != user);
                            list.push((user, now - age));
                            if list.len() > 20 {
                                list.remove(0); // the oldest goes, never the newest
                            }
                        }
                    }
                }
                Evt::Caps(c) => self.caps = c,
                Evt::ActDone(id, what) => {
                    self.act_busy.remove(&(id, what));
                }
                Evt::Revealed(p, server_now) => {
                    self.note_burn_files(&p);
                    // the time left is the server's `expire_at` against the server's own clock, kept as a deadline (and never more than
                    // the configured duration); only for a post that is still here and not burned already
                    let here = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).any(|x| x.id == p.id);
                    let left = priority::remaining_ms(p.metadata.expire_at, server_now, i64::from(self.caps.burn_secs) * 1000);
                    if here && !self.burned.contains(&p.id) && self.start_burn(&p.id, left) {
                        self.on_edited(*p);
                    }
                }
                Evt::Notice(text) => self.status = text,
                Evt::AckChanged(add, a) => {
                    let in_channel = posts::apply_ack(&mut self.posts, &a, add);
                    let in_thread = self.thread.as_mut().is_some_and(|t| posts::apply_ack(&mut t.posts, &a, add));
                    if in_channel || in_thread {
                        self.row_heights.remove(&a.post_id);
                    }
                }
                Evt::ReactionDone(r) => {
                    self.reactions_in_flight.finish(&r);
                }
                Evt::ReactionFailed { reaction, add, error } => {
                    self.status = format!("Could not change your reaction: {error}");
                    if self.reactions_in_flight.finish(&reaction) {
                        self.apply_reaction_everywhere(&reaction, !add); // undo what was shown optimistically
                        // and ask the server what the truth is, in case quick clicks left the screen guessing
                        if let Some(ch) = self.current.clone() {
                            self.cmd(Cmd::Posts(ch));
                        }
                        if let Some(th) = &self.thread {
                            self.cmd(Cmd::Thread(th.root.clone(), th.cap));
                        }
                    }
                }
                Evt::EditFailed { id, message, error } => {
                    // put the old text back (the new one was shown optimistically)
                    if let Some(original) = self.edit_backup.remove(&id) {
                        set_message(&mut self.posts, &id, &original);
                        if let Some(t) = self.thread.as_mut() {
                            set_message(&mut t.posts, &id, &original);
                        }
                    }
                    let on_screen = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).any(|p| p.id == id);
                    let reopen = on_screen && self.editing.borrow().is_none();
                    if reopen {
                        *self.editing.borrow_mut() = Some((id, message.clone(), true)); // give the user's text back
                    }
                    self.status = edit_failure_message(&error, &message, reopen);
                }
                Evt::NamesFailed(ids) => {
                    for id in ids {
                        self.asked.remove(&id);
                    }
                    self.lookups_blocked_until = self.now + 10.0;
                    self.ctx.request_repaint_after(std::time::Duration::from_secs(11));
                }
                Evt::Me(m) => {
                    self.asked.insert(m.id.clone());
                    self.names.insert(m.id.clone(), m.username.clone());
                    self.notif.prefs = notify::Prefs::of(&m);
                    self.me = Some(m);
                    self.claim_recent_searches(); // (also done in `Session`: whichever of the two arrives second finds both known)
                }
                Evt::AdminAccess { epoch, result } => self.on_admin_access(epoch, result),
                Evt::Teams(t) => {
                    self.ws_fails = 0; // a new session starts connected; a stale count from before must not stick
                    self.busy = false;
                    self.logged_in = true;
                    self.status.clear();
                    self.teams = t;
                    self.boot.teams(!self.teams.is_empty());
                    self.load_flags();
                    self.load_favs();
                    self.load_prefs();
                    self.load_admin_access();
                    self.cmd(Cmd::Recent);
                    if self.custom.needs_load() {
                        self.custom.started();
                        self.cmd(Cmd::CustomEmoji);
                    }
                    if !self.teams.is_empty() {
                        let first = pick_team(&self.last_team, &self.teams);
                        self.select_team(first);
                    }
                }
                Evt::Channels(team, c) if self.team_id() == Some(team.as_str()) => {
                    let me = self.my_id().to_string();
                    for ch in c.iter().filter(|c| c.kind == "D") {
                        if let Some(o) = dm_other(&ch.name, &me) {
                            self.lookup(o);
                        }
                    }
                    let gone: Vec<String> = self.channels.iter().filter(|o| !c.iter().any(|n| n.id == o.id)).map(|o| o.id.clone()).collect();
                    for g in &gone {
                        self.close_notif_dialog_for(Some(g));
                    }
                    self.channels = c;
                    self.boot.channels();
                    self.chan_rev = self.chan_rev.wrapping_add(1);
                    self.cats_watch_channels();
                    if !self.cats.active() {
                        self.cats_request(); // a retry after a failed first ask (an old server answers each time; that is one cheap request per refresh)
                    }
                    self.after_channels();
                    // the first list after sign-in: back to where I was (or the default channel)
                    if std::mem::take(&mut self.restore) && self.current.is_none() {
                        let last = self.team_id().and_then(|t| self.last_channels.get(t)).cloned();
                        if let Some(id) = pick_channel(last.as_deref(), &self.channels) {
                            self.open_channel(id);
                        }
                    }
                }
                Evt::CommandList(team, list) => self.on_command_list(team, list),
                Evt::CommandDone(team, channel, trigger, out) => self.on_command_done(team, channel, trigger, out),
                Evt::Dialog if self.logged_in => self.status = "The server asked for a dialog, which this app does not support yet.".into(),
                Evt::Posts(ch, p) if self.current.as_deref() == Some(&ch) => {
                    // The server's reply_count already includes the replies it sent us; don't count them again when they echo live.
                    self.counted_replies.extend(p.iter().filter(|x| !x.root_id.is_empty()).map(|x| x.id.clone()));
                    if !self.history_known {
                        self.history_known = true;
                        self.more_history = p.len() >= PAGE;
                    }
                    // After a long disconnect the newest page can start after everything we hold: the middle is missing and
                    // "Load earlier" (which pages back from the oldest loaded post) could never fill it. Start over from the new page.
                    if let Some(keep) = gap_survivors(&self.posts, &p) {
                        self.posts = keep;
                        self.more_history = p.len() >= PAGE;
                        self.loading_older = None;
                        self.post_cap = MAX_POSTS;
                        self.row_heights.clear();
                    }
                    // posts deleted meanwhile must not come back from a fetch that started before the delete
                    let mut p = p;
                    p.retain(|x| !self.deleted.contains(&x.id));
                    // keep live posts that arrived while the list was loading, drop ones deleted while we were disconnected
                    let held = reconcile(std::mem::take(&mut self.posts), &p);
                    self.posts = merge_posts(p, held, self.post_cap);
                    self.unread_posts_in();
                }
                // Only the answer to the request we are waiting for: a late page from before a channel switch would leave a hole.
                Evt::Older(ch, before, p) if self.loading_older.as_deref() == Some(before.as_str()) && self.current.as_deref() == Some(&ch) => {
                    self.loading_older = None;
                    self.more_history = p.len() >= PAGE;
                    self.counted_replies.extend(p.iter().filter(|x| !x.root_id.is_empty()).map(|x| x.id.clone()));
                    if let Some(first) = channel_posts(&self.posts).first() {
                        self.row_heights.remove(&first.id); // it may have gained or lost a day divider or its grouping
                    }
                    self.post_cap = usize::MAX; // never trim away what the user asked for (bounded by how far they scroll back)
                    let mut p = p;
                    p.retain(|x| !self.deleted.contains(&x.id));
                    self.posts = merge_posts(p, std::mem::take(&mut self.posts), self.post_cap);
                }
                Evt::OlderFailed(ch, before, error) if self.loading_older.as_deref() == Some(before.as_str()) && self.current.as_deref() == Some(&ch) => {
                    self.loading_older = None;
                    self.status = format!("Could not load earlier messages: {error}");
                }
                Evt::ThreadPosts(root, cap, fetch) => {
                    // an answer for a smaller cap than the panel now asks for (a slow earlier request) must not replace a newer one
                    if let Some(th) = self.thread.as_mut().filter(|t| t.root == root && t.cap == cap) {
                        th.error.clear();
                        (th.cut, th.newest_missing) = (fetch.cut, fetch.newest_missing);
                        let mut p = fetch.posts;
                        p.retain(|x| !self.deleted.contains(&x.id));
                        let held = reconcile(std::mem::take(&mut th.posts), &p);
                        th.posts = merge_posts(p, held, usize::MAX);
                    }
                }
                Evt::ThreadFailed(root, error) => {
                    if let Some(th) = self.thread.as_mut().filter(|t| t.root == root) {
                        th.error = format!("Could not load this thread: {error}");
                    }
                }
                Evt::Members(team, ms) if self.team_id() == Some(team.as_str()) => {
                    self.unread.clear(); // rebuilt from the server, so reads on other devices are picked up
                    self.fav.apply_members(&ms);
                    self.notif_apply_members(&ms);
                    self.load_favs(); // a retry after a failed first ask
                    let held = self.unread_state.hold.then(|| self.current.clone()).flatten();
                    for m in ms.into_iter().filter(|m| self.current.as_deref() != Some(&m.channel_id) || held.as_deref() == Some(&m.channel_id)) {
                        let chan = self.channels.iter().find(|c| c.id == m.channel_id);
                        let total = chan.map_or(0, |c| c.total_msg_count);
                        let is_dm = chan.is_some_and(|c| c.kind == "D" || c.kind == "G"); // the server counts every direct message as a mention
                        let unread = total.saturating_sub(m.msg_count).max(0);
                        if unread > 0 && favorites::counts_unread(self.fav.muted.contains(&m.channel_id), m.mention_count > 0 && !is_dm) {
                            self.unread.insert(m.channel_id, (unread, m.mention_count));
                        }
                    }
                }
                Evt::Viewed(channel, prev) => self.on_viewed(&channel, prev),
                Evt::UnreadAt(channel, at) => self.on_unread_at(&channel, at, false),
                Evt::UnreadResult { id, channel, result } => self.on_unread_result(id, channel, result),
                Evt::Uploaded { uid, attempt, result } => {
                    // a chip that was removed (or of an earlier sign-in) is not found, and an earlier try is not the current one: dropped
                    if let Some(a) = self.find_att(uid).filter(|a| a.attempt == attempt) {
                        a.up = match result {
                            Ok(id) => {
                                attach::forget(&a.path); // a pasted picture is on the server now: the temporary file goes
                                attach::Up::Done(id)
                            }
                            Err(e) => attach::Up::Failed(e),
                        };
                    }
                    // the hints of a send that had to wait are out of date once nothing waits
                    if (self.status == attach::STILL || self.status == attach::FAILED_FILE) && !self.any_uploading() {
                        self.status.clear();
                    }
                }
                Evt::Thumb { uid, image } => {
                    let img = egui::ColorImage::from_rgba_unmultiplied([image.width, image.height], &image.data);
                    let ctx = self.ctx.clone();
                    if let Some(a) = self.find_att(uid) {
                        a.thumb = Some(ctx.load_texture(format!("att-{uid}"), img, egui::TextureOptions::LINEAR));
                    }
                }
                Evt::Posted(p, send_id) => {
                    if let Some((_, o, _)) = self.in_flight_opts.remove(&send_id)
                        && let Some(warn) = priority::unapplied(&o, &p)
                    {
                        self.status = warn;
                        self.unburned = (o.burn && !p.id.is_empty()).then(|| (p.channel_id.clone(), p.id.clone())); // a plain post that was meant to burn: offer to take it back
                    }
                    self.on_posted(p, None);
                }
                Evt::PostedLive(p, kind) => self.on_posted(p, Some(kind)),
                Evt::People(q, users) => {
                    self.on_details_people(&q, users.clone());
                    if let Some(sw) = self.switcher.as_mut().filter(|sw| sw.asked == q) {
                        sw.people = users;
                    }
                }
                Evt::Completed { seq, first, second } => {
                    if self.comp_sent.as_ref().is_some_and(|s| s.0 == seq)
                        && let Some((_, key)) = self.comp_sent.take()
                    {
                        self.comp_remote = Some(Remote { key, first, second });
                    }
                }
                Evt::SuggestedPeople(prefix, users) => {
                    if let Some(s) = self.search.as_mut() {
                        s.people_busy = false;
                        if s.people_asked == prefix {
                            let p = prefix.to_lowercase();
                            s.people = users.into_iter().filter(|u| u.username.to_lowercase().starts_with(&p)).take(6).collect();
                        }
                    }
                }
                Evt::SearchResults { team, terms, all, page, result } => {
                    if self.search.as_ref().is_some_and(|s| s.asked == (team.clone(), terms.clone(), all) && s.page == page) {
                        let hour12 = self.settings.is_12h(&self.lang);
                        let marks = self.search.as_ref().map(|s| s.marks.clone()).unwrap_or_default();
                        let rows = result.map(|(posts, full)| {
                            let rows = posts
                                .into_iter()
                                .map(|p| {
                                    let text = if priority::is_burn(&p) { String::from("Burn-on-read message") } else { clean_to(&p.message.chars().take(400).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" "), 160) };
                                    SearchRow {
                                        channel: self.channels.iter().find(|c| c.id == p.channel_id).map(|c| clean_name(&self.label(c))),
                                        when: when(p.create_at).map(|d| settings::format_date_time(&d, hour12, true)).unwrap_or_default(),
                                        marks: searchq::highlight(&text, &marks),
                                        text,
                                        post_id: p.id,
                                        user_id: p.user_id,
                                    }
                                })
                                .collect::<Vec<_>>();
                            (rows, full)
                        });
                        if let Ok((rows, _)) = &rows {
                            for id in rows.iter().map(|r| r.user_id.clone()).collect::<Vec<_>>() {
                                self.lookup(&id);
                            }
                        }
                        if let Some(s) = self.search.as_mut() {
                            s.loading_more = false;
                            match rows {
                                Ok((rows, full)) => {
                                    let mut all_rows = match s.results.take() {
                                        Some(Ok(old)) if page > 0 => old,
                                        _ => Vec::new(),
                                    };
                                    let known: HashSet<String> = all_rows.iter().map(|r| r.post_id.clone()).collect();
                                    all_rows.extend(rows.into_iter().filter(|r| !known.contains(&r.post_id)));
                                    all_rows.truncate(searchq::MAX_RESULTS);
                                    s.more = full && all_rows.len() < searchq::MAX_RESULTS;
                                    s.results = Some(Ok(all_rows));
                                }
                                Err(e) if page > 0 => {
                                    s.page = page - 1; // the next click asks for this page again
                                    s.note = Some(clean_to(&e, 200));
                                }
                                Err(e) => s.results = Some(Err(clean_to(&e, 200))),
                            }
                        }
                    }
                }
                Evt::Resolved { post, result } => self.on_resolved(post, result),
                Evt::PinResult { id, pin, error } => self.on_pin_result(id, pin, error),
                Evt::FlagResult { id, on, error } => self.on_flag_result(id, on, error),
                Evt::PinnedList { channel, result } => self.on_pinned_list(channel, result),
                Evt::Saved { id, life, name, open, result } => self.on_saved(id, life, name, open, result),
                Evt::ChannelFiles { channel, page, seq, result } => self.on_channel_files(channel, page, seq, result),
                Evt::SavedList { team, page, result } => self.on_saved_list(team, page, result),
                Evt::Flags(r) => self.on_flags(r),
                Evt::Prefs(r) => self.on_prefs(r),
                Evt::PrefsPut { cat, items, error } => self.on_prefs_put(cat, items, error),
                Evt::NotifyPatched { epoch, result } => self.on_notify_patched(epoch, result),
                Evt::ThreadsList { team, seq, before, result } => self.on_threads_list(team, seq, before, result),
                Evt::ThreadInfo { team, id, following } => self.on_thread_info(team, id, following),
                Evt::ThreadDone { team, act, id, error } => self.on_thread_done(team, act, id, error),
                Evt::ThreadsStale => self.threads_stale(),
                Evt::ConvShow { name, show, seq, error } => self.on_conv_show(name, show, seq, error),
                Evt::PrefsLive(list, deleted) => self.on_prefs_live(list, deleted),
                Evt::FavoriteResult { id, on, error } => self.on_favorite_result(id, on, error),
                Evt::MuteResult { id, on, error } => self.on_mute_result(id, on, error),
                Evt::NotifyResult { id, prev, error } => self.on_notify_result(id, prev, error),
                Evt::NotifyLoaded { id, result } => self.on_notify_loaded(id, result),
                Evt::Favs(r) => self.on_favs(r),
                Evt::Cats { team, life, result } => self.on_cats(team, life, result),
                Evt::CatDone { team, life, error } => self.on_cat_done(team, life, error),
                Evt::CatsStale(team) => {
                    if team.is_empty() || self.team_id() == Some(team.as_str()) {
                        self.cats_request();
                    }
                }
                Evt::Browse { team, term, result } => self.on_browse(team, term, result),
                Evt::TeamUnread(m) => self.team_unread = m,
                Evt::TeamsNow(t, note) => self.on_teams_now(t, note),
                Evt::TeamsFailed(e) => self.on_teams_failed(e),
                Evt::TeamBrowse(r) => self.on_team_browse(r),
                Evt::TeamDone { act, team, result } => self.on_team_done(act, team, result),
                Evt::TeamAns { seq, team, req, result } => self.on_team_ans(seq, team, req, result),
                Evt::TeamEvent(e) => self.on_team_event(e),
                Evt::ChanDone { team, act, id, result } => self.on_chan_done(team, act, id, result),
                Evt::Profile { id, result } => self.on_profile(id, result),
                Evt::ProfileDmFailed { id, error } => self.on_profile_dm_failed(id, error),
                Evt::MyProfile(r) => self.on_my_profile(r),
                Evt::Details { id, seq, result } => self.on_details(id, seq, result),
                Evt::Patched { id, win, result } => self.on_patched(id, win, result),
                Evt::Converted { id, win, result } => self.on_converted(id, win, result),
                Evt::Archived { team, seq, result } => self.on_archived(team, seq, result),
                Evt::Restored { team, id, win, result } => self.on_restored(team, id, win, result),
                Evt::ChannelsStale => self.chan_owed = true,
                Evt::MemberDone { channel, win, user, add, error } => self.on_member_done(channel, win, user, add, error),
                Evt::Dm(c) => {
                    self.close_card();
                    if !self.channels.iter().any(|x| x.id == c.id) {
                        self.channels.push(c.clone());
                        self.chan_rev = self.chan_rev.wrapping_add(1);
                    }
                    self.open_channel(c.id);
                }
                Evt::DmPeople { seq, result } => self.on_dm_people(seq, result),
                Evt::DmDone { seq, result } => self.on_dm_done(seq, result),
                Evt::Names(ns) => self.names.extend(ns),
                Evt::Err(e) => {
                    self.busy = false;
                    self.loading_older = None; // the request may have failed before reaching the server
                    self.status = e; // (cleaned and cut with every other status text at the start of `logic`)
                }
                _ => {}
            }
        }
        self.sync_drafts();
        self.flush_remembered(false);
        self.flush_prefs(false);
        if self.recent_dirty && self.recent_loaded && self.now - self.recent_saved_at > 2.0 {
            self.recent_dirty = false;
            self.recent_saved_at = self.now;
            let me = self.my_id().to_string();
            self.cmd(Cmd::SaveRecent(me, recent::to_json(&self.recent)));
        }
        self.flush_lookups();
    }

    fn next_gen(&mut self) -> u64 {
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
                ui.add(egui::Spinner::new().size(18.0).color(pal().muted));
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
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() - 540.0).max(0.0) / 2.0);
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
                            "Sign in with a personal access token: create one in Mattermost under Profile > Security > Personal Access Tokens (your administrator must allow them). Use this if your account signs in with Google, GitLab or SAML."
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
                            store::Storage::Keychain => drop(ui.checkbox(&mut self.stay, "Stay signed in on this computer")),
                            store::Storage::File => drop(ui.checkbox(&mut self.stay, "Stay signed in (development mode: kept in a file)")),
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
                        ui.add_space(8.0);
                        let col = if self.status.ends_with('…') { pal().muted } else { pal().error };
                        ui.label(RichText::new(&self.status).color(col));
                        ui.add_space(8.0);
                        if ui.link("About matterless").clicked() {
                            self.about = true;
                        }
                    });
                });
            });
        });
        self.about_ui(ui);
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        notify::set_repaint(ui.ctx());
        self.main_ui(ui);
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
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // The one place every status text passes before it is drawn: whatever its source (a server's words included), it is a clean, short line.
        if self.status.len() > STATUS_MAX || text::dirty(&self.status) || self.status.contains(['\n', '\r', '\t']) {
            self.status = clean_to(&self.status, STATUS_MAX);
        }
        self.open_external_links(ctx);
        let dt = self.last_tick.elapsed().as_secs_f64();
        self.last_tick = std::time::Instant::now();
        let hidden = ctx.input(|i| i.viewport().occluded == Some(true) || i.viewport().minimized == Some(true));
        if hidden {
            self.now += dt; // egui's clock is that of the last drawn frame: keep the notification throttle moving
            self.window_focused = false; // nobody is looking: notify even for the open channel
            self.drain();
            self.update_badge();
            self.sweep_burns(ctx);
        }
    }

    fn on_exit(&mut self) {
        self.flush_prefs(true);
        self.clean_open_dir();
        self.sync_drafts();
        self.flush_remembered(true); // the last channel change may still be waiting for its write
        if self.recent_dirty && self.recent_loaded {
            self.recent_dirty = false;
            let me = self.my_id().to_string();
            self.cmd(Cmd::SaveRecent(me, recent::to_json(&self.recent))); // best effort: the worker may not finish before the process ends
        }
    }

    /// Demo screenshots: the pointer is put where `MATTERLESS_SCREENSHOT_HOVER` says, every frame (the real pointer is ignored). Not in release builds.
    #[cfg(any(test, feature = "demo"))]
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if let Some((x, y)) = self.demo.as_ref().and_then(|d| d.shot.as_ref()).and_then(|s| s.hover) {
            raw.events.retain(|e| !matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerGone));
            raw.events.push(egui::Event::PointerMoved(egui::pos2(x, y)));
        }
    }

    /// Only the window's size and position are remembered between runs, never the interface state.
    fn persist_egui_memory(&self) -> bool {
        false
    }
}

impl App {
    fn main_ui(&mut self, ui: &mut egui::Ui) {
        self.frame += 1;
        self.now = ui.input(|i| i.time);
        self.window_focused = ui.input(|i| i.focused);
        self.drain();
        self.chan_refetch_tick(ui.ctx());
        self.refresh_known();
        self.jump_tick();
        self.threads_tick();
        self.teams_tick();
        if self.refresh_channels && self.now - self.refreshed_at > 5.0 {
            self.refresh_channels = false;
            self.refreshed_at = self.now;
            if let Some(t) = self.team_id().map(String::from) {
                self.cmd(Cmd::Channels(t));
            }
        }
        if self.refresh_channels {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1)); // wake up to retry the throttled refresh
        }
        // Computed before the login early-return, so signing out resets the title instead of leaking the count.
        let mentions_waiting: i64 = if self.logged_in { self.unread.values().map(|u| u.1).sum() } else { 0 };
        let title = if mentions_waiting > 0 { format!("({mentions_waiting}) matterless") } else { "matterless".to_string() };
        if title != self.title {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        self.update_badge();
        self.sweep_burns(ui.ctx());
        if self.applied_theme != Some(self.settings.theme) {
            self.applied_theme = Some(self.settings.theme);
            ui.ctx().set_theme(self.settings.theme.preference()); // "system" is left to egui, which follows the OS while running
        }
        settings::set_light(ui.ctx().theme() == egui::Theme::Light);
        settings::set_still(self.settings.still_images);
        motion::set_reduced(self.settings.reduce_motion);
        motion::apply_style(ui.ctx());
        // The screen being shown fades in when it changes (splash -> main, login <-> main).
        let screen = if self.boot.splash() { 0 } else if !self.logged_in { 1 } else { 2 };
        ui.multiply_opacity(motion::enter(ui.ctx(), egui::Id::NULL.with("m_screen"), screen, motion::SLOW));
        settings::set_view(&self.settings);
        embeds::set_direct_auto(!self.settings.ask_before_direct_pictures);
        // The setting is the only zoom (egui's Cmd+/- zoom is off, see `setup`), so it is compared with what egui has, not with the last choice.
        if (ui.ctx().zoom_factor() - self.settings.text_size.zoom()).abs() > 1e-3 {
            ui.ctx().set_zoom_factor(self.settings.text_size.zoom());
        }
        if let Some(why) = self.boot.tick(self.now) {
            self.give_up_restore(match why {
                boot::GaveUp::Keychain => "Waiting for the keychain timed out. Log in below, or unlock the keychain and restart matterless.".to_string(),
                boot::GaveUp::Host => format!("Could not reach {}: no answer.", boot_host(&self.url)),
            });
        }
        if self.boot.splash() {
            return self.splash_screen(ui);
        }
        if !self.logged_in {
            return self.login_screen(ui);
        }
        let other_modal = self.pickers > 0 || self.link_ask.is_some() || self.picker.is_some() || self.viewer.is_some() || self.confirm_delete.is_some() || self.chan_modal() || self.player.is_some() || self.yt.is_some() || self.pins_modal() || self.files_modal() || self.threads_modal() || self.profile_modal() || self.notif_modal() || self.settings_modal() || self.admin_modal();
        if (self.settings_modal() || (!other_modal && self.switcher.is_none() && self.search.is_none())) && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma)) {
            self.settings_open = if self.settings_open.is_some() { None } else { Some(settings::Tab::default()) };
        }
        if (self.settings_modal() || (!other_modal && self.switcher.is_none() && self.search.is_none())) && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Slash)) {
            self.settings_open = Some(settings::Tab::Shortcuts);
        }
        if !other_modal && self.switcher.is_none() && self.search.is_none() && !self.teams.is_empty() && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::F)) {
            self.search = Some(PostSearch::default());
        }
        if !other_modal && self.switcher.is_none() && self.search.is_none() && !self.teams.is_empty() && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::L)) {
            self.open_chans();
        }
        // (Ctrl+Shift+K is the message box's link button off the Mac: there it works only while no text box has the focus)
        if !other_modal && self.switcher.is_none() && self.search.is_none() && (cfg!(target_os = "macos") || !ui.ctx().egui_wants_keyboard_input()) && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::K)) {
            self.open_dm();
        }
        if !other_modal && self.switcher.is_none() && self.search.is_none() && !self.teams.is_empty() && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::S)) {
            self.open_saved();
        }
        let other_modal = other_modal || self.search.is_some() || self.chan_modal() || self.notif_modal() || self.settings_modal() || self.admin_modal();
        if !other_modal && self.switcher.is_none() {
            let (up, down, shift) = ui.input_mut(|i| {
                let shift = i.modifiers.shift;
                let m = if shift { egui::Modifiers::ALT | egui::Modifiers::SHIFT } else { egui::Modifiers::ALT };
                (i.consume_key(m, egui::Key::ArrowUp), i.consume_key(m, egui::Key::ArrowDown), shift)
            });
            if up || down {
                self.step_channel(down, shift);
            }
        }
        if !other_modal && self.switcher.is_none() && self.search.is_none() && let Some(i) = self.team_shortcut(ui) {
            self.select_team(i);
        }
        if !other_modal && ui.input_mut(|i| !i.modifiers.alt && !i.modifiers.shift && i.consume_key(egui::Modifiers::COMMAND, egui::Key::K)) { // (Cmd+Alt+K / Ctrl+Shift+K is the link button)
            self.switcher = if self.switcher.is_some() { None } else { Some(Switcher::default()) };
        }
        if desktop::connection_lost(self.ws_fails) {
            egui::Panel::top("offline")
                .exact_size(32.0)
                .resizable(false)
                .frame(egui::Frame::new().fill(pal().warn_bg).stroke(Stroke::new(1.0, pal().warn_border)))
                .show(ui, |ui| {
                    ui.centered_and_justified(|ui| {
                        let r = ui.label(RichText::new("Connection lost, retrying…").size(13.0).color(pal().warn_text));
                        a11y::live(&r, ui.ctx(), egui::accesskit::Live::Assertive);
                    });
                });
        }
        if self.current.as_deref() == Some(self.announce.0.as_str()) {
            a11y::announce(ui, &self.announce.1); // (only for the channel that is open: a stale line is never read after a switch)
        }
        let mut pick_team = None;
        let mut team_menu_act: Option<(usize, teams::MenuAct)> = None;
        let mut ask_role: Option<usize> = None;
        let mut sign_out = false;
        let mut toggle_alerts = false;
        let mut open_chans = false;
        let mut open_dm = false;
        let mut open_pinned = false;
        let mut open_files = false;
        let mut open_details = false;
        let mut open_saved = false;
        let mut open_threads = false;
        let mut ask_leave: Option<bool> = None;
        let mut pick_channel = None;
        let mut toggle_fav: Option<String> = None;
        let mut toggle_muted: Option<String> = None;
        let mut open_notif: Option<String> = None;
        let mut cat_act: Option<categories::CatAct> = None;
        let (mut row_act, mut sec_act) = (None, None);
        let mut plus_act = None;

        egui::Panel::left("rail")
            .exact_size(64.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(pal().rail).inner_margin(Margin::symmetric(12, 14)))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
                    ui.add_space(6.0); // room for the first badge, which sticks out above its square
                    for (i, t) in self.teams.iter().enumerate() {
                        let (rect, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
                        let active = i == self.team;
                        let badge = if active { teams::Badge::None } else { teams::badge(self.team_unread.get(&t.id)) };
                        let icon = match self.team_icons.get(&t.id) {
                            Some((_, PicState::Ready(tex))) => Some(tex),
                            _ => None,
                        };
                        ui.painter().rect_filled(rect, CornerRadius::same(10), if active { pal().raised } else { pal().panel });
                        let hovered = resp.hovered();
                        match icon {
                            Some(tex) => egui::Image::new((tex.id(), rect.size())).corner_radius(10).paint_at(ui, rect),
                            None => {
                                ui.painter().text(rect.center(), Align2::CENTER_CENTER, initials(&t.display_name), FontId::proportional(14.0), pal().text);
                            }
                        }
                        let p = ui.painter();
                        // the active team has a 2 px accent ring (with a picture the bar at the left is easy to miss); hover darkens the border
                        let ring = if active { Stroke::new(2.0, pal().accent) } else if hovered { Stroke::new(1.5, pal().muted) } else { Stroke::new(1.0, pal().border) };
                        p.rect_stroke(rect, CornerRadius::same(10), ring, StrokeKind::Inside);
                        if active {
                            p.rect_filled(egui::Rect::from_min_size(rect.left_top() + vec2(-10.0, 10.0), vec2(4.0, 20.0)), CornerRadius::same(2), pal().accent);
                        }
                        match badge {
                            teams::Badge::None => {}
                            teams::Badge::Dot => {
                                p.circle_filled(rect.right_top() + vec2(-3.0, 3.0), 5.0, pal().text);
                                p.circle_stroke(rect.right_top() + vec2(-3.0, 3.0), 5.0, Stroke::new(1.0, pal().rail));
                            }
                            teams::Badge::Mentions(n) => {
                                let at = rect.right_top() + vec2(-4.0, 4.0);
                                p.circle_filled(at, 8.0, pal().badge_bg);
                                p.text(at, Align2::CENTER_CENTER, teams::badge_text(n), FontId::proportional(if n > 9 { 8.5 } else { 10.0 }), pal().on_badge);
                            }
                        }
                        let label = teams::tip(&t.display_name, badge);
                        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label.clone()));
                        let resp = resp.on_hover_text(label);
                        if resp.clicked() {
                            pick_team = Some(i);
                        }
                        if resp.secondary_clicked() {
                            ask_role = Some(i);
                        }
                        let admin = self.team_admin.get(&t.id) == Some(&true);
                        resp.context_menu(|ui| {
                            if let Some(a) = teams::team_menu(ui, admin, false) {
                                team_menu_act = Some((i, a));
                            }
                        });
                        ui.add_space(4.0);
                    }
                    let (rect, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
                    ui.painter().rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.0, pal().border), StrokeKind::Inside);
                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, "+", FontId::proportional(20.0), pal().muted);
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Create or join a team"));
                    let resp = resp.on_hover_text("Create or join a team");
                    egui::Popup::menu(&resp).id(egui::Id::NULL.with("rail_plus")).show(|ui| {
                        if let Some(a) = teams::plus_menu(ui) {
                            team_menu_act = Some((self.team, a));
                        }
                    });
                });
            });

        let blocked_hint = notify::show_blocked_hint(self.alerts, notify::delivery_failed());
        let blocked_extra = if blocked_hint { 42.0 } else { 0.0 }; // room for the up to three-line hint under the Alerts switch
        egui::Panel::left("sidebar").exact_size(260.0).resizable(false).frame(egui::Frame::new().fill(pal().panel)).show(ui, |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), SIDEBAR_HEAD), Sense::hover());
            self.team_name_menu(ui, rect);
            // the "+" sits between the team name (cut with "…" to what is left) and About
            let plus = egui::Rect::from_min_size(rect.right_top() + vec2(-94.0, 14.0), vec2(28.0, 28.0));
            let pr = ui.interact(plus, ui.make_persistent_id("side-plus"), Sense::click());
            pr.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Create or browse"));
            #[cfg(test)]
            icons::SEEN.with(|s| s.borrow_mut().push(("Create or browse".into(), plus)));
            let hot = pr.hovered() || pr.has_focus() || egui::Popup::is_id_open(ui.ctx(), pr.id.with("menu"));
            if hot {
                ui.painter().rect_filled(plus, 6, pal().strong.gamma_multiply(0.10));
            }
            if pr.has_focus() {
                ui.painter().rect_stroke(plus.shrink(1.0), 6, Stroke::new(2.0, pal().accent), egui::StrokeKind::Inside);
            }
            ui.painter().text(plus.center(), Align2::CENTER_CENTER, "+", FontId::proportional(20.0), if hot { pal().text } else { pal().muted });
            let pr = pr.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Create or browse channels, direct messages");
            if self.demo_opens("plusmenu") {
                egui::Popup::open_id(ui.ctx(), pr.id.with("menu")); // (a screenshot scene)
            }
            let mut head_acts = SideActs::default();
            if self.menus_blocked() {
                egui::Popup::close_id(ui.ctx(), pr.id.with("menu"));
            } else {
                egui::Popup::menu(&pr).id(pr.id.with("menu")).show(|ui| self.plus_menu(ui, true, &mut head_acts));
            }
            if head_acts.plus.is_some() {
                plus_act = head_acts.plus;
            }
            let about_btn = egui::Button::new(RichText::new("About").size(12.0).color(pal().faint)).frame(false);
            if widgets::put_at(ui, egui::Rect::from_min_size(rect.right_top() + vec2(-62.0, 15.0), vec2(52.0, 26.0)), about_btn).on_hover_text("Version, licence and notices").clicked() {
                self.about = true;
            }
            ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, pal().border));

            let open = [self.switcher.is_some(), self.threads.open, self.chans.is_some(), self.pins.saved.is_some()];
            match icons::top_row(ui, self.threads.badge(), open, self.settings.top_labels).0 {
                Some(icons::Top::Jump) => self.switcher = Some(Switcher::default()),
                Some(icons::Top::Threads) => open_threads = true,
                Some(icons::Top::Browse) => open_chans = true,
                Some(icons::Top::Saved) => open_saved = true,
                None => {}
            }
            let [favs, unreads, chans, dms] = if self.cats.active() { Default::default() } else { self.sidebar_lists() };

            let mut fold_toggled = None;
            // the list takes all the room that is left above the footer, so the footer sits at the bottom whatever the list length
            egui::ScrollArea::vertical().max_height((ui.available_height() - SIDEBAR_FOOT - blocked_extra).max(40.0)).auto_shrink([false, false]).show(ui, |ui| {
                ui.add_space(2.0);
                let mut acts = SideActs::default();
                if self.cats.active() {
                    self.cats_sidebar(ui, &mut acts);
                } else {
                    let groups = [("Favorites", &favs, settings::FOLD_FAVORITES), ("Unreads", &unreads, 0), ("Channels", &chans, settings::FOLD_CHANNELS), ("Direct messages", &dms, settings::FOLD_DIRECT)];
                    for (title, list, bit) in groups {
                        if list.is_empty() && (title == "Unreads" || title == "Favorites") {
                            continue;
                        }
                        let mut open_t = 1.0;
                        if bit == 0 {
                            section(ui, title); // every channel here is unread, so there is nothing to fold
                        } else {
                            let folded = self.settings.fold_mask & bit != 0;
                            let mentions: i64 = list.iter().filter_map(|(_, c)| self.unread.get(&c.id)).map(|u| u.1).sum();
                            let (r, t, plus, more) = categories::cat_header_plus(ui, title, folded, mentions, (title == "Direct messages").then_some(categories::DM_PLUS), !self.menus_blocked());
                            acts.open_dm |= plus;
                            open_t = t;
                            if (self.demo_opens("catmenu") && title == "Direct messages") || (self.demo_opens("catmenu2") && title == "Channels") {
                                egui::Popup::open_id(ui.ctx(), sidebar::menu_id(r.id)); // (a screenshot scene)
                            }
                            let mut menu = |ui: &mut egui::Ui| self.section_menu(ui, title, bit, list, &mut acts);
                            if let Some(b) = more {
                                egui::Popup::menu(&b).id(sidebar::menu_id(r.id)).show(&mut menu);
                            }
                            if !self.menus_blocked() {
                                rowmenu::key_opens(ui, &r);
                                r.context_menu(&mut menu);
                            }
                            if r.on_hover_text("Click, or press Enter or Space, to fold or unfold").clicked() {
                                fold_toggled = Some(bit);
                            }
                        }
                        let current = self.current.as_deref();
                        categories::fold_list(ui, egui::Id::NULL.with(("fold", bit)), open_t, list, |(_, c)| bit == 0 || self.unread.contains_key(&c.id) || current == Some(&c.id), |(_, c)| &c.id, |ui, (l, c)| self.chan_row(ui, l, c, None, &mut acts));
                        if bit == settings::FOLD_CHANNELS && open_t > 0.0 {
                            self.add_channels_row(ui, &mut acts);
                        }
                    }

                }
                pick_channel = acts.pick.or(pick_channel.take());
                toggle_fav = acts.toggle_fav.or(toggle_fav.take());
                toggle_muted = acts.toggle_muted.or(toggle_muted.take());
                open_notif = acts.open_notif.or(open_notif.take());
                cat_act = acts.cat;
                row_act = acts.row;
                sec_act = acts.sec;
                open_dm |= acts.open_dm;
                plus_act = acts.plus.or(plus_act);
            });
            if let Some(bit) = fold_toggled {
                self.settings.fold_mask ^= bit;
                self.save_settings();
            }

            let (foot, _) = ui.allocate_exact_size(vec2(ui.available_width(), SIDEBAR_FOOT + blocked_extra), Sense::hover());
            ui.painter().hline(foot.x_range(), foot.top(), Stroke::new(1.0, pal().border));
            let name = self.me.as_ref().map_or("", |m| m.username.as_str());
            let a = egui::Rect::from_min_size(foot.left_top() + vec2(14.0, 10.0), vec2(28.0, 28.0));
            let mut new_status: Option<&str> = None;
            let mut open_profile = false;
            let mut open_admin = false;
            let (mut new_dnd, mut open_custom, mut clear_custom) = (None, false, false);
            let my_custom = self.my_custom().map(custom_status::line).unwrap_or_default();
            let has_custom = self.my_custom().is_some();
            let dnd_end = self.dnd_label().unwrap_or_default();
            if !self.avatars.contains_key(self.my_id()) {
                self.want_avatars.borrow_mut().push(self.my_id().to_string());
            }
            // the picture, its presence dot and the name are one button that opens the account menu
            let row = egui::Rect::from_min_max(foot.left_top() + vec2(8.0, 4.0), egui::pos2(foot.right() - 8.0, foot.top() + 44.0));
            let mine = self.presence.get(self.my_id()).copied().unwrap_or(Presence::Online);
            let (fill, label) = match mine {
                Presence::Online => (pal().online, "Online"),
                Presence::Away => (pal().away, "Away"),
                Presence::Dnd => (pal().busy, "Do not disturb"),
                Presence::Offline => (pal().faint, "Offline"),
            };
            let r = ui.interact(row, ui.make_persistent_id("my-account"), Sense::click());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Account menu, {name}, status {label}")));
            let r = r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(if !has_custom { "Account menu".to_string() } else { format!("{my_custom}\nAccount menu") });
            if r.hovered() || r.has_focus() {
                ui.painter().rect_filled(row, CornerRadius::same(8), pal().raised);
            }
            if r.has_focus() {
                ui.painter().rect_stroke(row, CornerRadius::same(8), Stroke::new(2.0, pal().accent), egui::StrokeKind::Inside);
            }
            avatar_at(ui, a, self.my_id(), name, avatar_texture(&self.avatars, self.my_id()));
            let dot = a.right_bottom() - vec2(3.0, 3.0);
            ui.painter().circle_filled(dot, 6.0, if r.hovered() { pal().raised } else { pal().panel });
            if mine == Presence::Offline {
                ui.painter().circle_stroke(dot, 4.0, Stroke::new(1.5, fill));
            } else {
                ui.painter().circle_filled(dot, 4.5, fill);
            }
            if self.me.is_some() {
              egui::Popup::menu(&r).show(|ui| {
                for (text, value) in [("Online", "online"), ("Away", "away"), ("Offline", "offline")] {
                    if ui.button(text).clicked() {
                        new_status = Some(value);
                    }
                }
                ui.menu_button(if dnd_end.is_empty() { "Do not disturb".to_string() } else { format!("Do not disturb until {dnd_end}") }, |ui| {
                    for d in custom_status::DndFor::ALL {
                        if ui.button(d.label()).clicked() {
                            new_dnd = Some(d);
                            ui.close();
                        }
                    }
                });
                ui.separator();
                if ui.button(if !has_custom { "Set a custom status…".to_string() } else { format!("{my_custom}  (change)") }).clicked() {
                    open_custom = true;
                    ui.close();
                }
                if has_custom && ui.button("Clear custom status").clicked() {
                    clear_custom = true;
                    ui.close();
                }
                ui.separator();
                if ui.button("Your profile…").clicked() {
                    open_profile = true;
                    ui.close();
                }
                if self.admin_entry() && ui.button("Admin console…").clicked() {
                    open_admin = true;
                    ui.close();
                }
              });
            }
            let my_emoji = self.my_custom().map_or("", |c| custom_status::glyph(&c.emoji));
            let room = row.right() - 8.0 - (foot.left() + 52.0) - if my_emoji.is_empty() { 0.0 } else { 22.0 };
            let mut job = egui::text::LayoutJob::simple_singleline(name.to_string(), FontId::proportional(13.0), pal().text);
            job.wrap = egui::text::TextWrapping { max_width: room, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
            let galley = ui.painter().layout_job(job);
            let name_rect = egui::Align2::LEFT_CENTER.anchor_size(foot.left_top() + vec2(52.0, 24.0), galley.size());
            ui.painter().galley(name_rect.min, galley, pal().text);
            if !my_emoji.is_empty() {
                ui.painter().text(name_rect.right_center() + vec2(5.0, 0.0), Align2::LEFT_CENTER, my_emoji, FontId::proportional(13.0), pal().text);
            }
            if let Some(end) = self.my_custom().and_then(|c| c.expires) {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs((end - chrono::Utc::now().timestamp()).clamp(1, 60) as u64)); // so it disappears when it ends
            }
            if open_profile {
                self.open_my_profile();
            }
            if open_admin {
                self.open_admin();
            }
            if open_custom {
                self.open_cstat_dialog();
            }
            if clear_custom {
                self.clear_custom();
            }
            if let Some(d) = new_dnd {
                self.set_dnd(d);
            }
            if let Some(s) = new_status {
                self.dnd_cleared();
                self.my_status_set = Some(std::time::Instant::now());
                self.presence.insert(self.my_id().to_string(), Presence::parse(s)); // shown at once; the server's answer or a refresh corrects it
                let me = self.my_id().to_string();
                self.cmd(Cmd::SetStatus(me, s.to_string()));
            }
            // second row: small icon buttons, right-aligned: desktop alerts, settings, sign out
            let row2 = egui::Rect::from_min_size(foot.left_top() + vec2(0.0, 50.0), vec2(foot.width(), 30.0));
            ui.painter().hline(egui::Rangef::new(foot.left() + 14.0, foot.right() - 14.0), foot.top() + 47.0, Stroke::new(1.0, pal().border));
            {
                // left to right in the order they are drawn, so Tab follows the picture; the group is pushed to the right edge
                let group = egui::Rect::from_min_size(egui::pos2(row2.right() - 10.0 - 88.0, row2.top() + 1.0), vec2(88.0, 28.0));
                let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(group).layout(egui::Layout::left_to_right(egui::Align::Center)));
                ui.spacing_mut().item_spacing.x = 2.0;
                let tip = if self.alerts { "Desktop alerts are on. Click to turn them off" } else { "Desktop alerts are off. Click to turn them on" };
                let tip = format!("{tip}. Which messages notify you is set in Settings > Notifications and per channel; unread badges are not affected.");
                if icons::toggle(ui, if self.alerts { Icon::Bell } else { Icon::BellOff }, "Desktop alerts", &tip, self.alerts, egui::Role::CheckBox).clicked() {
                    toggle_alerts = true;
                }
                if icons::action(ui, Icon::Gear, "Settings", &format!("Settings ({}+,)", icons::MOD)).clicked() {
                    self.settings_open = Some(settings::Tab::default());
                }
                if icons::action(ui, Icon::SignOut, "Sign out", "Sign out").clicked() {
                    sign_out = true;
                }
            }
            if blocked_hint {
                let text = if cfg!(target_os = "macos") { "macOS may be blocking notifications: check System Settings > Notifications." } else { "Notifications may be blocked: check your system settings." };
                let g = ui.painter().layout(text.to_string(), FontId::proportional(10.5), pal().muted, foot.width() - 28.0);
                ui.painter().galley(egui::pos2(foot.left() + 14.0, row2.bottom() + 1.0), g, pal().muted);
            }
        });

        let mut ask = vec![];
        let mut open_thread = None;
        let mut view_image: Option<FileInfo> = None;
        let mut play_video: Option<FileInfo> = None;
        let mut actions: Vec<PostAction> = vec![];
        let mut close_thread = false;
        let mut toggle_follow: Option<String> = None;
        let follow_now = self.thread.as_ref().and_then(|t| self.threads.follow_label(&t.root));
        let mut load_older = false;
        let mut reply: Option<(String, String, String, Vec<Att>)> = None;
        let mut earlier_replies: Option<(String, usize)> = None;
        // thread reply box: the choice taken from the list, the word at the cursor, the box's id and whether it has focus
        let (mut th_accept, mut th_word, mut th_id, mut th_focus): (Option<usize>, Option<Word>, Option<egui::Id>, bool) = (self.comp_click.take_if(|c| c.0).map(|c| c.1), None, None, false);
        let mut thread_pick: Option<(String, String)> = None;
        let mut retry: Vec<u64> = vec![];
        let mut emoji_into: Option<bool> = None; // the emoji button of a box was pressed (true: the thread box)
        let mut toggle_format = false;
        let mut thread_note: Option<&'static str> = None;
        let mut thread_focus = false;
        let mut composer_focus = false;
        let any_modal = self.any_modal();
        // Cmd+V with files on the clipboard (Finder) attaches them and swallows the file name that arrives as text; only when the focus is a
        // message box or nowhere, and only on a paste event (the clipboard is not read otherwise).
        if !any_modal && self.current.is_some() && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_)))) {
            let focus = ui.memory(|m| m.focused());
            let in_thread = focus.is_some() && focus == self.box_ids[1];
            if focus.is_none() || in_thread || focus == self.box_ids[0] {
                let files = attach::clipboard_files();
                if !files.is_empty() {
                    ui.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Paste(_) | egui::Event::PasteImage(_))));
                    let dest = match (&self.thread, in_thread) {
                        (Some(th), true) => Dest::Thread(th.root.clone(), th.channel.clone()),
                        _ => Dest::Channel(self.current.clone().unwrap_or_default()),
                    };
                    let _ = self.attach_tx.send(attach::Done { dest, epoch: self.attach_gen, result: Ok(files), ours: false, picker: false });
                    ui.ctx().request_repaint();
                }
            }
        }
        let chan_label = self.thread.as_ref().and_then(|th| self.channels.iter().find(|c| c.id == th.channel)).map(|c| format!("# {}", self.label(c))).unwrap_or_default();
        if let Some(th) = self.thread.as_mut() {
            egui::Panel::right("thread").exact_size(380.0).resizable(false).frame(egui::Frame::new().fill(pal().panel)).show(ui, |ui| {
                ui.multiply_opacity(motion::enter_with(ui.ctx(), egui::Id::NULL.with("m_thread"), motion::key(&th.root), motion::BASE, true));
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
                ui.painter().text(rect.left_center() + vec2(18.0, -9.0), Align2::LEFT_CENTER, "Thread", FontId::proportional(15.0), pal().text);
                ui.painter().text(rect.left_center() + vec2(18.0, 9.0), Align2::LEFT_CENTER, &chan_label, FontId::proportional(12.0), pal().faint);
                ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, pal().border));
                // created left to right (Follow, then Close) so Tab follows the picture
                if let Some(following) = follow_now {
                    let (label, tip) = if following { ("Unfollow", "Stop following this thread") } else { ("Follow", "Follow this thread") };
                    let b = egui::Button::new(RichText::new(label).size(12.5).color(pal().muted)).fill(Color32::TRANSPARENT).stroke(Stroke::new(1.0, pal().border)).corner_radius(14);
                    if widgets::put_at(ui, egui::Rect::from_min_size(rect.right_top() + vec2(-134.0, 14.0), vec2(76.0, 28.0)), b).on_hover_text(tip).clicked() {
                        toggle_follow = Some(th.root.clone());
                    }
                }
                let at = egui::Rect::from_min_size(rect.right_top() + vec2(-46.0, 14.0), vec2(28.0, 28.0));
                if icons::action(&mut ui.new_child(egui::UiBuilder::new().max_rect(at)), Icon::Close, "Close thread", "Close thread").clicked() { // new_child: the cursor stays below the header
                    close_thread = true;
                }
                // The composer is a bottom panel of its own, so it keeps its place however many lines the reply grows to.
                egui::Panel::bottom("thread_compose").frame(egui::Frame::new().fill(pal().panel).inner_margin(Margin { left: 18, right: 18, top: 8, bottom: 14 })).show(ui, |ui| {
                    if !th.error.is_empty() {
                        ui.colored_label(pal().error, &th.error);
                    }
                    let boxed = egui::Frame::new().fill(pal().ground).stroke(Stroke::new(1.0, pal().border)).corner_radius(10).inner_margin(Margin::same(12)).show(ui, |ui| {
                        let id = ui.make_persistent_id("thread_composer");
                        th_id = Some(id);
                        self.box_ids[1] = Some(id);
                        if !any_modal && ui.memory(|m| m.has_focus(id)) && let Some(c) = self.comp.as_mut().filter(|c| c.thread) {
                            let (take, esc) = comp_keys(ui, c);
                            if take {
                                th_accept = Some(c.sel);
                            }
                            if esc {
                                self.comp_dismissed = Some(c.token.clone());
                                self.comp = None;
                            }
                        }
                        thread_focus = ui.memory(|m| m.has_focus(id));
                        let enter = !any_modal && thread_focus && ui.input_mut(|i| settings::send_pressed(i, settings::send_mode(), &th.draft));
                        let keep_keys = self.comp.as_ref().is_some_and(|c| c.thread);
                        let env = composer::Env { known: &self.known, md: &self.md, guard: &self.guard };
                        let mut core = composer::Core { id, draft: &mut th.draft, atts: &mut th.attachments, hint: "Reply…", preview: self.preview[1], format_on: self.settings.format_bar, keep_keys, modal: any_modal || self.pickers > 0, focused: thread_focus, compact: true, env, send: None };
                        let shown = composer::show(ui, &mut core);
                        retry.extend(shown.retry);
                        let (bar, gate) = (shown.bar, shown.gate);
                        if let Some(out) = shown.edit {
                            th_focus = out.response.has_focus();
                            let selecting = out.cursor_range.is_some_and(|c| c.primary.index != c.secondary.index);
                            if !any_modal && !selecting && th_focus {
                                th_word = out.cursor_range.map(|c| usize::from(c.primary.index)).and_then(|c| complete::token_at(&th.draft, c).map(|t| (t, c)));
                            }
                        }
                        toggle_format |= bar.toggle_format;
                        if bar.toggle_preview {
                            self.preview[1] = !self.preview[1];
                        }
                        if bar.attach {
                            thread_pick = Some((th.root.clone(), th.channel.clone()));
                        }
                        if bar.emoji {
                            emoji_into = Some(true);
                        }
                        if (bar.send || enter) && (!th.draft.trim().is_empty() || !th.attachments.is_empty()) {
                            let files = !th.attachments.is_empty();
                            if files && gate != attach::Gate::Ready {
                                thread_note = Some(if gate == attach::Gate::Uploading { attach::STILL } else { attach::FAILED_FILE });
                            } else if files && self.cmdst.is_command(&th.draft) {
                                thread_note = Some("A command cannot carry files. Remove the attachments first.");
                            } else {
                                self.preview[1] = false;
                                reply = Some((th.channel.clone(), th.root.clone(), std::mem::take(&mut th.draft), std::mem::take(&mut th.attachments)));
                            }
                            ui.memory_mut(|m| m.request_focus(id));
                        }
                    }).response.rect;
                    if !any_modal && let Some(c) = self.comp.as_ref().filter(|c| c.thread) {
                        let (hit, rect) = comp_list(ui, c, boxed);
                        self.comp_rect = Some(rect);
                        if let Some(n) = hit {
                            self.comp_click = Some((true, n));
                            ui.ctx().request_repaint();
                        }
                    }
                });
                egui::ScrollArea::vertical().id_salt("thread_scroll").stick_to_bottom(true).auto_shrink(false).show(ui, |ui| {
                    egui::Frame::new().inner_margin(Margin::symmetric(18, 12)).show(ui, |ui| {
                        let view = post_view!(self, any_modal, false, None); // the modal state as it was at the start of the frame
                        if th.newest_missing {
                            ui.label(RichText::new(format!("This thread is longer than {} replies; the newest ones could not be loaded.", THREAD_MAX_PAGES * THREAD_PAGE)).color(pal().muted));
                        } else if th.cut {
                            ui.vertical_centered(|ui| {
                                if ui.button("Load earlier replies").clicked() {
                                    th.cap += THREAD_CAP;
                                    earlier_replies = Some((th.root.clone(), th.cap));
                                }
                            });
                        }
                        let mut prev: Option<&Post> = None;
                        // Same cull as the channel list: replies far outside the view are a gap of their measured height.
                        let (mut clip, th_heights) = (ui.clip_rect(), &mut self.thread_heights);
                        let width = ui.available_width();
                        let visible = || th.posts.iter().filter(|p| !p.is_system());
                        if th_heights.is_empty() {
                            clip = rowcache::bottom_window(clip, ui.cursor().top(), visible(), width); // a thread opens at its newest reply
                        }
                        let keep_all = th.posts.len() < a11y::KEEP_ALL_ROWS && a11y::tree_on(ui.ctx());
                        let margin = if th_heights.begin(ui.available_width(), keep_all) { rowcache::MARGIN_RESIZING } else { rowcache::MARGIN };
                        for p in visible() {
                            let row_top = ui.cursor().top();
                            if let Some(h) = th_heights.gap(&p.id, row_top, clip, margin, || rowcache::raw(p, prev, width)) {
                                ui.allocate_space(vec2(1.0, (h - ui.spacing().item_spacing.y).max(0.0))); // allocate_space adds item spacing itself
                                prev = Some(p);
                                continue;
                            }
                            let grouped = prev.is_some_and(|q| q.user_id == p.user_id && p.create_at.saturating_sub(q.create_at) < 300_000);
                            actions.push(ui.push_id(&p.id, |ui| draw_post(ui, p, grouped, &view, &mut ask, false)).inner);
                            ui.add_space(self.settings.density.gap(grouped, 12.0));
                            th_heights.insert(p.id.clone(), ui.cursor().top() - row_top);
                            prev = Some(p);
                        }
                        if std::mem::take(&mut self.thread_jump) {
                            ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
                        }
                    });
                });
            });
        }

        let cur = self.current.as_ref().and_then(|id| self.channels.iter().find(|c| &c.id == id));
        let title = cur.map(|c| format!("{} {}", if c.kind == "D" { "@" } else { "#" }, self.label(c)));
        let purpose = cur.map(details::top_text).unwrap_or_default();
        // public and private channels can be left or archived (never direct or group messages)
        let leavable = cur.filter(|c| c.kind == "O" || c.kind == "P").map(|c| (c.id.clone(), clean_name(&self.label(c)), c.kind == "P"));

        egui::Panel::top("chead")
            .exact_size(56.0)
            .frame(egui::Frame::new().fill(pal().ground).inner_margin(Margin::symmetric(24, 0)))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    // The title is never overlapped (it is cut with an ellipsis only when it alone fills the bar); the icons take what is left
                    // beside a minimum of room for the purpose, and the ones that do not fit go into the "..." menu, the leftmost first.
                    let full = ui.available_width();
                    let shown_title = title.as_deref().unwrap_or("matterless");
                    let title_w = ui.painter().layout_no_wrap(shown_title.to_string(), FontId::proportional(16.0), pal().text).size().x.ceil() + 2.0;
                    let title_w = title_w.min((full - 44.0).max(24.0));
                    ui.allocate_ui_with_layout(vec2(title_w, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let r = ui.add(egui::Label::new(RichText::new(shown_title).size(16.0).strong()).truncate().sense(Sense::hover())).on_hover_text(shown_title);
                        #[cfg(test)]
                        icons::SEEN.with(|s| s.borrow_mut().push(("title".into(), r.rect)));
                        let _ = r;
                    });
                    ui.add_space(8.0);
                    let room = ui.available_width() - if purpose.is_empty() { 0.0 } else { HEADER_PURPOSE_MIN };
                    let slots = ((room + 2.0) / (HEADER_BTN + 2.0)).floor().max(0.0) as usize;
                    let (fav, muted) = self.current.as_deref().map_or((false, false), |id| (self.fav.favs.contains(id), self.fav.muted.contains(id)));
                    // left to right; the code says what a click does. The names are the same in every state (the state is in `on`).
                    struct Item {
                        icon: Icon,
                        name: &'static str,
                        menu: &'static str,
                        tip: &'static str,
                        on: bool,
                        toggle: bool,
                        code: u8,
                    }
                    let it = |icon, name, menu, tip, on, toggle, code| Item { icon, name, menu, tip, on, toggle, code };
                    let prim: Vec<Item> = if cur.is_some() {
                        vec![
                            it(Icon::BellDot, "Notifications", "Notifications…", "Desktop notifications and unread marks for this channel", false, false, 2),
                            it(Icon::BellOff, "Mute", if muted { "Unmute" } else { "Mute" }, if muted { "Muted: only mentions mark it unread and nothing notifies. Click to unmute" } else { "Muted channels only show unread marks for mentions and send no desktop notifications" }, muted, true, 1),
                            it(if fav { Icon::StarFill } else { Icon::Star }, "Favorite", if fav { "Unfavorite" } else { "Favorite" }, if fav { "A favorite: listed at the top of the sidebar. Click to remove" } else { "Favorites are listed at the top of the sidebar" }, fav, true, 0),
                            it(Icon::Pin, "Pinned messages", "Pinned messages", "Pinned messages in this channel", false, false, 5),
                            it(Icon::File, "Files", "Files", "Files shared in this channel", false, false, 6),
                            it(Icon::Info, "Details", "Channel details", "Header, purpose and members of this channel", false, false, 7),
                        ]
                    } else {
                        vec![]
                    };
                    let extra: Vec<(&str, u8)> = if leavable.is_some() { vec![("Leave channel", 3), ("Archive channel", 4)] } else { vec![] };
                    let shown_n = if slots >= prim.len() + usize::from(!extra.is_empty()) { prim.len() } else { prim.len().min(slots.saturating_sub(1)) };
                    let hidden = &prim[..prim.len() - shown_n];
                    let has_menu = !hidden.is_empty() || !extra.is_empty();
                    let n_btn = (shown_n + usize::from(has_menu)) as f32;
                    let group_w = (n_btn * (HEADER_BTN + 2.0) - 2.0).max(0.0);
                    let mut picked = None;
                    // The purpose first (it takes what the icons leave), then the icons left to right, so that Tab follows the picture.
                    let purpose_w = (ui.available_width() - group_w - 8.0).max(0.0);
                    ui.allocate_ui_with_layout(vec2(purpose_w, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_min_width(purpose_w); // else the box shrinks to its text and the icons would not sit at the right edge
                        ui.add(egui::Label::new(RichText::new(&purpose).size(13.0).color(pal().faint)).truncate().sense(Sense::hover())).on_hover_text(&purpose);
                    });
                    // the icons sit in a group of their own at the bar's right edge (exact, whatever the spacing before them)
                    let bar = ui.max_rect();
                    let group = egui::Rect::from_min_size(egui::pos2(bar.right() - group_w, bar.center().y - HEADER_BTN / 2.0), vec2(group_w, HEADER_BTN));
                    let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(group).layout(egui::Layout::left_to_right(egui::Align::Center)));
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for item in &prim[prim.len() - shown_n..] {
                        let tip = format!("{}: {}", item.name, item.tip);
                        let r = if item.toggle { icons::toggle(ui, item.icon, item.name, &tip, item.on, egui::Role::Button) } else { icons::action(ui, item.icon, item.name, &tip) };
                        if r.clicked() {
                            picked = Some(item.code);
                        }
                    }
                    if has_menu {
                        let id = ui.make_persistent_id("chead_more");
                        let r = icons::toggle(ui, Icon::More, "More actions", "More actions", egui::Popup::is_id_open(ui.ctx(), id.with("p")), egui::Role::Button);
                        egui::Popup::menu(&r).id(id.with("p")).show(|ui| {
                            for item in hidden {
                                if ui.button(item.menu).on_hover_text(item.tip).clicked() {
                                    picked = Some(item.code);
                                }
                            }
                            if !hidden.is_empty() && !extra.is_empty() {
                                ui.separator();
                            }
                            for (label, code) in &extra {
                                if ui.button(*label).clicked() {
                                    picked = Some(*code);
                                }
                            }
                        });
                    }
                    let id = self.current.clone().unwrap_or_default();
                    match picked {
                        Some(0) => toggle_fav = Some(id),
                        Some(1) => toggle_muted = Some(id),
                        Some(2) => open_notif = Some(id),
                        Some(3) => ask_leave = Some(false),
                        Some(4) => ask_leave = Some(true),
                        Some(5) => open_pinned = true,
                        Some(6) => open_files = true,
                        Some(7) => open_details = true,
                        _ => {}
                    }
                });
            });

        // Files dropped on the window join the next message of this channel.
        let dropped: Vec<_> = ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        for path in dropped {
            if any_modal || self.current.is_none() {
                continue;
            }
            let ch = self.current.clone().unwrap_or_default();
            let room = attach::MAX_PENDING_ALL.saturating_sub(self.all_atts().map(|a| a.size).sum());
            if let Err(e) = attach::add(&mut self.attachments, &path, &ch, room) {
                self.status = e;
            }
        }
        let mut send = false;

        let mut edit_last: Option<(String, String)> = None;
        egui::Panel::bottom("compose").frame(egui::Frame::new().fill(pal().ground).inner_margin(Margin { left: 24, right: 24, top: 0, bottom: 20 })).show(ui, |ui| {
            if !self.status.is_empty() {
                ui.colored_label(if self.status.ends_with('…') { pal().muted } else { pal().error }, &self.status);
            }
            if let Some((_, id)) = self.unburned.clone().filter(|(c, _)| self.current.as_deref() == Some(c.as_str())) {
                ui.horizontal(|ui| {
                    ui.colored_label(pal().error, "The server did not apply burn-on-read: your last message is a normal message.");
                    if kit::danger(ui, "Delete message", true) {
                        self.confirm_delete = Some(id);
                    }
                    if kit::secondary(ui, "Dismiss", true) {
                        self.unburned = None;
                    }
                });
            }
            // a row that is always there (empty when nobody types), so the message list does not jump when someone starts or stops
            let who: Vec<String> = self.current.as_ref().and_then(|c| self.typing.get(c)).map_or_else(Vec::new, |list| list.iter().filter(|(_, t)| self.now - t < TYPING_SHOWN).map(|(u, _)| self.names.get(u).map_or_else(|| "Someone".to_string(), |n| clean_name(n))).collect());
            ui.label(RichText::new(if who.is_empty() { " ".to_string() } else { typing_line(&who.iter().map(String::as_str).collect::<Vec<_>>()) }).size(12.0).color(pal().faint));
            if !who.is_empty() {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(1)); // so the line goes away by itself
            }
            self.notice_ui(ui);
            self.file_note_ui(ui);
            let mut accept: Option<usize> = self.comp_click.take_if(|c| !c.0).map(|c| c.1);
            let composer = egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border)).corner_radius(10).inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.add_enabled_ui(self.current.is_some(), |ui| {
                    let hint = format!("Message {}", title.as_deref().unwrap_or(""));
                    // Enter sends, Shift+Enter is a newline.
                    let id = ui.make_persistent_id("composer");
                    self.box_ids[0] = Some(id);
                    let focused = ui.memory(|m| m.has_focus(id));
                    composer_focus = focused;
                    // While suggestions are open, the arrows, Tab and Enter belong to them and Esc closes them.
                    if !any_modal && focused && let Some(c) = self.comp.as_mut().filter(|c| !c.thread) {
                        let (take, esc) = comp_keys(ui, c);
                        if take {
                            accept = Some(c.sel);
                        }
                        if esc {
                            self.comp_dismissed = Some(c.token.clone());
                            self.comp = None;
                        }
                    }
                    if let Some(n) = accept.take() {
                        self.comp_accept(ui.ctx(), id, n, false);
                    }
                    if !any_modal && focused && self.comp.is_none() && self.draft.is_empty() && self.attachments.is_empty() && self.editing.borrow().is_none() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)) {
                        // my newest message among the ones the list really shows (not join notices, not replies hidden under a loaded root)
                        let me = self.my_id();
                        if let Some(p) = channel_posts(&self.posts).into_iter().rev().find(|p| !me.is_empty() && p.user_id == me && !p.id.is_empty() && !priority::is_burn(p)) {
                            if p.message.is_empty() {
                                self.status = "Your last message has no text to edit.".into();
                            } else {
                                edit_last = Some((p.id.clone(), p.message.clone()));
                            }
                        }
                    }
                    let enter = !any_modal && focused && ui.input_mut(|i| settings::send_pressed(i, self.settings.send_mode, &self.draft));
                    let keep_keys = self.comp.as_ref().is_some_and(|c| !c.thread);
                    let env = composer::Env { known: &self.known, md: &self.md, guard: &self.guard };
                    if let Some(ch) = &self.current {
                        self.send_opts.for_channel(ch);
                        if !self.send_opts.is_set() && let Some(o) = self.parked_opts.remove(ch) {
                            self.send_opts = o;
                        }
                    }
                    let mut core = composer::Core { id, draft: &mut self.draft, atts: &mut self.attachments, hint: &hint, preview: self.preview[0], format_on: self.settings.format_bar, keep_keys, modal: any_modal || self.pickers > 0, focused, compact: false, env, send: (self.caps.priority_or_burn() || self.send_opts.is_set()).then_some((&self.caps, &mut self.send_opts)) };
                    let shown = composer::show(ui, &mut core);
                    retry.extend(shown.retry);
                    let bar = shown.bar;
                    let mut r_focus = false;
                    if let Some(out) = shown.edit {
                        let r = out.response;
                        r_focus = r.has_focus();
                        // tell the others I am typing (at most every 4 seconds, never for an empty box)
                        if r.changed() && !self.draft.trim().is_empty() && let Some(ch) = self.current.clone() && (self.typing_sent.0 != ch || self.now - self.typing_sent.1 > 4.0) {
                            self.typing_sent = (ch.clone(), self.now);
                            self.cmd(Cmd::Typing(ch));
                        }
                        // Work out the suggestions for the word at the cursor (a new list only when the word changed).
                        let cursor: Option<usize> = out.cursor_range.map(|c| c.primary.index.into());
                        let selecting = out.cursor_range.is_some_and(|c| c.primary.index != c.secondary.index);
                        let token = if !any_modal && !selecting && r.has_focus() { cursor.and_then(|c| complete::token_at(&self.draft, c).map(|t| (t, c))) } else { None };
                        if r.has_focus() || self.comp.as_ref().is_some_and(|c| !c.thread) {
                            self.comp_refresh(ui.ctx(), token, false);
                        }
                    }
                    toggle_format |= bar.toggle_format;
                    if bar.toggle_preview {
                        self.preview[0] = !self.preview[0];
                    }
                    if bar.attach && let Some(ch) = self.current.clone() {
                        self.pickers += 1;
                        attach::pick(ui.ctx(), &self.attach_tx, Dest::Channel(ch), self.attach_gen);
                    }
                    if bar.emoji {
                        emoji_into = Some(false);
                    }
                    if bar.send || enter {
                        send = true;
                        if r_focus || enter {
                            ui.memory_mut(|m| m.request_focus(id));
                        }
                    }
                });
            }).response.rect;
            if !any_modal && let Some(c) = self.comp.as_ref().filter(|c| !c.thread) {
                let (hit, rect) = comp_list(ui, c, composer);
                self.comp_rect = Some(rect);
                if let Some(n) = hit {
                    self.comp_click = Some((false, n));
                    ui.ctx().request_repaint();
                }
            }
        });
        if let Some((id, text)) = edit_last {
            self.begin_edit(id, text);
        }
        // A picture pasted with Cmd+V (egui hands one over only when the clipboard has no text) joins the box that has the cursor.
        let pasted = ui.input(|i| i.events.iter().find_map(|e| if let egui::Event::PasteImage(img) = e { Some(img.clone()) } else { None }));
        if let Some(img) = pasted && !any_modal && self.current.is_some() && (thread_focus || composer_focus || ui.memory(|m| m.focused()).is_none()) {
            let (dest, full) = match (&self.thread, thread_focus) {
                (Some(th), true) => (Dest::Thread(th.root.clone(), th.channel.clone()), th.attachments.len() >= MAX_ATTACH),
                _ => (Dest::Channel(self.current.clone().unwrap_or_default()), self.attachments.len() >= MAX_ATTACH),
            };
            if full {
                self.status = format!("At most {MAX_ATTACH} files go with one message.");
            } else {
                attach::paste(ui.ctx(), &self.attach_tx, dest, self.attach_gen, img);
            }
        }
        if toggle_format {
            self.settings.format_bar = !self.settings.format_bar;
            self.preview = [false; 2]; // the preview is part of the formatting bar
            self.save_settings();
        }
        if let Some(thread) = emoji_into {
            self.picker = Some((PickFor::Box { thread }, String::new(), true));
        }
        for uid in std::mem::take(&mut retry) {
            self.retry_upload(uid);
        }
        let gate = attach::gate(&self.attachments);
        if send && !self.attachments.is_empty() && gate != attach::Gate::Ready {
            self.status = if gate == attach::Gate::Uploading { attach::STILL } else { attach::FAILED_FILE }.into();
        } else if send && !self.attachments.is_empty() && self.cmdst.is_command(&self.draft) {
            self.status = "A command cannot carry files. Remove the attachments first.".into();
        } else if send && let Some(why) = self.send_opts.missing(&self.caps) {
            self.status = why.into(); // nothing is sent, the text and the chips stay
        } else if send && self.current.as_ref().is_some_and(|ch| self.in_flight_opts.values().any(|(c, o, at)| c == ch && o.burn && at.elapsed() < std::time::Duration::from_secs(60))) {
            self.status = "Wait for the burn-on-read message to be sent first.".into();
        } else if send && (!self.draft.trim().is_empty() || !self.attachments.is_empty())
            && let Some(ch) = self.current.clone() {
                let msg = std::mem::take(&mut self.draft);
                let files = std::mem::take(&mut self.attachments);
                self.status.clear();
                self.preview[0] = false;
                if files.is_empty() && self.try_command(&ch, "", &msg) {
                    // sent as a command, not as a post
                } else {
                    let opts = std::mem::take(&mut self.send_opts);
                    self.next_send_id += 1;
                    let send_id = self.next_send_id;
                    if opts.is_set() {
                        self.in_flight_opts.insert(send_id, (ch.clone(), opts.clone(), std::time::Instant::now()));
                    }
                    self.cmd(Cmd::Send { channel: ch, root: String::new(), msg, files, opts, send_id });
                }
            }

        let slot = self.inline.as_ref().map(youtube::Slot::new);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(pal().ground).inner_margin(Margin::symmetric(24, 12))).show(ui, |ui| {
            if self.current.is_none() {
                ui.centered_and_justified(|ui| ui.label(RichText::new("Pick a channel to start").size(18.0).color(pal().muted)));
                return;
            }
            let view = post_view!(self, self.any_modal(), true, slot.as_ref()); // live: a picker may have opened since the frame began
            let me_line = self.my_id().to_string();
            let line = self.unread_state.line;
            let shown = channel_posts(&self.posts);
            let line_at = line.and_then(|l| unread::line_index(&shown, &me_line, l.boundary, l.mine));
            let line_id = line_at.map(|n| shown[n].id.clone());
            if line_id != self.unread_state.line_id {
                // the line is part of its row's height: only the two rows it leaves and joins are measured again
                for old in [self.unread_state.line_id.take(), line_id.clone()].into_iter().flatten() {
                    self.row_heights.remove(&old);
                }
                self.unread_state.line_id = line_id;
            }
            // Switching channel fades the list in (opacity only: no layout moves, so the unread jump and stick-to-bottom are untouched).
            ui.multiply_opacity(motion::enter(ui.ctx(), egui::Id::NULL.with("m_chan"), motion::key(&(&self.current, !self.posts.is_empty())), motion::SWITCH));
            let mut area = egui::ScrollArea::vertical().id_salt("channel_scroll").stick_to_bottom(true).auto_shrink(false);
            if line_at.is_none() && !shown.is_empty() {
                self.unread_state.scroll = false; // no line to seek (it went away): the in-frame correction must not stay off
            }
            if self.unread_state.scroll && line_at.is_some() {
                ui.multiply_opacity(0.0); // the list is not shown while it searches for the unread line (a few frames): it would jump about
            }
            if let Some(y) = self.anchor.fix.take() {
                area = area.vertical_scroll_offset(y); // rows above the first visible one were re-measured last frame: put it back
            }
            let (mut shift, mut jumped, mut comp) = (0.0f32, false, 0.0f32);
            let mut line_at_y: Option<(f32, f32)> = None; // (where the unread line was drawn, where the content starts), to scroll there
            let scroll = area.show(ui, |ui| {
                let origin = ui.cursor().top();
                if self.more_history {
                    ui.vertical_centered(|ui| {
                        if self.loading_older.is_some() {
                            ui.label(RichText::new("Loading…").color(pal().faint));
                        } else if self.posts.len() >= HISTORY_MAX {
                            ui.label(RichText::new("Older messages are loaded. Open the channel again to start from the latest.").color(pal().faint));
                        } else if ui.button("Load earlier messages").clicked() {
                            load_older = true;
                        }
                    });
                }
                let mut prev: Option<&Post> = None;
                // Laying out formatted text is not free: rows well outside the visible area are replaced by a gap of their last known height.
                let mut clip = ui.clip_rect();
                let width = ui.available_width();
                // A cold list that sticks to the bottom (a channel just opened) starts from its newest rows, with the rest estimated.
                let cold = self.row_heights.is_empty() && self.list_at_bottom && !shown.is_empty(); // an empty or loading channel has nothing to lay out
                if cold {
                    clip = rowcache::bottom_window(clip, ui.cursor().top(), shown.iter().copied(), width);
                    ui.ctx().request_repaint(); // this frame was laid out before the scroll area went to the bottom: the next one follows at once
                }
                // A width change keeps the old heights as estimates: only rows near the view are measured again (see `rowcache`).
                let keep_all = shown.len() < a11y::KEEP_ALL_ROWS && a11y::tree_on(ui.ctx());
                let margin = if self.row_heights.begin(ui.available_width(), keep_all) { rowcache::MARGIN_RESIZING } else { rowcache::MARGIN };
                let content_top = ui.cursor().top();
                #[cfg(test)]
                ui.ctx().data_mut(|d| d.remove::<Vec<(String, f32)>>(egui::Id::NULL.with("t_rows"))); // one pass's rows only
                let mut first_visible: Option<(String, f32)> = None;
                let scroll_to = self.jump.as_ref().and_then(|j| j.scroll(self.now));
                let ids = (shown.last().map(|p| p.id.as_str()), shown.len().checked_sub(2).map(|i| shown[i].id.as_str()));
                self.fresh.see(self.current.as_deref().unwrap_or(""), ids.0, ids.1, ui.input(|i| i.time));
                // Rows above the view that were estimated and are now measured change the height of everything below them. The change is taken out
                // of the space in front of the next row that starts above the view (the overlap or hole it makes is out of sight), so nothing on screen
                // moves this frame, and the scroll offset follows next frame.
                let wanted_jump = scroll_to.is_some() || self.unread_state.scroll;
                let steady = !cold && !self.list_at_bottom && !wanted_jump;
                let mut drift = 0.0f32;
                for (n, p) in shown.iter().copied().enumerate() {
                    let mut row_top = ui.cursor().top();
                    let old = self.row_heights.height(&p.id, || rowcache::raw(p, prev, width));
                    let pending = drift - comp;
                    if steady && pending != 0.0 {
                        // a hole (negative) may reach only up to the top of the view; an overlap (positive) needs the row to start above it
                        let room = clip.top() - row_top;
                        let amount = if pending > 0.0 { if room >= 0.0 { pending } else { 0.0 } } else { pending.max(-room.max(0.0)) };
                        if amount != 0.0 {
                            ui.add_space(-amount);
                            (comp, row_top) = (comp + amount, ui.cursor().top());
                        }
                    }
                    if let Some(d) = self.anchor.shift(&p.id, row_top - content_top + comp) {
                        shift = d;
                    }
                    let wanted = scroll_to == Some(p.id.as_str()) || (line_at == Some(n) && self.unread_state.scroll); // a jump needs its row drawn
                    if !wanted && self.row_heights.culled(old, row_top, clip, margin) {
                        let h = old;
                        ui.allocate_space(vec2(1.0, (h - ui.spacing().item_spacing.y).max(0.0))); // allocate_space adds item spacing itself
                        prev = Some(p);
                        continue;
                    }
                    let (t, pt) = (when(p.create_at), prev.and_then(|q| when(q.create_at)));
                    let new_day = t.map(|d| d.date_naive()) != pt.map(|d| d.date_naive());
                    if prev.is_none() || new_day {
                        ui.add_space(8.0);
                        day_divider(ui, &t.map(|d| d.format("%a, %b %-d").to_string()).unwrap_or_default());
                        ui.add_space(8.0);
                    }
                    if line_at == Some(n) {
                        if self.unread_state.scroll {
                            // the channel opened with unread messages: start at the first one. Asked again each frame until the line is at the top
                            // (see below): rows above it are measured on the way and move it.
                            (jumped, line_at_y) = (true, Some((ui.cursor().top(), origin)));
                            ui.scroll_to_cursor_animation(Some(egui::Align::TOP), egui::style::ScrollAnimation::none());
                        }
                        #[cfg(test)]
                        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::NULL.with("t_line"), ui.cursor().top())); // the unread-line test reads it
                        new_messages_line(ui);
                        ui.add_space(4.0);
                    }
                    let grouped = !new_day && !(line_at == Some(n)) && prev.is_some_and(|q| q.user_id == p.user_id && p.create_at.saturating_sub(q.create_at) < 300_000);
                    // a stable id per post, so widget state (code-block scrolling, copy buttons) does not shift when rows are culled
                    let (open, fade) = (ui.opacity(), self.fresh.alpha(ui.ctx(), &p.id, ui.input(|i| i.time)));
                    ui.set_opacity(open * fade);
                    actions.push(ui.push_id(&p.id, |ui| draw_post(ui, p, grouped, &view, &mut ask, true)).inner);
                    ui.set_opacity(open);
                    ui.add_space(self.settings.density.gap(grouped, 14.0));
                    let h = ui.cursor().top() - row_top;
                    #[cfg(test)]
                    ui.ctx().data_mut(|d| d.get_temp_mut_or_default::<Vec<(String, f32)>>(egui::Id::NULL.with("t_rows")).push((p.id.clone(), row_top))); // the scroll-jolt test reads it
                    self.row_heights.insert(p.id.clone(), h);
                    if steady && ui.cursor().top() <= clip.top() {
                        drift += h - old; // entirely above the view
                    }
                    if first_visible.is_none() && row_top + h > clip.top() {
                        first_visible = Some((p.id.clone(), row_top - content_top + comp));
                    }
                    if scroll_to == Some(p.id.as_str()) {
                        jumped = true;
                        ui.scroll_to_rect(egui::Rect::from_x_y_ranges(ui.min_rect().x_range(), row_top..=ui.cursor().top()), Some(egui::Align::Center));
                    }
                    prev = Some(p);
                }
                if std::mem::take(&mut self.unread_state.jump) {
                    jumped = true;
                    ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
                }
                match first_visible {
                    Some((id, y)) if !jumped => self.anchor.set(&id, y),
                    _ => self.anchor.reset(), // a jump moves the view on purpose: no correction against the old place
                }
            });
            #[cfg(test)]
            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::NULL.with("t_list"), (scroll.inner_rect, scroll.state.unclamped_offset().y, scroll.content_size.y))); // the bounce test reads it
            // with a "New messages" line, a way back down once the list is not at the bottom
            let at_bottom = scroll.state.unclamped_offset().y + scroll.inner_rect.height() >= scroll.content_size.y - 8.0;
            self.list_at_bottom = at_bottom;
            if let Some((y, origin)) = line_at_y {
                // done when the line was drawn at the top (egui leaves it 4 points below), is too near the end of the list to get there, or after
                // 30 tries
                self.unread_state.seek += 1;
                if (-1.0..=6.0).contains(&(y - scroll.inner_rect.top())) || (y - origin) + scroll.inner_rect.height() >= scroll.content_size.y || self.unread_state.seek > 30 {
                    self.unread_state.scroll = false;
                } else {
                    ui.ctx().request_repaint();
                }
            }
            if shift == 0.0 {
                shift = comp; // no anchor row to compare (just after a jump): the measured rows above are the whole change
            }
            if shift.abs() > 0.5 && !at_bottom && !jumped {
                self.anchor.fix = Some((scroll.state.unclamped_offset().y + shift).max(0.0));
                ui.ctx().request_repaint();
            }
            if line_at.is_some() && !at_bottom {
                let size = vec2(120.0, 28.0);
                let rect = egui::Rect::from_min_size(egui::pos2(scroll.inner_rect.center().x - size.x / 2.0, scroll.inner_rect.bottom() - size.y - 10.0), size);
                let btn = egui::Button::new(RichText::new("Jump to latest").color(pal().on_accent).strong().size(12.5)).fill(pal().accent).corner_radius(14);
                if ui.put(rect, btn).clicked() {
                    self.unread_state.jump = true;
                    ui.ctx().request_repaint();
                }
            }
        });
        self.placed = slot.and_then(youtube::Slot::take); // where the playing card was drawn (None: its row was not drawn)
        for a in actions {
            if a.thread.is_some() {
                open_thread = a.thread;
            }
            if a.image.is_some() {
                view_image = a.image;
            }
            if a.video.is_some() {
                play_video = a.video;
            }
            if let Some((id, name, open)) = a.file {
                self.file_action(&id, &name, open);
            }
            if let Some((id, text)) = a.edit_start {
                self.begin_edit(id, text);
            }
            if a.edit_cancel {
                *self.editing.borrow_mut() = None;
            }
            if let Some((id, text)) = a.edit_save {
                self.finish_edit(id, text);
            }
            if let Some(id) = a.delete {
                self.confirm_delete = Some(id);
            }
            if let Some((post, emoji)) = a.react {
                self.toggle_reaction(post, emoji);
            }
            if let Some(post) = a.pick_reaction {
                self.picker = Some((PickFor::Reaction(post), String::new(), true));
            }
            if let Some((post, add)) = a.ack && self.begin_act(&post, "ack") {
                let me = self.my_id().to_string();
                self.cmd(Cmd::Ack { me, post, add });
            }
            if let Some(post) = a.reveal && self.begin_act(&post, "reveal") {
                self.cmd(Cmd::Reveal(post));
            }
            if let Some(post) = a.burn && self.begin_act(&post, "burn") {
                self.cmd(Cmd::Burn(post));
            }
            if let Some(post) = a.pin {
                self.toggle_pin(post);
            }
            if let Some(post) = a.save {
                self.toggle_save(post);
            }
            if let Some(post) = a.unread {
                self.mark_unread(post);
            }
            if let Some(id) = a.profile {
                self.open_profile(id);
            }
        }
        if load_older
            && self.loading_older.is_none()
            && let (Some(channel), Some(before)) = (self.current.clone(), oldest_id(&self.posts).map(String::from))
        {
            self.loading_older = Some(before.clone());
            self.post_cap = usize::MAX; // live posts must not trim the oldest one while we wait: the answer is matched to it
            self.cmd(Cmd::Older { channel, before });
        }
        if let Some(root) = open_thread {
            self.open_thread(root);
        }
        if close_thread {
            self.close_thread();
        }
        if let Some(root) = toggle_follow {
            self.toggle_follow(root);
        }
        if let Some(id) = th_id {
            if let Some(n) = th_accept.take() {
                self.comp_accept(ui.ctx(), id, n, true);
            } else if th_focus || self.comp.as_ref().is_some_and(|c| c.thread) {
                self.comp_refresh(ui.ctx(), th_word, true);
            }
        }
        if let Some(n) = thread_note {
            self.status = n.into();
        }
        if let Some((root, channel)) = thread_pick {
            self.pickers += 1;
            attach::pick(ui.ctx(), &self.attach_tx, Dest::Thread(root, channel), self.attach_gen);
        }
        if let Some((root, cap)) = earlier_replies {
            self.cmd(Cmd::Thread(root, cap));
            ui.ctx().request_repaint();
        }
        if let Some((channel, root, msg, files)) = reply {
            self.status.clear();
            if files.is_empty() && self.try_command(&channel, &root, &msg) {
                // sent as a command, not as a post
            } else {
                self.cmd(Cmd::Send { channel, root, msg, files, opts: Default::default(), send_id: 0 });
            }
        }
        for id in ask {
            self.lookup(&id);
        }
        self.lookup_dm_names();
        // presence of my direct-message partners: ask now and then (live changes arrive as events after the first answer)
        if self.now - self.presence_asked > 60.0 && !self.channels.is_empty() {
            self.presence_asked = self.now;
            let me = self.my_id().to_string();
            let ids: Vec<String> = std::iter::once(me.as_str()).chain(self.channels.iter().filter(|c| c.kind == "D").filter_map(|c| dm_other(&c.name, &me))).map(String::from).take(500).collect(); // me and 499 partners
            if !ids.is_empty() {
                self.cmd(Cmd::Statuses(ids));
            }
        }
        let (shown, played) = self.pins_ui(ui); // before the picture requests below, so what it draws is asked for in this frame
        view_image = view_image.or(shown);
        play_video = play_video.or(played);
        self.flush_lookups();
        // Ask once for each picture that is not known yet.
        // at most NEW_AVATARS a frame: the rest are asked again by the next frame (their rows still lack the picture)
        for id in std::mem::take(&mut *self.want_avatars.borrow_mut()).into_iter().take(NEW_AVATARS) {
            if let std::collections::hash_map::Entry::Vacant(e) = self.avatars.entry(id.clone()) {
                e.insert(PicState::Loading);
                self.cmd(Cmd::Media(Key::Avatar(id)));
            }
        }
        self.evict_avatars();
        self.ask_team_icons();
        for (id, want) in std::mem::take(&mut *self.want_files.borrow_mut()) {
            if let std::collections::hash_map::Entry::Vacant(e) = self.files.entry(id.clone()) {
                e.insert(PicState::Loading);
                self.file_last_drawn.insert(id.clone(), self.frame);
                self.cmd(Cmd::Media(match want {
                    Want::Video => Key::Video(id),
                    Want::Gif => Key::Gif(id),
                    Want::Picture => Key::Picture(id),
                }));
            }
        }
        for id in std::mem::take(&mut *self.seen_files.borrow_mut()) {
            self.file_last_drawn.insert(id, self.frame);
        }
        self.evict_pictures();
        for id in self.custom.tick(self.frame) {
            self.cmd(Cmd::Media(Key::Emoji(id)));
        }
        if let Some(f) = view_image {
            if !self.files.contains_key(&f.id) {
                self.want_files.borrow_mut().push((f.id.clone(), Want::Picture));
            }
            self.viewer = Some(f);
        }
        if let Some(f) = play_video {
            self.viewer = None;
            ui.ctx().memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id); // the message box must not take the space bar meant for the player
                }
            });
            self.player = Some(player::Player::new(&f));
            self.cmd(Cmd::PlayVideo(f.id));
        }
        self.show_viewer(ui);
        self.show_player(ui);
        self.show_youtube(ui);
        for url in embeds::take_retries(ui.ctx()) {
            embeds::forget(&url, &mut self.files, &mut self.preview_ok.borrow_mut()); // "Try again" on a preview picture
        }
        self.show_delete_confirm(ui);
        self.show_notif_dialog(ui);
        self.show_cat_dialog(ui);
        self.link_confirm_ui(ui);
        self.show_admin(ui);
        if let Some(mut tab) = self.settings_open {
            let before = self.settings;
            let o = settings::show(ui, &mut self.settings, &mut tab, &settings::Account { me: self.me.as_ref(), saving: self.sp.notify_busy });
            let (changed, close) = (o.changed, o.close);
            self.settings_open = if close { None } else { Some(tab) };
            if let Some((k, v)) = o.notify {
                self.patch_notify(k, &v);
            }
            if changed {
                self.write_prefs(serverprefs::diff(&before, &self.settings));
                if let Err(e) = self.config(&self.server).save() {
                    self.status = e;
                }
            }
            if changed && !self.settings.server_categories {
                if self.cats.busy() {
                    self.status = "Sidebar categories are off. Changes not yet sent to the server were dropped.".into();
                }
                self.reload_favs(); // the Favorites category no longer speaks for them: read the preference again
                self.cats.reset(); // turned off: back to the app's own grouping at once, answers still on the way are dropped
            } else if changed && !self.cats.active() {
                self.cats_request();
            }
        }
        if self.cats.active() {
            self.cats_watch_channels();
        }
        self.chan_confirm_ui(ui);
        self.team_confirm_ui(ui);
        self.show_picker(ui);

        if let Some(p) = plus_act {
            self.plus_apply(p);
        }
        if open_dm {
            self.open_dm();
        }
        if open_chans {
            self.open_chans();
        }
        if open_details {
            self.open_details();
        }
        if open_files {
            self.open_files();
        }
        if open_pinned {
            self.open_pinned();
        }
        if open_saved {
            self.open_saved();
        }
        if open_threads {
            self.open_threads();
        }
        if let (Some(archive), Some((id, name, private))) = (ask_leave, leavable) {
            self.ask_leave(id, name, private, archive);
        }
        if let Some(id) = toggle_fav {
            self.toggle_favorite(id);
        }
        if let Some(id) = toggle_muted {
            self.toggle_mute(id);
        }
        if let Some(id) = open_notif {
            self.open_notif_dialog(id);
        }
        if let Some(a) = cat_act {
            self.cats_apply(a);
        }
        if let Some(a) = row_act {
            self.row_apply(ui.ctx(), a);
        }
        if let Some(a) = sec_act {
            self.sec_apply(a);
        }
        self.drain_reads(ui.ctx());
        self.read_confirm_ui(ui);
        if toggle_alerts {
            self.alerts = !self.alerts;
            if self.alerts {
                notify::clear_failed();
            }
            if let Err(e) = self.config(&self.server).save() {
                self.status = e;
            }
        }
        if sign_out {
            self.sign_out();
            return;
        }
        if let Some(i) = pick_team {
            self.select_team(i);
        }
        if let Some(i) = ask_role {
            self.team_role_ask(i);
        }
        if let Some((i, a)) = team_menu_act {
            self.team_act(i, a);
        }
        if let Some(id) = pick_channel {
            self.open_channel(id);
        }
        self.switcher_ui(ui);
        self.search_ui(ui);
        self.about_ui(ui);
        self.chans_ui(ui);
        self.dm_ui(ui);
        self.teams_ui(ui);
        self.team_dlg_ui(ui);
        self.details_ui(ui);
        self.files_ui(ui);
        self.threads_ui(ui);
        self.profile_ui(ui);
    }
}

fn main() -> eframe::Result {
    let demo = demo::Run::from_env();
    let size = demo.as_ref().and_then(|d| d.shot.as_ref()).map_or([1280.0, 800.0], |s| [s.size.0, s.size.1]);
    let mut viewport = egui::ViewportBuilder::default().with_inner_size(size).with_min_inner_size([900.0f32.min(size[0]), 500.0f32.min(size[1])]);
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
    let inbox = ext_inbox.clone();
    let wake = Arc::new(std::sync::OnceLock::<egui::Context>::new());
    let wake2 = wake.clone();
    url_handler::install(move |u| {
        if std::env::var_os("MATTERLESS_DEBUG").is_some() {
            eprintln!("[matterless] open-URL event received ({} bytes)", u.len());
        }
        extlink::offer(&inbox, u);
        if let Some(ctx) = wake2.get() {
            ctx.request_repaint(); // wakes an idle (or hidden) app so `logic` runs
        }
    });
    let run = eframe::run_native(
        "matterless",
        opts,
        Box::new(move |cc| {
            let _ = wake.set(cc.egui_ctx.clone());
            Ok(Box::new(App::new(cc.egui_ctx.clone(), ext_inbox, demo)))
        }),
    );
    if let Some(dir) = demo_dir {
        let _ = std::fs::remove_dir_all(dir); // eframe's own state file of a demo run is not kept
    }
    run
}

#[cfg(test)]
mod tests {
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
        assert_eq!(ev_kind(&Evt::Err(String::new())), boot::Ev::Attempted);
        assert_eq!(ev_kind(&Evt::ResumeFailed { url: String::new(), error: String::new(), expired: false, pat: false, unreachable: false }), boot::Ev::Attempted);
        assert_eq!(ev_kind(&Evt::Dialog), boot::Ev::Other);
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
        let chan = |id: &str, name: &str, kind: &str| Channel { id: id.into(), display_name: name.into(), name: name.into(), kind: kind.into(), purpose: String::new(), header: String::new(), total_msg_count: 0, last_post_at: 0, delete_at: 0 };
        let list = [chan("c1", "general", "O"), chan("c2", "town-square", "O"), chan("c3", "secret", "P")];
        assert_eq!(pick_channel(Some("c3"), &list).as_deref(), Some("c3"));
        assert_eq!(pick_channel(Some("gone"), &list).as_deref(), Some("c2")); // the default channel
        assert_eq!(pick_channel(None, &list).as_deref(), Some("c2"));
        assert_eq!(pick_channel(None, &list[..1]), None);
        assert_eq!(pick_channel(None, &[]), None);
        assert_eq!(remembered_id("abc123"), "abc123");
        assert_eq!(remembered_id("../x"), "");
    }

    fn burn_app() -> App {
        let mut app = App::new(egui::Context::default(), Default::default(), Some(demo::Run::for_scene("main")));
        (app.me, app.channels) = (Some(demo::me()), demo::channels());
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
            Evt::Posts(_, v) | Evt::Older(_, _, v) => (v[0].message.clone(), v[0].metadata.files.len()),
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
        app.burns.insert("a".into(), priority::Deadline::after_ms(60_000));
        let mut e = Evt::Posts("c".into(), vec![burn_post("a", "u-ann", "secret")]);
        app.seal_event(&mut e);
        assert_eq!(text(&e).0, "secret");
        app.burned.insert("a".into());
        let mut e = Evt::Posts("c".into(), vec![burn_post("a", "u-ann", "secret")]);
        app.seal_event(&mut e);
        assert!(matches!(e, Evt::Posts(_, v) if v.is_empty()));
    }

    #[test]
    fn dropping_a_burn_post_clears_the_viewer_the_player_and_the_caches() {
        let mut app = burn_app();
        app.burns.insert("a".into(), priority::Deadline::after_ms(60_000));
        app.posts = vec![burn_post("a", "u-ann", "secret")];
        let file = app.posts[0].metadata.files[0].clone();
        app.viewer = Some(file.clone());
        app.player = Some(player::Player::new(&file));
        app.files.insert("f-1".into(), PicState::Missing);
        app.prepared.borrow_mut().insert("a".into(), (String::new(), 0, String::new()));
        app.drop_post("a".into(), String::new());
        assert!(app.posts.is_empty() && app.viewer.is_none() && app.player.is_none());
        assert!(!app.files.contains_key("f-1") && app.prepared.borrow().is_empty());
        assert!(app.burned.contains("a") && !app.burns.contains_key("a"));
        assert!(app.announce.1.starts_with("Message burned"));
        // a second drop (the live echo) announces nothing new
        app.announce = Default::default();
        app.drop_post("a".into(), String::new());
        assert!(app.announce.1.is_empty());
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
        }
        assert_eq!(files::OPEN_COPY_MAX_AGE, std::time::Duration::from_secs(3600));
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
    fn a_stale_burn_send_does_not_block_its_channel() {
        let mut app = burn_app();
        app.current = Some("c-engineering".into());
        let opts = priority::SendOpts { channel: "c-engineering".into(), burn: true, ..Default::default() };
        let old = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(61)).unwrap();
        app.in_flight_opts.insert(1, ("c-engineering".into(), opts, old));
        let blocked = |a: &App| a.current.as_ref().is_some_and(|ch| a.in_flight_opts.values().any(|(c, o, at)| c == ch && o.burn && at.elapsed() < std::time::Duration::from_secs(60)));
        assert!(!blocked(&app), "an answer that never came stops blocking after 60 s");
        app.in_flight_opts.get_mut(&1).unwrap().2 = std::time::Instant::now();
        assert!(blocked(&app));
    }

    #[test]
    fn a_burn_send_answered_as_a_normal_post_warns_and_offers_delete() {
        let mut app = burn_app();
        let burn = priority::SendOpts { channel: "c-engineering".into(), burn: true, ..Default::default() };
        let plain: Post = serde_json::from_value(serde_json::json!({"id": "n1", "user_id": "u-tj", "channel_id": "c-engineering", "message": "secret"})).unwrap();
        app.in_flight_opts.insert(7, ("c-engineering".into(), burn.clone(), std::time::Instant::now()));
        app.events.send(Evt::Posted(plain, 7));
        app.drain();
        assert!(app.status.contains("did not apply burn-on-read"));
        assert_eq!(app.unburned.as_ref().map(|(c, i)| (c.as_str(), i.as_str())), Some(("c-engineering", "n1")));
        // an honoured send says nothing
        app.status.clear();
        app.unburned = None;
        app.in_flight_opts.insert(8, ("c-engineering".into(), burn, std::time::Instant::now()));
        app.events.send(Evt::Posted(burn_post("n2", "u-tj", "x"), 8));
        app.drain();
        assert!(app.status.is_empty() && app.unburned.is_none());
        // deleting the post clears the banner
        app.unburned = Some(("c-engineering".into(), "n1".into()));
        app.drop_post("n1".into(), String::new());
        assert!(app.unburned.is_none());
    }

    #[test]
    fn each_failed_send_gets_back_its_own_settings() {
        let mut app = burn_app();
        app.current = Some("c-engineering".into());
        let burn = priority::SendOpts { channel: "c-engineering".into(), burn: true, ..Default::default() };
        let urgent = priority::SendOpts { channel: "c-engineering".into(), prio: priority::Prio { level: priority::Level::Urgent, ..Default::default() }, ..Default::default() };
        app.in_flight_opts.insert(1, ("c-engineering".into(), burn.clone(), std::time::Instant::now()));
        app.in_flight_opts.insert(2, ("c-design".into(), urgent.clone(), std::time::Instant::now()));
        let fail = |id| Evt::SendFailed { channel: if id == 1 { "c-engineering" } else { "c-design" }.into(), root: String::new(), msg: "x".into(), files: vec![], error: "no".into(), send_id: id };
        // the first failure goes back into the open box, the second (another channel) is parked for it
        app.events.send(fail(2));
        app.events.send(fail(1));
        app.drain();
        assert!(app.send_opts.burn);
        assert_eq!(app.parked_opts.get("c-design"), Some(&urgent));
        assert!(app.in_flight_opts.is_empty());
        // a post answered for one send leaves the other alone
        app.in_flight_opts.insert(3, ("c-engineering".into(), burn, std::time::Instant::now()));
        app.in_flight_opts.insert(4, ("c-engineering".into(), urgent, std::time::Instant::now()));
        app.events.send(Evt::Posted(burn_post("n", "u-tj", "x"), 3));
        app.drain();
        assert!(app.in_flight_opts.contains_key(&4) && !app.in_flight_opts.contains_key(&3));
    }

    /// Row and section menus stay shut under any window; a closed conversation leaves the categories' rows too, and a message opens it again.
    #[test]
    fn menus_wait_for_windows_and_closed_conversations_hide_in_both_groupings() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene("main")));
        (app.me, app.channels) = (Some(demo::me()), demo::channels());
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
            let (entry, rects): (f32, [egui::Rect; 4]) = ctx.data(|d| d.get_temp(icons::geom_id())).expect("the row was drawn");
            let side = 64.0; // the team rail's width: the sidebar starts there
            assert!(entry >= SIDEBAR_HEAD, "the cursor is {entry}, above the header's divider at {SIDEBAR_HEAD}");
            for (i, r) in rects.iter().enumerate() {
                assert!(r.top() >= SIDEBAR_HEAD + 8.0, "button {i} (top {}) is closer than 8 pt to the divider at {SIDEBAR_HEAD}", r.top());
                assert!(r.right() <= side + 260.0 - 8.0, "button {i} runs past the sidebar's right margin");
            }
            let (l, r) = (rects[0].left() - side, side + 260.0 - rects[3].right());
            assert!((l - r).abs() <= 1.0, "the icon group is not centred in the sidebar: left margin {l}, right margin {r}");
        }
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
                app.cats.list = crate::categories::parse(&serde_json::json!([cat("catfav", "favorites", "Favorites"), cat("catchan", "channels", "Channels"), cat("catdm", "direct_messages", "Direct Messages")]));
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
                }
                assert_eq!(app.thread.is_some(), scene == "thread", "{scene}: the thread panel");
                let seen = icons::SEEN.with(|s| s.borrow().clone());
                let get = |n: &str| seen.iter().find(|(l, _)| l == n).map(|(_, r)| *r);
                let head = ["Notifications", "Mute", "Favorite", "Pinned messages", "Files", "Details", "More actions"];
                let btns: Vec<(String, egui::Rect)> = seen.iter().filter(|(l, _)| head.contains(&l.as_str())).cloned().collect();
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
                let account_bottom = 800.0 - SIDEBAR_FOOT + 47.0;
                let foot: Vec<(String, egui::Rect)> = seen.iter().filter(|(l, _)| ["Sign out", "Settings", "Desktop alerts"].contains(&l.as_str())).cloned().collect();
                assert_eq!(foot.len(), 3, "{scene} {width}: footer buttons {foot:?}");
                assert!(foot.windows(2).all(|w| w[0].1.left() < w[1].1.left()), "footer buttons are not created left to right (Tab order)");
                for (i, (name, r)) in foot.iter().enumerate() {
                    assert_eq!((r.width(), r.height()), (28.0, 28.0), "{name}");
                    assert!(r.top() >= account_bottom && r.bottom() <= 800.0, "{scene} {width}: {name} is not in the footer's second row: {r:?}");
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
        app.caps = priority::Caps { priority: true, ack: true, persistent: true, interval_min: 5, burn: true, burn_secs: 600 };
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
                    let (rec, busy) = toggle_run(up, |a| a.send_opts = from.clone(), |a| a.send_opts = to.clone());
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
        app.caps = priority::Caps { priority: true, ack: true, persistent: true, interval_min: 5, burn: true, burn_secs: 600 };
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
