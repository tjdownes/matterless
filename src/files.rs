// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Received files (spec 054): saving an attachment, opening it with the system, and the channel's file list (its window is `files/browser.rs`, spec 078). The rules at the top are
//! pure and tested; the worker side, the window and the handlers are `impl App` blocks (a child of the crate root, like `pins`).
//! Everything the server says about a file (name, type, size, uploader) is hostile.

use super::*;
use serde_json::json;
use std::io::{self, Read, Write};
use crate::api::{Cancel, Progress};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// A saved name is at most this many characters and `NAME_BYTES` bytes (file systems count bytes: 255 on most).
const NAME_CHARS: usize = 120;
const NAME_BYTES: usize = 200;
/// So much of a name is read from the server.
const RAW_CHARS: usize = 300;
/// Largest file we save (the server's default upload limit is 100 MB). Saving streams to disk, so memory is not the limit.
pub const MAX_SAVE: u64 = 100 << 20;
/// Files asked for per page of the channel list, and the most rows one window keeps (a row is a few hundred bytes; with the longest names a hostile server can send about 2.4 KB, 12 MB in all).
const PER_PAGE: usize = 50;
/// Message ids in one request for their kinds (`check_posts`).
const POSTS_ASKED: usize = 200;
/// Files saved at once; "Save all" keeps the others waiting.
const MAX_BUSY: usize = 4;
const MAX_ROWS: usize = 5000;

/// Windows device names: a file called that cannot be created there (and confuses other tools).
const RESERVED: [&str; 25] = ["CONIN$", "CONOUT$", "CLOCK$", "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9"];

/// The only types opened with the system's program: the name's extension decides, never the server's `mime_type` (it is the sender's
/// claim). Nothing that can run code or carry a script is in here: no macro-enabled documents, SVG or HTML, and none of the legacy binary Office or OpenDocument formats (`doc xls ppt odt ods odp`), `rtf`, `csv`, `pages` or `numbers`, which are Save-only.
const OPENABLE: [&str; 30] = [
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "heic", "pdf", "txt", "md", "log", "json", "mp3", "wav", "m4a", "aac", "flac", "ogg", "opus", "mp4", "mov", "m4v", "webm", "mkv", "avi", "docx", "xlsx", "pptx",
];

/// Programs, scripts, installers, disk images, shortcuts and documents with macros or active content: only "Save" is offered, with a
/// warning. (Anything not in `OPENABLE` is not opened either; this list is what earns the warning.)
const DANGEROUS: [&str; 79] = [
    "app", "command", "sh", "bash", "zsh", "csh", "ksh", "fish", "bat", "cmd", "com", "exe", "msi", "msp", "scr", "pif", "dmg", "pkg", "mpkg", "iso", "img", "jar", "jnlp", "scpt", "scptd", "applescript", "workflow", "terminal", "action", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta", "lnk", "reg", "dll", "dylib", "so", "py", "pl", "rb", "php", "run", "bin", "appimage", "deb", "rpm", "apk", "ipa", "url", "webloc", "inetloc", "fileloc", "desktop", "svg", "html", "htm", "xhtml", "shtml", "swf", "docm", "xlsm", "pptm", "dotm", "xlam", "cpl", "gadget", "msc", "scf", "slk", "prefpane", "saver", "plugin", "kext",
];

/// The extension: what follows the last dot of a name that has something before it, when that is short and made of letters and digits.
fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => {
            let ext = &name[i + 1..];
            if !ext.is_empty() && ext.chars().count() <= 16 && ext.chars().all(char::is_alphanumeric) { (&name[..i], &name[i..]) } else { (name, "") }
        }
        _ => (name, ""),
    }
}

pub(crate) fn ext_of(name: &str) -> String {
    split_ext(name).1.trim_start_matches('.').to_lowercase()
}

/// A file name that is safe to create on any system from what the server said: one path part, nothing hidden, reordering, control or
/// reserved, no leading dot (no hidden or dot files), no device name, bounded, the extension kept. Never empty.
pub fn safe_name(raw: &str) -> String {
    let cleaned: String = text::clean_name(raw).chars().filter(|c| !c.is_control()).collect();
    let last = cleaned.rsplit(['/', '\\']).next().unwrap_or("");
    let swapped: String = last.chars().map(|c| if matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*') { '_' } else { c }).collect();
    let s = swapped.trim_matches(|c: char| c == '.' || c.is_whitespace());
    let (stem, ext) = split_ext(s);
    let reserved = RESERVED.contains(&stem.split('.').next().unwrap_or("").trim().to_uppercase().as_str());
    let mut stem: String = if reserved { format!("_{stem}") } else { stem.to_string() };
    let (mut chars, mut bytes) = (NAME_CHARS.saturating_sub(ext.chars().count()), NAME_BYTES.saturating_sub(ext.len()));
    stem = stem
        .chars()
        .take_while(|c| {
            let ok = chars > 0 && bytes >= c.len_utf8();
            chars = chars.saturating_sub(1);
            bytes = bytes.saturating_sub(c.len_utf8());
            ok
        })
        .collect();
    let stem = stem.trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    format!("{}{ext}", if stem.is_empty() { "file" } else { stem })
}

/// The `n`-th try for a name: the name itself, then `name (1).ext`, `name (2).ext`...
fn candidate(name: &str, n: u32) -> String {
    if n == 0 {
        return name.to_string();
    }
    let (stem, ext) = split_ext(name);
    format!("{stem} ({n}){ext}")
}

/// May this file be opened with the system's program? Only by the allow-list of its (sanitised) name's extension.
pub fn can_open(name: &str) -> bool {
    let ext = ext_of(&safe_name(name));
    OPENABLE.contains(&ext.as_str())
}

/// Does this name carry a program, script, installer or active document (a warning is shown, only Save is offered)?
pub fn is_risky(name: &str) -> bool {
    let n = safe_name(name);
    // the last extension decides, as it does for the system ("photo.jpg.exe" is a program)
    DANGEROUS.contains(&ext_of(&n).as_str())
}

fn cancelled() -> io::Error {
    io::Error::other("cancelled")
}

fn create_new(path: &Path) -> io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o644);
    }
    let f = o.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        f.set_permissions(std::fs::Permissions::from_mode(0o644))?; // never executable, whatever the umask
    }
    Ok(f)
}

/// `<pid>-<nanos and a count>`: the count keeps two threads apart that read the same time. Digits only: `sweep` knows our names by that.
fn unique() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{}-{nanos}{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed))
}

fn part_name() -> String {
    format!(".matterless-{}.part", unique())
}

/// Write a file into `dir` under a safe, unused name and return its path. The content goes to a temporary file first (a failure leaves
/// nothing behind), then takes its name by `create_new` (an existing file, or a link, is never replaced) and a rename.
#[cfg(test)]
pub fn save_file(dir: &Path, make_dir: bool, raw_name: &str, fill: impl FnOnce(&mut std::fs::File) -> io::Result<()>) -> io::Result<PathBuf> {
    save_with(dir, make_dir, raw_name, false, &Cancel::default(), fill).map(|(p, _)| p)
}

/// `save_file` that also marks the file as downloaded (macOS quarantine) on the temporary file, so the flag is there the moment the name
/// exists. Returns whether the flag is set (always true off macOS). With `need_flag` a failure to set it is an error and nothing is kept:
/// a file that is about to be opened must carry it. `cancel` counts until the file gets its name.
pub fn save_with(dir: &Path, make_dir: bool, raw_name: &str, need_flag: bool, cancel: &Cancel, fill: impl FnOnce(&mut std::fs::File) -> io::Result<()>) -> io::Result<(PathBuf, bool)> {
    if make_dir {
        std::fs::create_dir_all(dir)?; // only the Downloads folder: the private open folder is never recreated (it may have been removed at sign-out)
    }
    let name = safe_name(raw_name);
    let tmp = dir.join(part_name());
    let mut f = create_new(&tmp)?;
    let done = fill(&mut f).and_then(|()| f.flush());
    drop(f);
    if let Err(e) = done {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    let flagged = quarantine(&tmp);
    if need_flag && !flagged {
        let _ = std::fs::remove_file(&tmp);
        return Err(io::Error::other("could not mark the file as downloaded, so it is not opened from here (Save it instead)"));
    }
    if cancel.is_on() {
        let _ = std::fs::remove_file(&tmp);
        return Err(cancelled());
    }
    for n in 0..1000 {
        let dest = dir.join(candidate(&name, n));
        match create_new(&dest) {
            Ok(f) => {
                drop(f); // an open handle on `dest` would make the rename fail on Windows
                return match std::fs::rename(&tmp, &dest) {
                    Ok(()) => Ok((dest, flagged)),
                    Err(e) => {
                        let _ = std::fs::remove_file(&tmp);
                        let _ = std::fs::remove_file(&dest);
                        Err(e)
                    }
                };
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(e);
            }
        }
    }
    let _ = std::fs::remove_file(&tmp);
    Err(io::Error::other("too many files with that name"))
}

/// Write the file the user picked in the system's save dialog (which has already asked about replacing): a temporary file beside it,
/// marked as downloaded, then renamed over the name. A failure, or `cancel` before the rename, leaves what was there.
pub fn save_to(dest: &Path, cancel: &Cancel, fill: impl FnOnce(&mut std::fs::File) -> io::Result<()>) -> io::Result<(PathBuf, bool)> {
    let dir = dest.parent().ok_or_else(|| io::Error::other("there is no folder to save in"))?;
    let tmp = dir.join(part_name());
    let mut f = create_new(&tmp)?;
    // a file being replaced keeps its permissions (never gaining "execute"); owner-writable until the download mark is on
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        let old = std::fs::symlink_metadata(dest).ok().filter(std::fs::Metadata::is_file).map(|m| m.permissions().mode() & 0o666);
        if let Some(m) = old {
            f.set_permissions(std::fs::Permissions::from_mode(m | 0o200))?;
        }
        old
    };
    let done = fill(&mut f).and_then(|()| f.flush());
    drop(f);
    let flagged = done.is_ok() && quarantine(&tmp);
    #[cfg(unix)]
    let done = done.and_then(|()| {
        use std::os::unix::fs::PermissionsExt;
        mode.map_or(Ok(()), |m| std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(m)))
    });
    let done = done.and_then(|()| if cancel.is_on() { Err(cancelled()) } else { std::fs::rename(&tmp, dest) });
    match done {
        Ok(()) => Ok((dest.to_path_buf(), flagged)),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// The value of the macOS quarantine attribute: `flags;hex unix time;app;` (flag 0081: downloaded, user approval needed).
#[cfg(any(target_os = "macos", test))]
pub fn quarantine_value(unix_secs: u64) -> String {
    format!("0081;{unix_secs:x};Matterless;")
}

/// Did the `xattr` run succeed? Only a started program that exited with 0 counts.
#[cfg(any(target_os = "macos", all(unix, test)))]
fn flag_set(run: io::Result<std::process::ExitStatus>) -> bool {
    run.is_ok_and(|s| s.success())
}

/// What Windows keeps in the `Zone.Identifier` stream of a file from the internet (zone 3): SmartScreen and Office then check it.
#[cfg(any(windows, test))]
const ZONE_TRANSFER: &str = "[ZoneTransfer]\r\nZoneId=3\r\n";

/// The name of the file's `Zone.Identifier` alternate data stream (NTFS): the file's own name plus `:Zone.Identifier`.
#[cfg(any(windows, test))]
fn zone_stream_path(path: &Path) -> std::ffi::OsString {
    let mut s = path.as_os_str().to_owned();
    s.push(":Zone.Identifier");
    s
}

/// Mark a file as downloaded from the internet; true when it is set. Off macOS and Windows there is no such flag (true: nothing to set;
/// a file is still only opened when its name and content pass `open_with_system`).
/// macOS: `xattr` is called by its absolute path with an empty environment (`PATH=/usr/bin` only: a poisoned `PYTHONPATH` or `DYLD_*` cannot
/// change what the launcher runs) and the absolute file name as a separate argument.
/// Windows: Mark-of-the-Web, written as the `Zone.Identifier` stream; a volume without streams (FAT, exFAT) fails, so such a file is saved
/// but never opened from here.
/// shortcut: a child process on macOS, because the app crate has no unsafe code and `libc::setxattr` needs it; revisit if a safe xattr wrapper is allowed.
fn quarantine(path: &Path) -> bool {
    if !path.is_absolute() {
        return !cfg!(any(target_os = "macos", windows));
    }
    #[cfg(target_os = "macos")]
    {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let mut c = std::process::Command::new("/usr/bin/xattr");
        c.env_clear().env("PATH", "/usr/bin").arg("-w").arg("com.apple.quarantine").arg(quarantine_value(now)).arg(path);
        flag_set(c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status())
    }
    #[cfg(windows)]
    {
        std::fs::write(zone_stream_path(path), ZONE_TRANSFER).is_ok()
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    true
}

/// Where "Save" puts files.
pub fn downloads_dir() -> Option<PathBuf> {
    crate::userdirs::downloads()
}

fn all_digits_dash(s: &str) -> bool {
    let mut parts = s.split('-');
    let ok = |p: Option<&str>| p.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

/// The exact names we create (`unique`): `matterless-open-<digits>-<digits>` (a folder) and `.matterless-<digits>-<digits>.part` (a file).
fn open_folder_name(n: &str) -> bool {
    n.strip_prefix("matterless-open-").is_some_and(all_digits_dash)
}

fn part_file_name(n: &str) -> bool {
    n.strip_prefix(".matterless-").and_then(|r| r.strip_suffix(".part")).is_some_and(all_digits_dash)
}

/// Remove what a crashed run left in `dir`: entries whose whole name is one of ours, of the right kind (never a link), older than
/// `max_age` and, where we can tell, owned by `uid`. Returns how many were removed.
fn sweep(dir: &Path, folders: bool, max_age: std::time::Duration, uid: Option<u32>) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    let mut n = 0;
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !(if folders { open_folder_name(&name) } else { part_file_name(&name) }) {
            continue;
        }
        let Ok(m) = std::fs::symlink_metadata(e.path()) else { continue }; // not followed: a link is never ours
        if m.file_type().is_symlink() || m.is_dir() != folders || (!folders && !m.is_file()) {
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if uid.is_some_and(|u| m.uid() != u) {
                continue;
            }
        }
        let _ = uid;
        if m.modified().ok().and_then(|t| t.elapsed().ok()).is_none_or(|age| age <= max_age) {
            continue;
        }
        if (if folders { std::fs::remove_dir_all(e.path()) } else { std::fs::remove_file(e.path()) }).is_ok() {
            n += 1;
        }
    }
    n
}

/// An opened copy that a crashed run left behind is removed after this long (it may hold a file the user only meant to look at).
pub(crate) const OPEN_COPY_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(3600);

/// At startup: remove open folders in the temp folder that are over an hour old and half-written downloads in Downloads over a day old.
pub fn sweep_stale() {
    let day = std::time::Duration::from_secs(24 * 3600);
    #[cfg(unix)]
    let uid = crate::userdirs::home().and_then(|h| std::fs::metadata(h).ok()).map(|m| std::os::unix::fs::MetadataExt::uid(&m));
    #[cfg(not(unix))]
    let uid = None;
    sweep(&crate::userdirs::temp(), true, OPEN_COPY_MAX_AGE, uid);
    if let Some(d) = downloads_dir() {
        sweep(&d, false, day, uid);
    }
}

/// A new private (owner only) folder for files that are opened, removed at sign-out and exit.
pub fn make_open_dir() -> io::Result<PathBuf> {
    let dir = crate::userdirs::temp().join(format!("matterless-open-{}", unique()));
    crate::userdirs::make_private(&dir)?;
    Ok(dir)
}

pub(crate) fn run_detached(mut cmd: std::process::Command) -> io::Result<()> {
    if cfg!(test) {
        return Err(io::Error::other("a test run starts no program"));
    }
    use std::process::Stdio;
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    thread::spawn(move || {
        let _ = child.wait(); // so the finished helper does not stay a zombie
    });
    Ok(())
}

/// Does the start of the content fit the extension? Office documents are ZIP files (`PK\x03\x04`) and a PDF begins `%PDF-` (a few readers
/// accept junk before it, so look in the first KB). Other allow-listed types are not checked here. A file that is something else under
/// this name (an old binary format, a script) is not handed to the program that its name would pick.
fn content_fits(name: &str, head: &[u8]) -> bool {
    match ext_of(&safe_name(name)).as_str() {
        "docx" | "xlsx" | "pptx" => head.starts_with(b"PK\x03\x04"),
        "pdf" => head.iter().take(1024).copied().collect::<Vec<u8>>().windows(5).any(|w| w == b"%PDF-"),
        _ => true,
    }
}

/// Open a saved file with the system's program, only when its name passes `can_open` and its content fits that name (`content_fits`).
/// Arguments are an array: no shell is involved.
pub fn open_with_system(path: &Path) -> io::Result<()> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if !path.is_absolute() || !can_open(name) {
        return Err(io::Error::other("this kind of file is never opened from here"));
    }
    let mut head = Vec::new();
    std::fs::File::open(path).and_then(|f| f.take(4096).read_to_end(&mut head))?;
    if !content_fits(name, &head) {
        return Err(io::Error::other("its content does not match its name, so it is not opened from here (Save it instead)"));
    }
    let mut c = if cfg!(target_os = "macos") {
        open_cmd()
    } else if cfg!(windows) {
        std::process::Command::new("explorer")
    } else {
        std::process::Command::new("xdg-open")
    };
    c.arg(path);
    run_detached(c)
}

/// macOS `open` by absolute path with a bare environment (as `quarantine` does), so nothing earlier in the PATH can stand in for it.
fn open_cmd() -> std::process::Command {
    let mut c = std::process::Command::new("/usr/bin/open");
    c.env_clear().env("PATH", "/usr/bin");
    c
}

/// Show a file in the file manager (Finder: `open -R`).
pub fn reveal(path: &Path) -> io::Result<()> {
    let mut c;
    if cfg!(target_os = "macos") {
        c = open_cmd();
        c.arg("-R").arg(path);
    } else if cfg!(windows) {
        c = std::process::Command::new("explorer");
        c.arg(format!("/select,{}", path.display()));
    } else {
        c = std::process::Command::new("xdg-open");
        c.arg(path.parent().unwrap_or(path));
    }
    run_detached(c)
}

/// One file on its way to the disk: the window shows it, the thread that saves it moves `seen` on.
#[derive(Default)]
pub struct Saving {
    id: String,
    /// Cleaned and cut for display.
    name: String,
    open: bool,
    /// One of a "Save all": it gets no line of its own when it ends, only the sum does.
    batch: bool,
    /// The system's save dialog is open: nothing moves until it is answered.
    asking: AtomicBool,
    pub cancel: Cancel,
    pub seen: Progress,
}

impl Saving {
    #[cfg(test)]
    pub fn of(id: &str) -> Self {
        Self { id: id.into(), ..Default::default() }
    }

    /// The whole file into `f`. Cut short by Cancel it can look whole, so that is asked last: `f` then never gets its real name.
    fn fill(&self, c: &Client, f: &mut std::fs::File) -> io::Result<()> {
        let done = c.until(&self.cancel).download_seen(&self.id, MAX_SAVE, f, &self.seen);
        if self.cancel.is_on() {
            return Err(cancelled());
        }
        done.map(drop).map_err(|e| io::Error::other(e.to_string()))
    }

    /// What the window says, and the part that is there (None: the server did not say how much there is).
    fn status(&self) -> (String, Option<f32>) {
        let (done, total) = (self.seen.done.load(Ordering::Relaxed), self.seen.total.load(Ordering::Relaxed));
        let size = |n: u64| media::human_size(n as i64);
        let verb = if self.open { "Opening" } else { "Saving" };
        match (done, total) {
            _ if self.cancel.is_on() => (format!("Cancelling {}…", self.name), None),
            (0, _) => (format!("{verb} {}…", self.name), None),
            // (more than the server said: then what it said is worth nothing)
            (_, total) if total < done => (format!("{verb} {}: {}", self.name, size(done)), None),
            _ => (format!("{verb} {}: {} of {}", self.name, size(done), size(total)), Some(done as f32 / total as f32)),
        }
    }
}

/// Download a file into `dir` (`None`: the Downloads folder) under a safe name; the path it got.
pub fn download(c: &Client, s: &Saving, raw_name: &str, dir: Option<&Path>) -> Result<(PathBuf, bool), String> {
    let make = dir.is_none();
    let dir = dir.map(Path::to_path_buf).or_else(downloads_dir).ok_or("there is no Downloads folder")?;
    save_with(&dir, make, raw_name, s.open, &s.cancel, |f| s.fill(c, f)).map_err(|e| e.to_string())
}

/// "Save as…": ask where with the system's dialog (this blocks: call it on its own thread), then download there. A closed dialog is the
/// error "" (nothing to report). `answered` is called when the dialog is gone: from then on there is something to show.
#[allow(clippy::disallowed_methods)] // a test run opens no dialog: as if it was closed
pub fn download_as(c: &Client, s: &Saving, raw_name: &str, answered: impl FnOnce()) -> Result<(PathBuf, bool), String> {
    if cfg!(test) {
        return Err(String::new());
    }
    let d = rfd::FileDialog::new().set_title("Save as").set_file_name(safe_name(raw_name));
    let dest = downloads_dir().map_or(d.clone(), |dir| d.set_directory(dir)).save_file().ok_or_else(String::new)?;
    s.asking.store(false, Ordering::Relaxed);
    answered();
    save_to(&dest, &s.cancel, |f| s.fill(c, f)).map_err(|e| e.to_string())
}

/// One file of the channel list; every text is already bounded.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    /// The message it is attached to ("" when the server does not say): the row goes with it.
    pub post: String,
    /// As the server wrote it (only for the saved name, which `safe_name` makes safe).
    pub raw_name: String,
    /// Cleaned for display, whole: where it is drawn on one line it is cut in the middle.
    pub name: String,
    pub size: i64,
    pub user_id: String,
    pub create_at: i64,
    pub thumb: bool,
    /// The server calls it a video: it can be played (the helper decides what it really is).
    pub video: bool,
}

/// Without a search engine the server does not page: whatever is asked, it answers with up to this many files, and nothing after them.
const UNPAGED: usize = 100;

/// A page of the answer: the rows (newest first) and how many files the server sent (a full page means there may be more).
#[derive(Debug, Default)]
pub struct Page {
    pub rows: Vec<Row>,
    pub sent: usize,
}

/// So many words of the search box go to the server.
const SEARCH_WORDS: usize = 10;

/// The words of what was typed, for the server and for the filter here: operators (`from:`, `-word`, quotes) are read as text.
pub fn plain_words(typed: &str) -> String {
    let plain = typed.replace([':', '"', '*'], " ");
    plain.split_whitespace().map(|w| w.trim_start_matches('-')).filter(|w| !w.is_empty()).take(SEARCH_WORDS).collect::<Vec<_>>().join(" ")
}

/// `plain_words` as the file search takes them: each matches from its start.
pub fn search_words(typed: &str) -> String {
    plain_words(typed).split_whitespace().map(|w| format!("{w}*")).collect::<Vec<_>>().join(" ")
}

/// The request body: files in a channel (`channel_ids`, and the `in:` search operator for servers that only know that), newest
/// first by the server's own order.
pub fn search_body(channel: &str, channel_name: &str, page: u32, words: &str) -> serde_json::Value {
    let ok = !channel_name.is_empty() && channel_name.len() <= 64 && channel_name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.'));
    let within = if ok { format!("in:{channel_name}") } else { String::new() };
    let terms = [within, search_words(words)].join(" ");
    json!({"terms": terms.trim(), "is_or_search": false, "include_deleted_channels": false, "channel_ids": [channel], "page": page, "per_page": PER_PAGE})
}

/// Read the answer of the file search for `channel`: files of other channels (a server that ignores the filter) and unusable ids are
/// dropped, texts are bounded, rows are sorted newest first.
pub fn parse_page(v: &serde_json::Value, channel: &str) -> Page {
    let infos = v["file_infos"].as_object();
    let order: Vec<&str> = match v["order"].as_array() {
        Some(a) => a.iter().filter_map(|x| x.as_str()).collect(),
        None => infos.map(|m| m.keys().map(String::as_str).collect()).unwrap_or_default(),
    };
    let mut page = Page { sent: order.len().min(1000), rows: Vec::new() };
    for id in order.into_iter().take(1000) {
        let Some(i) = infos.and_then(|m| m.get(id)) else { continue };
        if safe_id(id).is_err() || page.rows.iter().any(|r| r.id == id) || i["channel_id"].as_str().is_some_and(|c| !c.is_empty() && c != channel) {
            continue;
        }
        let raw: String = i["name"].as_str().unwrap_or("").chars().take(RAW_CHARS).collect();
        let user = i["user_id"].as_str().filter(|u| safe_id(u).is_ok()).unwrap_or("");
        let mime = i["mime_type"].as_str().unwrap_or("");
        page.rows.push(Row {
            id: id.to_string(),
            post: i["post_id"].as_str().filter(|p| safe_id(p).is_ok()).unwrap_or("").to_string(),
            name: clean_to(&raw, RAW_CHARS),
            raw_name: raw,
            size: i["size"].as_i64().unwrap_or(0).max(0),
            user_id: user.to_string(),
            create_at: i["create_at"].as_i64().unwrap_or(0),
            thumb: i["has_preview_image"].as_bool().unwrap_or(false) && mime.starts_with("image/"),
            video: mime.starts_with("video/"),
        });
        if page.rows.len() >= PER_PAGE * 2 {
            break;
        }
    }
    page.rows.sort_by_key(|r| std::cmp::Reverse(r.create_at));
    page
}

/// The note under the message box after a save or an open.
#[derive(Default)]
pub struct Note {
    text: String,
    path: Option<PathBuf>,
    /// How a "Save all" went, and its folder: stays beside whatever is said later, until Dismiss or the next save.
    sum: String,
    dir: Option<PathBuf>,
}

impl Note {
    pub(crate) fn text(&self) -> String {
        let sep = if self.text.is_empty() || self.sum.is_empty() { "" } else { "  ·  " };
        format!("{}{sep}{}", self.text, self.sum)
    }

    fn target(&self) -> Option<&PathBuf> {
        self.path.as_ref().or(self.dir.as_ref())
    }
}

#[derive(Default)]
struct Dlg {
    channel: String,
    title: String,
    rows: Vec<Row>,
    /// The page asked for last, and whether an answer is awaited.
    page: u32,
    loading: bool,
    more: bool,
    /// The server lists no more than these, but there may be more.
    cut: bool,
    error: Option<String>,
    /// The last page added a row: only then is the next one fetched unasked.
    grew: bool,
    /// Pages fetched unasked in a row without filling the view: after a few, "Load more" asks (a search with few matches would walk the whole list).
    auto: u8,
    /// The search box's text the server was last asked for, whether its answer is awaited, and whether it failed.
    sought: String,
    searching: bool,
    search_failed: bool,
    /// Files only a search brought (no page had them): they go when the box is cleared, or the list would have gaps in its dates.
    found: HashSet<String>,
    /// What of them is shown, and how (`browser.rs`).
    look: browser::Look,
}

/// "Save all" so far: saved, not saved (failed, refused or cancelled), and saved without the download mark.
#[derive(Default)]
struct Batch {
    ok: usize,
    failed: usize,
    unmarked: usize,
    /// The first failure: the file and the reason, cleaned.
    why: Option<String>,
    /// The files that failed by themselves (not cancelled): selected again at the end.
    lost: HashSet<String>,
}

/// Everything about received files that lives for one session.
#[derive(Default)]
pub struct State {
    dlg: Option<Dlg>,
    /// Files being saved, oldest first (one request per file at a time, at most a few at once). Their Cancel button
    /// ends them, and a sign-out (`reset`): nothing of a session goes on without a line that tells of it.
    busy: Vec<Arc<Saving>>,
    /// "Save all": the files still to start (id, name as the server wrote it), and the count so far.
    queue: std::collections::VecDeque<(String, String)>,
    batch: Option<Batch>,
    /// Files of the window whose message is not known yet (file id, message id): nothing is done with them (`check_posts`).
    locked: HashMap<String, String>,
    /// The message ids of them that are asked about now, and whether the last answer was an error ("Check again").
    asked: HashSet<String>,
    check_failed: bool,
    /// Grid or list, until the session ends.
    view: browser::View,
    pub note: Option<Note>,
    open_dir: Option<PathBuf>,
    /// Moves on at every `reset`: an answer carrying an older number is dropped (like `categories`).
    pub life: u64,
    /// Moves on whenever the Files window opens or closes: a late page of an earlier window is dropped.
    seq: u64,
    /// The text shown in the viewer, and the number of the newest public link asked for.
    pub(crate) preview: Option<preview::Text>,
    /// The PDF in the viewer.
    pub(crate) pdf: Option<crate::pdf_view::View>,
    pub(crate) link_seq: u64,
}

impl State {
    /// A file that is gone leaves the Files window.
    pub(crate) fn drop_row(&mut self, id: &str) {
        if let Some(d) = self.dlg.as_mut() {
            d.rows.retain(|r| r.id != id);
            d.look.stale = true;
        }
    }

    /// The rows of messages that are gone leave too: (message, file) of each.
    pub(crate) fn drop_rows_of(&mut self, posts: &HashSet<String>) -> Vec<(String, String)> {
        let Some(d) = self.dlg.as_mut() else { return Vec::new() };
        d.look.stale = true;
        d.rows.extract_if(.., |r| posts.contains(&r.post)).map(|r| (r.post, r.id)).collect()
    }

    /// The locks of a window go with it.
    fn unlock_window(&mut self) {
        self.locked.clear();
        self.asked.clear();
        self.check_failed = false;
    }

    pub fn close(&mut self) {
        self.dlg = None;
        self.seq += 1;
    }

    pub fn saving(&self) -> bool {
        !self.busy.is_empty()
    }

    /// Forget everything (a new session); the counters keep going up.
    pub fn reset(&mut self) {
        self.busy.iter().for_each(|s| s.cancel.cancel());
        *self = State { life: self.life + 1, seq: self.seq + 1, ..Default::default() };
    }
}

/// Height of one line of `note_row`.
const NOTE_H: f32 = 40.0;

/// The room the result line takes at the width there is: its text wraps (a long path, a warning, the line of a "Save all"), and its
/// buttons may need a line of their own.
fn note_height(ui: &egui::Ui, n: &Note) -> f32 {
    let text = ui.painter().layout(n.text(), FontId::proportional(12.5), pal().muted, ui.available_width());
    (text.size().y + 28.0).max(NOTE_H)
}

/// The room `note_row` asks for (a little more than it takes).
pub(crate) fn notes_height(fl: &State, ui: &egui::Ui) -> f32 {
    NOTE_H * (fl.busy.len() + usize::from(!fl.queue.is_empty())) as f32 + fl.note.as_ref().map_or(0.0, |n| note_height(ui, n))
}

/// Draw a line for each file being saved, one for those waiting, and the result line; returns (show in folder clicked, dismissed, "Cancel all" clicked).
pub fn note_row(fl: &State, ui: &mut egui::Ui) -> (bool, bool, bool) {
    for s in &fl.busy {
        let (text, part) = s.status();
        ui.horizontal(|ui| {
            if ui.add_enabled(!s.cancel.is_on(), egui::Button::new("Cancel").small()).on_hover_text("Stop, and remove what was downloaded").clicked() {
                s.cancel.cancel();
            }
            if let Some(p) = part {
                ui.add(egui::ProgressBar::new(p).desired_width(120.0).desired_height(6.0).fill(pal().accent));
            }
            ui.add(egui::Label::new(RichText::new(text).size(12.5).color(pal().muted)).truncate());
        });
        if !s.asking.load(Ordering::Relaxed) {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
    let mut stop = false;
    if !fl.queue.is_empty() {
        ui.horizontal(|ui| {
            stop = ui.add(egui::Button::new("Cancel all").small()).on_hover_text("Stop saving these files").clicked();
            ui.label(RichText::new(format!("{} more waiting to be saved", fl.queue.len())).size(12.5).color(pal().muted));
        });
    }
    let Some(n) = &fl.note else { return (false, false, stop) };
    let (mut show, mut close) = (false, false);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(n.text()).size(12.5).color(pal().muted));
        if n.target().is_some() && ui.small_button(if cfg!(target_os = "macos") { "Show in Finder" } else { "Show in folder" }).clicked() {
            show = true;
        }
        close = ui.small_button("Dismiss").clicked();
    });
    (show, close, stop)
}

impl App {
    pub fn files_modal(&self) -> bool {
        self.fl.dlg.is_some()
    }

    pub(crate) fn note(&mut self, text: String, path: Option<PathBuf>) {
        let n = self.fl.note.get_or_insert_default();
        (n.text, n.path) = (text, path);
    }

    /// The result line above the message box.
    pub fn file_note_ui(&mut self, ui: &mut egui::Ui) {
        let clicks = note_row(&self.fl, ui);
        self.note_clicks(clicks);
    }

    pub fn note_clicks(&mut self, (show, close, stop): (bool, bool, bool)) {
        if stop {
            if let Some(b) = self.fl.batch.as_mut() {
                b.failed += self.fl.queue.len();
            }
            self.fl.queue.clear();
            self.fl.busy.iter().filter(|s| s.batch).for_each(|s| s.cancel.cancel());
            self.batch_end();
        }
        if show && let Some(p) = self.fl.note.as_ref().and_then(|n| n.target().cloned()) && let Err(e) = reveal(&p) {
            self.status = format!("Could not show the file: {e}");
        }
        if close {
            self.fl.note = None;
        }
    }

    fn session_dir(&mut self) -> Option<PathBuf> {
        if self.fl.open_dir.is_none() {
            self.fl.open_dir = make_open_dir().ok();
        }
        self.fl.open_dir.clone()
    }

    /// End the saves, then remove the folder of opened files (sign-out, exit): a file still on its way into it would keep it there.
    /// shortcut: not waited for, so quitting can still leave a `.part` file where "Save as" was writing; `sweep_stale` looks in Downloads only.
    pub fn clean_open_dir(&mut self) {
        self.fl.queue.clear();
        self.fl.busy.iter().for_each(|s| s.cancel.cancel());
        if let Some(d) = self.fl.open_dir.take() {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// Is this file attached to a burn-on-read post that is seen by this session (`BurnState::files`, which also covers the Files window, search and the lists) or on screen? Such files are view only: no Save, no
    /// Open, so no copy of one is ever written to Downloads or to the open folder.
    pub fn is_burn_file(&self, id: &str) -> bool {
        self.burn.files.borrow().contains(id) || self.fl.locked.contains_key(id) || self.burn_files_shown().any(|f| f == id)
    }

    /// Ids of the files of the burn-on-read posts loaded now.
    fn burn_files_shown(&self) -> impl Iterator<Item = &str> {
        let posts = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter()));
        posts.filter(|p| crate::priority::is_burn(p)).flat_map(|p| p.metadata.files.iter().map(|f| f.id.as_str()))
    }

    /// Save a file to Downloads (`open` false) or put it in the private folder and open it with the system (`open` true, only for the
    /// allow-listed types).
    pub fn file_action(&mut self, id: &str, raw_name: &str, open: bool) {
        self.file_start(id, raw_name, open, false, false);
    }

    /// Save a file where the user says.
    pub fn save_as(&mut self, id: &str, raw_name: &str) {
        self.file_start(id, raw_name, false, true, false);
    }

    /// "Save all": these go to Downloads, a few at a time, and one line says how it went.
    fn save_all(&mut self, mut files: Vec<(String, String)>) {
        // (asked for again while it waits or runs in a "Save all": not a second copy in Downloads. A file on its way for a single
        // Save, Open or Save as… is tried when its turn comes: refused and counted as not saved if it is still on its way then, saved
        // again under the next free name if that single save has finished)
        let known: HashSet<String> = self.fl.queue.iter().map(|f| f.0.clone()).chain(self.fl.busy.iter().filter(|s| s.batch).map(|s| s.id.clone())).collect();
        files.retain(|f| !known.contains(&f.0));
        if files.is_empty() {
            return;
        }
        self.fl.queue.extend(files);
        if self.fl.batch.is_none() {
            self.fl.note = None; // (not by a second one while the first runs: what a single save said meanwhile stays)
        }
        self.fl.batch.get_or_insert_default();
        self.pump_saves();
    }

    /// Start waiting files while there is room, in at most three of the four places (so one single Save or Open can start meanwhile); one that is refused (a burn-on-read file, one already on its way) counts as not saved.
    fn pump_saves(&mut self) {
        while self.fl.busy.len() < MAX_BUSY && self.fl.busy.iter().filter(|s| s.batch).count() < MAX_BUSY - 1 && let Some((id, name)) = self.fl.queue.pop_front() {
            let before = self.fl.busy.len();
            self.file_start(&id, &name, false, false, true);
            if self.fl.busy.len() == before && let Some(b) = self.fl.batch.as_mut() {
                b.failed += 1;
            }
        }
        self.batch_end();
    }

    /// The last of a "Save all" is done: say how it went.
    fn batch_end(&mut self) {
        if !self.fl.queue.is_empty() || self.fl.busy.iter().any(|s| s.batch) {
            return;
        }
        let Some(b) = self.fl.batch.take() else { return };
        let dir = downloads_dir().filter(|_| b.ok > 0);
        let whole = b.ok + b.failed;
        let mut text = if b.failed == 0 { format!("Saved {} to Downloads", browser::count(b.ok)) } else { format!("Saved {} of {} to Downloads; the others failed or were cancelled", b.ok, browser::count(whole)) };
        if let Some(why) = &b.why {
            text += &format!(" (first failure: {why})");
        }
        if b.unmarked > 0 {
            text += &format!(" ({} could not be marked as downloaded: do not open them unless you trust them)", b.unmarked);
        }
        // (what a single save said meanwhile stays: a failure, or a file that could not be marked as downloaded)
        let n = self.fl.note.get_or_insert_default();
        (n.sum, n.dir) = (text, dir);
        if let Some(d) = self.fl.dlg.as_mut() {
            browser::pick_again(d, &b.lost);
        }
    }

    fn file_start(&mut self, id: &str, raw_name: &str, open: bool, ask: bool, batch: bool) {
        let name = crate::kit::middle(&clean_to(raw_name, RAW_CHARS), NAME_CHARS);
        if safe_id(id).is_err() {
            return;
        }
        // (a file of "Save all" that is refused counts as not saved, and says nothing over what a single save said)
        if self.is_burn_file(id) {
            if !batch {
                self.note(format!("{name} is in a burn-on-read message: it can only be viewed here."), None);
            }
            return;
        }
        if self.fl.busy.iter().any(|s| s.id == id) {
            if !batch {
                self.note(format!("{name} is already being saved."), None);
            }
            return;
        }
        if self.fl.busy.len() >= MAX_BUSY {
            self.note("Four files are being saved already. Wait for one to finish.".into(), None);
            return;
        }
        let dir = if open {
            if !can_open(raw_name) {
                self.note(format!("{name} can only be saved, not opened from here."), None);
                return;
            }
            match self.session_dir() {
                Some(d) => Some(d),
                None => {
                    self.note("Could not make a private folder to open the file in.".into(), None);
                    return;
                }
            }
        } else {
            None
        };
        let saving = Arc::new(Saving { id: id.to_string(), name, open, batch, asking: ask.into(), ..Default::default() });
        self.fl.busy.push(saving.clone());
        if !batch {
            self.fl.note = None; // (a file of "Save all" starts unasked: what another save said stays)
        }
        self.cmd(Cmd::SaveFile { saving, name: raw_name.chars().take(RAW_CHARS).collect(), dir, ask, life: self.fl.life });
    }

    pub fn on_saved(&mut self, saving: &Arc<Saving>, life: u64, result: Result<(PathBuf, bool), String>) {
        let Some(at) = self.fl.busy.iter().position(|s| Arc::ptr_eq(s, saving)).filter(|_| life == self.fl.life) else {
            return; // not ours (a session that ended)
        };
        self.fl.busy.remove(at);
        if saving.batch {
            if let Some(b) = self.fl.batch.as_mut() {
                match &result {
                    Ok((_, flagged)) => (b.ok, b.unmarked) = (b.ok + 1, b.unmarked + usize::from(!flagged)),
                    Err(e) => {
                        b.failed += 1;
                        if !saving.cancel.is_on() {
                            b.why.get_or_insert_with(|| format!("{}: {}", saving.name, clean_to(e, 200)));
                            b.lost.insert(saving.id.clone());
                        }
                    }
                }
            }
            return self.pump_saves();
        }
        let (shown, open) = (&saving.name, saving.open);
        match result {
            Err(e) if e.is_empty() => {} // the save dialog was closed
            // (what was already there when Cancel came is not opened either)
            _ if saving.cancel.is_on() && (open || result.is_err()) => self.note(format!("Cancelled: {shown} was not {}.", if open { "opened" } else { "saved" }), None),
            Err(e) => self.note(format!("Could not {} {shown}: {}", if open { "open" } else { "save" }, clean_to(&e, 200)), None),
            Ok((p, _)) if open => match open_with_system(&p) {
                Ok(()) => self.note(format!("Opened {shown}"), None),
                Err(e) => self.note(format!("Could not open {shown}: {}", clean_to(&e.to_string(), 200)), None),
            },
            Ok((p, flagged)) => {
                let warn = if flagged { "" } else { " (could not mark it as downloaded: do not open it unless you trust it)" };
                self.note(format!("Saved to {}{warn}", clean_to(&p.display().to_string(), 300)), Some(p));
            }
        }
        self.pump_saves(); // (a "Save all" asked for while single saves filled the places starts now)
    }

    /// The files of the current channel (button in the channel's top bar).
    pub fn open_files(&mut self) {
        let (Some(channel), Some(team)) = (self.current.clone(), self.team_id().map(str::to_string)) else { return };
        let (title, name) = self.channels.iter().find(|c| c.id == channel).map_or_else(|| ("this channel".to_string(), String::new()), |c| (clean_name(&self.label(c)), c.name.clone()));
        self.fl.seq += 1;
        self.fl.unlock_window();
        self.fl.dlg = Some(Dlg { channel: channel.clone(), title: format!("Files in {title}"), loading: true, ..Default::default() });
        self.cmd(Cmd::ChannelFiles { team, channel, name, words: String::new(), page: 0, seq: self.fl.seq });
    }

    /// Screenshot scenes: the list as if the server had answered.
    #[cfg(any(test, feature = "demo"))]
    pub(crate) fn demo_files(&mut self, rows: Vec<Row>) {
        if let Some(c) = self.fl.dlg.as_ref().map(|d| d.channel.clone()) {
            let seq = self.fl.seq;
            self.on_channel_files(c, 0, seq, Ok(Page { sent: rows.len(), rows }));
        }
    }

    /// A server with a search engine also lists the files of burn-on-read messages (its own database search does not), and nothing in a
    /// file says so. So where the feature is offered, a file (file id, message id) of a message not held here is locked like one of them
    /// until the server has said what its message is.
    fn check_posts(&mut self, new: &[(String, String)]) {
        if !self.caps.burn {
            return;
        }
        // (one pass over the loaded messages, however many files: not one search per file)
        let wanted: HashSet<&str> = new.iter().map(|f| f.1.as_str()).collect();
        let loaded = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter()));
        let held: HashMap<&str, bool> = loaded.filter(|p| wanted.contains(p.id.as_str())).map(|p| (p.id.as_str(), crate::priority::is_burn(p))).collect();
        for (file, post) in new.iter().filter(|f| !f.1.is_empty()) {
            match held.get(post.as_str()) {
                Some(true) => _ = self.burn.files.borrow_mut().insert(file.clone()),
                Some(false) => {}
                None => _ = self.fl.locked.insert(file.clone(), post.clone()),
            }
        }
        // (all that are still locked and not asked about already: one that was not answered is asked for again)
        let ids: HashSet<&String> = self.fl.locked.values().filter(|p| !self.fl.asked.contains(*p)).collect();
        let ids: Vec<String> = ids.into_iter().cloned().collect();
        // (all of them now: asking again from the answer would loop on the messages the server leaves out)
        for ids in ids.chunks(POSTS_ASKED) {
            self.fl.asked.extend(ids.iter().cloned());
            self.fl.check_failed = false;
            self.cmd(Cmd::PostKinds { ids: ids.to_vec(), seq: self.fl.seq });
        }
    }

    /// Burn on read came on while the window is open: what it lists is checked like a new page.
    pub(crate) fn check_listed_posts(&mut self) {
        let rows: Vec<(String, String)> = self.fl.dlg.iter().flat_map(|d| &d.rows).map(|r| (r.id.clone(), r.post.clone())).collect();
        self.check_posts(&rows);
    }

    /// The server's answer to `check_posts`. A message it leaves out, or an error, keeps the file locked.
    pub fn on_post_kinds(&mut self, seq: u64, ids: &[String], result: Result<Vec<Post>, String>) {
        if seq != self.fl.seq {
            return;
        }
        ids.iter().for_each(|id| _ = self.fl.asked.remove(id));
        let Ok(posts) = result else {
            self.fl.check_failed = true;
            return;
        };
        let burns: HashMap<&str, bool> = posts.iter().map(|p| (p.id.as_str(), crate::priority::is_burn(p))).collect();
        let mut burning = self.burn.files.borrow_mut();
        self.fl.locked.retain(|file, post| {
            let Some(&burn) = burns.get(post.as_str()) else { return true };
            if burn {
                burning.insert(file.clone());
            }
            false
        });
    }

    /// The next page (`retry` false) or the page that failed, again (`retry` true; also the first page).
    fn fetch_files(&mut self, retry: bool) {
        let Some(team) = self.team_id().map(str::to_string) else { return };
        let seq = self.fl.seq;
        let Some(d) = self.fl.dlg.as_mut() else { return };
        if d.loading {
            return;
        }
        d.loading = true;
        d.error = None;
        if !retry {
            d.page += 1;
        }
        let (channel, page) = (d.channel.clone(), d.page);
        let name = self.channels.iter().find(|c| c.id == channel).map(|c| c.name.clone()).unwrap_or_default();
        self.cmd(Cmd::ChannelFiles { team, channel, name, words: String::new(), page, seq });
    }

    /// Ask the server for the files whose name has these words, also those not loaded yet; they join the list.
    /// shortcut: the first page of matches only (50, or what a server without a search engine sends); "Load more" walks the list for the rest.
    fn search_files(&mut self, words: String) {
        let Some(team) = self.team_id().map(str::to_string) else { return };
        let seq = self.fl.seq;
        let Some(d) = self.fl.dlg.as_mut() else { return };
        (d.sought, d.searching, d.search_failed) = (words.clone(), true, false);
        let channel = d.channel.clone();
        let name = self.channels.iter().find(|c| c.id == channel).map(|c| c.name.clone()).unwrap_or_default();
        self.cmd(Cmd::ChannelFiles { team, channel, name, words, page: 0, seq });
    }

    /// The server's answer to `search_files`.
    pub fn on_files_found(&mut self, channel: String, seq: u64, result: Result<Page, String>) {
        if seq != self.fl.seq {
            return;
        }
        let Some(d) = self.fl.dlg.as_mut().filter(|d| d.channel == channel && d.searching) else { return };
        d.searching = false;
        match result {
            Err(_) => d.search_failed = true, // (the loaded files are still searched, and the window says so)
            Ok(p) => {
                let known: HashSet<&str> = d.rows.iter().map(|r| r.id.as_str()).collect();
                let new: Vec<String> = p.rows.iter().filter(|r| !known.contains(r.id.as_str())).map(|r| r.id.clone()).collect();
                d.found.extend(new);
                self.add_files(p.rows);
            }
        }
    }

    /// Put rows into the open window, newest first: never a file twice, one that is gone, or more than `MAX_ROWS`.
    fn add_files(&mut self, rows: Vec<Row>) {
        let Some(d) = self.fl.dlg.as_mut() else { return };
        let (mut who, mut new) = (Vec::new(), Vec::new());
        let known: HashSet<String> = d.rows.iter().map(|r| r.id.clone()).collect(); // (not a pass over the rows per new one)
        for r in rows {
            if d.rows.len() < MAX_ROWS && !self.burn.gone_files.contains(&r.id) && !self.dels.ids.contains(&r.post) && !known.contains(&r.id) {
                who.push(r.user_id.clone());
                new.push((r.id.clone(), r.post.clone()));
                d.rows.push(r);
            }
        }
        d.rows.sort_by_key(|r| std::cmp::Reverse(r.create_at));
        d.look.stale = true;
        self.check_posts(&new);
        for u in who.into_iter().filter(|u| !u.is_empty()) {
            self.lookup(&u);
        }
    }

    pub fn on_channel_files(&mut self, channel: String, page: u32, seq: u64, result: Result<Page, String>) {
        if seq != self.fl.seq {
            return;
        }
        let Some(d) = self.fl.dlg.as_mut().filter(|d| d.channel == channel && d.page == page && d.loading) else { return };
        d.loading = false;
        match result {
            Err(e) => {
                d.error = Some(clean_to(&e, 200)); // "Retry" asks for this page again
            }
            Ok(p) => {
                d.error = None;
                // more than was asked for: everything the server will ever list
                d.cut |= p.sent >= UNPAGED;
                p.rows.iter().for_each(|r| _ = d.found.remove(&r.id));
                let (full, before) = (p.sent == PER_PAGE, d.rows.len());
                self.add_files(p.rows);
                if let Some(d) = self.fl.dlg.as_mut() {
                    d.grew = d.rows.len() > before;
                    d.more = full && d.rows.len() < MAX_ROWS;
                }
            }
        }
    }
}

mod browser;

#[cfg(test)]
mod tests;
