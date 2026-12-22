// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The threads that fetch and decode pictures, emoji and videos for a session (one queue and thread per kind, a 3-thread pool for pictures from other sites, and the video player's download thread; see `worker::Session`).

use crate::api::{self, *};
use crate::proto::{Evt, Key};
use crate::worker::Out;
use crate::{embeds, media, video};
use std::{
    error::Error,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Sender, channel},
    },
    thread,
};

/// The last few whole videos downloaded (a poster needs the whole file, and so does the player): clicking play on a video whose poster was
/// just made needs no second download. Bounded: a video is at most `video::MAX_PREVIEW_BYTES`.
pub(crate) type VideoCache = Arc<std::sync::Mutex<std::collections::VecDeque<(String, Arc<Vec<u8>>)>>>;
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
pub(crate) fn spawn_play_thread(c: Client, out: Out, stop: Arc<AtomicBool>, cache: VideoCache) -> Sender<String> {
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

pub(crate) fn spawn_direct_pool(out: Out, stop: Arc<AtomicBool>) -> Sender<Key> {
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
                    Ok(bytes) => embeds::decode_for(id, &bytes).map_err(|e| format!("the answer ({} bytes) could not be read as a picture: {e}", bytes.len())),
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

/// Run `handle` on each key of one queue, on its own thread, until the session ends. Any failure (network, status, size, format, decoder
/// limits) just means "no picture": the initials or file line stay.
pub(crate) fn media_loop(c: &Client, out: &Out, stop: &Arc<AtomicBool>, mut handle: impl FnMut(&Client, &Out, Key) + Send + 'static) -> Sender<Key> {
    let (tx, rx) = channel::<Key>();
    let (c, out, stop) = (c.clone(), out.gated(stop), stop.clone());
    thread::spawn(move || {
        for key in rx {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            handle(&c, &out, key); // (answers through the gate: nothing is sent once the session ended)
        }
    });
    tx
}

/// `f`, and once more after a second for a network hiccup (never for a 4xx, which answers the same way again, nor when `retry` is off).
fn with_retry(retry: bool, f: impl Fn() -> Result<Vec<u8>, Box<dyn Error>>) -> Result<Vec<u8>, Box<dyn Error>> {
    f().or_else(|e| {
        if !retry || is_client_error(e.as_ref()) || is_unauthorized(e.as_ref()) {
            return Err(e);
        }
        thread::sleep(std::time::Duration::from_secs(1));
        f()
    })
}

/// A decoder panic (a bug in a library) is a failed picture with this reason, not a dead thread.
fn guarded<T>(crashed: &str, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err(crashed.into()))
}

/// Decode what was fetched; the error is the reason (shown only where a picture's failure has a place: link cards and the emoji picker).
fn decode_fetched<T>(fetched: Result<Vec<u8>, Box<dyn Error>>, decode: impl FnOnce(&[u8]) -> Result<T, String>) -> Result<T, String> {
    let bytes = fetched.map_err(|e| e.to_string())?;
    guarded("the picture reader crashed on this file", || decode(&bytes).map_err(|e| format!("the answer ({} bytes) could not be read as a picture: {e}", bytes.len())))
}

pub(crate) fn load_avatar(c: &Client, out: &Out, key: Key) {
    let fetched = match &key {
        Key::Avatar(id) => with_retry(true, || c.avatar(id)),
        Key::TeamIcon(id, _) => with_retry(true, || c.team_icon(id)),
        _ => return,
    };
    let picture = decode_fetched(fetched, media::decode_avatar).ok();
    out.send(Evt::Picture(key, picture));
}

/// Attached pictures and link preview pictures (direct loads go to `spawn_direct_pool`), and the original file of an animated GIF.
pub(crate) fn load_picture(c: &Client, out: &Out, key: Key) {
    match &key {
        Key::Picture(id) => {
            // a link preview picture that fails says why (shown on the card: the owner's server may have its image proxy off)
            let link = embeds::is_link_key(id);
            let fetch = || match embeds::target_of(id) {
                Some(url) => c.proxied_image(url),
                None => c.file_preview(id),
            };
            let picture = decode_fetched(with_retry(!link, fetch), |b| embeds::decode_for(id, b));
            if let (Err(e), true) = (&picture, link) {
                embeds::note_failure(id, e);
            }
            out.send(Evt::Picture(key, picture.ok()));
        }
        Key::Gif(id) => {
            // the original file, all frames; any failure falls back to the still preview (see `Evt::Animation`)
            let anim = c.file_bytes(id, media::GIF_MAX_BYTES).map_err(|e| format!("download failed: {e}")).and_then(|b| guarded("the decoder crashed", || media::decode_gif(&b)));
            out.send(Evt::Animation(id.clone(), anim));
        }
        _ => {}
    }
}

/// A video's poster frame (no second try: a second 30 MB download is not worth it); the whole file is kept for the player.
pub(crate) fn load_poster(c: &Client, out: &Out, cache: &VideoCache, key: Key) {
    let Key::Video(id) = &key else { return };
    let poster = |bytes: &[u8]| {
        let p = video::poster(cache_video(cache, id, bytes))?;
        out.send(Evt::VideoLength(id.clone(), p.duration_ms));
        Ok(p.picture)
    };
    let picture = decode_fetched(c.file_bytes(id, video::MAX_PREVIEW_BYTES), poster).ok();
    out.send(Evt::Picture(key, picture));
}

/// A custom emoji: still or animated (GIF, WebP); a failure says why (the picker's hover text).
pub(crate) fn load_emoji(c: &Client, out: &Out, key: Key) {
    let Key::Emoji(id) = &key else { return };
    match decode_fetched(with_retry(true, || c.emoji_image(id)), media::decode_emoji) {
        Ok(media::EmojiPicture::Still(p)) => out.send(Evt::Picture(key, Some(p))),
        Ok(media::EmojiPicture::Animated(a)) => out.send(Evt::EmojiAnim(id.clone(), a)),
        Err(e) => {
            embeds::note_failure(&format!("emoji:{id}"), &e);
            out.send(Evt::Picture(key, None));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_second_try_when_retry_is_off() {
        let calls = std::cell::Cell::new(0);
        let r = with_retry(false, || {
            calls.set(calls.get() + 1);
            Err("boom".into())
        });
        assert!(r.is_err());
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn a_decoder_panic_is_a_failed_picture() {
        let r: Result<(), String> = decode_fetched(Ok(vec![1, 2]), |_| panic!("bad file"));
        assert_eq!(r, Err("the picture reader crashed on this file".to_string()));
        let r: Result<(), String> = decode_fetched(Ok(vec![1, 2]), |_| Err("nope".into()));
        assert_eq!(r, Err("the answer (2 bytes) could not be read as a picture: nope".to_string()));
    }
}
