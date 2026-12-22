// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Attaching files to a message (spec 058): the checks shared by drag and drop, the Attach button and paste, the native file picker (on its
//! own thread, because the dialog blocks) and turning a pasted image into a PNG file. (A child of the crate root, so it sees its constants.)

use super::{MAX_ATTACH, MAX_UPLOAD, clean_name, media, upload_name};
use eframe::egui;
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

/// The answer of a picker or a paste job. `epoch` is the sign-in it started under: an answer from an older one is dropped.
pub struct Done {
    pub dest: Dest,
    pub epoch: u64,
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
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => Err("Links are not attached; choose the file itself.".into()),
        Ok(m) if m.is_file() && m.len() <= MAX_UPLOAD && list.len() < MAX_ATTACH => {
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
        Ok(m) if m.is_file() => Err(format!("At most {MAX_ATTACH} files go with one message.")),
        _ => Err("Only files can be attached (not folders).".into()),
    }
}

/// What a thumbnail may cost: a picture over 24 MB or 8000 px a side (or needing more than 128 MB to decode) gets the plain file card instead;
/// the result is 96 px at most.
const THUMB: media::Limits = media::Limits { max_bytes: 24 << 20, max_side: 8000, max_alloc: 128 << 20, out_side: 96, square: false, gif: true, webp: true };

/// The thumbnail of an image file's bytes (None for anything else or when it does not decode: the card shows a file icon then).
#[cfg(test)]
pub fn thumbnail(name: &str, bytes: &[u8]) -> Option<media::Rgba> {
    is_picture_name(&name.to_ascii_lowercase()).then(|| media::decode(bytes, &THUMB).ok()).flatten()
}

/// Make the thumbnail on its own thread (a copy of the bytes, only for a picture that is small enough) and hand it to `done`; the upload
/// does not wait for it.
pub fn spawn_thumbnail(name: &str, bytes: &[u8], done: impl FnOnce(media::Rgba) + Send + 'static) {
    let n = name.to_ascii_lowercase();
    if !is_picture_name(&n) || bytes.len() as u64 > THUMB.max_bytes {
        return;
    }
    let bytes = bytes.to_vec();
    std::thread::spawn(move || {
        if let Ok(p) = std::panic::catch_unwind(|| media::decode(&bytes, &THUMB)).unwrap_or(Err(String::new())) {
            done(p);
        }
    });
}

fn is_picture_name(lower: &str) -> bool {
    [".png", ".jpg", ".jpeg", ".gif", ".webp"].iter().any(|e| lower.ends_with(e))
}

/// The bytes of a file to upload, with the size checks (the file may have changed since it was attached).
pub fn read_file(p: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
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
    let big = || format!("{} is not a file or is bigger than {}", upload_name(p), media::human_size(MAX_UPLOAD as i64));
    if !meta.is_file() || meta.len() > MAX_UPLOAD {
        return Err(big());
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    f.take(MAX_UPLOAD + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?; // the file may have grown since the check
    if bytes.len() as u64 > MAX_UPLOAD {
        return Err(big());
    }
    Ok(bytes)
}

/// Where pasted images are kept until they are sent: a private folder in the user's cache (owner only).
fn paste_dir() -> Option<PathBuf> {
    dirs::cache_dir().map(|d| d.join("matterless").join("paste"))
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

/// PNG bytes for straight (not premultiplied) RGBA pixels. Refuses a wrong buffer length, an empty image, more than `MAX_PIXELS` and a result
/// over the upload limit.
pub fn encode_png(rgba: &[u8], w: usize, h: usize) -> Result<Vec<u8>, String> {
    use image::ImageEncoder;
    let pixels = (w as u64).saturating_mul(h as u64);
    if pixels == 0 || w > u32::MAX as usize || h > u32::MAX as usize {
        return Err("The clipboard picture is empty.".into());
    }
    if pixels > MAX_PIXELS {
        return Err(format!("The clipboard picture is too big ({} million pixels; at most {}).", pixels / 1_000_000, MAX_PIXELS / 1_000_000));
    }
    if rgba.len() as u64 != pixels * 4 {
        return Err("The clipboard picture could not be read.".into());
    }
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out).write_image(rgba, w as u32, h as u32, image::ExtendedColorType::Rgba8).map_err(|e| format!("Could not encode the picture: {e}"))?;
    if out.len() as u64 > MAX_UPLOAD {
        return Err(format!("The picture is bigger than {} once encoded.", media::human_size(MAX_UPLOAD as i64)));
    }
    Ok(out)
}

/// Write PNG bytes to a new owner-only file `image-<date>-<time>.png` in `dir` (made if needed, owner only); never overwrites.
fn save_png(dir: &Path, png: &[u8], stamp: &str) -> std::io::Result<PathBuf> {
    use std::io::Write;
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        use std::os::unix::fs::PermissionsExt;
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        // a folder that already existed with looser rights is tightened; if it is not ours this fails and nothing is saved
        if std::fs::metadata(dir)?.permissions().mode() & 0o077 != 0 {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(dir)?;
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
                f.write_all(png)?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("too many pasted pictures with the same name"))
}

/// Open the system's file picker on its own thread (it blocks); the chosen files (none when cancelled) come back as a `Done`.
pub fn pick(ctx: &egui::Context, tx: &Sender<Done>, dest: Dest, epoch: u64) {
    let (ctx, tx) = (ctx.clone(), tx.clone());
    std::thread::spawn(move || {
        // an answer is always sent, even if the dialog panics: the window counts open pickers
        let picture = dest == Dest::Avatar;
        let files = std::panic::catch_unwind(move || {
            let d = rfd::FileDialog::new();
            if picture { d.set_title("Choose a picture").add_filter("Pictures (PNG, JPEG)", &["png", "jpg", "jpeg"]).pick_file().map(|p| vec![p]) } else { d.set_title("Attach files").pick_files() }
        })
        .ok()
        .flatten()
        .unwrap_or_default();
        let _ = tx.send(Done { dest, epoch, result: Ok(files), ours: false, picker: true });
        ctx.request_repaint();
    });
}

/// The files on the clipboard (copied in Finder): absolute paths only, and at most one more than a message may carry (so the surplus is
/// reported by `add`) before the disk is touched. Empty when there are none, and always elsewhere than macOS (Explorer sends no text, so
/// no paste event arrives there).
pub fn clipboard_files() -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    if let Ok(list) = arboard::Clipboard::new().and_then(|mut c| c.get().file_list()) {
        return only_absolute(list);
    }
    vec![]
}

#[cfg(any(target_os = "macos", test))]
fn only_absolute(list: Vec<PathBuf>) -> Vec<PathBuf> {
    list.into_iter().filter(|p| p.is_absolute()).take(MAX_ATTACH + 1).collect()
}

/// Turn a pasted picture into a PNG file on its own thread (encoding a large one takes a moment).
pub fn paste(ctx: &egui::Context, tx: &Sender<Done>, dest: Dest, epoch: u64, img: Arc<egui::ColorImage>) {
    if crate::store::demo() {
        return; // demo mode writes nothing but its screenshot
    }
    let (ctx, tx) = (ctx.clone(), tx.clone());
    std::thread::spawn(move || {
        let [w, h] = img.resolution();
        let result = if (w as u64).saturating_mul(h as u64) > MAX_PIXELS {
            Err(encode_png(&[], w, h).unwrap_err()) // the one place that words the refusal
        } else {
            let mut rgba: Vec<u8> = Vec::with_capacity(w * h * 4);
            rgba.extend(img.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()));
            drop(img);
            let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
            encode_png(&rgba, w, h).and_then(|png| {
                drop(rgba);
                let dir = paste_dir().ok_or_else(|| "No place to keep the picture.".to_string())?;
                save_png(&dir, &png, &stamp).map_err(|e| format!("Could not save the picture: {e}"))
            })
        };
        let _ = tx.send(Done { dest, epoch, result: result.map(|p| vec![p]), ours: true, picker: false });
        ctx.request_repaint();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_paths_are_absolute_and_capped() {
        let mut l: Vec<PathBuf> = vec!["relative.png".into(), "".into()];
        l.extend((0..9).map(|n| std::env::temp_dir().join(format!("f{n}"))));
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
        let px = vec![200u8; 4 * 300 * 200];
        let png = encode_png(&px, 300, 200).unwrap();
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
        assert_eq!(read_file(&f).unwrap(), b"abc");
        assert!(read_file(&d).is_err(), "a folder is not a file");
        assert!(read_file(&d.join("missing")).unwrap_err().contains("cannot read"));
        #[cfg(unix)]
        {
            let l = d.join("link.bin");
            std::os::unix::fs::symlink(&f, &l).unwrap();
            assert!(read_file(&l).is_err(), "a path swapped for a link after attaching is refused");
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
        assert!(read_file(&f).is_err());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn png_encoding_is_bounded_and_valid() {
        let px = vec![200u8; 4 * 3 * 2];
        let png = encode_png(&px, 3, 2).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert!(encode_png(&px, 0, 2).is_err());
        assert!(encode_png(&px, 3, 3).is_err(), "wrong buffer length");
        // refused on size alone, before the buffer matters (no allocation of that many pixels here)
        assert!(encode_png(&[], 6000, 6000).unwrap_err().contains("too big"));
        assert!(encode_png(&[], usize::MAX, usize::MAX).is_err());
    }

    #[test]
    fn saved_pictures_never_overwrite_and_are_private() {
        let d = scratch("save").join("paste");
        let a = save_png(&d, b"1", "20260101-000000").unwrap();
        let b = save_png(&d, b"2", "20260101-000000").unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read(&a).unwrap(), b"1");
        assert!(b.file_name().unwrap().to_string_lossy().ends_with("-2.png"));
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
    }
}
