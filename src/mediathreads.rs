// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The threads that fetch and decode pictures, emoji and videos for a session (one queue and thread per kind, a 3-thread pool for pictures from other sites, and the video player's download thread; see `worker::Session`).

use crate::sync::lock;
use crate::api::{self, *};
use crate::proto::{Evt, Key};
use crate::worker::Out;
use crate::video::{self, Media};
use crate::{embeds, media};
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
pub(crate) type VideoCache = Arc<std::sync::Mutex<Videos>>;
const VIDEO_CACHE_LEN: usize = 2;

#[derive(Default)]
pub(crate) struct Videos {
    kept: std::collections::VecDeque<(String, Arc<Vec<u8>>)>,
    /// Files of messages that burned or were deleted: one that still arrives is not kept.
    gone: std::collections::HashSet<String>,
}

/// These files' messages are gone: forget their videos.
pub(crate) fn forget_videos(cache: &VideoCache, ids: Vec<String>) {
    let mut c = lock(cache);
    c.kept.retain(|(i, _)| !ids.contains(i));
    if c.gone.len() > 5000 {
        c.gone.clear(); // (it only needs to outlive a download in flight)
    }
    c.gone.extend(ids);
}

/// Keep `bytes` for `id` (the newest `VIDEO_CACHE_LEN` are kept) and hand back the shared copy.
fn cache_video(cache: &VideoCache, id: &str, b: Arc<Vec<u8>>) -> Arc<Vec<u8>> {
    let mut c = lock(cache);
    if c.gone.contains(id) {
        return b;
    }
    c.kept.retain(|(i, _)| i != id);
    c.kept.push_back((id.to_string(), b.clone()));
    while c.kept.len() > VIDEO_CACHE_LEN {
        c.kept.pop_front();
    }
    b
}

pub(crate) struct Play {
    pub id: String,
    /// What the message says.
    pub size: u64,
    /// Of a burn-on-read message: never written to the disk.
    pub burn: bool,
    pub closed: Arc<Cancel>,
}

/// A thread that fetches the whole video for the player, one at a time: a player that closes, also because another file is played, ends its own.
pub(crate) fn spawn_play_thread(c: Client, out: Out, stop: Arc<AtomicBool>, cache: VideoCache) -> Sender<Play> {
    let (tx, rx) = channel::<Play>();
    thread::spawn(move || {
        while let Ok(Play { id, size, burn, closed }) = rx.recv() {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let hit = lock(&cache).kept.iter().find(|(i, _)| *i == id).map(|(_, b)| b.clone());
            let media = match hit {
                Some(b) => Ok(Media::Memory(b)),
                None if closed.is_on() => continue,
                None if burn && size > video::MAX_PREVIEW_BYTES => Err("a file of a burn-on-read message is never written to the disk, and this one is too large for memory".into()),
                // (never more than the message said: that was checked against the setting)
                None if size > video::MAX_PREVIEW_BYTES => video::spool(|w| c.until(&closed).download_to(&id, size, w).map(drop).map_err(|e| e.to_string())),
                None => c.until(&closed).file_bytes(&id, video::MAX_PREVIEW_BYTES).map(|b| Media::Memory(Arc::new(b))).map_err(|e| e.to_string()),
            };
            if closed.is_on() || stop.load(Ordering::Relaxed) {
                continue; // (what was read may be cut short)
            }
            if let Ok(Media::Memory(b)) = &media {
                cache_video(&cache, &id, b.clone());
            }
            out.send(Evt::VideoMedia(id, media));
        }
    });
    tx
}

/// The viewer's sharp copy of a picture: whether to try the original file first, the longest side, and what ends it.
pub(crate) struct Sharp {
    pub id: String,
    pub original: bool,
    pub side: u32,
    pub closed: Arc<Cancel>,
}

/// Its own thread, so these big downloads hold up no other picture. The viewer cancels what it no longer shows, so only the newest runs.
pub(crate) fn spawn_sharp_thread(c: Client, out: Out, stop: Arc<AtomicBool>) -> Sender<Sharp> {
    let (tx, rx) = channel::<Sharp>();
    thread::spawn(move || {
        for Sharp { id, original, side, closed } in rx {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            if closed.is_on() {
                continue;
            }
            let c = c.until(&closed);
            let decode = |b: &[u8]| if closed.is_on() { Err("closed".into()) } else { media::decode_large(b, side) }.map(|p| eframe::egui::ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.data));
            // the original has all the detail; one that is too large or of another kind leaves the server's preview
            let full = original.then(|| with_retry(false, || closed.is_on(), || c.file_bytes(&id, media::PICTURE.max_bytes)));
            let picture = full.and_then(|f| decode_fetched(f, decode).ok()).or_else(|| (!closed.is_on()).then(|| decode_fetched(with_retry(true, || closed.is_on(), || c.file_preview(&id)), decode).ok()).flatten());
            if !closed.is_on() && !stop.load(Ordering::Relaxed) {
                out.send(Evt::Sharp(id, picture));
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
                let next = lock(&rx).recv(); // (the lock is held only while waiting for the next key)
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
                let picture = done.unwrap_or_else(|_| Err("the picture reader crashed on this file".into()));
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

/// How many times one fetch waits out a rate limit before it gives up.
const RATE_WAITS: u32 = 3;

/// `f`, waiting as the server asks while it answers 429 (whatever `retry` says: nothing was fetched; this also holds back the rest of the
/// queue), and once more after a second for a network hiccup (never for a 4xx, which answers the same way again, nor when `retry` is
/// off). `closed` ends the waiting.
fn with_retry(retry: bool, closed: impl Fn() -> bool, f: impl Fn() -> Result<Vec<u8>, Box<dyn Error>>) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut r = f();
    for _ in 0..RATE_WAITS {
        let Some(wait) = r.as_ref().err().and_then(|e| e.downcast_ref::<RateLimited>()).map(|l| l.0) else { break };
        if !api::pause(wait, &closed) {
            return r;
        }
        r = f();
    }
    r.or_else(|e| {
        if !retry || e.is::<RateLimited>() || is_client_error(e.as_ref()) || is_unauthorized(e.as_ref()) || !api::pause(std::time::Duration::from_secs(1), &closed) {
            return Err(e);
        }
        f()
    })
}

/// A link picture gets one try: the image proxy may pass another site's 429 through, and a hostile link must not stall the queue.
fn fetch_picture(link: bool, closed: impl Fn() -> bool, f: impl Fn() -> Result<Vec<u8>, Box<dyn Error>>) -> Result<Vec<u8>, Box<dyn Error>> {
    if link { f() } else { with_retry(true, closed, f) }
}

/// Whether a failed fetch may work later: no connection, a failing or busy server. Not a refusal, and not what a decoder rejects.
fn may_pass(fetched: &Result<Vec<u8>, Box<dyn Error>>) -> bool {
    let Err(e) = fetched else { return false };
    e.is::<RateLimited>() || api::is_unreachable(e.as_ref()) || matches!(e.downcast_ref::<ureq::Error>(), Some(ureq::Error::StatusCode(408)))
}

/// The answer for a picture, and after a failure that may pass, the request to try again later.
fn answer(out: &Out, key: Key, picture: Result<media::Rgba, String>, later: bool) {
    let again = (later && picture.is_err()).then(|| key.clone());
    out.send(Evt::Picture(key, picture));
    if let Some(key) = again {
        out.send(Evt::PictureLater(key));
    }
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
        Key::Avatar(id) => with_retry(true, || out.closed(), || c.avatar(id)),
        Key::TeamIcon(id, _) => with_retry(true, || out.closed(), || c.team_icon(id)),
        _ => return,
    };
    let later = may_pass(&fetched);
    let picture = decode_fetched(fetched, media::decode_avatar);
    answer(out, key, picture, later);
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
            let fetched = fetch_picture(link, || out.closed(), fetch);
            let later = !link && may_pass(&fetched); // a link gets its one try (its card says why it failed)
            let picture = decode_fetched(fetched, |b| embeds::decode_for(id, b));
            answer(out, key, picture, later);
        }
        Key::Tile(id) | Key::Thumb(id) => {
            let small = matches!(key, Key::Thumb(_));
            let fetched = with_retry(true, || out.closed(), || if small { c.file_thumbnail(id) } else { c.file_preview(id) });
            let later = may_pass(&fetched);
            let picture = decode_fetched(fetched, |b| media::decode(b, if small { &media::THUMB } else { &media::TILE }));
            answer(out, key, picture, later);
        }
        Key::Gif(id) => {
            // the original file, all frames; any failure falls back to the still preview (see `Evt::Animation`)
            let anim = with_retry(false, || out.closed(), || c.file_bytes(id, media::GIF_MAX_BYTES)).map_err(|e| format!("download failed: {e}")).and_then(|b| guarded("the decoder crashed", || media::decode_gif(&b)));
            out.send(Evt::Animation(id.clone(), anim));
        }
        _ => {}
    }
}

/// A video's poster frame (no second try: a second 30 MB download is not worth it); the whole file is kept for the player.
pub(crate) fn load_poster(c: &Client, out: &Out, cache: &VideoCache, key: Key) {
    let Key::Video(id) = &key else { return };
    let fetched = with_retry(false, || out.closed(), || c.file_bytes(id, video::MAX_PREVIEW_BYTES)).map_err(|e| e.to_string());
    let poster = |bytes| {
        let p = video::poster(cache_video(cache, id, Arc::new(bytes)))?;
        out.send(Evt::VideoLength(id.clone(), p.duration_ms));
        Ok(p.picture)
    };
    let picture = fetched.and_then(|bytes| guarded("the picture reader crashed on this file", || poster(bytes)));
    out.send(Evt::Picture(key, picture));
}

/// A custom emoji: still or animated (GIF, WebP); a failure says why (the picker's hover text).
pub(crate) fn load_emoji(c: &Client, out: &Out, key: Key) {
    let Key::Emoji(id) = &key else { return };
    let fetched = with_retry(true, || out.closed(), || c.emoji_image(id));
    let later = may_pass(&fetched);
    match decode_fetched(fetched, media::decode_emoji) {
        Ok(media::EmojiPicture::Still(p)) => out.send(Evt::Picture(key, Ok(p))),
        Ok(media::EmojiPicture::Animated(a)) => out.send(Evt::EmojiAnim(id.clone(), a)),
        Err(e) => answer(out, key, Err(e), later),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_player_frees_the_download_thread_for_the_next_file() {
        let (url, there) = crate::api::tests::stuck(b"HTTP/1.1 200 OK\r\nContent-Length: 999\r\n\r\nsome");
        let (tx, rx) = std::sync::mpsc::sync_channel(9);
        let cache = VideoCache::default();
        cache_video(&cache, "b", Arc::new(vec![1]));
        let play = spawn_play_thread(Client::from_token(&url, "t").unwrap(), Out(tx, eframe::egui::Context::default(), None), Arc::default(), cache);
        let a = Arc::new(Cancel::default());
        play.send(Play { id: "a".into(), size: 999, burn: false, closed: a.clone() }).unwrap();
        let _open = there.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
        play.send(Play { id: "b".into(), size: 1, burn: true, closed: Arc::default() }).unwrap();
        assert!(rx.recv_timeout(std::time::Duration::from_millis(200)).is_err(), "the first still loads");
        a.cancel();
        let Ok(Evt::VideoMedia(id, Ok(Media::Memory(bytes)))) = rx.recv_timeout(std::time::Duration::from_secs(20)) else { panic!("nothing came") };
        assert_eq!((id.as_str(), &bytes[..]), ("b", &[1][..])); // and nothing of the first
    }

    #[test]
    fn a_sharp_copy_nobody_waits_for_is_not_fetched() {
        let (tx, rx) = std::sync::mpsc::sync_channel(9);
        let reply = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec();
        let sharp = spawn_sharp_thread(Client::from_token(&crate::api::tests::serve(reply), "t").unwrap(), Out(tx, eframe::egui::Context::default(), None), Arc::default());
        let gone = Arc::new(Cancel::default());
        gone.cancel();
        for (id, closed) in [("old", gone), ("new", Arc::default())] {
            sharp.send(Sharp { id: id.into(), original: false, side: 2048, closed }).unwrap();
        }
        let Ok(Evt::Sharp(id, None)) = rx.recv_timeout(std::time::Duration::from_secs(20)) else { panic!("nothing came") };
        assert_eq!(id, "new");
    }

    #[test]
    fn an_original_that_is_no_picture_leaves_the_servers_preview() {
        let url = crate::testhttp::serve(2, |r| {
            let mut body = std::io::Cursor::new(b"not a picture".to_vec());
            if r.line.ends_with("/preview") {
                body = Default::default();
                image::RgbaImage::new(3, 2).write_to(&mut body, image::ImageFormat::Png).unwrap();
            }
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.get_ref().len());
            [head.as_bytes(), body.get_ref()].concat()
        });
        let (tx, rx) = std::sync::mpsc::sync_channel(9);
        let sharp = spawn_sharp_thread(Client::from_token(&url, "t").unwrap(), Out(tx, eframe::egui::Context::default(), None), Arc::default());
        sharp.send(Sharp { id: "a".into(), original: true, side: 2048, closed: Arc::default() }).unwrap();
        let Ok(Evt::Sharp(_, Some(picture))) = rx.recv_timeout(std::time::Duration::from_secs(20)) else { panic!("nothing came") };
        assert_eq!(picture.resolution(), [3, 2]);
    }

    #[test]
    fn a_video_whose_message_is_gone_is_forgotten_and_not_kept_again() {
        let cache = VideoCache::default();
        let kept = || cache.lock().unwrap().kept.iter().map(|k| k.0.clone()).collect::<Vec<_>>();
        for id in ["a", "b"] {
            cache_video(&cache, id, Arc::new(vec![1]));
        }
        forget_videos(&cache, vec!["a".into(), "late".into()]);
        assert_eq!(kept(), ["b"]);
        // one that was still loading, through the thread itself: it is handed on, not kept
        let reply = b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nfilm".to_vec();
        let (tx, rx) = std::sync::mpsc::sync_channel(9);
        let play = spawn_play_thread(Client::from_token(&crate::api::tests::serve(reply), "t").unwrap(), Out(tx, eframe::egui::Context::default(), None), Arc::default(), cache.clone());
        play.send(Play { id: "late".into(), size: 4, burn: true, closed: Arc::default() }).unwrap();
        assert!(matches!(rx.recv_timeout(std::time::Duration::from_secs(20)), Ok(Evt::VideoMedia(_, Ok(Media::Memory(b)))) if *b == b"film"));
        assert_eq!(kept(), ["b"]);
    }

    #[test]
    #[cfg(unix)] // (the player runs nowhere else)
    fn a_large_file_is_played_from_the_disk_and_never_grows_past_its_size() {
        let n = video::MAX_PREVIEW_BYTES as usize + 1;
        let get = |claimed: usize, burn| {
            let reply = [format!("HTTP/1.1 200 OK\r\nContent-Length: {n}\r\nConnection: close\r\n\r\n").into_bytes(), vec![b'x'; n]].concat();
            let (tx, rx) = std::sync::mpsc::sync_channel(9);
            let play = spawn_play_thread(Client::from_token(&crate::api::tests::serve(reply), "t").unwrap(), Out(tx, eframe::egui::Context::default(), None), Arc::default(), Default::default());
            play.send(Play { id: "abc".into(), size: claimed as u64, burn, closed: Arc::default() }).unwrap();
            let Ok(Evt::VideoMedia(_, media)) = rx.recv_timeout(std::time::Duration::from_secs(60)) else { panic!("nothing came") };
            media
        };
        assert!(matches!(get(n, false), Ok(Media::File(f)) if f.metadata().unwrap().len() == n as u64));
        assert!(get(n - 1, false).is_err() && get(1, false).is_err()); // more than it said, on either way
        // burn-on-read: refused as too large for memory, and one that fits stays there
        assert!(get(n, true).is_err_and(|e| e.contains("never written")) && get(1, true).is_err_and(|e| !e.contains("never written")));
    }

    #[test]
    fn no_second_try_when_retry_is_off() {
        let calls = std::cell::Cell::new(0);
        let r = with_retry(false, || false, || {
            calls.set(calls.get() + 1);
            Err("boom".into())
        });
        assert!(r.is_err());
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn a_rate_limit_is_waited_out_and_sign_out_ends_it() {
        let calls = std::cell::Cell::new(0);
        let limited = || {
            calls.set(calls.get() + 1);
            match calls.get() {
                1 => Err(RateLimited(std::time::Duration::from_millis(1)).into()),
                _ => Ok(vec![1]),
            }
        };
        assert!(with_retry(false, || false, limited).is_ok());
        assert_eq!(calls.replace(0), 2);
        assert!(with_retry(true, || true, limited).is_err());
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn a_rate_limited_link_picture_is_not_waited_for() {
        let calls = std::cell::Cell::new(0);
        let r = fetch_picture(true, || false, || {
            calls.set(calls.get() + 1);
            Err(RateLimited(std::time::Duration::from_secs(60)).into())
        });
        assert!(r.is_err());
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn only_a_failure_that_may_pass_is_tried_later() {
        let status = |s| -> Result<Vec<u8>, Box<dyn Error>> { Err(ureq::Error::StatusCode(s).into()) };
        assert!(may_pass(&status(503)) && may_pass(&status(408)) && may_pass(&Err(ureq::Error::HostNotFound.into())));
        assert!(may_pass(&Err(RateLimited(std::time::Duration::from_secs(1)).into())));
        assert!(!may_pass(&status(404)) && !may_pass(&status(403)) && !may_pass(&Err("not a web address".into())) && !may_pass(&Ok(vec![])));
    }

    /// `catch_unwind` here and the helper programs rely on it.
    #[test]
    fn a_panic_unwinds_in_every_profile() {
        let toml = include_str!("../Cargo.toml");
        let release = toml.split("[profile.release]").nth(1).unwrap().split("\n[").next().unwrap();
        assert!(release.contains("panic = \"unwind\"") && !toml.contains("\"abort\""));
    }

    #[test]
    fn a_decoder_panic_is_a_failed_picture() {
        let r: Result<(), String> = decode_fetched(Ok(vec![1, 2]), |_| panic!("bad file"));
        assert_eq!(r, Err("the picture reader crashed on this file".to_string()));
        let r: Result<(), String> = decode_fetched(Ok(vec![1, 2]), |_| Err("nope".into()));
        assert_eq!(r, Err("the answer (2 bytes) could not be read as a picture: nope".to_string()));
    }
}
