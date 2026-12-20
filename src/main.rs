// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

mod a11y;
mod about;
mod admin;
mod attach;
mod api;
mod channels;
mod details;
mod audio;
mod commands;
mod custom_status;
mod complete;
mod embeds;
mod custom_emoji;
mod desktop;
mod emoji;
mod extlink;
mod categories;
mod favorites;
mod files;
mod markdown;
mod media;
mod notify;
mod settings;
mod serverprefs;
mod notifprefs;
mod player;
mod recent;
mod searchq;
mod permalink;
mod picker;
mod format;
mod icons;
mod jumbo;
mod composer;
mod pins;
mod profile;
mod unread;
mod store;
mod teams;
mod text;
mod linkguard;
mod drafts;
mod threads;
mod video;
#[path = "video_proto.rs"]
mod video_proto;
mod webplayer;
mod youtube;
use api::*;
use attach::{Att, Dest};
use channels::{ChanAct, ChanConfirm, ChanDlg};
use custom_status::State as CStatState;
use details::{Details, Loaded};
use categories::{CatState, SideActs};
use favorites::{FavState, Section};
use files::State as FileState;
use notifprefs::NotifState;
use pins::PinState;
use threads::ThreadsState;
use profile::ProfileState;
use unread::UnreadState;
use settings::{Settings, pal};
use store::Config;
use teams::{TeamAct, TeamConfirm, TeamEvent, TeamsDlg};
use chrono::{Local, TimeZone};
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Margin, RichText, Sense, Stroke, StrokeKind, vec2};
use std::{
    collections::{HashMap, HashSet},
    error::Error,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
};

enum Cmd {
    Login { url: String, user: String, pass: String, mfa: String },
    LoginToken { url: String, token: String },
    Resume { url: String, token: String, pat: bool },
    Logout,
    Channels(String),
    Posts(String),
    /// `files` are all uploaded already (their ids go with the post).
    Send { channel: String, root: String, msg: String, files: Vec<Att> },
    /// Upload one attached file now (spec 062): `uid` names it in the answers.
    Upload { uid: u64, attempt: u32, channel: String, path: std::path::PathBuf, name: String },
    Thread(String),
    Older { channel: String, before: String },
    Media(Key),
    /// Fetch the whole video (or take it from the cache) for the player.
    PlayVideo(String),
    EditPost { id: String, message: String },
    DeletePost(String),
    /// Add or remove my reaction.
    React { reaction: Reaction, add: bool },
    Users(Vec<String>),
    Read(String),
    /// Make this message and the newer ones unread for me (my id, post id, its channel).
    SetUnread { me: String, id: String, channel: String },
    /// Tell the server I am typing in this channel.
    Typing(String),
    /// People (`@`) or channels (`~`) matching `prefix` for the message box; `seq` tells the answer apart from older ones.
    Complete { seq: u64, kind: complete::Kind, team: String, channel: String, prefix: String },
    /// Ask for the presence of these people.
    Statuses(Vec<String>),
    /// Set my own presence (my id, "online" / "away" / "dnd" / "offline").
    SetStatus(String, String),
    /// Do Not Disturb (my id, end in unix seconds or None), spec 051.
    SetDnd(String, Option<i64>),
    /// Set my custom status (the request body, and the emoji and text for "recent"), then read me again.
    SetCustom(serde_json::Value),
    ClearCustom,
    Search(String),
    /// Pin (`true`) or unpin a message.
    Pin { id: String, pin: bool },
    /// Save or unsave a message for me (my id, post id, on).
    Flag { me: String, id: String, on: bool },
    /// Which channel a message is in (for a jump to it).
    Resolve(String),
    /// The pinned messages of a channel.
    PinnedList(String),
    /// My saved messages in a team.
    SavedList(String),
    /// Unread counts of every team; my teams read again; the open teams I could join; join or leave a team (spec 053).
    TeamUnread,
    TeamsRefresh,
    BrowseTeams,
    JoinTeam { team: String, user: String },
    LeaveTeam { team: String, user: String },
    /// The ids of my saved messages.
    Flags,
    /// Read my roles and what they allow in the Admin console (the number of the sign-in that asked).
    AdminAccess(u64),
    /// Favorite or unfavorite a channel (my id, channel id, on).
    Favorite { me: String, id: String, on: bool },
    /// Mute or unmute a channel (channel id, on).
    Mute { id: String, on: bool },
    /// Save my notification settings for a channel (`prev` is what to show again if the server refuses).
    NotifyProps { id: String, body: serde_json::Value, prev: notify::ChannelProps },
    /// My notification settings for one channel, asked before its dialog shows them.
    NotifyLoad(String),
    /// The ids of my favorite channels.
    Favs,
    /// All my preferences (spec 059).
    Prefs,
    /// Write preferences of one category.
    PrefsPut { me: String, cat: &'static str, items: Vec<serverprefs::Item> },
    /// Save my notification settings (the whole `notify_props`).
    NotifyPatch { key: String, value: String, epoch: u64 },
    /// My sidebar categories in a team (my id, team id).
    Cats { me: String, team: String, life: u64 },
    /// Change my sidebar categories (own thread, own result event).
    CatWrite { me: String, team: String, op: categories::CatOp, life: u64 },
    /// My recently used emoji / store them (best effort, own threads).
    Recent,
    SaveRecent(String, String),
    /// Search messages: team id, the terms as typed, whether to search all teams and archived channels, and the page (from 0).
    SearchPosts { team: String, terms: String, all: bool, page: u32 },
    /// People for `from:` suggestions: best effort, an error is not shown.
    SuggestPeople(String),
    Dm(String),
    /// A person's full profile for the card.
    Profile(String),
    /// Open a direct message from the profile card (failures go to the card).
    Direct(String),
    /// Change my own profile (the body has only the changed fields).
    PatchMe(serde_json::Value),
    BrowseChannels { team: String, term: String },
    Join { team: String, id: String },
    CreateChannel { team: String, name: String, display: String, purpose: String, private: bool },
    Leave { team: String, id: String },
    Archive { team: String, id: String },
    /// Open a group message with these people (2 to 7 besides me).
    Group(Vec<String>),
    /// Load the details window of a channel (channel id, request number).
    Details { id: String, seq: u64 },
    /// Change a channel's header and/or purpose (the patch body).
    Patch { id: String, win: u64, body: serde_json::Value },
    Privacy { id: String, win: u64, private: bool },
    ArchivedChannels { team: String, seq: u64 },
    Restore { team: String, id: String, win: u64 },
    AddMember { channel: String, win: u64, user: Me },
    RemoveMember { channel: String, win: u64, user: Me },
    /// The slash commands of a team (best effort).
    CommandList(String),
    /// Collapsed reply threads (spec 035), each on its own thread: a page of the threads I follow (request number, `before` thread id or "").
    ThreadsList { team: String, seq: u64, before: String },
    /// Whether I follow a thread.
    ThreadInfo { team: String, id: String },
    ThreadFollow { team: String, id: String, on: bool },
    ThreadRead { team: String, id: String, at: i64 },
    ThreadsReadAll(String),
    /// Run a slash command typed in a channel or a thread (`root` is "" in a channel).
    Command { team: String, channel: String, root: String, command: String },
    /// Read the server's custom emoji list (once per session; again when the picker finds it failed).
    CustomEmoji,
    /// Download a file (into `dir`, else Downloads) under a safe name; `open` says the caller opens it afterwards.
    SaveFile { id: String, name: String, dir: Option<std::path::PathBuf>, open: bool, life: u64 },
    /// One page of the files of a channel.
    ChannelFiles { team: String, channel: String, name: String, page: u32, seq: u64 },
}

enum Evt {
    Session { server: String, token: String },
    /// A saved token was rejected (`expired`) or could not be tried (offline etc.).
    ResumeFailed { url: String, error: String, expired: bool, pat: bool },
    /// The server accepted nothing: give the text back so it is not lost.
    SendFailed { channel: String, root: String, msg: String, files: Vec<Att>, error: String },
    /// An attached file reached the server (its id) or did not (why).
    Uploaded { uid: u64, attempt: u32, result: Result<String, String> },
    /// The thumbnail of an attached picture.
    Thumb { uid: u64, image: media::Rgba },
    ThreadPosts(String, Vec<Post>),
    ThreadFailed(String, String),
    /// A decoded profile picture (None: could not be fetched or decoded).
    Picture(Key, Option<media::Rgba>),
    /// An animated GIF decoded (or not: then the still preview is asked for instead).
    Animation(String, Result<media::Animation, String>),
    /// An animated custom emoji (by emoji id).
    EmojiAnim(String, media::Animation),
    /// The whole file of the video in the player (or why it could not be fetched).
    VideoBytes(String, Result<Arc<Vec<u8>>, String>),
    /// A video's poster frame and length (the length is sent first, the poster follows as `Picture`).
    VideoLength(String, i64),
    /// The server's custom emoji list, or the server's reason it could not be read.
    CustomEmoji(Result<Vec<custom_emoji::Emoji>, String>),
    /// A post changed text (our own edit, or anyone's, live).
    PostEdited(Post),
    /// (post id, thread root id or "" when not known)
    PostDeleted(String, String),
    EditFailed { id: String, message: String, error: String },
    /// Someone (maybe me) added (`true`) or removed a reaction.
    ReactionChanged(bool, Reaction),
    /// My recently used emoji from the server.
    Recent(Vec<(String, u32)>),
    /// The server refused my status change.
    StatusFailed(String),
    /// A custom status set or cleared: me as the server has it now, or the reason it refused.
    CustomDone { result: Result<Option<Me>, String>, set: Option<serde_json::Value> },
    /// Presence answers and live changes: (user id, status text).
    Statuses(Vec<(String, String, Option<i64>)>),
    /// A live user update carrying `props`: (user id, custom status).
    UserProps(String, Option<custom_status::CustomStatus>),
    /// Someone is typing in a channel (channel id, user id, when the event arrived).
    Typing(String, String, std::time::Instant),
    ReactionFailed { reaction: Reaction, add: bool, error: String },
    /// A reaction request was accepted by the server.
    ReactionDone(Reaction),
    /// (channel, the post id the page was requested before, posts)
    Older(String, String, Vec<Post>),
    OlderFailed(String, String, String),
    /// The WebSocket came back after a gap: refetch what may have been missed.
    Resync,
    /// The live connection was refused by the server: the session is over.
    SessionEnded,
    /// Live connection attempts in a row that failed (0 = it is up).
    Retry(u32),
    /// A desktop notification was clicked: open this channel and bring the window forward.
    OpenChannel { user: String, channel: String },
    /// A batch of name lookups failed (offline, timeout): ask again later.
    NamesFailed(Vec<String>),
    Me(Me),
    AdminAccess { epoch: u64, result: Result<admin::Access, String> },
    Teams(Vec<Team>),
    TeamUnread(HashMap<String, (i64, i64)>),
    TeamsNow(Vec<Team>, Option<String>),
    TeamsFailed(String),
    TeamBrowse(Result<Vec<teams::JoinRow>, String>),
    TeamDone { act: TeamAct, team: String, result: Result<(), String> },
    TeamEvent(TeamEvent),
    Channels(String, Vec<Channel>),
    Members(String, Vec<Member>),
    /// A channel was marked read: where my read mark stood before (None if the server did not say).
    Viewed(String, Option<i64>),
    /// My read mark of a channel moved back (live, from any device).
    UnreadAt(String, UnreadAt),
    /// "Mark as unread" ended: (post id, channel, where the read mark stands now or the server's reason).
    UnreadResult { id: String, channel: String, result: Result<UnreadAt, String> },
    People(String, Vec<Me>),
    /// A pin or unpin request ended: `error` is the server's reason when it was refused.
    PinResult { id: String, pin: bool, error: Option<String> },
    FlagResult { id: String, on: bool, error: Option<String> },
    /// The message a jump asked for, or the server's reason.
    Resolved { post: String, result: Result<Post, String> },
    PinnedList { channel: String, result: Result<Vec<Post>, String> },
    /// A save or open of a file ended: the path it got, or the reason.
    Saved { id: String, life: u64, name: String, open: bool, result: Result<std::path::PathBuf, String> },
    ChannelFiles { channel: String, page: u32, seq: u64, result: Result<files::Page, String> },
    SavedList { team: String, result: Result<Vec<Post>, String> },
    Flags(Result<Vec<String>, String>),
    Prefs(Result<Vec<serde_json::Value>, String>),
    PrefsPut { cat: &'static str, items: Vec<serverprefs::Item>, error: Option<String> },
    NotifyPatched { epoch: u64, result: Result<api::Me, String> },
    /// A favorite or mute request ended: `error` is the server's reason when it was refused.
    FavoriteResult { id: String, on: bool, error: Option<String> },
    MuteResult { id: String, on: bool, error: Option<String> },
    NotifyResult { id: String, prev: notify::ChannelProps, error: Option<String> },
    NotifyLoaded { id: String, result: Result<notify::ChannelProps, String> },
    Favs(Result<Vec<String>, String>),
    /// My sidebar categories of a team, or why they could not be read (the sidebar then keeps its own grouping).
    Cats { team: String, life: u64, result: Result<categories::Fetched, String> },
    /// A category change ended.
    CatDone { team: String, life: u64, error: Option<String> },
    /// A category event arrived on the live connection for this team.
    CatsStale(String),
    /// Message search answer for these terms.
    SuggestedPeople(String, Vec<Me>),
    /// The server's answer to `Cmd::Complete`: rows (insert, label) for people in the channel / channels, and for people outside it. Empty when it failed.
    Completed { seq: u64, first: Vec<(String, String)>, second: Vec<(String, String)> },
    SearchResults { team: String, terms: String, all: bool, page: u32, result: Result<(Vec<Post>, bool), String> },
    /// Public channels of `team` matching `term` ("" = the list), for the browse window.
    Browse { team: String, term: String, result: Result<Vec<Channel>, String> },
    /// A join/create/leave/archive/group request finished: the channel (join, create, group) or nothing (leave, archive).
    ChanDone { team: String, act: ChanAct, id: String, result: Result<Option<Channel>, String> },
    /// The details window's channel and members (or the server's reason), for the request with this number.
    Details { id: String, seq: u64, result: Result<Loaded, String> },
    Patched { id: String, win: u64, result: Result<Channel, String> },
    Converted { id: String, win: u64, result: Result<Channel, String> },
    Archived { team: String, seq: u64, result: Result<Vec<Channel>, String> },
    Restored { team: String, id: String, win: u64, result: Result<Channel, String> },
    ChannelsStale,
    /// An add (`true`) or remove of a channel member ended: `error` is the server's reason when it was refused.
    MemberDone { channel: String, win: u64, user: Me, add: bool, error: Option<String> },
    Dm(Channel),
    /// A profile card's answer (user id, the user or the server's reason).
    Profile { id: String, result: Result<Me, String> },
    ProfileDmFailed { id: String, error: String },
    /// My own profile save ended (the updated user or the server's reason).
    MyProfile(Result<Me, String>),
    CommandList(String, Vec<commands::Command>),
    /// A page of followed threads for the request with this number (or the server's reason).
    ThreadsList { team: String, seq: u64, before: String, result: Result<threads::Page, String> },
    /// Whether I follow a thread (None: could not tell).
    ThreadInfo { team: String, id: String, following: Option<bool> },
    /// A follow / read request ended: `error` is the server's reason when it was refused.
    ThreadDone { team: String, act: threads::Act, id: String, error: Option<String> },
    /// A live event says some followed thread changed.
    ThreadsStale,
    /// A command ran: (team, channel, its trigger, what the server answered).
    CommandDone(String, String, String, commands::Outcome),
    /// The server wants to show a dialog.
    Dialog,
    Posts(String, Vec<Post>),
    Posted(Post),
    /// A post from the live connection, with its channel type.
    PostedLive(Post, String),
    Names(Vec<(String, String)>),
    Err(String),
}

#[derive(Clone)]
struct Out(Sender<Evt>, egui::Context, Option<Arc<AtomicBool>>);

impl Out {
    fn send(&self, e: Evt) {
        if self.2.as_ref().is_some_and(|stop| stop.load(Ordering::Relaxed)) {
            return; // the session that asked has ended: a late answer must not reach the next one
        }
        let _ = self.0.send(e);
        self.1.request_repaint();
    }

    /// The same channel, but silent once `stop` is set (the session was signed out).
    fn gated(&self, stop: &Arc<AtomicBool>) -> Out {
        Out(self.0.clone(), self.1.clone(), Some(stop.clone()))
    }
}

/// Start of the message shown for a rejected personal access token (also how a resume tells "rejected" from "network error").
const TOKEN_REJECTED: &str = "Token rejected";

struct Session {
    client: Client,
    stop: Arc<AtomicBool>,
    /// Signed in with a personal access token: it belongs to the user's account, so never log it out on the server.
    pat: bool,
    /// Pictures are fetched and decoded on their own threads (avatars on one, attached pictures on the other) so they never delay sends or
    /// reads, and a slow picture never holds up the avatars.
    media: Sender<Key>,
    media_pictures: Sender<Key>,
    /// Pictures straight from other sites: their own small pool, so a slow site never holds up avatars, attachments and emoji.
    media_direct: Sender<Key>,
    /// Videos are big downloads and slow decodes: their own thread, so pictures never wait behind them.
    media_video: Sender<Key>,
    /// Custom emoji pictures: small, and never queued behind big pictures.
    media_emoji: Sender<Key>,
    /// The video the player wants (it must not wait behind posters).
    play_video: Sender<String>,
}

fn worker(rx: Receiver<Cmd>, out: Out) {
    let mut sess = None;
    for cmd in rx {
        if let Err(e) = handle(cmd, &mut sess, &out) {
            out.send(Evt::Err(e.to_string()));
        }
    }
}

fn stop_session(sess: &mut Option<Session>) {
    if let Some(s) = sess.take() {
        s.stop.store(true, Ordering::Relaxed);
        if !s.pat {
            let _ = s.client.logout(); // best effort: if offline, the token simply stays valid until it expires
        }
    }
}

/// The last few whole videos downloaded (a poster needs the whole file, and so does the player): clicking play on a video whose poster was
/// just made needs no second download. Bounded: a video is at most `video::MAX_PREVIEW_BYTES`.
type VideoCache = Arc<std::sync::Mutex<std::collections::VecDeque<(String, Arc<Vec<u8>>)>>>;
const VIDEO_CACHE_LEN: usize = 2;

/// Keep `bytes` for `id` (the newest `VIDEO_CACHE_LEN` are kept) and hand back the shared copy.
fn cache_video(cache: &VideoCache, id: &str, bytes: &[u8]) -> Arc<Vec<u8>> {
    let b = Arc::new(bytes.to_vec());
    let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
    c.retain(|(i, _)| i != id);
    c.push_back((id.to_string(), b.clone()));
    while c.len() > VIDEO_CACHE_LEN {
        c.pop_front();
    }
    b
}

/// A thread that fetches the whole video for the player. Only the newest request matters: a click on another video while this one is
/// still downloading replaces it.
fn spawn_play_thread(c: Client, out: Out, stop: Arc<AtomicBool>, cache: VideoCache) -> Sender<String> {
    let (tx, rx) = channel::<String>();
    thread::spawn(move || {
        while let Ok(mut id) = rx.recv() {
            while let Ok(newer) = rx.try_recv() {
                id = newer;
            }
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let hit = cache.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(i, _)| *i == id).map(|(_, b)| b.clone());
            let bytes = match hit {
                Some(b) => Ok(b),
                None => c.file_bytes(&id, video::MAX_PREVIEW_BYTES).map(|b| cache_video(&cache, &id, &b)).map_err(|e| e.to_string()),
            };
            if !stop.load(Ordering::Relaxed) {
                out.send(Evt::VideoBytes(id, bytes));
            }
        }
    });
    tx
}

/// At most `DIRECT_FETCHES` pictures are fetched at once from other sites (no token, 8 s each, see `api::direct_image`).
const DIRECT_FETCHES: usize = 3;

fn spawn_direct_pool(out: Out, stop: Arc<AtomicBool>) -> Sender<Key> {
    let (tx, rx) = channel::<Key>();
    let rx = Arc::new(std::sync::Mutex::new(rx));
    for _ in 0..DIRECT_FETCHES {
        let (rx, out, stop) = (rx.clone(), out.clone(), stop.clone());
        thread::spawn(move || {
            loop {
                let next = rx.lock().unwrap_or_else(std::sync::PoisonError::into_inner).recv(); // (the lock is held only while waiting for the next key)
                let Ok(key) = next else { break };
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let Key::Picture(id) = &key else { continue };
                let Some(url) = embeds::direct_target(id) else { continue };
                // a panic anywhere in fetch or decode is a failed picture, not a dead worker
                let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match api::direct_image(url) {
                    Ok(bytes) => media::decode_picture(&bytes).map_err(|e| format!("the answer ({} bytes) could not be read as a picture: {e}", bytes.len())),
                    Err(e) => Err(e.to_string()),
                }));
                let picture = match done {
                    Ok(Ok(p)) => Some(p),
                    Ok(Err(e)) => {
                        embeds::note_failure(id, &e);
                        None
                    }
                    Err(_) => {
                        embeds::note_failure(id, "the picture reader crashed on this file");
                        None
                    }
                };
                if !stop.load(Ordering::Relaxed) {
                    out.send(Evt::Picture(key, picture));
                }
            }
        });
    }
    tx
}

/// A thread that fetches and decodes pictures one at a time. Any failure (network, status, size, format, decoder limits) just means "no
/// picture": the initials or file line stay. One retry for a network hiccup (not for a 4xx, which answers the same way again); a decoder
/// panic (a bug in a library) counts as a failed picture, not a dead thread.
fn spawn_media_thread(c: Client, out: Out, stop: Arc<AtomicBool>, cache: VideoCache) -> Sender<Key> {
    let (tx, rx) = channel::<Key>();
    thread::spawn(move || {
        for key in rx {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            if let Key::Emoji(id) = &key {
                // a custom emoji: still or animated (GIF, WebP); a failure says why (the picker's hover text)
                let fetched = c.emoji_image(id).or_else(|e| {
                    if is_client_error(e.as_ref()) || is_unauthorized(e.as_ref()) {
                        return Err(e);
                    }
                    thread::sleep(std::time::Duration::from_secs(1));
                    c.emoji_image(id)
                });
                let result = fetched.map_err(|e| e.to_string()).and_then(|b| {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| media::decode_emoji(&b).map_err(|e| format!("the answer ({} bytes) could not be read as a picture: {e}", b.len()))))
                        .unwrap_or_else(|_| Err("the picture reader crashed on this file".into()))
                });
                if !stop.load(Ordering::Relaxed) {
                    match result {
                        Ok(media::EmojiPicture::Still(p)) => out.send(Evt::Picture(key.clone(), Some(p))),
                        Ok(media::EmojiPicture::Animated(a)) => out.send(Evt::EmojiAnim(id.clone(), a)),
                        Err(e) => {
                            embeds::note_failure(&format!("emoji:{id}"), &e);
                            out.send(Evt::Picture(key.clone(), None));
                        }
                    }
                }
                continue;
            }
            if let Key::Gif(id) = &key {
                // the original file, all frames; any failure falls back to the still preview (see `Evt::Animation`)
                let anim = c
                    .file_bytes(id, media::GIF_MAX_BYTES)
                    .map_err(|e| format!("download failed: {e}"))
                    .and_then(|b| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| media::decode_gif(&b))).unwrap_or_else(|_| Err("the decoder crashed".into())));
                if !stop.load(Ordering::Relaxed) {
                    out.send(Evt::Animation(id.clone(), anim));
                }
                continue;
            }
            let fetch = |key: &Key| match key {
                Key::Avatar(id) => c.avatar(id),
                Key::Picture(id) => match embeds::target_of(id) {
                    Some(url) => c.proxied_image(url), // a link preview picture: through the server's image proxy (direct loads go to `spawn_direct_pool`)
                    None => c.file_preview(id),
                },
                Key::Emoji(_) => unreachable!("handled above"),
                Key::Video(id) => c.file_bytes(id, video::MAX_PREVIEW_BYTES),
                Key::Gif(_) => unreachable!("handled above"),
            };
            let fetched = fetch(&key).or_else(|e| {
                if matches!(key, Key::Video(_)) || matches!(&key, Key::Picture(id) if embeds::is_link_key(id)) || is_client_error(e.as_ref()) || is_unauthorized(e.as_ref()) { // a second 30 MB download is not worth it
                    return Err(e);
                }
                thread::sleep(std::time::Duration::from_secs(1));
                fetch(&key)
            });
            let decode = |bytes: &[u8]| match &key {
                Key::Avatar(_) => media::decode_avatar(bytes),
                Key::Picture(_) => media::decode_picture(bytes),
                Key::Gif(_) => unreachable!("handled above"),
                Key::Emoji(_) => unreachable!("handled above"),
                Key::Video(id) => match video::poster(cache_video(&cache, id, bytes)) {
                    Ok(p) => {
                        out.send(Evt::VideoLength(id.clone(), p.duration_ms));
                        Ok(p.picture)
                    }
                    Err(e) => Err(e),
                },
            };
            // a link preview picture that fails says why (shown on the card: the owner's server may have its image proxy off)
            let link_key = match &key {
                Key::Picture(id) if embeds::is_link_key(id) => Some(id.clone()),
                Key::Emoji(id) => Some(format!("emoji:{id}")), // (the picker shows why a custom emoji has no picture)
                _ => None,
            };
            let picture = match fetched {
                Ok(bytes) => match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decode(&bytes))) {
                    Ok(Ok(p)) => Some(p),
                    Ok(Err(e)) => {
                        if let Some(k) = &link_key {
                            embeds::note_failure(k, &format!("the answer ({} bytes) could not be read as a picture: {e}", bytes.len()));
                        }
                        None
                    }
                    Err(_) => {
                        if let Some(k) = &link_key {
                            embeds::note_failure(k, "the picture reader crashed on this file");
                        }
                        None
                    }
                },
                Err(e) => {
                    if let Some(k) = &link_key {
                        embeds::note_failure(k, &e.to_string());
                    }
                    None
                }
            };
            if !stop.load(Ordering::Relaxed) {
                out.send(Evt::Picture(key, picture));
            }
        }
    });
    tx
}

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

/// Load the account, then start the live connection. Fails on an expired token before anything is shown.
fn start(c: Client, revoke_on_failure: bool, pat: bool, sess: &mut Option<Session>, out: &Out) -> Result<(), Box<dyn Error>> {
    let r = start_inner(c.clone(), pat, sess, out);
    // For a fresh login, don't leave a live token on the server when we could not finish signing in.
    // Never for a resumed token: a network blip must not destroy a session that is still valid.
    if r.is_err() && revoke_on_failure {
        let _ = c.logout();
    }
    r
}

fn start_inner(c: Client, pat: bool, sess: &mut Option<Session>, out: &Out) -> Result<(), Box<dyn Error>> {
    stop_session(sess); // a second login must not leave the first session's socket running
    let me = c.me().map_err(|e| -> Box<dyn Error> {
        if pat && is_unauthorized(e.as_ref()) {
            format!("{TOKEN_REJECTED}: it may be wrong or revoked, or your administrator may have turned personal access tokens off.").into()
        } else {
            e
        }
    })?;
    out.send(Evt::Me(me));
    out.send(Evt::Teams(teams::order(c.teams()?, &c.teams_order().unwrap_or_default())));
    embeds::set_no_proxy(c.no_image_proxy());
    let stop = Arc::new(AtomicBool::new(false));
    let (c2, o2, s2) = (c.clone(), out.clone(), stop.clone());
    thread::spawn(move || {
        let gate = s2.clone();
        ws_loop(c2, s2, move |e| {
            if gate.load(Ordering::Relaxed) {
                return; // this session was stopped: its late events must not touch the next one
            }
            match e {
                WsEvent::Post(p, kind) => o2.send(Evt::PostedLive(*p, kind)),
                WsEvent::PostEdited(p) => o2.send(Evt::PostEdited(*p)),
                WsEvent::PostDeleted(id, root) => o2.send(Evt::PostDeleted(id, root)),
                WsEvent::Reaction(add, r) => o2.send(Evt::ReactionChanged(add, r)),
                WsEvent::Status(u, s, e) => o2.send(Evt::Statuses(vec![(u, s, e)])),
                WsEvent::UserProps(u, c) => o2.send(Evt::UserProps(u, c)),
                WsEvent::Unread(c, at) => o2.send(Evt::UnreadAt(c, at)),
                WsEvent::Typing(c, u) => o2.send(Evt::Typing(c, u, std::time::Instant::now())),
                WsEvent::Dialog => o2.send(Evt::Dialog),
                WsEvent::Threads => o2.send(Evt::ThreadsStale),
                WsEvent::Team(t) => o2.send(Evt::TeamEvent(t)),
                WsEvent::ChannelChanged => o2.send(Evt::ChannelsStale),
                WsEvent::Categories(t) => o2.send(Evt::CatsStale(t)),
                WsEvent::Reconnected => o2.send(Evt::Resync),
                WsEvent::AuthFailed => o2.send(Evt::SessionEnded),
                WsEvent::Connected => o2.send(Evt::Retry(0)),
                WsEvent::Retry(n) => o2.send(Evt::Retry(n)),
            }
        })
    });
    out.send(Evt::Session { server: c.base().to_string(), token: c.token().to_string() });
    // Avatars are small and many; attached pictures are big and slow. Separate threads so a slow picture never holds up the avatars.
    let cache = VideoCache::default();
    let media = spawn_media_thread(c.clone(), out.clone(), stop.clone(), cache.clone());
    let media_pictures = spawn_media_thread(c.clone(), out.clone(), stop.clone(), cache.clone());
    let media_direct = spawn_direct_pool(out.clone(), stop.clone());
    let media_video = spawn_media_thread(c.clone(), out.clone(), stop.clone(), cache.clone());
    let media_emoji = spawn_media_thread(c.clone(), out.clone(), stop.clone(), cache.clone());
    let play_video = spawn_play_thread(c.clone(), out.clone(), stop.clone(), cache);
    *sess = Some(Session { client: c, stop, pat, media, media_pictures, media_direct, media_video, media_emoji, play_video });
    Ok(())
}

fn handle(cmd: Cmd, sess: &mut Option<Session>, out: &Out) -> Result<(), Box<dyn Error>> {
    match cmd {
        Cmd::Login { url, user, pass, mfa } => return start(Client::login(&url, &user, &pass, &mfa)?, true, false, sess, out),
        Cmd::LoginToken { url, token } => {
            let token = token.trim();
            if token.is_empty() {
                return Err("Enter your personal access token.".into());
            }
            if token.chars().any(char::is_whitespace) {
                return Err("A token has no spaces or line breaks: check what you pasted.".into());
            }
            return start(Client::from_token(&url, token)?, false, true, sess, out);
        }
        Cmd::Resume { url, token, pat } => {
            if let Err(e) = Client::from_token(&url, &token).and_then(|c| start(c, false, pat, sess, out)) {
                let expired = is_unauthorized(e.as_ref()) || (pat && e.to_string().starts_with(TOKEN_REJECTED));
                out.send(Evt::ResumeFailed { url, pat, expired, error: e.to_string() });
            }
            return Ok(());
        }
        Cmd::Logout => {
            stop_session(sess);
            return Ok(());
        }
        // an upload asked for without a session still gets its answer, or its card would wait for ever
        Cmd::Upload { uid, attempt, .. } if sess.is_none() => {
            drop(attach::Slot);
            out.send(Evt::Uploaded { uid, attempt, result: Err("not signed in".into()) });
            return Ok(());
        }
        _ => {}
    }
    let session = sess.as_ref().ok_or("not logged in")?;
    let c = &session.client;
    // everything below answers through a gate that closes at sign-out, so the answers of background threads that outlive the session
    // (uploads, presence, browsing...) are dropped instead of reaching the next sign-in
    let gated = out.gated(&session.stop);
    let out = &gated;
    let stop = session.stop.clone();
    match cmd {
        Cmd::Media(key) => {
            let queue = match key {
                Key::Avatar(_) => &session.media,
                Key::Picture(ref id) if embeds::direct_target(id).is_some() => &session.media_direct,
                Key::Picture(_) | Key::Gif(_) => &session.media_pictures,
                Key::Video(_) => &session.media_video,
                Key::Emoji(_) => &session.media_emoji,
            };
            let _ = queue.send(key);
        }
        Cmd::PlayVideo(id) => {
            let _ = session.play_video.send(id);
        }
        Cmd::EditPost { id, message } => match c.edit_post(&id, &message) {
            Ok(p) => out.send(Evt::PostEdited(p)),
            Err(e) => out.send(Evt::EditFailed { id, message, error: e.to_string() }),
        },
        Cmd::React { reaction, add } => {
            let done = if add { c.add_reaction(&reaction.user_id, &reaction.post_id, &reaction.emoji_name) } else { c.remove_reaction(&reaction.user_id, &reaction.post_id, &reaction.emoji_name) };
            match done {
                Ok(()) => out.send(Evt::ReactionDone(reaction)),
                Err(e) => out.send(Evt::ReactionFailed { reaction, add, error: e.to_string() }),
            }
        }
        Cmd::DeletePost(id) => match c.delete_post(&id) {
            Ok(()) => out.send(Evt::PostDeleted(id, String::new())),
            Err(e) => out.send(Evt::Err(format!("Could not delete the message: {e}"))),
        },
        Cmd::Channels(t) => {
            out.send(Evt::Channels(t.clone(), c.channels(&t)?));
            out.send(Evt::Members(t.clone(), c.members(&t)?));
        }
        Cmd::Read(ch) => out.send(Evt::Viewed(ch.clone(), c.mark_read(&ch)?)),
        // user-triggered: its own thread and its own failure event (a refusal must not reset the busy flags of a send or a page load)
        Cmd::SetUnread { me, id, channel } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let result = c.set_unread(&me, &id).map_err(|e| e.to_string());
                out.send(Evt::UnreadResult { id, channel, result });
            });
        }
        Cmd::SetStatus(me, status) => {
            // not through `?`: a refused status must not reset the busy flags of a send or a page load that is in flight
            if let Err(e) = c.set_status(&me, &status) {
                out.send(Evt::StatusFailed(e.to_string()));
            }
        }
        Cmd::SetDnd(me, end) => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                if let Err(e) = c.set_dnd(&me, end) {
                    out.send(Evt::StatusFailed(e.to_string()));
                }
            });
        }
        Cmd::AdminAccess(epoch) => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || out.send(Evt::AdminAccess { epoch, result: admin::load_access(&c) }));
        }
        Cmd::SetCustom(body) => {
            let (c, out) = (c.clone(), out.clone());
            // the PUT is the success signal; reading me again is a bonus
            thread::spawn(move || out.send(Evt::CustomDone { result: c.set_custom(Some(body.clone())).map(|_| c.me().ok()).map_err(|e| e.to_string()), set: Some(body) }));
        }
        Cmd::ClearCustom => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || out.send(Evt::CustomDone { result: c.set_custom(None).map(|_| c.me().ok()).map_err(|e| e.to_string()), set: None }));
        }
        Cmd::Statuses(ids) => {
            // best effort, on its own thread: a failure must neither show an error nor cancel a real action, nor wait behind an upload
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let s = c.statuses(&ids);
                if !s.is_empty() {
                    out.send(Evt::Statuses(s));
                }
            });
        }
        Cmd::Typing(ch) => {
            // best effort, and on its own thread so a slow server cannot hold up real work
            let c = c.clone();
            thread::spawn(move || {
                let _ = c.typing(&ch);
            });
        }
        // its own thread (one request per pause in typing must not queue behind sends and page loads); a failure just shows no people
        Cmd::Search(q) => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                if let Ok(users) = c.search_users(&q) {
                    out.send(Evt::People(q, users));
                }
            });
        }
        // its own thread, best effort: a failure just leaves the local suggestions
        Cmd::Complete { seq, kind, team, channel, prefix } => {
            let (c, out) = (c.clone(), out.clone());
            // at most 2 at once; a request over that is answered empty at once (the next pause in typing asks again for the newer word)
            static BUSY: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            struct Slot;
            impl Drop for Slot {
                fn drop(&mut self) {
                    BUSY.fetch_sub(1, Ordering::SeqCst);
                }
            }
            if BUSY.fetch_add(1, Ordering::SeqCst) >= 2 {
                BUSY.fetch_sub(1, Ordering::SeqCst);
                out.send(Evt::Completed { seq, first: Vec::new(), second: Vec::new() });
                return Ok(());
            }
            thread::spawn(move || {
                let _slot = Slot;
                let people = |l: Vec<Me>| l.iter().filter_map(|u| complete::person_item(&u.username, &format!("{} {}", u.first_name, u.last_name))).collect::<Vec<_>>();
                let (first, second) = match kind {
                    complete::Kind::Mention => c.autocomplete_users(&team, &channel, &prefix).map(|(a, b)| (people(a), people(b))),
                    complete::Kind::Channel => c.autocomplete_channels(&team, &prefix).map(|l| (l.iter().filter_map(|ch| complete::channel_item(&ch.name, &ch.display_name)).collect(), Vec::new())),
                    _ => Ok(Default::default()),
                }
                .unwrap_or_default();
                out.send(Evt::Completed { seq, first, second });
            });
        }
        Cmd::SuggestPeople(prefix) => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let users = c.suggest_users(&prefix).unwrap_or_default();
                out.send(Evt::SuggestedPeople(prefix, users));
            });
        }
        // user-triggered and possibly slow: its own thread and its own result event
        Cmd::SearchPosts { team, terms, all, page } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let result = c.search_posts(if all { None } else { Some(&team) }, &terms, page, all).map_err(|e| e.to_string());
                out.send(Evt::SearchResults { team, terms, all, page, result });
            });
        }
        // pins and saves: user-triggered and possibly slow, so on their own threads with their own failure events (a refusal must
        // never reset the busy flags of a send or a page load that is in flight, nor wait behind an upload)
        Cmd::Pin { id, pin } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let error = c.pin_post(&id, pin).err().map(|e| e.to_string());
                out.send(Evt::PinResult { id, pin, error });
            });
        }
        Cmd::Flag { me, id, on } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let error = c.set_flag(&me, &id, on).err().map(|e| e.to_string());
                out.send(Evt::FlagResult { id, on, error });
            });
        }
        Cmd::SaveFile { id, name, dir, open, life } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let result = files::download(&c, &id, &name, dir.as_deref());
                out.send(Evt::Saved { id, life, name, open, result });
            });
        }
        Cmd::ChannelFiles { team, channel, name, page, seq } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let result = c.channel_files(&team, &channel, &name, page).map_err(|e| e.to_string());
                out.send(Evt::ChannelFiles { channel, page, seq, result });
            });
        }
        Cmd::PinnedList(channel) => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let result = c.pinned_posts(&channel).map_err(|e| e.to_string());
                out.send(Evt::PinnedList { channel, result });
            });
        }
        Cmd::SavedList(team) => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let result = c.flagged_posts(&team).map_err(|e| e.to_string());
                out.send(Evt::SavedList { team, result });
            });
        }
        Cmd::CustomEmoji => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || out.send(Evt::CustomEmoji(c.custom_emojis().map_err(|e| e.to_string()))));
        }
        // collapsed reply threads: like pins, on their own threads with their own result events
        Cmd::ThreadsList { team, seq, before } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let result = c.threads_page(&team, &before).map(|v| threads::parse(&v)).map_err(|e| e.to_string());
                out.send(Evt::ThreadsList { team, seq, before, result });
            });
        }
        Cmd::ThreadInfo { team, id } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let following = match c.thread_info(&team, &id) {
                    Ok(v) => Some(threads::parse_following(&v)),
                    Err(e) if e.to_string().starts_with("404") => Some(false),
                    Err(_) => None,
                };
                out.send(Evt::ThreadInfo { team, id, following });
            });
        }
        Cmd::ThreadFollow { team, id, on } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let error = c.thread_follow(&team, &id, on).err().map(|e| e.to_string());
                out.send(Evt::ThreadDone { team, act: threads::Act::Follow(on), id, error });
            });
        }
        Cmd::ThreadRead { team, id, at } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let error = c.thread_read(&team, &id, at).err().map(|e| e.to_string());
                out.send(Evt::ThreadDone { team, act: threads::Act::Read, id, error });
            });
        }
        Cmd::ThreadsReadAll(team) => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let error = c.threads_read_all(&team).err().map(|e| e.to_string());
                out.send(Evt::ThreadDone { team, act: threads::Act::ReadAll, id: String::new(), error });
            });
        }
        Cmd::Recent => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                if let Ok(l) = c.recent_emojis() {
                    out.send(Evt::Recent(l));
                }
            });
        }
        Cmd::SaveRecent(me, json) => {
            let c = c.clone();
            thread::spawn(move || {
                let _ = c.save_recent_emojis(&me, &json); // a missed save only means the web app does not see it
            });
        }
        // favorites and mute: like pins, on their own threads with their own failure events
        Cmd::Favorite { me, id, on } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let error = c.set_favorite(&me, &id, on).err().map(|e| e.to_string());
                out.send(Evt::FavoriteResult { id, on, error });
            });
        }
        Cmd::Mute { id, on } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let error = c.set_muted(&id, on).err().map(|e| e.to_string());
                out.send(Evt::MuteResult { id, on, error });
            });
        }
        Cmd::NotifyProps { id, body, prev } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let error = c.set_notify_props(&id, &body).err().map(|e| e.to_string());
                out.send(Evt::NotifyResult { id, prev, error });
            });
        }
        Cmd::NotifyLoad(id) => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || out.send(Evt::NotifyLoaded { result: c.my_notify_props(&id).map_err(|e| e.to_string()), id }));
        }
        Cmd::Cats { me, team, life } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let result = categories::list_request(&me, &team).and_then(|p| c.category_request("GET", &p, None).map_err(|e| e.to_string())).map(|v| categories::parse_all(&v));
                out.send(Evt::Cats { team, life, result });
            });
        }
        Cmd::CatWrite { me, team, op, life } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let error = op.request(&me, &team).and_then(|(m, p, b)| c.category_request(m, &p, b).map(|_| ()).map_err(|e| e.to_string())).err();
                out.send(Evt::CatDone { team, life, error });
            });
        }
        Cmd::Favs => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || out.send(Evt::Favs(c.favorite_ids().map_err(|e| e.to_string()))));
        }
        Cmd::Resolve(id) => out.send(Evt::Resolved { result: c.post_by_id(&id).map_err(|e| e.to_string()), post: id }),
        Cmd::Prefs => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || out.send(Evt::Prefs(c.preferences().map_err(|e| e.to_string()))));
        }
        Cmd::PrefsPut { me, cat, items } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let error = c.put_preferences(&me, cat, &items.iter().map(|i| (i.name, i.value.as_str())).collect::<Vec<_>>()).err().map(|e| e.to_string());
                out.send(Evt::PrefsPut { cat, items, error });
            });
        }
        Cmd::NotifyPatch { key, value, epoch } => {
            let (c, out) = (c.clone(), out.clone());
            // the whole map is replaced by the server, so change one key of the fresh copy (another device may have changed the rest)
            thread::spawn(move || {
                let r = c.me().map_err(|e| e.to_string()).and_then(|m| serverprefs::notify_body(&m, &key, &value).ok_or_else(|| "the server did not give your current notification settings".to_string())).and_then(|body| c.patch_me(serde_json::json!({"notify_props": body})).map_err(|e| e.to_string()));
                out.send(Evt::NotifyPatched { epoch, result: r });
            });
        }
        Cmd::Flags => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || out.send(Evt::Flags(c.flagged_ids().map_err(|e| e.to_string()))));
        }
        Cmd::Dm(id) => out.send(Evt::Dm(c.direct(&id)?)),
        // the three profile requests are on their own threads and report failure by their own events: they never touch the busy flags
        Cmd::Profile(id) => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || out.send(Evt::Profile { result: c.user(&id).map_err(|e| e.to_string()), id }));
        }
        Cmd::Direct(id) => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || match c.direct(&id) {
                Ok(ch) => out.send(Evt::Dm(ch)),
                Err(e) => out.send(Evt::ProfileDmFailed { id, error: e.to_string() }),
            });
        }
        Cmd::PatchMe(body) => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || out.send(Evt::MyProfile(c.patch_me(body).map_err(|e| e.to_string()))));
        }
        Cmd::TeamUnread => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                if let Ok(v) = c.team_unread() {
                    out.send(Evt::TeamUnread(teams::parse_unread(&v)));
                }
            });
        }
        Cmd::TeamsRefresh => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || match c.teams() {
                Ok(t) => {
                    let (order, note) = match c.teams_order() {
                        Ok(o) => (o, None),
                        Err(e) => (String::new(), Some(format!("Could not read your team order ({e}): teams are sorted by name."))),
                    };
                    out.send(Evt::TeamsNow(teams::order(t, &order), note));
                }
                Err(e) => out.send(Evt::TeamsFailed(e.to_string())),
            });
        }
        Cmd::BrowseTeams => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || out.send(Evt::TeamBrowse(c.teams_pages().map(|p| teams::join_rows(&p)).map_err(|e| e.to_string()))));
        }
        Cmd::JoinTeam { team, user } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let result = c.join_team(&team, &user).map_err(|e| e.to_string());
                out.send(Evt::TeamDone { act: TeamAct::Join, team, result });
            });
        }
        Cmd::LeaveTeam { team, user } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let result = c.leave_team(&team, &user).map_err(|e| e.to_string());
                out.send(Evt::TeamDone { act: TeamAct::Leave, team, result });
            });
        }
        Cmd::BrowseChannels { team, term } => {
            // up to five requests: not on the worker, which must keep serving everything else
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let result = c.browse_channels(&team, &term).map_err(|e| e.to_string());
                out.send(Evt::Browse { team, term, result });
            });
        }
        Cmd::Join { team, id } => {
            let result = c.join_channel(&id).map(Some).map_err(|e| e.to_string());
            out.send(Evt::ChanDone { team, act: ChanAct::Join, id, result });
        }
        Cmd::CreateChannel { team, name, display, purpose, private } => {
            let result = c.create_channel(&team, &name, &display, &purpose, private).map(Some).map_err(|e| e.to_string());
            out.send(Evt::ChanDone { team, act: ChanAct::Create, id: String::new(), result });
        }
        Cmd::Leave { team, id } => {
            let result = c.leave_channel(&id).map(|()| None).map_err(|e| e.to_string());
            out.send(Evt::ChanDone { team, act: ChanAct::Leave, id, result });
        }
        Cmd::Archive { team, id } => {
            let result = c.archive_channel(&id).map(|()| None).map_err(|e| e.to_string());
            out.send(Evt::ChanDone { team, act: ChanAct::Archive, id, result });
        }
        Cmd::Group(ids) => {
            let result = c.group_channel(&ids).map(Some).map_err(|e| e.to_string());
            out.send(Evt::ChanDone { team: String::new(), act: ChanAct::Group, id: String::new(), result });
        }
        // channel details: user-triggered, on their own threads with their own failure events
        Cmd::Details { id, seq } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let result = details::load(&c, &id);
                out.send(Evt::Details { id, seq, result });
            });
        }
        Cmd::Patch { id, win, body } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let result = c.patch_channel(&id, body).map_err(|e| e.to_string());
                out.send(Evt::Patched { id, win, result });
            });
        }
        Cmd::Privacy { id, win, private } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let result = c.convert_channel(&id, private).map_err(|e| e.to_string());
                out.send(Evt::Converted { id, win, result });
            });
        }
        Cmd::ArchivedChannels { team, seq } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let result = c.archived_channels(&team).map_err(|e| e.to_string());
                out.send(Evt::Archived { team, seq, result });
            });
        }
        Cmd::Restore { team, id, win } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let result = c.restore_channel(&id).map_err(|e| e.to_string());
                out.send(Evt::Restored { team, id, win, result });
            });
        }
        Cmd::AddMember { channel, win, user } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let error = c.add_channel_member(&channel, &user.id).err().map(|e| e.to_string());
                out.send(Evt::MemberDone { channel, win, user, add: true, error });
            });
        }
        Cmd::RemoveMember { channel, win, user } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                let error = c.remove_channel_member(&channel, &user.id).err().map(|e| e.to_string());
                out.send(Evt::MemberDone { channel, win, user, add: false, error });
            });
        }
        Cmd::CommandList(team) => {
            // best effort, on its own thread: without the list the built-in commands still work
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || {
                if let Ok(v) = c.commands(&team) {
                    out.send(Evt::CommandList(team, commands::parse_list(&v)));
                }
            });
        }
        // user-triggered and as slow as the integration behind it: its own thread, and a refusal gives the text back like a failed send
        Cmd::Command { team, channel, root, command } => {
            let (c, out) = (c.clone(), out.clone());
            thread::spawn(move || match c.execute_command(&team, &channel, &root, &command) {
                Ok(v) => out.send(Evt::CommandDone(team, channel, commands::trigger_of(&command).unwrap_or_default(), commands::outcome(&v))),
                Err(e) => out.send(Evt::SendFailed { channel, root, msg: command, files: Vec::new(), error: e.to_string() }),
            });
        }
        Cmd::Posts(ch) => out.send(Evt::Posts(ch.clone(), c.posts(&ch)?)),
        Cmd::Send { channel, root, msg, files } => match c.send(&channel, &root, &msg, &attach::ids(&files)) {
            Ok(p) => out.send(Evt::Posted(p)),
            Err(e) => out.send(Evt::SendFailed { channel, root, msg, files, error: e.to_string() }),
        },
        // slow (a file can be 50 MB): its own thread, so the worker keeps serving everything else (and sign-out). The answer is always sent,
        // even when the thread panics.
        Cmd::Upload { uid, attempt, channel, path, name } => {
            let (c, out, stop) = (c.clone(), out.clone(), stop.clone());
            thread::spawn(move || {
                let _slot = attach::Slot; // the caller reserved it
                let work = || {
                    let bytes = attach::read_file(&path)?;
                    if stop.load(Ordering::Relaxed) {
                        return Err("signed out".to_string());
                    }
                    let o2 = out.clone();
                    attach::spawn_thumbnail(&name, &bytes, move |image| o2.send(Evt::Thumb { uid, image })); // does not hold the upload back
                    c.upload(&channel, &name, bytes).map_err(|e| e.to_string()) // what the card showed is what is sent
                };
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| Err("the upload stopped unexpectedly".into()));
                out.send(Evt::Uploaded { uid, attempt, result });
            });
        }
        Cmd::Older { channel, before } => match c.posts_before(&channel, &before) {
            Ok(p) => out.send(Evt::Older(channel, before, p)),
            Err(e) => out.send(Evt::OlderFailed(channel, before, e.to_string())),
        },
        Cmd::Thread(root) => match c.thread(&root) {
            Ok(p) => out.send(Evt::ThreadPosts(root, p)),
            Err(e) => out.send(Evt::ThreadFailed(root, e.to_string())),
        },
        Cmd::Users(ids) => {
            // one request for many ids; ids the server does not return (deleted users) become "(unknown)" so they are not asked again
            match c.users_by_ids(&ids) {
                Ok(found) => {
                    let names = ids.into_iter().map(|id| {
                        let n = found.iter().find(|u| u.id == id).map_or_else(|| "(unknown)".to_string(), |u| u.username.clone());
                        (id, n)
                    });
                    out.send(Evt::Names(names.collect()));
                }
                // A 4xx (e.g. one malformed id) fails the same way forever: give up on these ids. Anything else may be a blip: retry later.
                Err(e) if is_client_error(e.as_ref()) => out.send(Evt::Names(ids.into_iter().map(|id| (id, "(unknown)".to_string())).collect())),
                Err(_) => out.send(Evt::NamesFailed(ids)),
            }
        }
        Cmd::Login { .. } | Cmd::LoginToken { .. } | Cmd::Resume { .. } | Cmd::Logout => unreachable!(),
    }
    Ok(())
}

const AVATARS: [Color32; 6] = [
    Color32::from_rgb(0x7c, 0xc4, 0xff),
    Color32::from_rgb(0xff, 0xb8, 0x6b),
    Color32::from_rgb(0xb6, 0x9c, 0xff),
    Color32::from_rgb(0x6f, 0xdc, 0x9f),
    Color32::from_rgb(0xff, 0x9e, 0xb5),
    Color32::from_rgb(0xe8, 0xd4, 0x6a),
];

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

fn initials(s: &str) -> String {
    let w: Vec<&str> = s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let i: String = if w.len() >= 2 {
        w.iter().take(2).filter_map(|w| w.chars().next()).collect()
    } else {
        w.first().map(|w| w.chars().take(2).collect()).unwrap_or_default()
    };
    i.to_uppercase()
}

fn avatar_color(user_id: &str) -> Color32 {
    AVATARS[user_id.bytes().map(usize::from).sum::<usize>() % AVATARS.len()]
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

/// Sidebar rows: label and channel.
type Rows<'a> = Vec<(String, &'a Channel)>;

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

/// Id of the oldest loaded post (the list is kept sorted oldest first): where the next page of history starts.
fn oldest_id(posts: &[Post]) -> Option<&str> {
    posts.first().map(|p| p.id.as_str())
}

/// The thread a reply button should open for `p`: its root, or itself when it starts one.
fn thread_root(p: &Post) -> &str {
    if p.root_id.is_empty() { &p.id } else { &p.root_id }
}

/// The small blue text under a message: reply count on a thread's root, or a pointer on a reply whose root is not loaded.
fn reply_chip(p: &Post) -> Option<String> {
    match (p.root_id.is_empty(), p.reply_count) {
        (false, _) => Some("Reply in a thread".to_string()), // checked first: servers may put the thread's count on replies too
        (true, 1) => Some("1 reply".to_string()),
        (true, n) if n > 1 => Some(format!("{n} replies")),
        _ => None,
    }
}

/// Count a live reply on its root once. Returns whether the root's chip changed.
/// Only marks the reply as counted when the root is actually loaded, so a reply that races the history load is not lost.
fn apply_reply(posts: &mut [Post], counted: &mut HashSet<String>, reply: &Post) -> bool {
    match posts.iter_mut().find(|x| x.id == reply.root_id) {
        Some(root) if counted.insert(reply.id.clone()) => {
            root.reply_count = root.reply_count.saturating_add(1);
            true
        }
        _ => false,
    }
}

/// What the channel list shows: replies live in their thread, unless their root is not loaded (then they would be invisible).
fn channel_posts(posts: &[Post]) -> Vec<&Post> {
    let roots: HashSet<&str> = posts.iter().filter(|p| p.root_id.is_empty()).map(|p| p.id.as_str()).collect();
    posts.iter().filter(|p| !p.is_system() && (p.root_id.is_empty() || !roots.contains(p.root_id.as_str()))).collect()
}

/// Which held posts survive a refetch of a page: a post inside the fetched time range that the server no longer returns was deleted
/// meanwhile and must go; posts older (earlier pages) or newer (arrived live after the page was cut) than the range are kept.
fn reconcile(held: Vec<Post>, fetched: &[Post]) -> Vec<Post> {
    let (Some(first), Some(last)) = (fetched.first(), fetched.last()) else { return held };
    let ids: HashSet<&str> = fetched.iter().map(|p| p.id.as_str()).collect();
    let (lo, hi) = (first.create_at.min(last.create_at), first.create_at.max(last.create_at));
    held.into_iter().filter(|h| ids.contains(h.id.as_str()) || h.create_at < lo || h.create_at > hi).collect()
}

/// Merge freshly fetched posts with ones that arrived live in the meantime: union by id, oldest first, newest `cap` kept.
fn merge_posts(mut fetched: Vec<Post>, live: Vec<Post>, cap: usize) -> Vec<Post> {
    let have: HashSet<String> = fetched.iter().map(|p| p.id.clone()).collect();
    fetched.extend(live.into_iter().filter(|x| !have.contains(&x.id)));
    fetched.sort_by_key(|x| x.create_at);
    let extra = fetched.len().saturating_sub(cap);
    fetched.drain(..extra);
    fetched
}

/// After a reconnect: if posts were missed (nothing we hold is in the fetched newest page, and we hold something older than it), the
/// held posts to KEEP: only those at least as new as the page (live ones that arrived first); anything older would leave a hole that
/// "Load earlier messages" can never fill. `None` when there is no gap.
fn gap_survivors(held: &[Post], fetched: &[Post]) -> Option<Vec<Post>> {
    let first = fetched.first()?;
    let overlaps = held.iter().any(|h| fetched.iter().any(|f| f.id == h.id));
    if held.is_empty() || overlaps || !held.iter().any(|h| h.create_at < first.create_at) {
        return None;
    }
    Some(held.iter().filter(|h| h.create_at >= first.create_at).cloned().collect())
}

/// Apply an edit that arrived (ours or someone else's) to a list of posts. Only the text and edit time change: the server's copy of an
/// edited post may lack things we hold (reply count). Returns whether the post is in the list. Applying twice changes nothing more.
/// A pin or unpin arrives as an edit event with the same text: it only moves the pinned flag and never the edit time (no bogus "(edited)").
/// While my own pin request for the post is in flight (`pin_locked`) the flag is left alone, so a live echo cannot undo the click.
fn apply_edit(posts: &mut [Post], edited: &Post, pin_locked: bool) -> bool {
    match posts.iter_mut().find(|p| p.id == edited.id) {
        Some(p) => {
            let pin_event = p.message == edited.message && (p.is_pinned != edited.is_pinned || pin_locked);
            if !pin_event {
                if p.message != edited.message {
                    p.metadata.embeds = edited.metadata.embeds.clone(); // previews belong to the text they were made for
                }
                p.message = edited.message.clone();
                p.edit_at = p.edit_at.max(edited.edit_at); // edit times only grow: a late copy without one must not clear "(edited)"
            }
            if !pin_locked {
                p.is_pinned = edited.is_pinned;
            }
            true
        }
        None => false,
    }
}

/// Remove a deleted post (and, if it was a thread root, its replies). Returns whether anything was removed.
fn apply_delete(posts: &mut Vec<Post>, id: &str) -> bool {
    let before = posts.len();
    posts.retain(|p| p.id != id && p.root_id != id);
    posts.len() != before
}

/// Reactions grouped for display: (emoji name, how many people, whether I am one of them), in order of first appearance.
fn group_reactions(reactions: &[Reaction], me: &str) -> Vec<(String, usize, bool)> {
    let mut groups: Vec<(String, usize, bool)> = vec![];
    for r in reactions {
        match groups.iter_mut().find(|g| g.0 == r.emoji_name) {
            Some(g) => {
                g.1 += 1;
                g.2 |= r.user_id == me;
            }
            None => groups.push((r.emoji_name.clone(), 1, r.user_id == me)),
        }
    }
    groups
}

/// The hover text of a reaction chip: `:name:  count`, the first `REACTORS_SHOWN` people (me as "You"; names are cleaned, as they come from
/// the server) and "and N more"; also the ids of people whose names are not known yet (shown as "...").
const REACTORS_SHOWN: usize = 10;
fn reactors_text(name: &str, users: &[&str], me: &str, names: &HashMap<String, String>) -> (String, Vec<String>) {
    let mut missing = vec![];
    // I come first, so "You" is listed even when many others reacted before me
    let ordered: Vec<&str> = users.iter().copied().filter(|u| *u == me).chain(users.iter().copied().filter(|u| *u != me)).collect();
    let who: Vec<String> = ordered
        .iter()
        .take(REACTORS_SHOWN)
        .map(|u| match names.get(*u) {
            _ if *u == me => "You".to_string(),
            Some(n) => clean_name(n),
            None => {
                missing.push(u.to_string());
                "…".to_string()
            }
        })
        .collect();
    let mut text = format!(":{name}:  {}\n{}", users.len(), who.join(", "));
    if users.len() > REACTORS_SHOWN {
        text.push_str(&format!("\nand {} more", users.len() - REACTORS_SHOWN));
    }
    (text, missing)
}

/// Apply a reaction change to a list of posts. Idempotent (our own request and the live echo both arrive). Returns whether the post is here.
fn apply_reaction(posts: &mut [Post], r: &Reaction, add: bool) -> bool {
    let Some(p) = posts.iter_mut().find(|p| p.id == r.post_id) else { return false };
    let reactions = &mut p.metadata.reactions;
    let present = reactions.iter().any(|x| x.user_id == r.user_id && x.emoji_name == r.emoji_name);
    if add && !present {
        reactions.push(r.clone());
    } else if !add {
        reactions.retain(|x| !(x.user_id == r.user_id && x.emoji_name == r.emoji_name));
    }
    true
}

/// Reaction changes sent but not yet answered, per (post, emoji): a failure only undoes what the screen shows when nothing newer for the
/// same reaction is still in flight, and the server's own copy is fetched afterwards, so quick double clicks cannot leave a ghost.
#[derive(Default)]
struct ReactionTracker(HashMap<(String, String), u32>);

impl ReactionTracker {
    fn begin(&mut self, r: &Reaction) {
        *self.0.entry((r.post_id.clone(), r.emoji_name.clone())).or_default() += 1;
    }

    /// A request ended (either way). True when no request for the same reaction is left in flight.
    fn finish(&mut self, r: &Reaction) -> bool {
        let key = (r.post_id.clone(), r.emoji_name.clone());
        let left = self.0.get(&key).copied().unwrap_or(1).saturating_sub(1);
        if left == 0 {
            self.0.remove(&key);
        } else {
            self.0.insert(key, left);
        }
        left == 0
    }
}


/// Show new text for a post right away (before the server has confirmed it).
fn set_message(posts: &mut [Post], id: &str, text: &str) {
    if let Some(p) = posts.iter_mut().find(|p| p.id == id) {
        p.message = text.to_string();
    }
}

/// What to do with the editor when an edit was refused: put the user's text back only if the post is still on screen and nothing else is
/// being edited; otherwise just report it, with the text, so nothing typed is lost silently.
fn edit_failure_message(error: &str, text: &str, reopen: bool) -> String {
    if reopen { format!("Could not save your edit: {error}") } else { format!("Could not save your edit: {error}. Your text was: {text}") }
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
}

struct PostView<'a> {
    twelve: bool,
    always_time: bool,
    names: &'a HashMap<String, String>,
    me: &'a str,
    md: &'a std::cell::RefCell<egui_commonmark::CommonMarkCache>,
    /// `markdown::prepare` output per post, so a message is parsed and rewritten once, not every frame.
    prepared: &'a std::cell::RefCell<HashMap<String, (String, u64, String)>>,
    /// Names that `prepared` may rewrite as mentions and channel links, and a number that changes with them (a cached entry from an older one is redone).
    known: &'a markdown::Known,
    known_gen: u64,
    /// Links whose text shows another address than where they go: destination -> the text. Filled when a message is prepared (spec 049).
    guard: &'a std::cell::RefCell<HashMap<String, String>>,
    avatars: &'a HashMap<String, PicState>,
    /// Users whose picture is not known yet; the app asks for them once per frame.
    want_avatars: &'a std::cell::RefCell<Vec<String>>,
    /// Attached pictures by file id: what is loaded, which are wanted, and which were drawn this frame (so they are not evicted).
    files: &'a HashMap<String, PicState>,
    want_files: &'a std::cell::RefCell<Vec<(String, Want)>>,
    /// The time now (egui seconds), for animated pictures.
    now: f64,
    /// Length of each video whose poster is known (milliseconds), and whether video previews work at all.
    video_len: &'a HashMap<String, i64>,
    video_ok: bool,
    seen_files: &'a std::cell::RefCell<Vec<String>>,
    /// Link preview pictures the user clicked to load this session.
    previews: &'a std::cell::RefCell<HashSet<String>>,
    /// The message being edited: (post id, text so far, still needs keyboard focus).
    editing: &'a std::cell::RefCell<Option<(String, String, bool)>>,
    /// Ids of the messages I saved.
    flags: &'a HashSet<String>,
    /// The three emoji the quick bar offers.
    recent: &'a [String],
    /// A modal window (switcher, picture viewer, delete confirmation) is open: keys belong to it.
    modal_open: bool,
    /// Server address and team URL name, when a link to a message can be copied.
    permalink: Option<(&'a str, &'a str)>,
    /// The messages a jump has just arrived at (marked for a moment).
    reveal: Option<(&'a str, &'a str)>,
    /// The server's custom emoji (reaction chips).
    custom: &'a custom_emoji::State,
    /// YouTube cards may play in place (the main list only), and the card that does, if any (spec 042).
    inline_ok: bool,
    inline: Option<&'a youtube::Slot>,
}

/// Draw one message. With `threads`, show the "N replies" chip and a Reply button on hover; returns the thread to open if one was clicked.
/// Ids whose names are unknown are pushed to `ask`.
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

/// Draw a message body, folded behind "Show more" when it is long (see `markdown::should_fold`). Whether a post is expanded is kept
/// in egui's memory for this session only. The button appears only if something is actually hidden.
fn folded(ui: &mut egui::Ui, post_id: &str, text: &str, body: impl FnOnce(&mut egui::Ui)) {
    const FOLDED_HEIGHT: f32 = 260.0;
    if !markdown::should_fold(text) {
        return body(ui);
    }
    let key = egui::Id::NULL.with(("fold-open", post_id));
    let open = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
    let overflow = if open {
        let top = ui.cursor().top();
        body(ui);
        ui.min_rect().bottom() - top > FOLDED_HEIGHT
    } else {
        let out = egui::ScrollArea::vertical().id_salt(("fold", post_id)).max_height(FOLDED_HEIGHT).auto_shrink([false, true]).scroll_source(egui::scroll_area::ScrollSource::NONE).show(ui, body);
        out.content_size.y > out.inner_rect.height() + 1.0
    };
    if overflow && ui.add(egui::Button::new(RichText::new(if open { "Show less" } else { "Show more…" }).size(12.0).color(pal().accent)).frame(false)).clicked() {
        ui.data_mut(|d| d.insert_temp(key, !open));
    }
}

/// The reaction chips under a message: emoji and count, highlighted when I reacted; a click toggles mine.
fn draw_reactions(ui: &mut egui::Ui, p: &Post, v: &PostView, ask: &mut Vec<String>, action: &mut PostAction) {
    let me = v.me;
    let groups = group_reactions(&p.metadata.reactions, me);
    if groups.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        for (name, count, mine) in groups {
            // a custom emoji of the server is its picture once loaded; until then (and when it cannot be shown) it is shown by name
            let std = emoji::lookup(&name);
            let glyph = std.map_or_else(|| format!(":{name}:"), |e| e.glyph.clone());
            let (fill, edge) = if mine { (pal().accent.gamma_multiply(0.22), pal().accent) } else { (pal().panel, pal().border) };
            let picture = std.is_none().then(|| v.custom.texture_at(&name, v.now, ui.is_rect_visible(egui::Rect::from_min_size(ui.cursor().min, vec2(40.0, 26.0))))).flatten();
            let text = if picture.is_some() { count.to_string() } else { format!("{glyph} {count}") };
            let resp = chip(ui, &text, picture, fill, edge).on_hover_ui(|ui| {
                let users: Vec<&str> = p.metadata.reactions.iter().filter(|r| r.emoji_name == name).map(|r| r.user_id.as_str()).collect();
                let (text, missing) = reactors_text(&name, &users, me, v.names);
                ask.extend(missing); // unknown names are looked up (once) when someone hovers
                ui.label(text);
            });
            if resp.clicked() {
                action.react = Some((p.id.clone(), name));
            }
        }
    });
}

/// A reaction chip drawn by hand at a size that depends only on what is in it, never on the pointer: egui's own buttons change their
/// stroke and padding a little when hovered, which made the text creep by a pixel.
fn chip(ui: &mut egui::Ui, text: &str, picture: Option<&egui::TextureHandle>, fill: Color32, edge: Color32) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(13.0), pal().text);
    let image = picture.map(|t| media::fit_size(t.resolution()[0] as i64, t.resolution()[1] as i64, 18.0, 18.0));
    let inner_w = galley.size().x + image.map_or(0.0, |(w, _)| w + 4.0);
    let size = vec2(inner_w + 14.0, galley.size().y.max(image.map_or(0.0, |(_, h)| h)) + 8.0);
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if r.hovered() { fill.lerp_to_gamma(pal().strong, 0.08) } else { fill };
        ui.painter().rect(rect, CornerRadius::same(10), fill, Stroke::new(1.0, edge), StrokeKind::Inside);
        let mut x = rect.left() + 7.0;
        if let (Some(t), Some((w, h))) = (picture, image) {
            ui.painter().image(t.id(), egui::Rect::from_min_size(egui::pos2(x, rect.center().y - h / 2.0), vec2(w, h)), egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
            x += w + 4.0;
        }
        ui.painter().galley(egui::pos2(x, rect.center().y - galley.size().y / 2.0), galley, pal().text);
    }
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    r
}

/// What a click on a message asked for.
#[derive(Default)]
struct PostAction {
    /// Open this thread.
    thread: Option<String>,
    /// Show this attached picture larger.
    image: Option<FileInfo>,
    /// Play this attached video in the player.
    video: Option<FileInfo>,
    /// Save (false) or open (true) this attachment: (id, name, open).
    file: Option<(String, String, bool)>,
    /// Start editing this message: (id, text).
    edit_start: Option<(String, String)>,
    /// Send this edit: (id, new text).
    edit_save: Option<(String, String)>,
    edit_cancel: bool,
    /// Ask before deleting this message.
    delete: Option<String>,
    /// Toggle my reaction: (post id, emoji name).
    react: Option<(String, String)>,
    /// Open the emoji picker for this post.
    pick_reaction: Option<String>,
    /// Pin or unpin (toggle) / save or unsave (toggle) this message.
    pin: Option<String>,
    save: Option<String>,
    /// Make this message and the newer ones unread.
    unread: Option<String>,
    /// Open this person's profile card.
    profile: Option<String>,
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

/// File names come from other people: show them as plain text without control characters.
fn clean_name(name: &str) -> String {
    clean_to(name, 120)
}

/// `clean_name` with a chosen length cap (message text in search results).
fn clean_to(name: &str, max: usize) -> String {
    // Hidden and reordering characters are dropped (see `text::clean`, which keeps emoji joiners), then every control character and line
    // break, and the text is cut to `max` characters so a huge one cannot slow the layout.
    let clean: String = text::clean_name(name).chars().filter(|c| !c.is_control()).collect();
    if clean.chars().count() > max { format!("{}…", clean.chars().take(max).collect::<String>()) } else { clean }
}

/// Attachments under a message: pictures the server made a preview for are drawn (and open larger when clicked); everything else is a
/// plain "name (size)" line, never a link.
fn draw_files(ui: &mut egui::Ui, p: &Post, v: &PostView, action: &mut PostAction) {
    for f in &p.metadata.files {
        let name = clean_name(&f.name);
        // a GIF is recognised by its type or its name (servers differ), and needs no server preview: we fetch the original
        let gif = f.mime_type.eq_ignore_ascii_case("image/gif") || (f.mime_type.starts_with("application/octet-stream") && name.to_ascii_lowercase().ends_with(".gif"));
        if gif || (f.has_preview_image && f.mime_type.starts_with("image/")) {
            // At most the width that is really available (a thread panel is narrower than the channel).
            let (w, h) = media::fit_size(f.width, f.height, ui.available_width().clamp(48.0, 360.0), 280.0);
            let slot = egui::Rect::from_min_size(ui.cursor().min, vec2(w, h));
            if !ui.is_rect_visible(slot) {
                ui.allocate_space(vec2(w, h)); // off screen: keep the layout, request and draw nothing
                continue;
            }
            // Everything drawn is marked as seen, whatever its state, so it is never evicted and refetched while it is on screen.
            v.seen_files.borrow_mut().push(f.id.clone());
            let animated = gif && f.size <= media::GIF_MAX_BYTES as i64; // (an unknown size is fine: the download itself is capped)
            match v.files.get(&f.id) {
                Some(PicState::Ready(_) | PicState::Animated(_)) => {
                    let t = match v.files.get(&f.id) {
                        Some(PicState::Animated(a)) => {
                            let (t, wait) = a.at(v.now);
                            if let Some(wait) = wait {
                                ui.ctx().request_repaint_after(wait); // the next frame
                            }
                            t
                        }
                        Some(PicState::Ready(t)) => t,
                        _ => continue,
                    };
                    let natural = t.resolution_vec2();
                    // the server's size is missing for a file without a preview (an animated GIF): use the picture's own shape then
                    let (w, h) = if f.width > 0 && f.height > 0 { (w, h) } else { media::fit_size(natural.x as i64, natural.y as i64, ui.available_width().clamp(48.0, 360.0), 280.0) };
                    let r = ui.add(egui::Image::new((t.id(), natural)).fit_to_exact_size(vec2(w, h)).corner_radius(8).sense(Sense::click()));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Open image {name}")));
                    let r = r.on_hover_text(format!("{name} ({})", media::human_size(f.size))).on_hover_cursor(egui::CursorIcon::PointingHand);
                    if r.clicked() {
                        action.image = Some(f.clone());
                    }
                    r.context_menu(|ui| file_menu(ui, f, action));
                    continue;
                }
                Some(PicState::Missing) => {} // fall through to the file line
                _ => {
                    if !v.files.contains_key(&f.id) {
                        v.want_files.borrow_mut().push((f.id.clone(), if animated { Want::Gif } else { Want::Picture }));
                    }
                    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
                    ui.painter().rect_filled(rect, CornerRadius::same(8), pal().panel);
                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Loading picture…", FontId::proportional(12.0), pal().faint);
                    continue;
                }
            }
        }
        if f.mime_type.starts_with("video/") && v.video_ok && (1..=video::MAX_PREVIEW_BYTES as i64).contains(&f.size) {
            let (w, h) = (ui.available_width().clamp(48.0, 360.0), 200.0);
            let slot = egui::Rect::from_min_size(ui.cursor().min, vec2(w, h));
            if !ui.is_rect_visible(slot) {
                ui.allocate_space(vec2(w, h));
                continue;
            }
            v.seen_files.borrow_mut().push(f.id.clone());
            match v.files.get(&f.id) {
                Some(PicState::Ready(t)) => {
                    // the box keeps its size whatever the poster's shape, so nothing jumps when it arrives
                    let (rect, r) = ui.allocate_exact_size(vec2(w, h), Sense::click());
                    ui.painter().rect_filled(rect, CornerRadius::same(8), Color32::BLACK);
                    let nat = t.resolution_vec2();
                    let k = (w / nat.x.max(1.0)).min(h / nat.y.max(1.0));
                    let shown = egui::Rect::from_center_size(rect.center(), nat * k);
                    ui.put(shown, egui::Image::new((t.id(), nat)).fit_to_exact_size(shown.size()).corner_radius(8));
                    let c = rect.center();
                    ui.painter().circle_filled(c, 22.0, Color32::from_black_alpha(150));
                    ui.painter().add(egui::Shape::convex_polygon(vec![c + vec2(-7.0, -12.0), c + vec2(-7.0, 12.0), c + vec2(13.0, 0.0)], Color32::WHITE, Stroke::NONE));
                    let secs = v.video_len.get(&f.id).copied().unwrap_or(0) / 1000;
                    if secs > 0 {
                        let g = ui.painter().layout_no_wrap(format!("{}:{:02}", secs / 60, secs % 60), FontId::proportional(11.5), Color32::WHITE);
                        let pos = rect.right_bottom() - g.size() - vec2(8.0, 6.0);
                        ui.painter().rect_filled(egui::Rect::from_min_size(pos, g.size()).expand2(vec2(4.0, 2.0)), CornerRadius::same(4), Color32::from_black_alpha(170));
                        ui.painter().galley(pos, g, Color32::WHITE);
                    }
                    let r = r.on_hover_text(format!("{name} ({}). Click to play.", media::human_size(f.size))).on_hover_cursor(egui::CursorIcon::PointingHand);
                    if r.clicked() {
                        action.video = Some(f.clone());
                    }
                    r.context_menu(|ui| file_menu(ui, f, action));
                    continue;
                }
                Some(PicState::Missing) => {} // unreadable or unsupported: fall through to the file line
                _ => {
                    if !v.files.contains_key(&f.id) {
                        v.want_files.borrow_mut().push((f.id.clone(), Want::Video));
                    }
                    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
                    ui.painter().rect_filled(rect, CornerRadius::same(8), pal().panel);
                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Loading video…", FontId::proportional(12.0), pal().faint);
                    continue;
                }
            }
        }
        let kind = if f.mime_type.starts_with("video/") { "Video" } else { "File" };
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("{kind}: {name} ({})", media::human_size(f.size))).size(12.5).color(pal().muted));
            file_buttons(ui, f, action);
        });
    }
}

/// Save (and, for safe types, Open) buttons for an attachment; a program or script gets a warning and only Save.
fn file_buttons(ui: &mut egui::Ui, f: &FileInfo, action: &mut PostAction) {
    if ui.small_button("Save").on_hover_text("Save to your Downloads folder").clicked() {
        action.file = Some((f.id.clone(), f.name.clone(), false));
    }
    if files::can_open(&f.name) {
        if ui.small_button("Open").on_hover_text("Open with the program your system uses for it").clicked() {
            action.file = Some((f.id.clone(), f.name.clone(), true));
        }
    } else if files::is_risky(&f.name) {
        ui.label(RichText::new("Program or script: only Save, never open it unless you trust the sender").size(11.0).color(pal().away));
    }
}

/// The right-click menu of a picture or video.
fn file_menu(ui: &mut egui::Ui, f: &FileInfo, action: &mut PostAction) {
    if ui.button("Save").clicked() {
        action.file = Some((f.id.clone(), f.name.clone(), false));
        ui.close();
    }
    if files::can_open(&f.name) && ui.button("Open").clicked() {
        action.file = Some((f.id.clone(), f.name.clone(), true));
        ui.close();
    }
}

fn draw_post(ui: &mut egui::Ui, p: &Post, grouped: bool, v: &PostView, ask: &mut Vec<String>, threads: bool) -> PostAction {
    let t = when(p.create_at);
    let name = if p.user_id == v.me { Some("You") } else { v.names.get(&p.user_id).map(String::as_str) };
    if name.is_none() {
        ask.push(p.user_id.clone());
    }
    let mut open = None;
    let mut action = PostAction::default();
    let width = ui.available_width();
    let editing_this = v.editing.borrow().as_ref().is_some_and(|(id, ..)| *id == p.id);
    let mut who_clicked = None;
    let row = ui.horizontal_top(|ui| {
        let mut body = |ui: &mut egui::Ui| {
            if editing_this {
                // The editor replaces the message text: Enter saves, Shift+Enter is a new line, Esc cancels.
                let mut cell = v.editing.borrow_mut();
                if let Some((_, text, needs_focus)) = cell.as_mut() {
                    let eid = ui.make_persistent_id(("edit-message", &p.id));
                    let focused = ui.memory(|m| m.has_focus(eid)) && !v.modal_open;
                    let enter = focused && ui.input_mut(|i| settings::send_pressed(i, settings::send_mode(), text));
                    let esc = focused && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
                    let r = ui.add(egui::TextEdit::multiline(text).id(eid).desired_width((ui.available_width() - 8.0).max(80.0)).desired_rows(2));
                    if std::mem::take(needs_focus) {
                        r.request_focus(); // only when the editor has just opened
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Save").clicked() || enter {
                            action.edit_save = Some((p.id.clone(), text.clone()));
                        }
                        if ui.button("Cancel").clicked() || esc {
                            action.edit_cancel = true;
                        }
                        ui.label(RichText::new("Enter saves, Shift+Enter adds a line, Esc cancels (while the box is focused)").size(11.0).color(pal().faint));
                    });
                }
            } else if p.metadata.files.is_empty()
                && !p.is_system()
                && let Some(pieces) = jumbo::is_emoji_only(&p.message, |n| v.custom.id(n).is_some())
            {
                jumbo::draw(ui, &pieces, v.custom, v.now);
            } else if markdown::is_plain(&p.message) && !text::dirty(&p.message) {
                folded(ui, &p.id, &p.message, |ui| {
                    ui.add(egui::Label::new(RichText::new(&p.message).color(pal().body)).wrap());
                });
            } else {
                let mut cache = v.prepared.borrow_mut();
                let mut guard = v.guard.borrow_mut();
                if guard.len() > 4000 {
                    // bounded: both are redone together, so no prepared message can be left without its links being watched
                    guard.clear();
                    cache.clear();
                }
                // keyed by post id, valid while the message text and the known names are unchanged (an edit with the same length must still re-render)
                if cache.get(&p.id).is_none_or(|(text, gen_, _)| *text != p.message || *gen_ != v.known_gen) {
                    // a plain message that holds hostile characters is cleaned once here (and drawn as plain text below), not every frame
                    let prepared = if markdown::is_plain(&p.message) { text::clean(&p.message).into_owned() } else { markdown::prepare(&p.message, v.known) };
                    guard.extend(markdown::disguised_links(&prepared));
                    cache.insert(p.id.clone(), (p.message.clone(), v.known_gen, prepared));
                }
                drop(guard);
                folded(ui, &p.id, &p.message, |ui| {
                    if markdown::is_plain(&p.message) {
                        ui.add(egui::Label::new(RichText::new(&cache[&p.id].2).color(pal().body)).wrap());
                    } else {
                        egui_commonmark::CommonMarkViewer::new().show(ui, &mut v.md.borrow_mut(), &cache[&p.id].2);
                    }
                });
            }
            if p.edit_at > 0 && !editing_this {
                ui.label(RichText::new("(edited)").size(11.0).color(pal().faint));
            }
            if p.is_pinned || v.flags.contains(&p.id) {
                ui.horizontal(|ui| {
                    if p.is_pinned {
                        ui.label(RichText::new("Pinned").size(11.0).color(pal().accent));
                    }
                    if v.flags.contains(&p.id) {
                        ui.label(RichText::new("Saved").size(11.0).color(pal().away));
                    }
                });
            }
            draw_files(ui, p, v, &mut action);
            embeds::draw(ui, p, v);
            draw_reactions(ui, p, v, ask, &mut action);
            if threads
                && let Some(chip) = reply_chip(p)
                    && {
                        let r = ui.add(egui::Label::new(RichText::new(&chip).size(12.0).color(pal().accent)).sense(Sense::click()));
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, format!("Open the thread, {chip}")));
                        if r.hovered() {
                            // it is a link: hand cursor and an underline
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            ui.painter().hline(r.rect.x_range(), r.rect.bottom() - 1.0, Stroke::new(1.0, pal().accent));
                        }
                        r.on_hover_text("Open the thread").clicked()
                    }
                {
                    open = Some(thread_root(p).to_string());
                }
        };
        if grouped {
            if v.always_time {
                // the time sits in the avatar gutter, which keeps its 48 points either way
                ui.add_sized([48.0, 14.0], egui::Label::new(RichText::new(t.map(|d| settings::format_time(&d, v.twelve)).unwrap_or_default()).size(10.0).color(pal().faint)).truncate());
            } else {
                ui.add_space(48.0);
            }
            ui.vertical(body);
        } else {
            if !v.avatars.contains_key(&p.user_id) {
                v.want_avatars.borrow_mut().push(p.user_id.clone());
            }
            let (pic, pic_click) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::click());
            avatar_at(ui, pic, &p.user_id, v.names.get(&p.user_id).map_or("?", String::as_str), avatar_texture(v.avatars, &p.user_id));
            let who_name = || clean_to(v.names.get(&p.user_id).map_or("?", String::as_str), 40);
            pic_click.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Profile of {}", who_name())));
            let pic_click = pic_click.on_hover_cursor(egui::CursorIcon::PointingHand);
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    let who = ui.add(egui::Label::new(RichText::new(name.unwrap_or("…")).strong()).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand);
                    who.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Profile of {}", who_name())));
                    if (who.clicked() || pic_click.clicked()) && !v.modal_open {
                        who_clicked = Some(p.user_id.clone());
                    }
                    ui.label(RichText::new(t.map(|d| settings::format_time(&d, v.twelve)).unwrap_or_default()).size(12.0).color(pal().faint));
                });
                body(ui);
            });
        }
    });
    action.profile = who_clicked;
    if v.reveal.is_some_and(|(a, b)| p.id == a || p.id == b) {
        ui.painter().rect_filled(row.response.rect.expand2(vec2(8.0, 3.0)), CornerRadius::same(6), pal().accent.gamma_multiply(0.16));
    }
    let mine = p.user_id == v.me && !p.is_system();
    let saved = v.flags.contains(&p.id);
    if !p.is_system() && !editing_this {
        let rect = egui::Rect::from_min_size(row.response.rect.left_top(), vec2(width, row.response.rect.height()));
        // the bar stays while its "more" menu is open, even when the pointer is over the menu
        let menu_id = ui.make_persistent_id(("more-menu", &p.id));
        let flagged = ui.data(|d| d.get_temp::<bool>(menu_id)).unwrap_or(false);
        let menu_open = flagged && egui::Popup::is_any_open(ui.ctx());
        if flagged && !menu_open {
            ui.data_mut(|d| d.insert_temp(menu_id, false)); // the menu closed
        }
        if let Some(s) = v.inline.filter(|s| s.post == p.id) {
            s.avoid(egui::Rect::from_min_size(egui::pos2(rect.right() - 240.0, rect.top()), vec2(240.0, 34.0))); // the hover bar: the web view must not hide it
        }
        // A keyboard stop for the message (Tab reaches it, and the bar's buttons are the next stops): the bar shows while the message or one
        // of its buttons has the focus, not only under the pointer.
        let stop = ui.interact(rect, ui.make_persistent_id(("msg-focus", &p.id)), Sense::focusable_noninteractive());
        stop.widget_info(|| {
            let who = clean_to(v.names.get(&p.user_id).map_or("?", String::as_str), 40);
            egui::WidgetInfo::labeled(egui::Role::Article, true, format!("Message from {who}: {}. Tab for actions", clean_to(&p.message, 160)))
        });
        let focus_id = ui.make_persistent_id(("bar-focus", &p.id));
        let bar_focus = ui.data(|d| d.get_temp::<bool>(focus_id)).unwrap_or(false);
        let kbd = stop.has_focus() || bar_focus;
        if stop.has_focus() {
            ui.painter().rect_stroke(rect.expand2(vec2(4.0, 1.0)), CornerRadius::same(6), Stroke::new(1.5, pal().accent), StrokeKind::Inside);
        }
        let mut inside = false;
        if ui.rect_contains_pointer(rect) || menu_open || kbd {
            inside = quick_bar(ui, p, rect, v, QuickBar { threads, mine, saved, menu_id }, &mut action, &mut open);
        }
        ui.data_mut(|d| d.insert_temp(focus_id, inside));
    }
    action.thread = open;
    action
}

/// What the quick bar needs to know about the message.
struct QuickBar {
    threads: bool,
    mine: bool,
    saved: bool,
    menu_id: egui::Id,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tool {
    Recent(usize),
    Add,
    Save,
    Reply,
    More,
}

/// Which tools fit in `room` slots, in the order they are shown: the three most used emoji, add reaction, save, reply, more.
/// When space is short, the least important go first (recent emoji from the last one, then save, then reply, then add reaction).
fn bar_tools(room: usize, recent: usize, threads: bool) -> Vec<Tool> {
    let mut by_priority = vec![Tool::More, Tool::Add];
    if threads {
        by_priority.push(Tool::Reply);
    }
    by_priority.push(Tool::Save);
    by_priority.extend((0..recent).map(Tool::Recent));
    let keep: Vec<Tool> = by_priority.into_iter().take(room).collect();
    let mut shown: Vec<Tool> = (0..recent).map(Tool::Recent).chain([Tool::Add, Tool::Save, Tool::Reply, Tool::More]).filter(|t| keep.contains(t)).collect();
    shown.dedup();
    shown
}

const BAR_BUTTON: f32 = 28.0;

/// The quick bar that appears on a message under the pointer: most used emoji, add reaction, save, reply, more.
/// True when one of its buttons has the keyboard focus.
fn quick_bar(ui: &mut egui::Ui, p: &Post, rect: egui::Rect, v: &PostView, q: QuickBar, action: &mut PostAction, open: &mut Option<String>) -> bool {
    let room = ((rect.width() - 16.0) / BAR_BUTTON).floor().max(0.0) as usize;
    let tools = bar_tools(room, v.recent.len().min(3), q.threads);
    if tools.is_empty() {
        return false;
    }
    let mut focused = false;
    // as tall as the message row allows (a one-line message is short), so the pointer stays inside the row while on the bar
    let inner = (rect.height() - 2.0).clamp(18.0, 28.0);
    let size = vec2(tools.len() as f32 * BAR_BUTTON + 6.0, inner + 2.0);
    let pill = egui::Rect::from_min_size(egui::pos2(rect.right() - 8.0 - size.x, rect.top() + 1.0), size);
    ui.painter().rect(pill, CornerRadius::same(8), pal().panel, Stroke::new(1.0, pal().border), StrokeKind::Inside);
    let mut more: Option<egui::Response> = None;
    for (i, tool) in tools.iter().enumerate() {
        let slot = egui::Rect::from_min_size(pill.min + vec2(3.0 + i as f32 * BAR_BUTTON, 1.0), vec2(BAR_BUTTON, inner));
        let r = ui.interact(slot, ui.make_persistent_id(("quick", &p.id, i)), Sense::click());
        if r.hovered() {
            ui.painter().rect_filled(slot.shrink(1.0), CornerRadius::same(6), pal().raised);
        }
        let c = slot.center();
        let ink = if r.hovered() { pal().text } else { pal().muted };
        let hint = match *tool {
            Tool::Recent(n) => {
                let name = &v.recent[n];
                let glyph = emoji::lookup(name).map_or("?", |e| e.glyph.as_str());
                ui.painter().text(c, Align2::CENTER_CENTER, glyph, FontId::proportional(16.0), pal().text);
                if r.clicked() {
                    action.react = Some((p.id.clone(), name.clone()));
                }
                format!("React with :{name}:")
            }
            Tool::Add => {
                icon_smile(ui.painter(), c, ink);
                if r.clicked() {
                    action.pick_reaction = Some(p.id.clone());
                }
                "Add a reaction".to_string()
            }
            Tool::Save => {
                icon_star(ui.painter(), c, if q.saved { pal().accent } else { ink }, q.saved);
                if r.clicked() {
                    action.save = Some(p.id.clone());
                }
                if q.saved { "Unsave" } else { "Save" }.to_string()
            }
            Tool::Reply => {
                icon_reply(ui.painter(), c, ink);
                if r.clicked() {
                    *open = Some(thread_root(p).to_string());
                }
                "Reply".to_string()
            }
            Tool::More => {
                icon_dots(ui.painter(), c, ink);
                if r.clicked() {
                    ui.data_mut(|d| d.insert_temp(q.menu_id, true));
                }
                "More actions".to_string()
            }
        };
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, hint.clone()));
        focused |= r.has_focus();
        let r = r.on_hover_text(hint);
        if *tool == Tool::More {
            more = Some(r);
        }
    }
    if let Some(r) = more {
        egui::Popup::menu(&r).show(|ui| {
            ui.set_min_width(150.0);
            if q.mine && ui.button("Edit").clicked() {
                action.edit_start = Some((p.id.clone(), p.message.clone()));
            }
            if ui.button(if p.is_pinned { "Unpin from channel" } else { "Pin to channel" }).clicked() {
                action.pin = Some(p.id.clone());
            }
            if ui.button("Mark as unread").clicked() {
                action.unread = Some(p.id.clone());
            }
            if !p.message.is_empty() && ui.button("Copy text").clicked() {
                ui.ctx().copy_text(p.message.clone());
            }
            if let Some(url) = v.permalink.and_then(|(server, team)| permalink::link(server, team, &p.id))
                && ui.button("Copy link").clicked()
            {
                ui.ctx().copy_text(url);
            }
            if q.mine && ui.add(egui::Button::new(RichText::new("Delete").color(pal().danger))).clicked() {
                action.delete = Some(p.id.clone());
            }
        });
    }
    focused
}

fn icon_smile(p: &egui::Painter, c: egui::Pos2, ink: Color32) {
    p.circle_stroke(c, 7.0, Stroke::new(1.4, ink));
    p.circle_filled(c + vec2(-2.6, -1.8), 1.0, ink);
    p.circle_filled(c + vec2(2.6, -1.8), 1.0, ink);
    let arc: Vec<egui::Pos2> = (0..=6).map(|i| {
        let t = i as f32 / 6.0 * std::f32::consts::PI;
        c + vec2(-t.cos() * 3.8, 1.2 + t.sin() * 2.6)
    }).collect();
    p.add(egui::Shape::line(arc, Stroke::new(1.3, ink)));
}

fn icon_star(p: &egui::Painter, c: egui::Pos2, ink: Color32, filled: bool) {
    let pts: Vec<egui::Pos2> = (0..10).map(|i| {
        let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
        let r = if i % 2 == 0 { 7.5 } else { 3.2 };
        c + vec2(a.cos() * r, a.sin() * r + 0.5)
    }).collect();
    p.add(egui::Shape::convex_polygon(pts.clone(), if filled { ink } else { Color32::TRANSPARENT }, Stroke::new(1.3, ink)));
    if !filled {
        // a star is not convex: draw its outline as a closed line as well so the hollow one is complete
        let mut closed = pts;
        closed.push(closed[0]);
        p.add(egui::Shape::line(closed, Stroke::new(1.3, ink)));
    }
}

fn icon_reply(p: &egui::Painter, c: egui::Pos2, ink: Color32) {
    let s = Stroke::new(1.5, ink);
    p.add(egui::Shape::line(vec![c + vec2(-3.0, -5.0), c + vec2(-7.0, -1.0), c + vec2(-3.0, 3.0)], s));
    p.add(egui::Shape::line(vec![c + vec2(-7.0, -1.0), c + vec2(1.0, -1.0), c + vec2(6.0, 1.5), c + vec2(6.5, 6.0)], s));
}

fn icon_dots(p: &egui::Painter, c: egui::Pos2, ink: Color32) {
    for dx in [-5.5, 0.0, 5.5] {
        p.circle_filled(c + vec2(dx, 0.0), 1.6, ink);
    }
}

/// Height of the sidebar footer: your picture and name, then the alerts switch and sign out.
const SIDEBAR_FOOT: f32 = 86.0;

/// Animated pictures kept decoded at once (each can hold up to 32 MB of textures).
const MAX_ANIMATED: usize = 4;

const MAX_POSTS: usize = 500;
/// Avatars decoded at once, and most new avatar requests in one frame.
const MAX_AVATARS: usize = 300;
const NEW_AVATARS: usize = 20;
/// Attached pictures kept as textures (about 4 MB each at most).
const MAX_PICTURES: usize = 16;

fn when(ms: i64) -> Option<chrono::DateTime<Local>> {
    Local.timestamp_millis_opt(ms).single()
}

#[derive(PartialEq, Clone, Copy)]
enum Glyph {
    Hash,
    Ring,
    Dot,
    /// A person's presence (direct messages).
    Person(Presence),
}

/// Whether someone is around. Anything the server says that we do not know counts as offline.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Presence {
    Online,
    Away,
    Dnd,
    Offline,
}

impl Presence {
    fn parse(s: &str) -> Presence {
        match s {
            "online" => Presence::Online,
            "away" => Presence::Away,
            "dnd" => Presence::Dnd,
            _ => Presence::Offline,
        }
    }
}

/// What a sidebar row marks besides its name: a muted channel, and an unsent message waiting in it.
#[derive(Default, Clone, Copy)]
struct RowFlags {
    muted: bool,
    draft: bool,
    /// Picture or icon in front of the name instead of the plain glyph (spec 065).
    art: Option<RowArt>,
}

/// What `sidebar_row` needs to paint a row's lead: its kind, and for a direct message the picture (if loaded) and the fallback colour.
#[derive(Clone, Copy)]
struct RowArt {
    lead: icons::Lead,
    pic: Option<egui::TextureId>,
    color: Color32,
    presence: Presence,
}

/// One 32px sidebar row, painted by hand to match the mock-up. True when clicked.
fn sidebar_row(ui: &mut egui::Ui, label: &str, glyph: Glyph, active: bool, unread: bool, badge: i64, flags: RowFlags) -> egui::Response {
    let RowFlags { muted, draft, art } = flags;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    let presence = match glyph {
        Glyph::Person(Presence::Online) => ", online",
        Glyph::Person(Presence::Away) => ", away",
        Glyph::Person(Presence::Dnd) => ", do not disturb",
        Glyph::Person(Presence::Offline) => ", offline",
        _ => "",
    };
    let kind = art.map_or("", |a| a.lead.prefix());
    resp.widget_info(|| {
        let count = if badge > 0 { format!(", {badge} mentions") } else if unread { ", unread".into() } else { String::new() };
        egui::WidgetInfo::selected(egui::Role::Button, true, active, format!("{kind}{label}{presence}{count}{}{}", if muted { ", muted" } else { "" }, if draft { ", draft" } else { "" }))
    });
    let bg = if active { pal().raised } else if resp.hovered() { pal().raised.gamma_multiply(0.5) } else { Color32::TRANSPARENT };
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius::same(6), bg);
    let c = rect.left_center() + vec2(18.0, 0.0);
    match art {
        Some(a) => paint_lead(ui, &p, c, a, label, pal().panel.blend(bg), muted), // the dot's ring is the row's colour, opaque
        None => match glyph {
            Glyph::Hash => drop(p.text(c, Align2::CENTER_CENTER, "#", FontId::proportional(15.0), pal().faint)),
            Glyph::Ring => drop(p.circle_stroke(c, 4.0, Stroke::new(1.5, pal().faint))),
            Glyph::Dot => drop(p.circle_filled(c, 4.5, pal().faint)),
            Glyph::Person(Presence::Online) => drop(p.circle_filled(c, 4.5, pal().online)),
            Glyph::Person(Presence::Away) => drop(p.circle_filled(c, 4.5, pal().away)),
            Glyph::Person(Presence::Dnd) => drop(p.circle_filled(c, 4.5, pal().busy)),
            Glyph::Person(Presence::Offline) => drop(p.circle_stroke(c, 4.0, Stroke::new(1.5, pal().faint))),
        },
    }
    let col = if active || (unread && (!muted || badge > 0)) { pal().text } else if muted { pal().faint } else { pal().muted };
    p.text(rect.left_center() + vec2(34.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(14.0), col);
    let mut right = rect.right() - 10.0;
    if badge > 0 {
        let g = p.layout_no_wrap(badge.to_string(), FontId::proportional(11.0), pal().on_accent);
        let pill = egui::Rect::from_center_size(rect.right_center() - vec2(10.0 + g.size().x / 2.0 + 6.0, 0.0), vec2(g.size().x + 14.0, 17.0));
        p.rect_filled(pill, CornerRadius::same(9), pal().accent);
        p.galley(pill.center() - g.size() / 2.0, g, pal().on_accent);
        right = pill.left() - 6.0;
    }
    if draft {
        p.text(egui::pos2(right, rect.center().y), Align2::RIGHT_CENTER, "Draft", FontId::proportional(11.0), pal().faint); // an unsent message waits here
    }
    if let Glyph::Person(p) = glyph {
        let what = match p {
            Presence::Online => "Online",
            Presence::Away => "Away",
            Presence::Dnd => "Do not disturb",
            Presence::Offline => "Offline",
        };
        return resp.on_hover_text(what);
    }
    resp
}

/// A sidebar row's lead (spec 065): a 20 px round picture (initials on a colour until it loads) with the presence dot, a drawn icon,
/// or the member count of a group. `ring` is the row's colour behind the dot.
fn paint_lead(ui: &egui::Ui, p: &egui::Painter, c: egui::Pos2, art: RowArt, label: &str, ring: Color32, muted: bool) {
    let rect = egui::Rect::from_center_size(c, vec2(20.0, 20.0));
    let ink = if muted { pal().faint.gamma_multiply(0.6) } else { pal().faint };
    match art.lead {
        icons::Lead::Icon(i) => icons::paint(p, egui::Rect::from_center_size(c, vec2(16.0, 16.0)), i, ink),
        icons::Lead::Group(n) => {
            p.circle_filled(c, 10.0, pal().raised);
            p.text(c, Align2::CENTER_CENTER, if n > 9 { "9+".to_string() } else { n.to_string() }, FontId::proportional(11.0), ink);
        }
        icons::Lead::Person => {
            match art.pic {
                Some(t) => egui::Image::new((t, rect.size())).corner_radius(10).tint(if muted { Color32::from_white_alpha(130) } else { Color32::WHITE }).paint_at(ui, rect),
                None => {
                    p.circle_filled(c, 10.0, art.color);
                    p.text(c, Align2::CENTER_CENTER, sidebar_initial(label).encode_utf8(&mut [0; 4]), FontId::proportional(11.0), Color32::from_rgb(0x0d, 0x10, 0x14));
                }
            }
            let dot = rect.right_bottom() - vec2(1.5, 1.5);
            p.circle_filled(dot, 5.5, ring);
            match art.presence {
                Presence::Online => drop(p.circle_filled(dot, 4.0, pal().online)),
                Presence::Away => drop(p.circle_filled(dot, 4.0, pal().away)),
                Presence::Dnd => drop(p.circle_filled(dot, 4.0, pal().busy)),
                Presence::Offline => drop(p.circle_stroke(dot, 3.2, Stroke::new(1.4, pal().faint))),
            }
        }
    }
}

/// The one letter on a person's circle: the first letter or digit of the name, else its first character (an emoji), else "?".
fn sidebar_initial(label: &str) -> char {
    let c = label.chars().find(|c| c.is_alphanumeric()).or_else(|| label.chars().next()).unwrap_or('?');
    c.to_uppercase().next().unwrap_or(c)
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(RichText::new(title.to_uppercase()).size(11.0).color(pal().faint).strong());
    });
}

/// A picture we may fetch from the signed-in server.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Key {
    /// A user's profile picture (by user id).
    Avatar(String),
    /// The preview of an attached image (by file id).
    Picture(String),
    /// A custom emoji's picture (by emoji id).
    Emoji(String),
    /// The poster frame of an attached video (by file id): fetched whole, decoded in the sandboxed helper process.
    Video(String),
    /// An animated GIF (by file id): the original file is fetched and every frame decoded, with hard limits.
    Gif(String),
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

fn avatar_texture<'a>(avatars: &'a HashMap<String, PicState>, id: &str) -> Option<&'a egui::TextureHandle> {
    match avatars.get(id) {
        Some(PicState::Ready(t)) => Some(t),
        _ => None,
    }
}

/// The user's picture in a rounded square, or their coloured initials.
fn avatar(ui: &mut egui::Ui, id: &str, name: &str, size: f32, picture: Option<&egui::TextureHandle>) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    avatar_at(ui, rect, id, name, picture);
}

fn avatar_at(ui: &mut egui::Ui, rect: egui::Rect, id: &str, name: &str, picture: Option<&egui::TextureHandle>) {
    let radius = CornerRadius::same((rect.width() * 0.22).round() as u8);
    match picture {
        Some(t) => {
            ui.put(rect, egui::Image::new((t.id(), rect.size())).corner_radius(radius));
        }
        None => {
            ui.painter().rect_filled(rect, radius, avatar_color(id));
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, initials(name), FontId::proportional(rect.width() * 0.38), Color32::from_rgb(0x0d, 0x10, 0x14));
        }
    }
}

fn day_divider(ui: &mut egui::Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let font = FontId::proportional(12.0);
    let w = ui.painter().layout_no_wrap(text.into(), font, pal().faint).size().x;
    let (y, mid) = (rect.center().y, rect.center().x);
    let line = Stroke::new(1.0, pal().border);
    ui.painter().line_segment([egui::pos2(rect.left(), y), egui::pos2(mid - w / 2.0 - 12.0, y)], line);
    ui.painter().line_segment([egui::pos2(mid + w / 2.0 + 12.0, y), egui::pos2(rect.right(), y)], line);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(12.0), pal().faint);
}

/// The "New messages" line: like a day divider, in the accent color.
fn new_messages_line(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let font = FontId::proportional(12.0);
    let w = ui.painter().layout_no_wrap("New messages".into(), font.clone(), pal().accent).size().x;
    let (y, mid) = (rect.center().y, rect.center().x);
    let line = Stroke::new(1.0, pal().accent);
    ui.painter().line_segment([egui::pos2(rect.left(), y), egui::pos2(mid - w / 2.0 - 12.0, y)], line);
    ui.painter().line_segment([egui::pos2(mid + w / 2.0 + 12.0, y), egui::pos2(rect.right(), y)], line);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, "New messages", font, pal().accent);
}

fn field(ui: &mut egui::Ui, label: &str, text: &mut String, password: bool) -> egui::Response {
    ui.label(RichText::new(label).size(12.0).color(pal().muted));
    let r = ui.add(egui::TextEdit::singleline(text).id_salt(label).password(password).desired_width(f32::INFINITY).margin(Margin::symmetric(12, 11)));
    ui.add_space(8.0);
    r
}

struct App {
    tx: Sender<Cmd>,
    rx: Receiver<Evt>,
    url: String,
    user: String,
    pass: String,
    mfa: String,
    logged_in: bool,
    /// `mattermost://` links from outside the app (macOS Apple event), and the latest one that waits for a signed-in app.
    ext_rx: Receiver<String>,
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
    /// The emoji picker for a reaction: (post id, search text, needs focus).
    picker: Option<(PickFor, String, bool)>,
    /// The message search window (Ctrl/Cmd+Shift+F).
    search: Option<PostSearch>,
    /// The About window is open, and the logo picture it and the login screen show.
    about: bool,
    logo: Option<egui::TextureHandle>,
    /// The browse / create channel / group message window (Ctrl/Cmd+Shift+L), and the leave / archive confirmation.
    chans: Option<ChanDlg>,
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
    confirm_chan: Option<ChanConfirm>,
    /// Teams (spec 053): the "Join a team" window, the leave confirmation, other teams' (unread, mentions), when they were asked, whether a post in
    /// an unknown channel wants them sooner, and the team to open once the list that holds it arrives (after a join).
    teams_dlg: Option<TeamsDlg>,
    confirm_team: Option<TeamConfirm>,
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
    /// The text of messages with an edit in flight, to put back if the server refuses.
    edit_backup: HashMap<String, String>,
    /// Unsaved editor text kept when the channel or team is switched, by post id, offered again when that message is edited.
    edit_stash: HashMap<String, String>,
    /// Ids deleted in this channel since it was opened: a refetch that started before the delete must not bring them back.
    deleted: std::collections::HashSet<String>,
    frame: u64,
    want_avatars: std::cell::RefCell<Vec<String>>,
    /// Heights of message rows from the last frame, so rows far off screen are skipped instead of laid out.
    row_heights: HashMap<String, f32>,
    row_width: f32,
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
}

impl App {
    fn new(ctx: egui::Context, ext_rx: Receiver<String>) -> Self {
        theme(&ctx);
        let (ctx_tx, rx) = channel();
        let (tx, cmd_rx) = channel();
        let (attach_tx, attach_rx) = channel();
        attach::clean_stale(); // pasted pictures of an earlier run
        let out = Out(ctx_tx, ctx.clone(), None);
        let out2 = out.clone();
        thread::spawn(move || worker(cmd_rx, out));
        let logo = about::logo_image().map(|i| ctx.load_texture("logo", i, egui::TextureOptions::LINEAR));
        thread::spawn(files::sweep_stale);
        let cfg = Config::load();
        let mut app = Self {
            tx,
            rx,
            url: cfg.server.clone(),
            user: cfg.username,
            pass: String::new(),
            mfa: String::new(),
            logged_in: false,
            ext_rx,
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
            picker: None,
            search: None,
            about: false,
            logo,
            chans: None,
            details: None,
            details_seq: 0,
            chan_owed: false,
            chan_fetched_at: -1000.0,
            pins: PinState::default(),
            fl: FileState::default(),
            threads: ThreadsState::default(),
            profile: ProfileState::default(),
            fav: FavState::default(),
            sp: Default::default(),
            cats: CatState::default(),
            chan_rev: 0,
            notif: NotifState::default(),
            unread_state: UnreadState::default(),
            jump: None,
            confirm_chan: None,
            teams_dlg: None,
            confirm_team: None,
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
            edit_backup: HashMap::new(),
            edit_stash: HashMap::new(),
            deleted: Default::default(),
            frame: 0,
            want_avatars: Default::default(),
            row_heights: HashMap::new(),
            row_width: 0.0,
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
        if cfg.stay_signed_in {
            match store::token_get(&cfg.server) {
                Ok(Some((token, pat))) => {
                    app.busy = true;
                    app.status = "signing in…".into();
                    app.use_token = pat;
                    app.token_login = pat;
                    app.cmd(Cmd::Resume { url: cfg.server, token, pat });
                }
                Ok(None) => {}
                Err(e) => app.status = e,
            }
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
        self.sync_drafts(); // what is typed now is saved before the boxes are emptied below
        self.flush_remembered(true);
        self.cmd(Cmd::Logout);
        // `server` is empty if we are signed out before the session was fully established; fall back to the saved one.
        let server = if self.server.is_empty() { Config::load().server } else { self.server.clone() };
        self.logged_in = false;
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
        self.sp = self.sp.next_session(); // an answer from before is told apart by its number
        self.cats.reset();
        self.notif = NotifState::default();
        self.settings_open = None;
        self.admin = self.admin.next_session();
        self.comp = None;
        self.comp_dismissed = None;
        (self.comp_remote, self.comp_sent, self.comp_due) = (None, None, None);
        self.announce = Default::default();
        self.typing_sent = (String::new(), -100.0);
        self.jump = None;
        self.confirm_chan = None;
        self.teams_dlg = None;
        self.confirm_team = None;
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
        self.row_width = 0.0;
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
        let _ = self.tx.send(c);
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

    fn my_id(&self) -> &str {
        self.me.as_ref().map_or("", |m| m.id.as_str())
    }

    fn lookup(&mut self, id: &str) {
        if self.now >= self.lookups_blocked_until && self.asked.insert(id.to_string()) {
            self.pending.push(id.to_string());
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
        let resp = egui::Modal::new(ui.make_persistent_id("confirm_delete"))
            .frame(egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border)).corner_radius(12).inner_margin(Margin::same(16)))
            .show(ui.ctx(), |ui| {
                ui.label(RichText::new("Delete this message?").strong().size(16.0));
                let preview = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).find(|p| p.id == id).map(|p| notify::preview(&p.message, 80));
                if let Some(text) = preview {
                    ui.label(RichText::new(format!("“{text}”")).color(pal().body));
                }
                ui.label(RichText::new("It is removed for everyone and cannot be undone.").color(pal().muted));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        decision = Some(false);
                    }
                    if ui.add(egui::Button::new(RichText::new("Delete").color(Color32::WHITE).strong()).fill(Color32::from_rgb(0xc0, 0x39, 0x2b))).clicked() {
                        decision = Some(true);
                    }
                });
            });
        match decision {
            Some(true) => {
                self.cmd(Cmd::DeletePost(id));
                self.confirm_delete = None;
            }
            Some(false) => self.confirm_delete = None,
            None if resp.should_close() => self.confirm_delete = None,
            None => {}
        }
    }

    /// The larger view of a picture: a window over everything, Esc or a click outside closes it.
    fn show_viewer(&mut self, ui: &mut egui::Ui) {
        let Some(f) = self.viewer.clone() else { return };
        let screen = ui.ctx().content_rect().size();
        let (mut act, mut show, mut dismiss): (Option<bool>, bool, bool) = (None, false, false);
        let resp = egui::Modal::new(ui.make_persistent_id("picture_viewer"))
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
        if !self.pending.is_empty() {
            let ids = std::mem::take(&mut self.pending);
            self.cmd(Cmd::Users(ids));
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

    /// The sidebar's four lists in display order: favorites, unread channels, other channels, direct and group messages (each sorted by name).
    fn sidebar_lists(&self) -> [Rows<'_>; 4] {
        let mut lists: [Rows<'_>; 4] = Default::default();
        for c in &self.channels {
            let at = match favorites::section_of(&c.kind, self.fav.favs.contains(&c.id), !self.settings.ungroup_unreads && self.unread.contains_key(&c.id)) {
                Section::Favorites => 0,
                Section::Unreads => 1,
                Section::Channels => 2,
                Section::Direct => 3,
            };
            lists[at].push((self.label(c), c));
        }
        for list in &mut lists {
            list.sort_by_cached_key(|(l, _)| l.to_lowercase());
        }
        lists
    }

    /// Alt+Up / Alt+Down: the previous / next channel as the sidebar shows them; with `unread_only` (Alt+Shift) the next one with unread messages.
    /// A channel of a folded section of the app's own grouping stays hidden, unless it is unread or open (as Mattermost does).
    fn fold_hides(&self, bit: u8, id: &str) -> bool {
        bit != 0 && self.settings.fold_mask & bit != 0 && !self.unread.contains_key(id) && self.current.as_deref() != Some(id)
    }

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
        let draft = self.thread_drafts.remove(&root).unwrap_or_default();
        self.preview[1] = false;
        let attachments = self.thread_attach.remove(&root).unwrap_or_default();
        self.thread = Some(Thread { root: root.clone(), channel, posts: seed, draft, attachments, error: String::new() });
        self.cmd(Cmd::Thread(root.clone()));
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
        let resp = egui::Modal::new(ui.make_persistent_id("post-search"))
            .frame(egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border_strong)).corner_radius(12).inner_margin(Margin::same(8)))
            .show(ui.ctx(), |ui| {
                ui.set_width(620.0);
                let r = ui.add(egui::TextEdit::singleline(&mut s.query).id(edit_id).frame(egui::Frame::NONE).desired_width(f32::INFINITY).margin(Margin::symmetric(10, 10)).hint_text("Search messages…"));
                r.request_focus();
                ui.label(RichText::new("from:user  in:channel  on: before: after: (YYYY-MM-DD)  -exclude  \"phrase\"  word*  #tag").size(11.5).color(pal().faint));
                if let Some(p) = searchq::problem(&s.query) {
                    ui.label(RichText::new(p).size(12.0).color(pal().warn_text));
                }
                if !sugg.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for (value, label) in &sugg {
                            if ui.small_button(label).clicked() {
                                accept = Some(value.clone());
                            }
                        }
                        ui.label(RichText::new("Tab picks the first").size(11.5).color(pal().faint));
                    });
                }
                if ui.checkbox(&mut s.all, "Include other teams and archived channels").changed() && !s.asked.1.is_empty() {
                    rerun = true;
                }
                ui.separator();
                if s.query.trim().is_empty() {
                    if self.recent_searches.is_empty() {
                        ui.label(RichText::new("Type your words and press Enter.").size(12.0).color(pal().faint));
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("Recent").size(12.0).color(pal().faint));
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
                        None if s.asked.1.is_empty() => {
                            ui.label(RichText::new("Press Enter to search.").size(12.0).color(pal().faint));
                        }
                        None => {
                            ui.label(RichText::new("Searching…").color(pal().faint));
                        }
                        Some(Err(e)) => {
                            ui.label(RichText::new(format!("The search failed: {e}")).color(pal().error_soft));
                        }
                        Some(Ok(posts)) if posts.is_empty() => {
                            ui.label(RichText::new("No messages found").color(pal().faint));
                        }
                        Some(Ok(posts)) => {
                            egui::ScrollArea::vertical().max_height(420.0).auto_shrink([false, true]).show(ui, |ui| {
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
                ui.label(RichText::new("Enter to search, click a result to jump to the message, Esc to close").size(12.0).color(pal().faint));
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
            None if !resp.should_close() => self.search = Some(s),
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

        let resp = egui::Modal::new(ui.make_persistent_id("switcher"))
            .frame(egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border_strong)).corner_radius(12).inner_margin(Margin::same(8)))
            .show(ui.ctx(), |ui| {
                ui.set_width(520.0);
                let r = ui.add(egui::TextEdit::singleline(&mut sw.query).frame(egui::Frame::NONE).desired_width(f32::INFINITY).margin(Margin::symmetric(10, 10)).hint_text("Jump to a channel or person…"));
                r.request_focus();
                ui.separator();
                for (n, h) in rows.iter().enumerate() {
                    let first_person = matches!(h, Hit::Person(_)) && (n == 0 || matches!(rows[n - 1], Hit::Chan(_)));
                    if first_person {
                        section(ui, "People");
                    }
                    let clicked = match h {
                        Hit::Chan(i) => sidebar_row(ui, &items[*i].0, items[*i].2, n == sw.sel, false, 0, RowFlags::default()).clicked(),
                        Hit::Person(i) => sidebar_row(ui, &people[*i].username, Glyph::Dot, n == sw.sel, false, 0, RowFlags::default()).clicked(),
                    };
                    if clicked {
                        chosen = Some(*h);
                    }
                }
                if rows.is_empty() {
                    ui.label(RichText::new("No matches").color(pal().faint));
                }
                ui.add_space(4.0);
                ui.label(RichText::new("Up/Down to move, Enter to open, Esc to close").size(12.0).color(pal().faint));
            });
        match chosen {
            Some(Hit::Chan(i)) => self.open_channel(items[i].1.clone()),
            Some(Hit::Person(i)) => {
                self.names.insert(people[i].id.clone(), people[i].username.clone());
                self.cmd(Cmd::Dm(people[i].id.clone()));
            }
            None if !resp.should_close() => self.switcher = Some(sw),
            None => {}
        }
    }

    /// Links opened from outside the app: remember the latest, and open it once signed in with the channel list loaded (same path as a
    /// click on such a link in a message: only this server's links open, any other host gets a status note).
    fn open_external_links(&mut self, ctx: &egui::Context) {
        let debug = std::env::var_os("MATTERLESS_DEBUG").is_some();
        while let Ok(raw) = self.ext_rx.try_recv() {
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
        notify::show(title, notify::preview(&p.message, 120), self.settings.sound, move || out.send(Evt::OpenChannel { user, channel }));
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
        let v = self.verdict(&p, is_dm); // the channel's settings, then mine (spec 043)
        self.maybe_notify(&p, Some(&channel), is_dm, v);
        if !p.root_id.is_empty() {
            // A reply: show it in its open thread, and bump the chip on its root once.
            if let Some(th) = self.thread.as_mut().filter(|t| t.root == p.root_id)
                && !th.posts.iter().any(|x| x.id == p.id)
            {
                let at = th.posts.partition_point(|x| x.create_at <= p.create_at);
                th.posts.insert(at, p.clone());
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
                    self.announce = (p.channel_id.clone(), format!("{who}: {}{}", clean_to(&p.message, 200), if self.announce_flip { "\u{200b}" } else { "" }));
                }
                let at = self.posts.partition_point(|x| x.create_at <= p.create_at);
                self.posts.insert(at, p);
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
        while let Ok(e) = self.rx.try_recv() {
            // Late events from a session that was just signed out must not repopulate the UI.
            if !self.logged_in && !matches!(e, Evt::Me(_) | Evt::Teams(_) | Evt::Err(_) | Evt::ResumeFailed { .. }) {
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
                Evt::ResumeFailed { url, error, expired, pat } => {
                    self.busy = false;
                    if expired && pat {
                        // A personal access token does not expire: 401 means revoked, tokens switched off, or a proxy hiccup.
                        // Keep it (Mattermost shows a token only once); entering a new one replaces it.
                        self.status = "Your personal access token was rejected: it may have been revoked, or your administrator turned tokens off. Enter a new one to sign in.".into();
                    } else if expired {
                        self.status = store::token_clear(&url).err().unwrap_or_else(|| "Your session expired. Please log in again.".into());
                    } else {
                        self.status = error;
                    }
                }
                Evt::SendFailed { channel, root, msg, files, error } => {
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
                        self.cmd(Cmd::Thread(th.root.clone()));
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
                Evt::PostEdited(p) => {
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
                }
                Evt::PostDeleted(id, event_root) => {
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
                    self.prepared.borrow_mut().remove(&id);
                    if self.editing.borrow().as_ref().is_some_and(|(e, ..)| *e == id) {
                        *self.editing.borrow_mut() = None;
                        self.status = "The message you were editing was deleted.".into();
                    }
                    if self.confirm_delete.as_deref() == Some(id.as_str()) {
                        self.confirm_delete = None;
                    }
                }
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
                            self.cmd(Cmd::Thread(th.root.clone()));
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
                    self.row_heights.clear(); // the old first post may have gained a day divider
                    self.post_cap = usize::MAX; // never trim away what the user asked for (bounded by how far they scroll back)
                    let mut p = p;
                    p.retain(|x| !self.deleted.contains(&x.id));
                    self.posts = merge_posts(p, std::mem::take(&mut self.posts), self.post_cap);
                }
                Evt::OlderFailed(ch, before, error) if self.loading_older.as_deref() == Some(before.as_str()) && self.current.as_deref() == Some(&ch) => {
                    self.loading_older = None;
                    self.status = format!("Could not load earlier messages: {error}");
                }
                Evt::ThreadPosts(root, p) => {
                    if let Some(th) = self.thread.as_mut().filter(|t| t.root == root) {
                        th.error.clear();
                        let mut p = p;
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
                Evt::Posted(p) => self.on_posted(p, None),
                Evt::PostedLive(p, kind) => self.on_posted(p, Some(kind)),
                Evt::People(q, users) => {
                    self.on_people(&q, users.clone());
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
                                    let text = clean_to(&p.message.chars().take(400).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" "), 160);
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
                Evt::SavedList { team, result } => self.on_saved_list(team, result),
                Evt::Flags(r) => self.on_flags(r),
                Evt::Prefs(r) => self.on_prefs(r),
                Evt::PrefsPut { cat, items, error } => self.on_prefs_put(cat, items, error),
                Evt::NotifyPatched { epoch, result } => self.on_notify_patched(epoch, result),
                Evt::ThreadsList { team, seq, before, result } => self.on_threads_list(team, seq, before, result),
                Evt::ThreadInfo { team, id, following } => self.on_thread_info(team, id, following),
                Evt::ThreadDone { team, act, id, error } => self.on_thread_done(team, act, id, error),
                Evt::ThreadsStale => self.threads_stale(),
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
                Evt::Names(ns) => self.names.extend(ns),
                Evt::Err(e) => {
                    self.busy = false;
                    self.loading_older = None; // the request may have failed before reaching the server
                    self.status = e;
                }
                _ => {}
            }
        }
        self.sync_drafts();
        self.flush_remembered(false);
        if self.recent_dirty && self.recent_loaded && self.now - self.recent_saved_at > 2.0 {
            self.recent_dirty = false;
            self.recent_saved_at = self.now;
            let me = self.my_id().to_string();
            self.cmd(Cmd::SaveRecent(me, recent::to_json(&self.recent)));
        }
        self.flush_lookups();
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
                        let btn = egui::Button::new(RichText::new("Log in").color(pal().on_accent).strong()).fill(pal().accent).min_size(vec2(ui.available_width(), 44.0));
                        let pressed_enter = enter && enter_field.lost_focus() && !self.about;
                        if (ui.add_enabled(!self.busy, btn).clicked() || pressed_enter) && !self.busy {
                            self.busy = true;
                            self.status = "logging in…".into();
                            self.token_login = self.use_token;
                            if self.use_token {
                                let token = std::mem::take(&mut self.pat);
                                self.cmd(Cmd::LoginToken { url: self.url.clone(), token });
                            } else {
                                let (pass, mfa) = (std::mem::take(&mut self.pass), std::mem::take(&mut self.mfa));
                                self.cmd(Cmd::Login { url: self.url.clone(), user: self.user.clone(), pass, mfa });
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
        self.main_ui(ui);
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
        self.open_external_links(ctx);
        let dt = self.last_tick.elapsed().as_secs_f64();
        self.last_tick = std::time::Instant::now();
        let hidden = ctx.input(|i| i.viewport().occluded == Some(true) || i.viewport().minimized == Some(true));
        if hidden {
            self.now += dt; // egui's clock is that of the last drawn frame: keep the notification throttle moving
            self.window_focused = false; // nobody is looking: notify even for the open channel
            self.drain();
            self.update_badge();
        }
    }

    fn on_exit(&mut self) {
        self.clean_open_dir();
        self.sync_drafts();
        self.flush_remembered(true); // the last channel change may still be waiting for its write
        if self.recent_dirty && self.recent_loaded {
            self.recent_dirty = false;
            let me = self.my_id().to_string();
            self.cmd(Cmd::SaveRecent(me, recent::to_json(&self.recent))); // best effort: the worker may not finish before the process ends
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
        if self.applied_theme != Some(self.settings.theme) {
            self.applied_theme = Some(self.settings.theme);
            ui.ctx().set_theme(self.settings.theme.preference()); // "system" is left to egui, which follows the OS while running
        }
        settings::set_light(ui.ctx().theme() == egui::Theme::Light);
        settings::set_still(self.settings.still_images);
        settings::set_view(&self.settings);
        embeds::set_direct_auto(!self.settings.ask_before_direct_pictures);
        // The setting is the only zoom (egui's Cmd+/- zoom is off, see `setup`), so it is compared with what egui has, not with the last choice.
        if (ui.ctx().zoom_factor() - self.settings.text_size.zoom()).abs() > 1e-3 {
            ui.ctx().set_zoom_factor(self.settings.text_size.zoom());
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
        let mut leave_team: Option<usize> = None;
        let mut join_team = false;
        let mut sign_out = false;
        let mut toggle_alerts = false;
        let mut open_chans = false;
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
                        let p = ui.painter();
                        p.rect_filled(rect, CornerRadius::same(10), if active { pal().raised } else { pal().panel });
                        p.rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.0, pal().border), StrokeKind::Inside);
                        p.text(rect.center(), Align2::CENTER_CENTER, initials(&t.display_name), FontId::proportional(14.0), pal().text);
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
                        resp.context_menu(|ui| {
                            if ui.button("Leave team…").clicked() {
                                leave_team = Some(i);
                                ui.close();
                            }
                        });
                        ui.add_space(4.0);
                    }
                    let (rect, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
                    ui.painter().rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.0, pal().border), StrokeKind::Inside);
                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, "+", FontId::proportional(20.0), pal().muted);
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Join another team"));
                    if resp.on_hover_text("Join another team").clicked() {
                        join_team = true;
                    }
                });
            });

        egui::Panel::left("sidebar").exact_size(260.0).resizable(false).frame(egui::Frame::new().fill(pal().panel)).show(ui, |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
            let team = self.teams.get(self.team).map_or("", |t| t.display_name.as_str());
            ui.painter().text(rect.left_center() + vec2(16.0, 0.0), Align2::LEFT_CENTER, team, FontId::proportional(15.0), pal().text);
            let about_btn = egui::Button::new(RichText::new("About").size(12.0).color(pal().faint)).frame(false);
            if ui.put(egui::Rect::from_min_size(rect.right_top() + vec2(-62.0, 15.0), vec2(52.0, 26.0)), about_btn).on_hover_text("Version, licence and notices").clicked() {
                self.about = true;
            }
            ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, pal().border));

            ui.add_space(12.0);
            let jump = egui::Button::new(RichText::new(if cfg!(target_os = "macos") { "Jump to…            Cmd K" } else { "Jump to…            Ctrl K" }).color(pal().faint).size(13.0)).fill(pal().ground).stroke(Stroke::new(1.0, pal().border)).min_size(vec2(ui.available_width() - 24.0, 34.0));
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                if ui.add(jump).clicked() {
                    self.switcher = Some(Switcher::default());
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                let n = self.threads.badge();
                let label = if n > 0 { format!("Threads    {n} unread") } else { "Threads".to_string() };
                let threads = egui::Button::new(RichText::new(label).color(if n > 0 { pal().text } else { pal().faint }).size(13.0)).fill(pal().ground).stroke(Stroke::new(1.0, pal().border)).min_size(vec2(ui.available_width() - 12.0, 30.0));
                if ui.add(threads).on_hover_text("Threads you follow").clicked() {
                    open_threads = true;
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                let browse = egui::Button::new(RichText::new("Browse channels…  +").color(pal().faint).size(13.0)).fill(pal().ground).stroke(Stroke::new(1.0, pal().border)).min_size(vec2(ui.available_width() - 12.0, 30.0));
                if ui.add(browse).on_hover_text("Join, create or start a group message (Ctrl/Cmd+Shift+L)").clicked() {
                    open_chans = true;
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                let saved = egui::Button::new(RichText::new("Saved messages").color(pal().faint).size(13.0)).fill(pal().ground).stroke(Stroke::new(1.0, pal().border)).min_size(vec2(ui.available_width() - 12.0, 30.0));
                if ui.add(saved).on_hover_text("Messages you saved (Ctrl/Cmd+Shift+S)").clicked() {
                    open_saved = true;
                }
            });
            let [favs, unreads, chans, dms] = if self.cats.active() { Default::default() } else { self.sidebar_lists() };

            let mut fold_toggled = None;
            // the list takes all the room that is left above the footer, so the footer sits at the bottom whatever the list length
            egui::ScrollArea::vertical().max_height((ui.available_height() - SIDEBAR_FOOT).max(40.0)).auto_shrink([false, false]).show(ui, |ui| {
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
                        if bit == 0 {
                            section(ui, title); // every channel here is unread, so there is nothing to fold
                        } else {
                            let folded = self.settings.fold_mask & bit != 0;
                            let mentions: i64 = list.iter().filter_map(|(_, c)| self.unread.get(&c.id)).map(|u| u.1).sum();
                            if categories::cat_header(ui, title, folded, mentions).on_hover_text("Click, or press Enter or Space, to fold or unfold").clicked() {
                                fold_toggled = Some(bit);
                            }
                        }
                        for (l, c) in list {
                            if self.fold_hides(bit, &c.id) {
                                continue;
                            }
                            self.chan_row(ui, l, c, None, &mut acts);
                        }
                    }

                }
                pick_channel = acts.pick.or(pick_channel.take());
                toggle_fav = acts.toggle_fav.or(toggle_fav.take());
                toggle_muted = acts.toggle_muted.or(toggle_muted.take());
                open_notif = acts.open_notif.or(open_notif.take());
                cat_act = acts.cat;
            });
            if let Some(bit) = fold_toggled {
                self.settings.fold_mask ^= bit;
                self.save_settings();
            }

            let (foot, _) = ui.allocate_exact_size(vec2(ui.available_width(), SIDEBAR_FOOT), Sense::hover());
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
            // second row: the alerts switch on the left, sign out on the right
            let row2 = egui::Rect::from_min_size(foot.left_top() + vec2(0.0, 50.0), vec2(foot.width(), 30.0));
            ui.painter().hline(egui::Rangef::new(foot.left() + 14.0, foot.right() - 14.0), foot.top() + 47.0, Stroke::new(1.0, pal().border));
            ui.painter().text(egui::pos2(row2.left() + 14.0, row2.center().y), Align2::LEFT_CENTER, "Alerts", FontId::proportional(12.5), pal().muted);
            let sw = egui::Rect::from_center_size(egui::pos2(row2.left() + 74.0, row2.center().y), vec2(34.0, 18.0));
            let r = ui.interact(sw.expand2(vec2(4.0, 6.0)), ui.make_persistent_id("alerts-switch"), Sense::click()).on_hover_text("Desktop notifications for direct messages and mentions").on_hover_cursor(egui::CursorIcon::PointingHand);
            ui.painter().rect_filled(sw, CornerRadius::same(9), if self.alerts { pal().accent } else { pal().raised });
            let knob_x = if self.alerts { sw.right() - 9.0 } else { sw.left() + 9.0 };
            ui.painter().circle_filled(egui::pos2(knob_x, sw.center().y), 7.0, if self.alerts { pal().on_accent } else { pal().muted });
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, self.alerts, "Alerts"));
            if r.clicked() {
                toggle_alerts = true;
            }
            let gear = egui::Button::new(RichText::new("Settings").size(12.5).color(pal().muted)).frame(false);
            if ui.put(egui::Rect::from_min_size(egui::pos2(row2.left() + 104.0, row2.top() + 2.0), vec2(64.0, 26.0)), gear).on_hover_text("Settings (Cmd/Ctrl+,)").on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                self.settings_open = Some(settings::Tab::default());
            }
            let out_btn = egui::Button::new(RichText::new("Sign out").size(12.5).color(pal().muted)).frame(false);
            if ui.put(egui::Rect::from_min_size(egui::pos2(row2.right() - 82.0, row2.top() + 2.0), vec2(70.0, 26.0)), out_btn).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                sign_out = true;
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
        // thread reply box: the choice taken from the list, the word at the cursor, the box's id and whether it has focus
        let (mut th_accept, mut th_word, mut th_id, mut th_focus): (Option<usize>, Option<Word>, Option<egui::Id>, bool) = (self.comp_click.take_if(|c| c.0).map(|c| c.1), None, None, false);
        let mut thread_pick: Option<(String, String)> = None;
        let mut retry: Vec<u64> = vec![];
        let mut emoji_into: Option<bool> = None; // the emoji button of a box was pressed (true: the thread box)
        let mut toggle_format = false;
        let mut thread_note: Option<&'static str> = None;
        let mut thread_focus = false;
        let mut composer_focus = false;
        let sw_open = self.pickers > 0 || self.link_ask.is_some() || self.switcher.is_some() || self.viewer.is_some() || self.confirm_delete.is_some() || self.picker.is_some() || self.search.is_some() || self.chan_modal() || self.player.is_some() || self.yt.is_some() || self.pins_modal() || self.files_modal() || self.threads_modal() || self.profile_modal() || self.notif_modal() || self.settings_modal() || self.admin_modal();
        let any_modal = sw_open;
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
        let me_id = self.my_id().to_string();
        let chan_label = self.thread.as_ref().and_then(|th| self.channels.iter().find(|c| c.id == th.channel)).map(|c| format!("# {}", self.label(c))).unwrap_or_default();
        if let Some(th) = self.thread.as_mut() {
            egui::Panel::right("thread").exact_size(380.0).resizable(false).frame(egui::Frame::new().fill(pal().panel)).show(ui, |ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
                ui.painter().text(rect.left_center() + vec2(18.0, -9.0), Align2::LEFT_CENTER, "Thread", FontId::proportional(15.0), pal().text);
                ui.painter().text(rect.left_center() + vec2(18.0, 9.0), Align2::LEFT_CENTER, &chan_label, FontId::proportional(12.0), pal().faint);
                ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, pal().border));
                let x = egui::Button::new(RichText::new("x").color(pal().muted)).fill(pal().panel);
                if ui.put(egui::Rect::from_min_size(rect.right_top() + vec2(-48.0, 13.0), vec2(30.0, 30.0)), x).on_hover_text("Close thread").clicked() {
                    close_thread = true;
                }
                if let Some(following) = follow_now {
                    let b = egui::Button::new(RichText::new(if following { "Unfollow" } else { "Follow" }).size(12.5).color(pal().muted)).fill(pal().panel);
                    if ui.put(egui::Rect::from_min_size(rect.right_top() + vec2(-130.0, 13.0), vec2(76.0, 30.0)), b).on_hover_text(if following { "Stop following this thread" } else { "Follow this thread" }).clicked() {
                        toggle_follow = Some(th.root.clone());
                    }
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
                        if !sw_open && ui.memory(|m| m.has_focus(id)) && let Some(c) = self.comp.as_mut().filter(|c| c.thread) {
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
                        let enter = !sw_open && thread_focus && ui.input_mut(|i| settings::send_pressed(i, settings::send_mode(), &th.draft));
                        let keep_keys = self.comp.as_ref().is_some_and(|c| c.thread);
                        let env = composer::Env { known: &self.known, md: &self.md, guard: &self.guard };
                        let mut core = composer::Core { id, draft: &mut th.draft, atts: &mut th.attachments, hint: "Reply…", preview: self.preview[1], format_on: self.settings.format_bar, keep_keys, modal: sw_open || self.pickers > 0, focused: thread_focus, compact: true, env };
                        let shown = composer::show(ui, &mut core);
                        retry.extend(shown.retry);
                        let (bar, gate) = (shown.bar, shown.gate);
                        if let Some(out) = shown.edit {
                            th_focus = out.response.has_focus();
                            let selecting = out.cursor_range.is_some_and(|c| c.primary.index != c.secondary.index);
                            if !sw_open && !selecting && th_focus {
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
                    if !sw_open && let Some(c) = self.comp.as_ref().filter(|c| c.thread) {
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
                        let view = PostView { twelve: self.settings.is_12h(&self.lang), always_time: self.settings.always_timestamps, names: &self.names, me: &me_id, md: &self.md, prepared: &self.prepared, known: &self.known, known_gen: self.known_gen, guard: &self.guard, avatars: &self.avatars, want_avatars: &self.want_avatars, files: &self.files, want_files: &self.want_files, now: self.now, video_len: &self.video_len, video_ok: self.video_ok, seen_files: &self.seen_files, previews: &self.preview_ok, custom: &self.custom, editing: &self.editing, flags: &self.pins.flags, recent: &self.recent_top, modal_open: sw_open, permalink: permalink::parts(&self.server, self.teams.get(self.team)), reveal: self.jump.as_ref().and_then(|j| j.mark(self.now)), inline_ok: false, inline: None };
                        let mut prev: Option<&Post> = None;
                        for p in th.posts.iter().filter(|p| !p.is_system()) {
                            let grouped = prev.is_some_and(|q| q.user_id == p.user_id && p.create_at.saturating_sub(q.create_at) < 300_000);
                            actions.push(draw_post(ui, p, grouped, &view, &mut ask, false));
                            ui.add_space(self.settings.density.gap(grouped, 12.0));
                            prev = Some(p);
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
                    ui.label(RichText::new(title.as_deref().unwrap_or("matterless")).size(16.0).strong());
                    ui.add_space(6.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if cur.is_some() && ui.button("Details").on_hover_text("Header, purpose and members of this channel").clicked() {
                            open_details = true;
                        }
                        if leavable.is_some() {
                            if ui.button("Archive").on_hover_text("Archive this channel for everyone").clicked() {
                                ask_leave = Some(true);
                            }
                            if ui.button("Leave").on_hover_text("Leave this channel").clicked() {
                                ask_leave = Some(false);
                            }
                        }
                        if let Some(id) = self.current.as_deref() {
                            let (f, mu) = (self.fav.favs.contains(id), self.fav.muted.contains(id));
                            if ui.button("Notifications").on_hover_text("Desktop notifications and unread marks for this channel").clicked() {
                                open_notif = Some(id.to_string());
                            }
                            if ui.button(if mu { "Unmute" } else { "Mute" }).on_hover_text("Muted channels only show unread marks for mentions and send no desktop notifications").clicked() {
                                toggle_muted = Some(id.to_string());
                            }
                            if ui.button(if f { "Unfavorite" } else { "Favorite" }).on_hover_text("Favorites are listed at the top of the sidebar").clicked() {
                                toggle_fav = Some(id.to_string());
                            }
                        }
                        if cur.is_some() && ui.button("Pinned").on_hover_text("Pinned messages in this channel").clicked() {
                            open_pinned = true;
                        }
                        if cur.is_some() && ui.button("Files").on_hover_text("Files shared in this channel").clicked() {
                            open_files = true;
                        }
                        // the header (else the purpose) takes the room that is left, on one line
                        ui.allocate_ui_with_layout(vec2(ui.available_width(), 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(RichText::new(&purpose).size(13.0).color(pal().faint)).truncate());
                        });
                    });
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
                        if let Some(p) = channel_posts(&self.posts).into_iter().rev().find(|p| !me.is_empty() && p.user_id == me && !p.id.is_empty()) {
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
                    let mut core = composer::Core { id, draft: &mut self.draft, atts: &mut self.attachments, hint: &hint, preview: self.preview[0], format_on: self.settings.format_bar, keep_keys, modal: any_modal || self.pickers > 0, focused, compact: false, env };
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
        } else if send && (!self.draft.trim().is_empty() || !self.attachments.is_empty())
            && let Some(ch) = self.current.clone() {
                let msg = std::mem::take(&mut self.draft);
                let files = std::mem::take(&mut self.attachments);
                self.status.clear();
                self.preview[0] = false;
                if files.is_empty() && self.try_command(&ch, "", &msg) {
                    // sent as a command, not as a post
                } else {
                    self.cmd(Cmd::Send { channel: ch, root: String::new(), msg, files });
                }
            }

        let slot = self.inline.as_ref().map(youtube::Slot::new);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(pal().ground).inner_margin(Margin::symmetric(24, 12))).show(ui, |ui| {
            if self.current.is_none() {
                ui.centered_and_justified(|ui| ui.label(RichText::new("Pick a channel to start").size(18.0).color(pal().muted)));
                return;
            }
            let view = PostView { twelve: self.settings.is_12h(&self.lang), always_time: self.settings.always_timestamps, names: &self.names, me: self.me.as_ref().map_or("", |m| m.id.as_str()), md: &self.md, prepared: &self.prepared, known: &self.known, known_gen: self.known_gen, guard: &self.guard, avatars: &self.avatars, want_avatars: &self.want_avatars, files: &self.files, want_files: &self.want_files, now: self.now, video_len: &self.video_len, video_ok: self.video_ok, seen_files: &self.seen_files, previews: &self.preview_ok, custom: &self.custom, editing: &self.editing, flags: &self.pins.flags, recent: &self.recent_top, modal_open: self.pickers > 0 || self.link_ask.is_some() || self.switcher.is_some() || self.viewer.is_some() || self.confirm_delete.is_some() || self.picker.is_some() || self.search.is_some() || self.chan_modal() || self.pins_modal() || self.files_modal() || self.profile_modal() || self.threads_modal() || self.notif_modal() || self.settings_modal() || self.admin_modal() || self.player.is_some() || self.yt.is_some(), permalink: permalink::parts(&self.server, self.teams.get(self.team)), reveal: self.jump.as_ref().and_then(|j| j.mark(self.now)), inline_ok: true, inline: slot.as_ref() };
            let me_line = self.my_id().to_string();
            let line = self.unread_state.line;
            let shown = channel_posts(&self.posts);
            let line_at = line.and_then(|l| unread::line_index(&shown, &me_line, l.boundary, l.mine));
            let line_id = line_at.map(|n| shown[n].id.clone());
            if line_id != self.unread_state.line_id {
                self.row_heights.clear(); // the line is part of its row's height: cached heights are wrong once it moves
                self.unread_state.line_id = line_id;
            }
            let scroll = egui::ScrollArea::vertical().id_salt("channel_scroll").stick_to_bottom(true).auto_shrink(false).show(ui, |ui| {
                if self.more_history {
                    ui.vertical_centered(|ui| {
                        if self.loading_older.is_some() {
                            ui.label(RichText::new("Loading…").color(pal().faint));
                        } else if ui.button("Load earlier messages").clicked() {
                            load_older = true;
                        }
                    });
                }
                let mut prev: Option<&Post> = None;
                // Laying out formatted text is not free: rows well outside the visible area are replaced by a gap of their last known height.
                let clip = ui.clip_rect();
                if (ui.available_width() - self.row_width).abs() > 1.0 {
                    self.row_heights.clear(); // heights depend on the width
                    self.row_width = ui.available_width();
                }
                let scroll_to = self.jump.as_ref().and_then(|j| j.scroll(self.now));
                for (n, p) in shown.iter().copied().enumerate() {
                    let row_top = ui.cursor().top();
                    if let Some(&h) = self.row_heights.get(&p.id)
                        && scroll_to != Some(p.id.as_str())
                        && (row_top + h < clip.top() - 400.0 || row_top > clip.bottom() + 400.0)
                    {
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
                        if std::mem::take(&mut self.unread_state.scroll) {
                            ui.scroll_to_cursor(Some(egui::Align::TOP)); // the channel opened with unread messages: start at the first one
                        }
                        new_messages_line(ui);
                        ui.add_space(4.0);
                    }
                    let grouped = !new_day && !(line_at == Some(n)) && prev.is_some_and(|q| q.user_id == p.user_id && p.create_at.saturating_sub(q.create_at) < 300_000);
                    // a stable id per post, so widget state (code-block scrolling, copy buttons) does not shift when rows are culled
                    actions.push(ui.push_id(&p.id, |ui| draw_post(ui, p, grouped, &view, &mut ask, true)).inner);
                    ui.add_space(self.settings.density.gap(grouped, 14.0));
                    self.row_heights.insert(p.id.clone(), ui.cursor().top() - row_top);
                    if scroll_to == Some(p.id.as_str()) {
                        ui.scroll_to_rect(egui::Rect::from_x_y_ranges(ui.min_rect().x_range(), row_top..=ui.cursor().top()), Some(egui::Align::Center));
                    }
                    prev = Some(p);
                }
                if std::mem::take(&mut self.unread_state.jump) {
                    ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
                }
            });
            // with a "New messages" line, a way back down once the list is not at the bottom
            let at_bottom = scroll.state.unclamped_offset().y + scroll.inner_rect.height() >= scroll.content_size.y - 8.0;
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
        if let Some((channel, root, msg, files)) = reply {
            self.status.clear();
            if files.is_empty() && self.try_command(&channel, &root, &msg) {
                // sent as a command, not as a post
            } else {
                self.cmd(Cmd::Send { channel, root, msg, files });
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
        if toggle_alerts {
            self.alerts = !self.alerts;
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
        if let Some(i) = leave_team {
            self.ask_leave_team(i);
        }
        if join_team {
            self.open_join_team();
        }
        if let Some(id) = pick_channel {
            self.open_channel(id);
        }
        self.switcher_ui(ui);
        self.search_ui(ui);
        self.about_ui(ui);
        self.chans_ui(ui);
        self.teams_ui(ui);
        self.details_ui(ui);
        self.pins_ui(ui);
        self.files_ui(ui);
        self.threads_ui(ui);
        self.profile_ui(ui);
    }
}

fn main() -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default().with_inner_size([1280.0, 800.0]).with_min_inner_size([900.0, 500.0]);
    if let Some(icon) = about::window_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    let opts = eframe::NativeOptions { viewport, persist_window: true, ..Default::default() };
    // Before the event loop exists: a launch by link delivers its Apple event right after start-up, long before the first frame. The URLs
    // wait in the channel; the window's context (for waking an idle app) is known later.
    let (ext_tx, ext_rx) = channel();
    let wake = Arc::new(std::sync::OnceLock::<egui::Context>::new());
    let wake2 = wake.clone();
    url_handler::install(move |u| {
        if std::env::var_os("MATTERLESS_DEBUG").is_some() {
            eprintln!("[matterless] open-URL event received ({} bytes)", u.len());
        }
        let _ = ext_tx.send(u);
        if let Some(ctx) = wake2.get() {
            ctx.request_repaint(); // wakes an idle (or hidden) app so `logic` runs
        }
    });
    eframe::run_native(
        "matterless",
        opts,
        Box::new(move |cc| {
            let _ = wake.set(cc.egui_ctx.clone());
            Ok(Box::new(App::new(cc.egui_ctx.clone(), ext_rx)))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_initial_prefers_letters() {
        assert_eq!(sidebar_initial("ann"), 'A');
        assert_eq!(sidebar_initial("😀 bob"), 'B');
        assert_eq!(sidebar_initial("😀"), '😀');
        assert_eq!(sidebar_initial(""), '?');
    }

    #[test]
    fn avatar_colour_is_stable_per_id() {
        assert_eq!(avatar_color("abc"), avatar_color("abc"));
        assert_eq!(avatar_color(""), AVATARS[0]);
    }

    #[test]
    fn initials_from_names_and_usernames() {
        assert_eq!(initials("Team America"), "TA");
        assert_eq!(initials("tj"), "TJ");
        assert_eq!(initials("maya.ortiz"), "MO");
        assert_eq!(initials(""), "");
    }

    #[test]
    fn filter_is_case_insensitive_and_prefix_first() {
        let l: Vec<String> = ["off-topic", "Design-review", "desktop", "ops"].map(String::from).into();
        assert_eq!(filter(&l, "", 10), [0, 1, 2, 3]);
        assert_eq!(filter(&l, "DES", 10), [1, 2]);
        assert_eq!(filter(&l, "o", 2), [0, 3]); // prefixes (off-topic, ops) before substrings
        assert!(filter(&l, "zzz", 10).is_empty());
    }

    fn post(id: &str, root: &str, at: i64) -> Post {
        serde_json::from_value(serde_json::json!({"id": id, "user_id": "u", "channel_id": "c", "message": id, "create_at": at, "root_id": root})).unwrap()
    }

    #[test]
    fn replies_are_listed_in_the_channel_only_when_their_root_is_missing() {
        let posts = vec![post("a", "", 1), post("b", "a", 2), post("c", "gone", 3), post("d", "", 4)];
        let ids: Vec<&str> = channel_posts(&posts).iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["a", "c", "d"]); // b is shown in a's thread; c's root is not loaded so it stays visible
        assert_eq!(thread_root(&posts[1]), "a");
        assert_eq!(thread_root(&posts[0]), "a");
    }

    #[test]
    fn a_page_that_starts_after_everything_we_hold_means_posts_were_missed() {
        let held = vec![post("a", "", 1), post("b", "", 2)];
        let page = [post("x", "", 50), post("y", "", 60)];
        assert_eq!(gap_survivors(&held, &page).unwrap().len(), 0); // slept through 48 posts: start over from the page
        // a live post that arrived before the refetch answered is newer than the page's first post: it survives
        let mut with_live = held.clone();
        with_live.push(post("live", "", 70));
        let keep = gap_survivors(&with_live, &page).unwrap();
        assert_eq!(keep.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["live"]);
        assert!(gap_survivors(&held, &[post("b", "", 2), post("c", "", 3)]).is_none()); // overlap: nothing missed
        assert!(gap_survivors(&[], &page).is_none()); // first load
        assert!(gap_survivors(&held, &[]).is_none());
        assert!(gap_survivors(&[post("c", "", 100)], &[post("x", "", 50)]).is_none()); // we hold nothing older than the page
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

    #[test]
    fn file_names_are_shown_safely() {
        assert_eq!(clean_name("report.pdf"), "report.pdf");
        assert_eq!(clean_name("a\nb\tc\u{0}d"), "abcd");
        assert_eq!(clean_name("report\u{202E}fdp.exe"), "reportfdp.exe"); // no right-to-left override
        assert_eq!(clean_name("a\u{200B}b\u{FEFF}c\u{2028}d"), "abcd");
        let long = clean_name(&"x".repeat(100_000));
        assert_eq!(long.chars().count(), 121);
        assert!(long.ends_with('…'));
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
    fn edits_and_deletes_apply_once_and_only_where_the_post_is() {
        let mut posts = vec![post("a", "", 1), post("b", "", 2), post("r", "a", 3)];
        posts[0].reply_count = 4;
        let mut edited = post("a", "", 1);
        edited.message = "changed".into();
        edited.edit_at = 99;
        edited.reply_count = 0; // the server copy may lack what we hold
        assert!(apply_edit(&mut posts, &edited, false));
        assert!(apply_edit(&mut posts, &edited, false)); // our own request and the live echo: same result
        assert_eq!((posts[0].message.as_str(), posts[0].edit_at, posts[0].reply_count), ("changed", 99, 4));
        assert!(!apply_edit(&mut posts, &post("zzz", "", 5), false)); // not in this list
        assert!(apply_delete(&mut posts, "b"));
        assert!(!apply_delete(&mut posts, "b"));
        assert!(apply_delete(&mut posts, "a")); // a deleted root takes its replies with it
        assert!(posts.is_empty());
    }

    #[test]
    fn a_refetch_drops_posts_deleted_meanwhile_but_keeps_older_and_newer_ones() {
        let held = vec![post("old", "", 1), post("gone", "", 18), post("kept", "", 15), post("live", "", 90)];
        let page = [post("kept", "", 15), post("x", "", 20), post("y", "", 30)];
        let ids: Vec<String> = reconcile(held, &page).into_iter().map(|p| p.id).collect();
        assert_eq!(ids, ["old", "kept", "live"]); // "gone" sits inside the page's time range but is not in it: deleted
        assert_eq!(reconcile(vec![post("a", "", 1)], &[]).len(), 1); // an empty fetch says nothing
    }

    #[test]
    fn failed_edits_report_the_reason_and_never_lose_the_text() {
        assert_eq!(edit_failure_message("403: no permission", "my text", true), "Could not save your edit: 403: no permission");
        assert!(edit_failure_message("403: no permission", "my text", false).contains("my text")); // the editor could not be reopened
        let mut posts = vec![post("a", "", 1)];
        set_message(&mut posts, "a", "shown at once");
        assert_eq!(posts[0].message, "shown at once");
        set_message(&mut posts, "nobody", "ignored");
    }

    fn reaction(user: &str, post: &str, emoji: &str) -> Reaction {
        Reaction { user_id: user.into(), post_id: post.into(), emoji_name: emoji.into() }
    }

    #[test]
    fn reactions_are_grouped_in_order_and_toggled_idempotently() {
        let rs = vec![reaction("a", "p", "+1"), reaction("b", "p", "heart"), reaction("me", "p", "+1"), reaction("c", "p", "+1")];
        assert_eq!(group_reactions(&rs, "me"), [("+1".to_string(), 3, true), ("heart".to_string(), 1, false)]);
        assert!(group_reactions(&[], "me").is_empty());
        let mut posts = vec![post("p", "", 1), post("q", "", 2)];
        let r = reaction("me", "p", "tada");
        assert!(apply_reaction(&mut posts, &r, true));
        assert!(apply_reaction(&mut posts, &r, true)); // our request and the live echo
        assert_eq!(posts[0].metadata.reactions.len(), 1);
        assert!(apply_reaction(&mut posts, &r, false));
        assert!(apply_reaction(&mut posts, &r, false));
        assert!(posts[0].metadata.reactions.is_empty());
        assert!(!apply_reaction(&mut posts, &reaction("me", "nobody", "x"), true)); // not in this list
        // everything the picker offers can be shown and sent
        for g in 0..emoji::GROUPS.len() {
            for e in emoji::in_group(g) {
                assert!(valid_emoji_name(&e.send), "{}", e.send);
            }
        }
    }

    #[test]
    fn a_failure_undoes_the_screen_only_when_nothing_newer_is_in_flight() {
        let r = reaction("me", "p", "+1");
        let mut t = ReactionTracker::default();
        t.begin(&r); // click: add
        t.begin(&r); // quick second click: remove
        assert!(!t.finish(&r)); // the add fails, but the remove is still queued: do not guess
        assert!(t.finish(&r)); // the last one ends: now the screen may be corrected
        assert!(t.finish(&r)); // an unknown extra answer cannot underflow
        t.begin(&r);
        t.begin(&reaction("me", "p", "heart")); // other emoji are independent
        assert!(t.finish(&r));
    }

    #[test]
    fn history_starts_before_the_oldest_loaded_post() {
        assert_eq!(oldest_id(&[]), None);
        let posts = vec![post("old", "", 1), post("new", "", 2)];
        assert_eq!(oldest_id(&posts), Some("old"));
    }

    #[test]
    fn reply_chip_prefers_the_thread_pointer_on_replies() {
        let mut p = post("r", "root", 1);
        p.reply_count = 3; // servers may report the thread's count on replies too
        assert_eq!(reply_chip(&p).as_deref(), Some("Reply in a thread"));
        let mut root = post("root", "", 1);
        assert_eq!(reply_chip(&root), None);
        root.reply_count = 1;
        assert_eq!(reply_chip(&root).as_deref(), Some("1 reply"));
        root.reply_count = 4;
        assert_eq!(reply_chip(&root).as_deref(), Some("4 replies"));
    }

    #[test]
    fn a_reply_is_counted_once_and_only_when_its_root_is_loaded() {
        let mut posts = vec![post("root", "", 1)];
        let mut counted = HashSet::new();
        let reply = post("r1", "root", 2);
        assert!(apply_reply(&mut posts, &mut counted, &reply));
        assert!(!apply_reply(&mut posts, &mut counted, &reply)); // the echo of the same reply
        assert_eq!(posts[0].reply_count, 1);
        let early = post("r2", "not-loaded-yet", 3);
        assert!(!apply_reply(&mut posts, &mut counted, &early));
        assert!(!counted.contains("r2")); // not marked, so it can still be counted once the root loads
    }

    #[test]
    fn merge_keeps_live_posts_dedupes_sorts_and_caps() {
        let merged = merge_posts(vec![post("a", "", 1), post("b", "", 3)], vec![post("b", "", 3), post("c", "", 2)], 10);
        assert_eq!(merged.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["a", "c", "b"]);
        let capped = merge_posts(vec![post("a", "", 1), post("b", "", 2), post("c", "", 3)], vec![], 2);
        assert_eq!(capped.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["b", "c"]); // newest kept
    }

    #[test]
    fn search_text_is_capped_and_stripped_of_invisible_formatting() {
        assert_eq!(clean_to("paid \u{202E}fdp.exe\u{200B}", 160), "paid fdp.exe");
        assert_eq!(clean_to(&"x".repeat(300), 160).chars().count(), 161);
        assert_eq!(clean_to("", 160), "");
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
    fn presence_text_maps_to_four_states() {
        assert_eq!(Presence::parse("online"), Presence::Online);
        assert_eq!(Presence::parse("away"), Presence::Away);
        assert_eq!(Presence::parse("dnd"), Presence::Dnd);
        assert_eq!(Presence::parse("offline"), Presence::Offline);
        assert_eq!(Presence::parse("something new"), Presence::Offline);
        assert_eq!(Presence::parse(""), Presence::Offline);
    }

    #[test]
    fn reactor_tooltip_names_up_to_ten_and_counts_the_rest() {
        let names: HashMap<String, String> = [("u1", "alice"), ("u2", "bo\u{202E}b")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let (t, missing) = reactors_text("+1", &["u1", "me", "u2", "u3"], "me", &names);
        assert_eq!(t, ":+1:  4\nYou, alice, bob, …");
        assert_eq!(missing, ["u3"]);
        let many: Vec<String> = (0..13).map(|i| format!("x{i}")).collect();
        let ids: Vec<&str> = many.iter().map(String::as_str).collect();
        let (t, missing) = reactors_text("tada", &ids, "me", &names);
        assert!(t.ends_with("\nand 3 more") && t.starts_with(":tada:  13\n"));
        assert_eq!(missing.len(), 10); // only the ones shown are looked up
    }

    #[test]
    fn quick_bar_drops_the_least_important_tools_first() {
        use Tool::*;
        assert_eq!(bar_tools(7, 3, true), [Recent(0), Recent(1), Recent(2), Add, Save, Reply, More]);
        assert_eq!(bar_tools(6, 3, true), [Recent(0), Recent(1), Add, Save, Reply, More]);
        assert_eq!(bar_tools(4, 3, true), [Add, Save, Reply, More]);
        assert_eq!(bar_tools(3, 3, true), [Add, Reply, More]);
        assert_eq!(bar_tools(2, 3, true), [Add, More]);
        assert_eq!(bar_tools(1, 3, true), [More]);
        assert_eq!(bar_tools(0, 3, true), []);
        assert_eq!(bar_tools(5, 3, false), [Recent(0), Recent(1), Add, Save, More]); // no thread: no reply
        assert_eq!(bar_tools(20, 0, true), [Add, Save, Reply, More]);
    }

    #[test]
    fn the_last_team_and_channel_come_back_when_they_still_exist() {
        let team = |id: &str| Team { id: id.into(), display_name: id.into(), name: id.into(), delete_at: 0 };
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

    /// Collect every piece of text drawn this frame with its position (shapes nest).
    fn drawn_text(shapes: &[egui::epaint::ClippedShape], out: &mut Vec<(String, egui::Pos2)>) {
        fn walk(s: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
            match s {
                egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos)),
                egui::Shape::Vec(v) => v.iter().for_each(|x| walk(x, out)),
                _ => {}
            }
        }
        for c in shapes {
            walk(&c.shape, out);
        }
    }

    /// The owner saw the layout move by a few pixels when hovering a reaction. Hover every part of a message that has reactions and a
    /// reply link: nothing that was drawn without the pointer may move.
    #[test]
    fn hovering_a_message_never_moves_what_is_drawn() {
        hover_check(false, false, false);
    }

    #[test]
    fn hovering_never_moves_what_is_drawn_in_the_light_theme() {
        hover_check(true, false, false);
    }

    #[test]
    fn hovering_never_moves_a_grouped_message_with_its_time_shown() {
        hover_check(false, true, true);
        hover_check(true, true, true);
    }

    fn hover_check(light: bool, grouped: bool, always_time: bool) {
        settings::set_light(light); // per thread, so the other tests are not disturbed
        let post: Post = serde_json::from_str(
            r#"{"id":"p1","user_id":"u2","channel_id":"c1","message":"hello there, this is a rather long message so that it wraps over more than one line in the six hundred pixel wide column of the test, and then goes on a little more to be sure","create_at":1700000000000,"reply_count":2,
                "metadata":{"reactions":[{"user_id":"u3","post_id":"p1","emoji_name":"+1"},{"user_id":"me","post_id":"p1","emoji_name":"rofl"},{"user_id":"u3","post_id":"p1","emoji_name":"not_a_known_emoji"}]}}"#,
        )
        .unwrap();
        let names: HashMap<String, String> = [("u2".to_string(), "alice".to_string()), ("u3".to_string(), "bob".to_string())].into();
        let md = std::cell::RefCell::new(egui_commonmark::CommonMarkCache::default());
        let (prepared, want_avatars, want_files, seen, previews, editing) = (Default::default(), Default::default(), Default::default(), Default::default(), Default::default(), Default::default());
        let (avatars, files): (HashMap<String, PicState>, HashMap<String, PicState>) = Default::default();
        let (known, guard): (markdown::Known, std::cell::RefCell<HashMap<String, String>>) = Default::default();
        let video_len: HashMap<String, i64> = Default::default();
        let flags: HashSet<String> = Default::default();
        let recent = vec!["+1".to_string(), "grinning".to_string(), "white_check_mark".to_string()];
        let custom = custom_emoji::State::default();
        let view = PostView { twelve: true, always_time, names: &names, me: "me", md: &md, prepared: &prepared, known: &known, known_gen: 0, guard: &guard, avatars: &avatars, want_avatars: &want_avatars, files: &files, want_files: &want_files, now: 0.0, video_len: &video_len, video_ok: false, seen_files: &seen, previews: &previews, editing: &editing, flags: &flags, recent: &recent, modal_open: false, permalink: None, reveal: None, custom: &custom, inline_ok: false, inline: None };

        let ctx = egui::Context::default();
        theme(&ctx);
        ctx.set_theme(if light { egui::Theme::Light } else { egui::Theme::Dark });
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), vec2(900.0, 500.0));
        let frame = |pointer: Option<egui::Pos2>| {
            let mut ask = vec![];
            let mut input = egui::RawInput { screen_rect: Some(rect), ..Default::default() };
            input.events.push(match pointer {
                Some(p) => egui::Event::PointerMoved(p),
                None => egui::Event::PointerGone,
            });
            let mut out = ctx.run_ui(input, |ui| {
                ui.add_space(20.0);
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    ui.vertical(|ui| {
                        ui.set_width(600.0);
                        draw_post(ui, &post, grouped, &view, &mut ask, true);
                    });
                });
            });
            out.textures_delta.clear();
            let mut text = vec![];
            drawn_text(&out.shapes, &mut text);
            text
        };
        for _ in 0..3 {
            frame(None); // settle (egui sizes things over two passes)
        }
        let base = frame(None);
        assert!(base.iter().any(|(t, _)| t.contains("hello")) && base.len() >= 4, "nothing drawn: {base:?}");
        if always_time {
            assert!(base.iter().any(|(t, _)| t.contains("M") && t.contains(':')), "no time drawn on a grouped message: {base:?}");
        }
        let mut worst: Option<(egui::Pos2, String, egui::Pos2, egui::Pos2)> = None;
        for y in (10..200).step_by(5) {
            for x in (10..700).step_by(15) {
                let at = egui::pos2(x as f32, y as f32);
                frame(Some(at));
                let hovered = frame(Some(at));
                for (t, pos) in &base {
                    // the text must still be drawn where it was (hover may add things: a tooltip, the quick bar)
                    if !hovered.iter().any(|(t2, p2)| t2 == t && (p2.x - pos.x).abs() < 0.01 && (p2.y - pos.y).abs() < 0.01) {
                        let moved = hovered.iter().find(|(t2, _)| t2 == t).map(|(_, p)| *p).unwrap_or(egui::Pos2::ZERO);
                        worst.get_or_insert((at, t.clone(), *pos, moved));
                    }
                }
                frame(None);
                frame(None);
            }
        }
        assert!(worst.is_none(), "with the pointer at {:?}, {:?} moved from {:?} to {:?}", worst.as_ref().map(|w| w.0), worst.as_ref().map(|w| &w.1), worst.as_ref().map(|w| w.2), worst.as_ref().map(|w| w.3));
    }

    #[test]
    fn dm_other_picks_the_other_user() {
        assert_eq!(dm_other("aaa__bbb", "aaa"), Some("bbb"));
        assert_eq!(dm_other("aaa__bbb", "bbb"), Some("aaa"));
        assert_eq!(dm_other("aaa__aaa", "aaa"), Some("aaa")); // note to self
        assert_eq!(dm_other("not-a-dm", "aaa"), None);
    }
}
