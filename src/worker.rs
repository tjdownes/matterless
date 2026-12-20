// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The worker side: the thread that does the REST calls, the signed-in `Session`, the media threads and `handle`, the one place a `Cmd` becomes work.

use crate::api::{self, *};
use crate::proto::{Cmd, Evt, Key};
use crate::{admin, attach, categories, channels::ChanAct, commands, complete, details, embeds, files, media, serverprefs, teams::{self, TeamAct}, threads, video};
use eframe::egui;
use std::{
    error::Error,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
};

#[derive(Clone)]
pub(crate) struct Out(pub(crate) Sender<Evt>, pub(crate) egui::Context, pub(crate) Option<Arc<AtomicBool>>);

impl Out {
    pub(crate) fn send(&self, e: Evt) {
        if self.2.as_ref().is_some_and(|stop| stop.load(Ordering::Relaxed)) {
            return; // the session that asked has ended: a late answer must not reach the next one
        }
        let _ = self.0.send(e);
        self.1.request_repaint();
    }

    /// The same channel, but silent once `stop` is set (the session was signed out).
    pub(crate) fn gated(&self, stop: &Arc<AtomicBool>) -> Out {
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

pub(crate) fn worker(rx: Receiver<Cmd>, out: Out) {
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
