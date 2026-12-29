// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Attaching files to a message (spec 058): the checks shared by drag and drop, the Attach button and paste, the native file picker (on its
//! own thread, because the dialog blocks) and turning a pasted image into a PNG file. (A child of the crate root, so it sees its constants.)

use crate::sync::lock;
use crate::attach;
use super::{App, Cmd, MAX_ATTACH, MAX_UPLOAD, clean_name, media, upload_name};
use eframe::egui;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc::Sender};

/// Where an attached file is: on its way to the server, there (with the id the post will carry), or refused.
#[derive(Clone, Debug, PartialEq)]
pub enum Up {
    /// Not started: at most `MAX_ACTIVE` files upload at once.
    Waiting,
    Uploading,
    Done(String),
    Failed(String),
}

/// The files waiting to go with messages (those of the open thread are in `Thread`).
#[derive(Default)]
pub struct State {
    /// Files dropped on the window, waiting to be sent with the next message in this channel: path, name, size.
    pub open: Vec<Att>,
    /// Attachments of other channels (like drafts).
    pub stash: std::collections::HashMap<String, Vec<Att>>,
    /// Attachments of thread replies that are not open now (like `ui_thread::Panel::drafts`), by root id.
    pub threads: std::collections::HashMap<String, Vec<Att>>,
    /// File pickers still open (each is a modal).
    pub pickers: usize,
}

/// A file waiting to go with a message (spec 062): it is uploaded as soon as it is attached, and keeps the id the server gave it.
#[derive(Clone)]
pub struct Att {
    pub path: PathBuf,
    /// The cleaned name that is shown and was uploaded.
    pub name: String,
    pub size: u64,
    /// Names this file for the answers of its upload and its thumbnail (never reused in a run), so an answer for a chip that was
    /// removed, or of an earlier sign-in, finds nothing and is dropped.
    pub uid: u64,
    pub channel: String,
    pub up: Up,
    /// When the upload started (a file that gets no answer for `STUCK` is marked failed).
    pub since: Option<std::time::Instant>,
    /// Counts the tries (starts, retries): an answer of an earlier try is ignored.
    pub attempt: u32,
    /// A small picture of an image file (96 px at most), made while it uploads.
    pub thumb: Option<egui::TextureHandle>,
}

static UIDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// The state of a box's files, as far as sending goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Gate {
    Ready,
    Uploading,
    Failed,
}

/// May the message go now? Only when every file is on the server.
pub fn gate(list: &[Att]) -> Gate {
    if list.iter().any(|a| matches!(a.up, Up::Uploading | Up::Waiting)) {
        Gate::Uploading
    } else if list.iter().any(|a| matches!(a.up, Up::Failed(_))) {
        Gate::Failed
    } else {
        Gate::Ready
    }
}

/// The server's ids of the files that are there.
pub fn ids(list: &[Att]) -> Vec<String> {
    list.iter().filter_map(|a| if let Up::Done(id) = &a.up { Some(id.clone()) } else { None }).collect()
}

/// A file that is on the server already: another device attached it to the draft. There is no local file, so no thumbnail.
pub fn on_server(id: &str, name: &str, size: u64, channel: &str) -> Att {
    let uid = UIDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Att { path: PathBuf::new(), name: name.to_string(), size, uid, channel: channel.to_string(), up: Up::Done(id.to_string()), since: None, attempt: 0, thumb: None }
}

/// Shown when Send is pressed while a file is still on its way (cleared again by the answer).
pub const STILL: &str = "Still uploading the last files. Wait for it to finish.";
/// Shown when Send is pressed with a file that did not upload.
pub const FAILED_FILE: &str = "A file did not upload. Retry it or remove it first.";

/// Where a finished pick or paste belongs: a channel's composer (by channel id) or a thread's (root post id, and the channel it is in).
#[derive(Clone, Debug, PartialEq)]
pub enum Dest {
    Channel(String),
    Thread(String, String),
    /// My profile picture (the picker takes one picture).
    Avatar,
    /// The picture of a new custom emoji (one).
    Emoji,
    /// The icon of this team (one).
    TeamIcon(String),
    /// The server's brand image, on the Admin console's Customization page (one).
    Brand,
    /// A file for a bookmark of this channel (the picker takes one).
    Bookmark(String),
    /// A field of an integration's form (`interact.rs`): which opening, the field's name, and whether it takes several.
    Form { form: u64, field: String, multi: bool },
}

/// Uploads running at once (the others wait), the bytes that may wait in all boxes together, and how long an upload may stay unanswered.
pub const MAX_ACTIVE: usize = 3;
/// `MAX_PENDING` is what one box may hold, `MAX_PENDING_ALL` all boxes together (the ones of other channels and threads too).
pub const MAX_PENDING: u64 = 200 << 20;
pub const MAX_PENDING_ALL: u64 = 1 << 30;
/// Longer than the upload's own 10 minute HTTP timeout: a card is only failed here if its thread is lost.
pub const STUCK: std::time::Duration = std::time::Duration::from_secs(660);
/// Upload threads that exist right now (reserved when one is asked for, released when it ends); the limit counts these, not cards.
pub static IN_FLIGHT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Releases an `IN_FLIGHT` slot when the upload thread ends, however it ends.
pub struct Slot;
impl Drop for Slot {
    fn drop(&mut self) {
        IN_FLIGHT.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The answer of a picker or a paste job. The channel of a session that ended is closed.
pub struct Done {
    pub dest: Dest,
    pub result: Result<Vec<PathBuf>, String>,
    /// Files made by us (pasted images): deleted again when nobody takes them.
    pub ours: bool,
    /// Answer of an open file picker (a modal that is counted until this arrives); false for pastes, which never counted.
    pub picker: bool,
}

/// Images larger than this many pixels are refused before anything is encoded (a decompression-bomb guard for the clipboard).
const MAX_PIXELS: u64 = 32_000_000;

/// Add one file to a composer's list (it waits for its upload to start), or say why not. Used by drag and drop, the picker and paste
/// alike. `room` is what is left of `MAX_PENDING_ALL`; one box may also hold at most `MAX_PENDING`.
pub fn add(list: &mut Vec<Att>, path: &Path, channel: &str, room: u64) -> Result<(), String> {
    add_up_to(MAX_ATTACH, list, path, channel, room)
}

/// The same for a list that may hold `max` files.
pub fn add_up_to(max: usize, list: &mut Vec<Att>, path: &Path, channel: &str, room: u64) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => Err("Links are not attached; choose the file itself.".into()),
        Ok(m) if m.is_file() && m.len() <= MAX_UPLOAD && list.len() < max => {
            if list.iter().any(|a| a.path == path) {
                return Ok(());
            }
            let held: u64 = list.iter().map(|a| a.size).sum();
            if m.len() > room || held + m.len() > MAX_PENDING {
                return Err(format!("{} would take the files waiting to be sent over {}: send some first.", clean_name(&upload_name(path)), media::human_size(if m.len() > room { MAX_PENDING_ALL } else { MAX_PENDING } as i64)));
            }
            let name = clean_name(&upload_name(path));
            let uid = UIDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            list.push(Att { path: path.to_path_buf(), name: name.clone(), size: m.len(), uid, channel: channel.to_string(), up: Up::Waiting, since: None, attempt: 0, thumb: None });
            Ok(())
        }
        Ok(m) if m.is_file() && m.len() > MAX_UPLOAD => Err(format!("{} is bigger than {}.", clean_name(&upload_name(path)), media::human_size(MAX_UPLOAD as i64))),
        Ok(m) if m.is_file() => Err(format!("At most {max} files go with one message.")),
        _ => Err("Only files can be attached (not folders).".into()),
    }
}

/// What a thumbnail may cost: a picture over 24 MB or 8000 px a side (or needing more than 128 MB beside the file to decode) gets the plain file card instead;
/// the result is 96 px at most.
const THUMB: media::Limits = media::Limits { max_bytes: 24 << 20, max_side: 8000, max_alloc: 128 << 20, out_side: 96, square: false, gif: true, webp: true };

fn decode_thumb(bytes: &[u8]) -> Result<media::Rgba, String> {
    media::decode(bytes, &media::Limits { max_alloc: THUMB.max_alloc.saturating_sub(media::progressive_extra(bytes)), ..THUMB })
}

/// The thumbnail of an image file's bytes (None for anything else or when it does not decode: the card shows a file icon then).
#[cfg(test)]
pub fn thumbnail(name: &str, bytes: &[u8]) -> Option<media::Rgba> {
    is_picture_name(&name.to_ascii_lowercase()).then(|| decode_thumb(bytes).ok()).flatten()
}

/// Make the thumbnail of the picture at `path` on its own thread and hand it to `done`; the upload does not wait for it. The file is opened
/// here, so a pasted file deleted after its upload can still be read.
pub fn spawn_thumbnail(name: &str, path: &Path, done: impl FnOnce(media::Rgba) + Send + 'static) {
    if !is_picture_name(&name.to_ascii_lowercase()) {
        return;
    }
    let Ok((f, len)) = open_file(path) else { return };
    if len > THUMB.max_bytes {
        return;
    }
    std::thread::spawn(move || {
        // one at a time: a decode can take `THUMB.max_alloc`; the waiting threads hold only their open file
        // shortcut: a queue of threads, and the file is read under the lock (reading first would hold up to `THUMB.max_bytes` per waiting
        // thread), so one slow cloud file delays the other thumbnails; use one decoding thread with a channel if that ever matters
        static DECODING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _one = lock(&DECODING);
        let work = move || {
            let mut bytes = Vec::with_capacity(len as usize);
            f.take(THUMB.max_bytes + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            decode_thumb(&bytes)
        };
        if let Ok(Ok(p)) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
            done(p);
        }
    });
}

fn is_picture_name(lower: &str) -> bool {
    [".png", ".jpg", ".jpeg", ".gif", ".webp"].iter().any(|e| lower.ends_with(e))
}

/// A file to upload, open, with its size (it may have changed since it was attached, so it is checked again here).
pub fn open_file(p: &Path) -> Result<(File, u64), String> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        // never wait for a writer if the path was swapped for a named pipe since it was checked, and never follow a link it was swapped for
        // (the kind is checked on the open file).
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    let f = o.open(p).map_err(|e| format!("cannot read {}: {e}", upload_name(p)))?;
    let meta = f.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > MAX_UPLOAD {
        return Err(format!("{} is not a file or is bigger than {}", upload_name(p), media::human_size(MAX_UPLOAD as i64)));
    }
    Ok((f, meta.len()))
}

/// Size and modification time of an open file: taken before and after an upload to see whether it was changed meanwhile.
pub fn stamp(f: &File) -> Option<(u64, std::time::SystemTime)> {
    f.metadata().and_then(|m| Ok((m.len(), m.modified()?))).ok()
}

/// Where pasted images are kept until they are sent: a private folder in the user's cache (owner only).
fn paste_dir() -> Option<PathBuf> {
    crate::userdirs::cache().map(|d| d.join("matterless").join("paste"))
}

/// True for a file in the paste folder (the only files the app deletes by itself).
pub fn is_pasted(p: &Path) -> bool {
    paste_dir().is_some_and(|d| p.starts_with(d) && !p.components().any(|c| c == std::path::Component::ParentDir))
}

/// Delete a pasted file (not any other file).
pub fn forget(p: &Path) {
    if is_pasted(p) {
        let _ = std::fs::remove_file(p);
    }
}

/// At start: pasted images left over from an earlier run (a crash, a failed send) are removed once a day old (another running copy of the
/// app keeps its fresh ones).
pub fn clean_stale() {
    let Some(d) = paste_dir().and_then(|d| std::fs::read_dir(d).ok()) else { return };
    let old = std::time::Duration::from_secs(24 * 3600);
    for e in d.flatten() {
        if e.metadata().ok().filter(|m| m.is_file()).and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|a| a > old) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Write `pixels` as an RGBA PNG (straight alpha) into `out`, a few thousand pixels at a time, so no second copy of the picture is made.
/// Refuses a wrong pixel count, an empty image, more than `MAX_PIXELS` and a result over the upload limit.
pub fn encode_png(pixels: &[egui::Color32], w: usize, h: usize, out: impl Write) -> Result<(), String> {
    let count = (w as u64).saturating_mul(h as u64);
    if count == 0 || w > u32::MAX as usize || h > u32::MAX as usize {
        return Err("The clipboard picture is empty.".into());
    }
    if count > MAX_PIXELS {
        return Err(format!("The clipboard picture is too big ({} million pixels; at most {}).", count / 1_000_000, MAX_PIXELS / 1_000_000));
    }
    if pixels.len() as u64 != count {
        return Err("The clipboard picture could not be read.".into());
    }
    let mut out = Capped { out, left: MAX_UPLOAD, over: false, failed: None };
    let encoded = (|| {
        let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut header = enc.write_header()?;
        let mut rows = header.stream_writer()?;
        let mut buf = [0u8; 16 * 1024];
        for part in pixels.chunks(buf.len() / 4) {
            for (to, c) in buf.as_chunks_mut::<4>().0.iter_mut().zip(part) {
                *to = c.to_srgba_unmultiplied();
            }
            rows.write_all(&buf[..part.len() * 4])?;
        }
        rows.finish()?;
        header.finish()
    })();
    if out.over {
        return Err(format!("The picture is bigger than {} once encoded.", media::human_size(MAX_UPLOAD as i64)));
    }
    // the encoder writes its last chunk while being dropped and ignores an error there, so `failed` is asked too
    let flushed = encoded.and_then(|()| out.flush().map_err(Into::into));
    let failed = out.failed.map_or(flushed, |e| Err(e.into()));
    failed.map_err(|e: png::EncodingError| format!("Could not save the picture: {e}"))
}

/// Passes at most `left` bytes on; `over` says that more were offered, `failed` keeps an error of the writer underneath.
struct Capped<W> {
    out: W,
    left: u64,
    over: bool,
    failed: Option<std::io::Error>,
}

impl<W: Write> Write for Capped<W> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        if b.len() as u64 > self.left {
            self.over = true;
            return Err(std::io::Error::other("too big"));
        }
        let n = self.out.write(b).inspect_err(|e| {
            if e.kind() != std::io::ErrorKind::Interrupted {
                self.failed = Some(std::io::Error::new(e.kind(), e.to_string()));
            }
        })?;
        self.left -= n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.out.flush()
    }
}

/// Make a new owner-only file `image-<date>-<time>.png` in `dir` (made if needed, owner only) and let `write` fill it; never overwrites, and
/// a file that could not be filled is removed.
fn save_png(dir: &Path, stamp: &str, write: impl FnOnce(&mut File) -> Result<(), String>) -> Result<PathBuf, String> {
    let fail = |e: std::io::Error| format!("Could not save the picture: {e}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        use std::os::unix::fs::PermissionsExt;
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(fail)?;
        // a folder that already existed with looser rights is tightened; if it is not ours this fails and nothing is saved
        if std::fs::metadata(dir).map_err(fail)?.permissions().mode() & 0o077 != 0 {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(fail)?;
        }
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(dir).map_err(fail)?;
    for n in 0..100 {
        let name = if n == 0 { format!("image-{stamp}.png") } else { format!("image-{stamp}-{}.png", n + 1) };
        let path = dir.join(name);
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        match o.open(&path) {
            Ok(mut f) => {
                let written = write(&mut f);
                drop(f);
                return written.map(|()| path.clone()).inspect_err(|_| {
                    let _ = std::fs::remove_file(&path);
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(fail(e)),
        }
    }
    Err("Could not save the picture: too many pasted pictures with the same name".into())
}

/// Open the system's file picker on its own thread (it blocks); the chosen files (none when cancelled) come back as a `Done`.
#[allow(clippy::disallowed_methods)] // a test run opens no dialog: as if it was closed
pub fn pick(ctx: &egui::Context, tx: &Sender<Done>, dest: Dest) {
    let (ctx, tx) = (ctx.clone(), tx.clone());
    std::thread::spawn(move || {
        // an answer is always sent, even if the dialog panics: the window counts open pickers
        let (picture, emoji) = (matches!(dest, Dest::Avatar | Dest::Brand | Dest::TeamIcon(_)), dest == Dest::Emoji);
        let (form, one) = (matches!(dest, Dest::Form { .. }), matches!(dest, Dest::Bookmark(_) | Dest::Form { multi: false, .. }));
        let files = std::panic::catch_unwind(move || {
            if cfg!(test) {
                return None;
            }
            let d = rfd::FileDialog::new();
            if emoji {
                d.set_title("Choose an emoji picture").add_filter("Pictures (PNG, GIF, JPEG)", &["png", "gif", "jpg", "jpeg"]).pick_file().map(|p| vec![p])
            } else if picture {
                d.set_title("Choose a picture").add_filter("Pictures (PNG, JPEG)", &["png", "jpg", "jpeg"]).pick_file().map(|p| vec![p])
            } else if one {
                d.set_title(if form { "Choose a file for the form" } else { "Choose a file to bookmark" }).pick_file().map(|p| vec![p])
            } else {
                d.set_title("Attach files").pick_files()
            }
        })
        .ok()
        .flatten()
        .unwrap_or_default();
        let _ = tx.send(Done { dest, result: Ok(files), ours: false, picker: true });
        ctx.request_repaint();
    });
}

/// The files on the clipboard (copied in Finder): absolute paths only, and at most one more than a message may carry (so the surplus is
/// reported by `add`) before the disk is touched. Empty when there are none, and always elsewhere than macOS (Explorer sends no text, so
/// no paste event arrives there).
#[allow(clippy::disallowed_methods)] // a test run does not read the user's clipboard
pub fn clipboard_files() -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    if !cfg!(test)
        && let Ok(list) = arboard::Clipboard::new().and_then(|mut c| c.get().file_list()) {
        return only_absolute(list);
    }
    vec![]
}

#[cfg(any(target_os = "macos", test))]
fn only_absolute(list: Vec<PathBuf>) -> Vec<PathBuf> {
    list.into_iter().filter(|p| p.is_absolute()).take(MAX_ATTACH + 1).collect()
}

/// Turn a pasted picture into a PNG file on its own thread (encoding a large one takes a moment).
pub fn paste(ctx: &egui::Context, tx: &Sender<Done>, dest: Dest, img: Arc<egui::ColorImage>) {
    if crate::store::demo() {
        return; // demo mode writes nothing but its screenshot
    }
    let (ctx, tx) = (ctx.clone(), tx.clone());
    std::thread::spawn(move || {
        let [w, h] = img.resolution();
        let stamp = jiff::ZonedDateTime::now().strftime("%Y%m%d-%H%M%S").to_string();
        let result = paste_dir()
            .ok_or_else(|| "No place to keep the picture.".to_string())
            .and_then(|dir| save_png(&dir, &stamp, |f| encode_png(img.pixels(), w, h, std::io::BufWriter::new(f))));
        if let Err(e) = tx.send(Done { dest, result: result.map(|p| vec![p]), ours: true, picker: false }) {
            e.0.result.iter().flatten().for_each(|p| forget(p)); // signed out meanwhile: nobody takes it
        }
        ctx.request_repaint();
    });
}

/// The composer side: what arrives from the picker, and the uploads.
impl App {
    /// Files chosen in the picker or made from a pasted picture arrive here (spec 058).
    pub(crate) fn drain_attach(&mut self) {
        while let Ok(d) = self.attach_rx.try_recv() {
            if d.picker {
                self.attach.pickers = self.attach.pickers.saturating_sub(1);
            }
            let paths = match d.result {
                Ok(p) => p,
                Err(e) => {
                    self.status = e;
                    continue;
                }
            };
            if d.dest == Dest::Avatar {
                if let Some(p) = paths.into_iter().next() {
                    self.upload_picture(p);
                }
                continue;
            }
            if let Dest::TeamIcon(team) = &d.dest {
                if let Some(p) = paths.into_iter().next() {
                    self.team_icon_picked(team, p);
                }
                continue;
            }
            if d.dest == Dest::Emoji {
                if let Some(m) = &mut self.emoji_mgr {
                    m.file = paths.into_iter().next().or_else(|| m.file.take()); // cancelled: the earlier choice stays
                }
                continue;
            }
            if d.dest == Dest::Brand {
                if let Some(p) = paths.into_iter().next() {
                    self.brand_picked(p);
                }
                continue;
            }
            if let Dest::Bookmark(channel) = &d.dest {
                if let Some(p) = paths.into_iter().next() {
                    self.bookmark_file(channel.clone(), p);
                }
                continue;
            }
            if let Dest::Form { form, field, .. } = &d.dest {
                let room = attach::MAX_PENDING_ALL.saturating_sub(self.all_atts().map(|a| a.size).sum());
                self.interact.add_files(*form, field, &paths, room);
                continue;
            }
            // Where it belongs now: the composer it was started for, whichever is open at this moment.
            let open_thread = matches!(&d.dest, Dest::Thread(r, _) if self.thread.as_ref().is_some_and(|t| t.root == *r));
            let mut room = attach::MAX_PENDING_ALL.saturating_sub(self.all_atts().map(|a| a.size).sum());
            let (list, channel) = match &d.dest {
                Dest::Avatar | Dest::Emoji | Dest::Brand | Dest::TeamIcon(_) | Dest::Bookmark(_) | Dest::Form { .. } => (None, String::new()), // handled above
                Dest::Channel(c) if self.current.as_ref() == Some(c) => (Some(&mut self.attach.open), c.clone()),
                Dest::Channel(c) => (Some(self.attach.stash.entry(c.clone()).or_default()), c.clone()),
                Dest::Thread(_, ch) if open_thread => (self.thread.as_mut().map(|t| &mut t.attachments), ch.clone()),
                Dest::Thread(r, ch) => (Some(self.attach.threads.entry(r.clone()).or_default()), ch.clone()),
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
    pub(crate) fn all_atts(&self) -> impl Iterator<Item = &Att> {
        self.attach.open.iter().chain(self.attach.stash.values().flatten()).chain(self.attach.threads.values().flatten()).chain(self.thread.iter().flat_map(|t| t.attachments.iter())).chain(self.interact.files())
    }

    fn all_atts_mut(&mut self) -> impl Iterator<Item = &mut Att> {
        self.attach.open.iter_mut().chain(self.attach.stash.values_mut().flatten()).chain(self.attach.threads.values_mut().flatten()).chain(self.thread.iter_mut().flat_map(|t| t.attachments.iter_mut())).chain(self.interact.files_mut())
    }

    pub(crate) fn find_att(&mut self, uid: u64) -> Option<&mut Att> {
        self.all_atts_mut().find(|a| a.uid == uid)
    }

    /// Start waiting uploads while fewer than `MAX_ACTIVE` upload threads exist, and fail a card whose thread got no answer for `STUCK`.
    pub(crate) fn pump_uploads(&mut self) {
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

    /// Upload a file that failed once more.
    pub(crate) fn retry_upload(&mut self, uid: u64) {
        let Some(a) = self.find_att(uid).filter(|a| matches!(a.up, attach::Up::Failed(_))) else { return };
        a.up = attach::Up::Waiting; // `pump_uploads` starts it
        if self.status == attach::FAILED_FILE {
            self.status.clear();
        }
    }

    pub(crate) fn any_uploading(&self) -> bool {
        self.all_atts().any(|a| matches!(a.up, attach::Up::Waiting | attach::Up::Uploading))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_paths_are_absolute_and_capped() {
        let mut l: Vec<PathBuf> = vec!["relative.png".into(), "".into()];
        l.extend((0..MAX_ATTACH + 4).map(|n| std::env::temp_dir().join(format!("f{n}"))));
        let r = only_absolute(l);
        assert_eq!(r.len(), MAX_ATTACH + 1);
        assert!(r.iter().all(|p| p.is_absolute()));
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("matterless-attach-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn add_checks_kind_count_and_duplicates() {
        let d = scratch("add");
        let f = d.join("a.txt");
        std::fs::write(&f, b"hi").unwrap();
        let mut list = Vec::new();
        assert!(add(&mut list, &f, "c", u64::MAX).is_ok());
        assert!(add(&mut list, &f, "c", u64::MAX).is_ok());
        assert_eq!(list.len(), 1, "the same file is added once");
        assert_eq!(list[0].name, "a.txt");
        assert_eq!(list[0].size, 2);
        assert_eq!(list[0].up, Up::Waiting);
        assert!(add(&mut list, &d, "c", u64::MAX).unwrap_err().contains("not folders"));
        #[cfg(unix)]
        {
            let l = d.join("link");
            std::os::unix::fs::symlink(&f, &l).unwrap();
            assert!(add(&mut list, &l, "c", u64::MAX).unwrap_err().contains("Links"));
        }
        assert!(add(&mut list, &d.join("missing"), "c", u64::MAX).is_err());
        for n in 0..MAX_ATTACH {
            let g = d.join(format!("f{n}"));
            std::fs::write(&g, b"x").unwrap();
            let _ = add(&mut list, &g, "c", u64::MAX);
        }
        assert_eq!(list.len(), MAX_ATTACH);
        let extra = d.join("extra");
        std::fs::write(&extra, b"x").unwrap();
        assert!(add(&mut list, &extra, "c", u64::MAX).unwrap_err().contains("At most"));
        let _ = std::fs::remove_dir_all(d);
    }

    fn png_of(w: usize, h: usize) -> Vec<u8> {
        let mut out = Vec::new();
        encode_png(&vec![egui::Color32::from_rgb(200, 100, 50); w * h], w, h, &mut out).unwrap();
        out
    }

    fn att(up: Up) -> Att {
        Att { path: PathBuf::from("x"), name: "x".into(), size: 1, uid: 1, channel: "c".into(), up, since: None, attempt: 0, thumb: None }
    }

    #[test]
    fn sending_waits_for_every_file_and_uses_their_ids() {
        assert_eq!(gate(&[]), Gate::Ready);
        assert_eq!(gate(&[att(Up::Done("a".into()))]), Gate::Ready);
        assert_eq!(gate(&[att(Up::Done("a".into())), att(Up::Uploading)]), Gate::Uploading);
        assert_eq!(gate(&[att(Up::Waiting)]), Gate::Uploading);
        assert_eq!(gate(&[att(Up::Failed("no".into())), att(Up::Uploading)]), Gate::Uploading);
        assert_eq!(gate(&[att(Up::Failed("no".into())), att(Up::Done("a".into()))]), Gate::Failed);
        assert_eq!(ids(&[att(Up::Done("a".into())), att(Up::Failed("e".into())), att(Up::Done("b".into()))]), ["a", "b"]);
    }

    #[test]
    fn thumbnails_are_small_and_only_for_pictures() {
        let png = png_of(300, 200);
        let t = thumbnail("Photo.PNG", &png).unwrap();
        assert!(t.width <= 96 && t.height <= 96 && t.width > 0 && t.height > 0);
        assert_eq!(t.width * 2, t.height * 3, "the shape is kept");
        assert!(thumbnail("notes.txt", &png).is_none(), "by name: only picture types are tried");
        assert!(thumbnail("broken.png", b"not a picture").is_none());
        assert!(thumbnail("empty.png", b"").is_none());
    }

    #[test]
    fn reading_a_file_is_bounded() {
        let d = scratch("read");
        let f = d.join("a.bin");
        std::fs::write(&f, b"abc").unwrap();
        let (open, len) = open_file(&f).unwrap();
        assert_eq!(len, 3);
        let before = stamp(&open);
        assert!(before.is_some() && stamp(&open) == before);
        std::fs::write(&f, b"abcd").unwrap();
        assert_ne!(stamp(&open), before, "grown while open");
        assert!(open_file(&d).is_err(), "a folder is not a file");
        assert!(open_file(&d.join("missing")).unwrap_err().contains("cannot read"));
        #[cfg(unix)]
        {
            let l = d.join("link.bin");
            std::os::unix::fs::symlink(&f, &l).unwrap();
            assert!(open_file(&l).is_err(), "a path swapped for a link after attaching is refused");
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_pending_bytes_of_all_boxes_are_capped() {
        let d = scratch("room");
        let f = d.join("big");
        std::fs::write(&f, vec![0u8; 100]).unwrap();
        let mut list = Vec::new();
        assert!(add(&mut list, &f, "c", 99).unwrap_err().contains("send some first"));
        assert!(list.is_empty());
        assert!(add(&mut list, &f, "c", 100).is_ok());
        // one box is limited by its own total too, whatever the room elsewhere
        list[0].size = MAX_PENDING;
        let g = d.join("more");
        std::fs::write(&g, b"x").unwrap();
        assert!(add(&mut list, &g, "c", u64::MAX).is_err());
        let _ = std::fs::remove_dir_all(d);
    }

    #[cfg(unix)]
    #[test]
    fn a_named_pipe_is_refused_without_waiting() {
        let d = scratch("fifo");
        let f = d.join("pipe");
        assert!(std::process::Command::new("mkfifo").arg(&f).status().is_ok_and(|s| s.success()));
        assert!(open_file(&f).is_err());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn png_encoding_is_bounded_and_valid() {
        // more pixels than one chunk, half transparent: what comes back is what went in
        let (w, h) = (101, 67);
        let px: Vec<egui::Color32> = (0..w * h).map(|n| egui::Color32::from_rgba_unmultiplied(n as u8, (n / 7) as u8, 9, if n % 2 == 0 { 255 } else { 128 })).collect();
        let mut png = Vec::new();
        encode_png(&px, w, h, &mut png).unwrap();
        let back = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(back.dimensions(), (w as u32, h as u32));
        assert_eq!(back.into_raw(), px.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect::<Vec<u8>>());
        let none = std::io::sink;
        assert!(encode_png(&px, 0, 2, none()).is_err());
        assert!(encode_png(&px, 3, 3, none()).is_err(), "wrong pixel count");
        // refused on size alone, before the pixels matter (no allocation of that many here)
        assert!(encode_png(&[], 6000, 6000, none()).unwrap_err().contains("too big"));
        assert!(encode_png(&[], usize::MAX, usize::MAX, none()).is_err());
        // any single write that fails is noticed, also the one of the last picture data (made while the encoder is dropped)
        struct Once(usize, usize);
        impl Write for Once {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.1 += 1;
                if self.1 == self.0 { Err(std::io::Error::other("disk full")) } else { Ok(b.len()) }
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut count = Once(0, 0);
        encode_png(&px, w, h, &mut count).unwrap();
        for bad in 1..=count.1 {
            assert!(encode_png(&px, w, h, Once(bad, 0)).is_err(), "write {bad} of {} failed unnoticed", count.1);
        }
        let mut c = Capped { out: Vec::new(), left: 3, over: false, failed: None };
        assert!(c.write_all(b"ab").is_ok() && !c.over);
        assert!(c.write_all(b"cd").is_err() && c.over);
    }

    #[test]
    fn saved_pictures_never_overwrite_and_are_private() {
        let d = scratch("save").join("paste");
        let save = |text: &[u8]| save_png(&d, "20260101-000000", |f| f.write_all(text).map_err(|e| e.to_string()));
        let a = save(b"1").unwrap();
        let b = save(b"2").unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read(&a).unwrap(), b"1");
        assert!(b.file_name().unwrap().to_string_lossy().ends_with("-2.png"));
        assert_eq!(save_png(&d, "20260101-000000", |_| Err("no".into())), Err("no".into()));
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2, "a picture that failed leaves no file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&a).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(&d).unwrap().permissions().mode() & 0o777, 0o700);
        }
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
    }

    #[test]
    fn only_the_paste_folder_is_deleted_by_forget() {
        let d = scratch("forget");
        let f = d.join("keep.txt");
        std::fs::write(&f, b"x").unwrap();
        forget(&f);
        assert!(f.exists(), "a user's own file is never deleted");
        assert!(!is_pasted(&f));
        if let Some(d) = paste_dir() {
            assert!(is_pasted(&d.join("a.png")));
            assert!(!is_pasted(&d.join("..").join("a.png")));
        }
        let _ = std::fs::remove_dir_all(d);
    }
}
