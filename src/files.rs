// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Received files (spec 054): saving an attachment, opening it with the system, and the channel's file list. The rules at the top are
//! pure and tested; the worker side, the window and the handlers are `impl App` blocks (a child of the crate root, like `pins`).
//! Everything the server says about a file (name, type, size, uploader) is hostile.

use super::*;
use serde_json::json;
use std::io::{self, Read, Write};
use crate::api::{Cancel, Progress};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

/// A saved name is at most this many characters and `NAME_BYTES` bytes (file systems count bytes: 255 on most).
const NAME_CHARS: usize = 120;
const NAME_BYTES: usize = 200;
/// Largest file we save (the server's default upload limit is 100 MB). Saving streams to disk, so memory is not the limit.
pub const MAX_SAVE: u64 = 100 << 20;
/// Files asked for per page of the channel list, and the most rows one window keeps.
const PER_PAGE: usize = 50;
const MAX_ROWS: usize = 500;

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
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let tmp = dir.join(format!(".matterless-{}-{nanos}.part", std::process::id()));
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
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let tmp = dir.join(format!(".matterless-{}-{nanos}.part", std::process::id()));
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

/// The exact names we create: `matterless-open-<pid>-<nanos>` (a folder) and `.matterless-<pid>-<nanos>.part` (a file).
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
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = crate::userdirs::temp().join(format!("matterless-open-{}-{nanos}", std::process::id()));
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut b = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(&dir)?; // not recursive, and an existing folder is an error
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
    /// Cleaned and cut for display.
    pub name: String,
    pub size: i64,
    pub user_id: String,
    pub create_at: i64,
    pub thumb: bool,
}

/// Without a search engine the server does not page: whatever is asked, it answers with up to this many files, and nothing after them.
const UNPAGED: usize = 100;

/// A page of the answer: the rows (newest first) and how many files the server sent (a full page means there may be more).
#[derive(Debug, Default)]
pub struct Page {
    pub rows: Vec<Row>,
    pub sent: usize,
}

/// The request body: files in a channel (`channel_ids`, and the `in:` search operator for servers that only know that), newest
/// first by the server's own order.
pub fn search_body(channel: &str, channel_name: &str, page: u32) -> serde_json::Value {
    let ok = !channel_name.is_empty() && channel_name.len() <= 64 && channel_name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.'));
    json!({"terms": if ok { format!("in:{channel_name}") } else { String::new() }, "is_or_search": false, "include_deleted_channels": false, "channel_ids": [channel], "page": page, "per_page": PER_PAGE})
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
        let raw: String = i["name"].as_str().unwrap_or("").chars().take(300).collect();
        let user = i["user_id"].as_str().filter(|u| safe_id(u).is_ok()).unwrap_or("");
        let mime = i["mime_type"].as_str().unwrap_or("");
        page.rows.push(Row {
            id: id.to_string(),
            post: i["post_id"].as_str().filter(|p| safe_id(p).is_ok()).unwrap_or("").to_string(),
            name: clean_to(&raw, NAME_CHARS),
            raw_name: raw,
            size: i["size"].as_i64().unwrap_or(0).max(0),
            user_id: user.to_string(),
            create_at: i["create_at"].as_i64().unwrap_or(0),
            thumb: i["has_preview_image"].as_bool().unwrap_or(false) && mime.starts_with("image/"),
        });
        if page.rows.len() >= PER_PAGE * 2 {
            break;
        }
    }
    page.rows.sort_by_key(|r| std::cmp::Reverse(r.create_at));
    page
}

/// The note under the message box after a save or an open.
pub struct Note {
    text: String,
    path: Option<PathBuf>,
}

#[cfg(test)]
impl Note {
    pub(crate) fn text(&self) -> &str {
        &self.text
    }
}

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
}

/// Everything about received files that lives for one session.
#[derive(Default)]
pub struct State {
    dlg: Option<Dlg>,
    /// Files being saved, oldest first (one request per file at a time, at most a few at once). Their Cancel button
    /// ends them, and a sign-out (`reset`): nothing of a session goes on without a line that tells of it.
    busy: Vec<Arc<Saving>>,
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
        }
    }

    /// The rows of messages that are gone leave too: (message, file) of each.
    pub(crate) fn drop_rows_of(&mut self, posts: &HashSet<String>) -> Vec<(String, String)> {
        let rows = self.dlg.iter_mut().flat_map(|d| d.rows.extract_if(.., |r| posts.contains(&r.post)));
        rows.map(|r| (r.post, r.id)).collect()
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

/// Draw a line for each file being saved, and the result line; returns (show in folder clicked, dismissed).
pub fn note_row(fl: &State, ui: &mut egui::Ui) -> (bool, bool) {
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
    let Some(n) = &fl.note else { return (false, false) };
    let (mut show, mut close) = (false, false);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(&n.text).size(12.5).color(pal().muted));
        if n.path.is_some() && ui.small_button(if cfg!(target_os = "macos") { "Show in Finder" } else { "Show in folder" }).clicked() {
            show = true;
        }
        close = ui.small_button("Dismiss").clicked();
    });
    (show, close)
}

impl App {
    pub fn files_modal(&self) -> bool {
        self.fl.dlg.is_some()
    }

    pub(crate) fn note(&mut self, text: String, path: Option<PathBuf>) {
        self.fl.note = Some(Note { text, path });
    }

    /// The result line above the message box.
    pub fn file_note_ui(&mut self, ui: &mut egui::Ui) {
        let (show, close) = note_row(&self.fl, ui);
        self.note_clicks(show, close);
    }

    pub fn note_clicks(&mut self, show: bool, close: bool) {
        if show && let Some(p) = self.fl.note.as_ref().and_then(|n| n.path.clone()) && let Err(e) = reveal(&p) {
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
        self.fl.busy.iter().for_each(|s| s.cancel.cancel());
        if let Some(d) = self.fl.open_dir.take() {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// Is this file attached to a burn-on-read post that is seen by this session (`burn_files`, which also covers the Files window, search and the lists) or on screen? Such files are view only: no Save, no
    /// Open, so no copy of one is ever written to Downloads or to the open folder.
    pub fn is_burn_file(&self, id: &str) -> bool {
        self.burn_files.borrow().contains(id) || self.burn_files_shown().any(|f| f == id)
    }

    /// Ids of the files of the burn-on-read posts loaded now.
    fn burn_files_shown(&self) -> impl Iterator<Item = &str> {
        let posts = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter()));
        posts.filter(|p| crate::priority::is_burn(p)).flat_map(|p| p.metadata.files.iter().map(|f| f.id.as_str()))
    }

    /// Save a file to Downloads (`open` false) or put it in the private folder and open it with the system (`open` true, only for the
    /// allow-listed types).
    pub fn file_action(&mut self, id: &str, raw_name: &str, open: bool) {
        self.file_start(id, raw_name, open, false);
    }

    /// Save a file where the user says.
    pub fn save_as(&mut self, id: &str, raw_name: &str) {
        self.file_start(id, raw_name, false, true);
    }

    fn file_start(&mut self, id: &str, raw_name: &str, open: bool, ask: bool) {
        let name = clean_to(raw_name, NAME_CHARS);
        if safe_id(id).is_err() {
            return;
        }
        if self.is_burn_file(id) {
            self.note(format!("{name} is in a burn-on-read message: it can only be viewed here."), None);
            return;
        }
        if self.fl.busy.iter().any(|s| s.id == id) {
            self.note(format!("{name} is already being saved."), None);
            return;
        }
        if self.fl.busy.len() >= 4 {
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
        let saving = Arc::new(Saving { id: id.to_string(), name, open, asking: ask.into(), ..Default::default() });
        self.fl.busy.push(saving.clone());
        self.fl.note = None;
        self.cmd(Cmd::SaveFile { saving, name: raw_name.chars().take(300).collect(), dir, ask, life: self.fl.life });
    }

    pub fn on_saved(&mut self, saving: &Arc<Saving>, life: u64, result: Result<(PathBuf, bool), String>) {
        let Some(at) = self.fl.busy.iter().position(|s| Arc::ptr_eq(s, saving)).filter(|_| life == self.fl.life) else {
            return; // not ours (a session that ended)
        };
        self.fl.busy.remove(at);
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
    }

    /// The files of the current channel (button in the channel's top bar).
    pub fn open_files(&mut self) {
        let (Some(channel), Some(team)) = (self.current.clone(), self.team_id().map(str::to_string)) else { return };
        let (title, name) = self.channels.iter().find(|c| c.id == channel).map_or_else(|| ("this channel".to_string(), String::new()), |c| (clean_name(&self.label(c)), c.name.clone()));
        self.fl.seq += 1;
        self.fl.dlg = Some(Dlg { channel: channel.clone(), title: format!("Files in {title}"), rows: Vec::new(), page: 0, loading: true, more: false, cut: false, error: None });
        self.cmd(Cmd::ChannelFiles { team, channel, name, page: 0, seq: self.fl.seq });
    }

    /// Screenshot scenes: the list as if the server had answered.
    #[cfg(any(test, feature = "demo"))]
    pub(crate) fn demo_files(&mut self, rows: Vec<Row>) {
        if let Some(c) = self.fl.dlg.as_ref().map(|d| d.channel.clone()) {
            let seq = self.fl.seq;
            self.on_channel_files(c, 0, seq, Ok(Page { sent: rows.len(), rows }));
        }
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
        self.cmd(Cmd::ChannelFiles { team, channel, name, page, seq });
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
                for r in p.rows {
                    if d.rows.len() < MAX_ROWS && !self.burn.gone_files.contains(&r.id) && !self.deleted.contains(&r.post) && !d.rows.iter().any(|x| x.id == r.id) {
                        d.rows.push(r);
                    }
                }
                d.rows.sort_by_key(|r| std::cmp::Reverse(r.create_at));
                // more than was asked for: everything the server will ever list
                d.more = p.sent == PER_PAGE && d.rows.len() < MAX_ROWS;
                d.cut |= p.sent >= UNPAGED;
                let who: Vec<String> = d.rows.iter().map(|r| r.user_id.clone()).filter(|u| !u.is_empty()).collect();
                for u in who {
                    self.lookup(&u);
                }
            }
        }
    }

    /// The channel's files window: newest first, Save and Open per row, "Load more".
    pub fn files_ui(&mut self, ui: &mut egui::Ui) {
        let Some(dlg) = self.fl.dlg.take() else { return };
        let mut act: Option<(String, String, bool)> = None;
        let mut save_as: Option<(String, String)> = None;
        let (mut view, mut play, mut link): (Option<FileInfo>, Option<FileInfo>, Option<String>) = (None, None, None);
        let public_link = self.caps.public_link;
        let (mut more, mut retry, mut show, mut close_note) = (false, false, false, false);
        let twelve = self.settings.is_12h(&self.lang);
        let burning: HashSet<&str> = self.burn_files_shown().collect(); // one pass over the posts, not one per row
        let resp = crate::dialog::Dialog::new("files-list", &dlg.title).size(crate::dialog::Size::Large).show(ui, |ui, dlg_parts| {
            let first = dlg_parts.first_frame;
            dlg_parts.body(ui, |ui, _| {
                if let Some(e) = &dlg.error {
                    crate::kit::banner(ui, crate::kit::Tone::Error, &format!("Could not load the list: {e}"));
                    retry = crate::kit::secondary(ui, "Retry", true);
                }
                if dlg.rows.is_empty() && dlg.error.is_none() {
                    if dlg.loading {
                        ui.label(crate::kit::muted("Loading…"));
                    } else {
                        crate::kit::empty_state(ui, crate::icons::Icon::File, "No files in this channel");
                    }
                }
                let note_room = NOTE_H * (self.fl.busy.len() + usize::from(self.fl.note.is_some())) as f32;
                crate::kit::scroll_top(egui::ScrollArea::vertical().max_height((ui.available_height() - note_room).max(120.0)).auto_shrink([false, true]), first).show(ui, |ui| {
                    for r in &dlg.rows {
                        crate::kit::list_row(ui, &r.name, 56.0, false, |ui, row| {
                            let burn = burning.contains(r.id.as_str()) || self.burn_files.borrow().contains(&r.id);
                            row.actions(ui, |ui| {
                                if burn {
                                    ui.label(RichText::new("view only").size(11.0).color(pal().faint));
                                    return;
                                }
                                let info = preview::row_info(r);
                                if preview::can_view(&info) && crate::kit::secondary_tip(ui, "Preview", true, "See it here") {
                                    view = Some(info);
                                } else if self.video_ok && preview::can_play(&info, false) && crate::kit::secondary_tip(ui, "Play", true, "Play it here") {
                                    play = Some(info);
                                }
                                if public_link && crate::kit::secondary_tip(ui, "Copy public link", true, preview::LINK_HINT) {
                                    link = Some(r.id.clone());
                                }
                                if crate::kit::secondary_tip(ui, "Save", true, "Save to your Downloads folder") {
                                    act = Some((r.id.clone(), r.raw_name.clone(), false));
                                }
                                if crate::kit::secondary_tip(ui, "Save as…", true, "Choose where to save it") {
                                    save_as = Some((r.id.clone(), r.raw_name.clone()));
                                }
                                if can_open(&r.raw_name) {
                                    if crate::kit::secondary_tip(ui, "Open", true, "Open with the program your system uses for it") {
                                        act = Some((r.id.clone(), r.raw_name.clone(), true));
                                    }
                                } else if is_risky(&r.raw_name) {
                                    ui.label(RichText::new("program, only Save").size(11.0).color(pal().away)).on_hover_text("Programs, scripts and installers are never opened from here");
                                }
                            });
                            row.text(ui, |ui| {
                            let (rect, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
                            ui.painter().rect_filled(rect, CornerRadius::same(6), pal().ground);
                            if r.thumb && ui.is_rect_visible(rect) {
                                self.seen_files.borrow_mut().push(r.id.clone());
                                match self.files.get(&r.id) {
                                    Some(PicState::Ready(t)) => {
                                        let nat = t.resolution_vec2();
                                        let k = (44.0 / nat.x.max(1.0)).min(44.0 / nat.y.max(1.0));
                                        let shown = egui::Rect::from_center_size(rect.center(), nat * k);
                                        ui.painter().image(t.id(), shown, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                                    }
                                    None => self.want_files.borrow_mut().push((r.id.clone(), Want::Picture)),
                                    _ => {}
                                }
                            } else {
                                icons::paint(ui.painter(), rect.shrink(12.0), Icon::File, pal().muted);
                            }
                            {
                                ui.vertical(|ui| {
                                    ui.add_space(8.0); // (a column starts at the top of the row: level with the picture)
                                    ui.add(egui::Label::new(RichText::new(&r.name).color(pal().text)).truncate());
                                    let who = if r.user_id.is_empty() { "someone".to_string() } else { self.names.get(&r.user_id).map_or_else(|| "…".to_string(), |n| clean_name(n)) };
                                    let date = when(r.create_at).map(|d| crate::settings::format_date_time(&d, twelve, true)).unwrap_or_default();
                                    ui.label(crate::kit::caption(&format!("{}  ·  {who}  ·  {date}", media::human_size(r.size))));
                                });
                            }
                            });
                        });
                    }
                    if dlg.more && crate::kit::secondary(ui, if dlg.loading { "Loading…" } else { "Load more" }, !dlg.loading) {
                        more = true;
                    }
                    if dlg.cut {
                        ui.label(crate::kit::muted(&format!("This server lists only the newest {UNPAGED} files here. Older ones are at their messages.")));
                    }
                });
                (show, close_note) = note_row(&self.fl, ui);
            });
        });
        if !resp.close {
            self.fl.dlg = Some(dlg);
        }
        if let Some((id, name, open)) = act {
            self.file_action(&id, &name, open);
        }
        if let Some((id, name)) = save_as {
            self.save_as(&id, &name);
        }
        if let Some(f) = view {
            self.drop_still(&f);
            self.viewer = Some(f);
            ui.ctx().request_repaint();
        }
        if let Some(f) = play {
            self.play_media(ui.ctx(), &f);
        }
        if let Some(id) = link {
            self.copy_public_link(&id);
        }
        if more || retry {
            self.fetch_files(retry);
        }
        self.note_clicks(show, close_note);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("matterless-test-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn the_windows_stream_is_the_file_name_plus_zone_identifier() {
        assert_eq!(zone_stream_path(Path::new(r"C:\Users\me\Downloads\a.docx")), std::ffi::OsString::from(r"C:\Users\me\Downloads\a.docx:Zone.Identifier"));
        assert_eq!(ZONE_TRANSFER, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }

    #[cfg(unix)]
    #[test]
    fn only_a_clean_exit_counts_as_the_flag_being_set() {
        use std::os::unix::process::ExitStatusExt;
        assert!(flag_set(Ok(std::process::ExitStatus::from_raw(0))));
        assert!(!flag_set(Ok(std::process::ExitStatus::from_raw(1 << 8))));
        assert!(!flag_set(Err(io::Error::other("no such program"))));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_file_that_must_open_is_flagged_before_it_has_its_name() {
        let d = std::env::temp_dir().join(format!("matterless-q-test-{}", std::process::id()));
        let (p, flagged) = save_with(&d, true, "q.txt", true, &Cancel::default(), |f| f.write_all(b"x")).unwrap();
        assert!(flagged);
        let out = std::process::Command::new("/usr/bin/xattr").arg("-p").arg("com.apple.quarantine").arg(&p).output().unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).starts_with("0081;"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_quarantine_value_has_the_macos_format() {
        assert_eq!(quarantine_value(0x6586_1234), "0081;65861234;Matterless;");
        assert_eq!(quarantine_value(255), "0081;ff;Matterless;");
    }

    #[test]
    fn hostile_names_become_one_plain_name() {
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("C:\\x"), "x");
        assert_eq!(safe_name("C:\\Windows\\System32\\evil.dll"), "evil.dll");
        assert_eq!(safe_name("..\\..\\x.txt"), "x.txt");
        assert_eq!(safe_name("a/b/"), "file"); // nothing after the last separator
        assert_eq!(safe_name("\u{202E}fdp.exe"), "fdp.exe"); // the reordering mark is gone, the real extension shows
        assert_eq!(safe_name("a\u{0}b\nc\u{7}.txt"), "abc.txt");
        assert_eq!(safe_name(".bashrc"), "bashrc");
        assert_eq!(safe_name("...hidden.txt"), "hidden.txt");
        assert_eq!(safe_name(".."), "file");
        assert_eq!(safe_name("."), "file");
        assert_eq!(safe_name(""), "file");
        assert_eq!(safe_name("   "), "file");
        assert_eq!(safe_name("name. . "), "name");
        assert_eq!(safe_name("a:b*c?.txt"), "a_b_c_.txt");
        assert_eq!(safe_name("report.pdf"), "report.pdf");
        assert_eq!(safe_name("archive.tar.gz"), "archive.tar.gz");
        for n in ["CON", "con.txt", "NUL.tar.gz", "LPT1", "Com9.log", "aux "] {
            assert!(safe_name(n).starts_with('_'), "{n}");
        }
        assert_eq!(safe_name("CONSOLE.txt"), "CONSOLE.txt");
    }

    #[test]
    fn long_and_unicode_names_are_bounded_by_characters_and_bytes() {
        let long = format!("{}.pdf", "a".repeat(300));
        let s = safe_name(&long);
        assert_eq!(s.chars().count(), NAME_CHARS);
        assert!(s.ends_with(".pdf"));
        let wide = format!("{}.png", "日".repeat(300)); // 3 bytes each
        let s = safe_name(&wide);
        assert!(s.len() <= NAME_BYTES && s.ends_with(".png") && s.chars().count() <= NAME_CHARS, "{} bytes", s.len());
        let emoji = safe_name(&"😀".repeat(300));
        assert!(emoji.len() <= NAME_BYTES);
        // a very long "extension" is not an extension: it is cut like the rest
        assert!(safe_name(&format!("x.{}", "b".repeat(400))).chars().count() <= NAME_CHARS);
        // composed and decomposed spellings stay as written (the file system decides), a fullwidth slash is an ordinary letter
        assert_eq!(safe_name("e\u{301}.txt"), "e\u{301}.txt");
        assert_eq!(safe_name("\u{e9}.txt"), "\u{e9}.txt");
        assert_eq!(safe_name("a\u{FF0F}b.txt"), "a\u{FF0F}b.txt");
        // the result is its own fixed point
        for n in ["../../etc/passwd", "\u{202E}fdp.exe", long.as_str(), "CON", ".x"] {
            assert_eq!(safe_name(&safe_name(n)), safe_name(n));
        }
    }

    #[test]
    fn the_window_offers_no_save_for_a_burn_file_loaded_or_only_recorded() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        let frame = |app: &mut App| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| app.files_ui(ui));
            out.textures_delta.clear();
            out.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "view only")).count()
        };
        (app.me, *app.channels, app.teams) = (Some(demo::me()), demo::channels(), demo::teams());
        app.current = Some(app.channels[0].id.clone());
        app.open_files();
        app.demo_files(["f-1", "f-2", "f-3"].map(|id| Row { id: id.into(), post: String::new(), raw_name: "a.png".into(), name: "a.png".into(), size: 1, user_id: String::new(), create_at: 1, thumb: false }).into());
        assert_eq!((frame(&mut app), frame(&mut app)), (0, 0));
        app.posts = vec![serde_json::from_value(json!({"id": "p", "user_id": "u", "channel_id": "c", "message": "x", "type": "burn_on_read", "metadata": {"files": [{"id": "f-1", "name": "a.png"}]}})).unwrap()];
        assert_eq!(frame(&mut app), 1);
        app.burn_files.borrow_mut().insert("f-2".into());
        assert_eq!(frame(&mut app), 2);
        app.posts.clear();
        assert_eq!(frame(&mut app), 1);
    }

    /// Its row would ask for the picture again, and so let an answer from before the burn back in.
    #[test]
    fn a_burned_file_leaves_the_window_and_is_not_asked_for_again() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        let frame = |app: &mut App| demo::frame(app, vec![]);
        frame(&mut app); // the demo's sign-in
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        let asked = |id: &str| sent.try_iter().filter(|c| matches!(c, Cmd::Media(Key::Picture(x)) if x == id)).count();
        let rows = || ["f-1", "f-2"].map(|id| Row { id: id.into(), post: String::new(), raw_name: "a.png".into(), name: "a.png".into(), size: 1, user_id: String::new(), create_at: 1, thumb: true }).to_vec();
        app.open_files();
        app.demo_files(rows());
        (0..3).for_each(|_| frame(&mut app));
        assert_eq!(asked("f-1"), 1);
        let post = serde_json::from_value(json!({"id": "p", "user_id": "u", "channel_id": "c", "message": "x", "type": "burn_on_read", "metadata": {"files": [{"id": "f-1", "name": "a.png"}]}})).unwrap();
        app.posts.push(post);
        app.drop_post("p".into(), String::new());
        for listed_again in [false, true] {
            if listed_again {
                app.fl.dlg.as_mut().unwrap().loading = true; // a page that was on its way
                app.demo_files(rows());
            }
            assert_eq!(app.fl.dlg.as_ref().unwrap().rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["f-2"]);
            app.want_files.borrow_mut().push(("f-1".into(), Want::Picture)); // whatever else may list it
            (0..3).for_each(|_| frame(&mut app));
            assert_eq!(asked("f-1"), 0);
            app.on_picture(Key::Picture("f-1".into()), Ok(media::Rgba { width: 1, height: 1, data: vec![9; 4] }));
            assert!(!app.files.contains_key("f-1") && app.files.contains_key("f-2"));
        }
    }

    /// The message was never loaded here: only the row knows whose file it is.
    #[test]
    fn a_file_leaves_the_window_with_a_message_that_was_never_loaded() {
        // not held at all, or held sealed: an unopened burn-on-read message has no file list
        for sealed in [false, true] {
            let ctx = egui::Context::default();
            let mut app = demo::app(&ctx, "main");
            demo::frame(&mut app, vec![]);
            if sealed {
                let mut p = Post { id: "gone".into(), kind: "burn_on_read".into(), ..app.posts[0].clone() };
                p.metadata.files = vec![FileInfo { id: "f-1".into(), ..Default::default() }];
                priority::seal_if_burn(&mut p, app.my_id(), &app.burn.burns);
                assert!(p.metadata.files.is_empty());
                app.posts.push(p);
            }
            let rows = || [("f-1", "gone"), ("f-2", "kept"), ("f-3", "")].map(|(id, post)| Row { id: id.into(), post: post.into(), raw_name: "a.png".into(), name: "a.png".into(), size: 1, user_id: String::new(), create_at: 1, thumb: true }).to_vec();
            app.open_files();
            app.demo_files(rows());
            for id in ["f-1", "f-2"] {
                app.files.insert(id.into(), PicState::Loading);
            }
            app.viewer = Some(FileInfo { id: "f-1".into(), ..Default::default() });
            app.drop_post("gone".into(), String::new());
            let listed = |app: &App| app.fl.dlg.as_ref().unwrap().rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>();
            assert_eq!(listed(&app), ["f-2", "f-3"]);
            assert!(app.viewer.is_none() && !app.files.contains_key("f-1") && app.files.contains_key("f-2"));
            app.fl.dlg.as_mut().unwrap().loading = true; // a page that was on its way
            app.demo_files(rows());
            assert_eq!(listed(&app), ["f-2", "f-3"]);
        }
    }

    #[test]
    fn a_taken_name_gets_a_number_before_the_extension() {
        assert_eq!(candidate("a.txt", 0), "a.txt");
        assert_eq!(candidate("a.txt", 1), "a (1).txt");
        assert_eq!(candidate("a.tar.gz", 2), "a.tar (2).gz");
        assert_eq!(candidate("noext", 3), "noext (3)");
    }

    #[test]
    fn nothing_dangerous_is_ever_opened() {
        for e in DANGEROUS {
            for n in [format!("x.{e}"), format!("X.{}", e.to_uppercase()), format!("x.pdf.{e}"), format!("\u{202E}x.{e}"), format!("../x.{e}"), format!("dir\\x.{e}")] {
                assert!(!can_open(&n), "{n}");
                assert!(is_risky(&n), "{n}");
            }
        }
        for n in ["a.app", "run.command", "x.sh", "x.bat", "x.exe", "x.dmg", "x.pkg", "x.jar", "x.scpt", "x.workflow", "x.terminal", "x.svg", "x.html", "x.docm"] {
            assert!(!can_open(n), "{n}");
        }
        // unknown, hidden and extension-less names are not opened either
        for n in ["", "noext", ".pdf", "x.", "x.unknown", "x.pdf ", "README"] {
            assert!(!can_open(n) || n == "x.pdf ", "{n}");
        }
        assert!(!OPENABLE.iter().any(|e| DANGEROUS.contains(e)));
        // the allow-list wins nothing from a sender's claimed type: only the name is looked at
        for e in OPENABLE {
            assert!(can_open(&format!("x.{e}")) && can_open(&format!("X.{}", e.to_uppercase())), "{e}");
        }
        assert!(!is_risky("photo.png") && !is_risky("notes.txt"));
    }

    #[test]
    fn content_must_fit_the_extension_before_open() {
        assert!(content_fits("a.docx", b"PK\x03\x04rest") && content_fits("a.XLSX", b"PK\x03\x04") && content_fits("a.pptx", b"PK\x03\x04"));
        assert!(!content_fits("a.docx", b"\xd0\xcf\x11\xe0old binary word") && !content_fits("a.xlsx", b"#!/bin/sh\n") && !content_fits("a.pptx", b""));
        assert!(content_fits("a.pdf", b"%PDF-1.7\n") && content_fits("a.pdf", b"junk\n%PDF-1.4") && !content_fits("a.pdf", b"<html>"));
        assert!(!content_fits("a.pdf", &[vec![b'x'; 1100], b"%PDF-".to_vec()].concat()), "only the first KB is searched");
        assert!(content_fits("a.png", b"anything") && content_fits("a.txt", b""));
        // end to end: a file named .docx that is not a ZIP is refused before any program is started
        let d = tmp();
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("fake.docx");
        std::fs::write(&f, "#!/bin/sh\necho hi\n").unwrap();
        assert!(open_with_system(&f).unwrap_err().to_string().contains("does not match"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn open_refuses_a_dangerous_path_before_running_anything() {
        assert!(open_with_system(Path::new("/tmp/x.command")).is_err());
        assert!(open_with_system(Path::new("relative.pdf")).is_err());
        assert!(open_with_system(Path::new("/tmp/Evil.App")).is_err());
    }

    #[test]
    fn saving_never_overwrites_and_leaves_no_temp_file() {
        let d = tmp();
        let a = save_file(&d, true, "../../r.txt", |f| f.write_all(b"one")).unwrap();
        let b = save_file(&d, true, "r.txt", |f| f.write_all(b"two")).unwrap();
        let c = save_file(&d, true, "r.txt", |f| f.write_all(b"three")).unwrap();
        assert_eq!((a.file_name().unwrap(), b.file_name().unwrap(), c.file_name().unwrap()), ("r.txt".as_ref(), "r (1).txt".as_ref(), "r (2).txt".as_ref()));
        assert_eq!((std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap()), (b"one".to_vec(), b"two".to_vec()));
        assert!(a.starts_with(&d));
        // a failed download leaves nothing, not even a placeholder
        assert!(save_file(&d, true, "bad.txt", |_| Err(io::Error::other("cut off"))).is_err());
        let mut names: Vec<String> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["r (1).txt", "r (2).txt", "r.txt"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for p in [&a, &b, &c] {
                assert_eq!(std::fs::metadata(p).unwrap().permissions().mode() & 0o7777, 0o644);
            }
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn cancel_ends_a_save_at_once_and_leaves_nothing() {
        let d = tmp();
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("old.bin"), "old").unwrap();
        for save_as in [false, true] {
            let (url, there) = crate::api::tests::stuck(b"HTTP/1.1 200 OK\r\nContent-Length: 999\r\n\r\nsome");
            let (c, s) = (Client::from_token(&url, "t").unwrap(), Arc::new(Saving { id: "abc".into(), name: "a.bin".into(), ..Default::default() }));
            let (dir, theirs) = (d.clone(), s.clone());
            let work = thread::spawn(move || if save_as { save_to(&dir.join("old.bin"), &theirs.cancel, |f| theirs.fill(&c, f)) } else { download_in(&c, &theirs, &dir) });
            let _open = there.recv().unwrap();
            let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while s.status().1.is_none() {
                assert!(std::time::Instant::now() < until && !work.is_finished());
                thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(s.status(), ("Saving a.bin: 4 B of 999 B".into(), Some(4.0 / 999.0)));
            let begun = std::time::Instant::now();
            s.cancel.cancel();
            assert_eq!(work.join().unwrap().unwrap_err().to_string(), "cancelled");
            // far below the 60 s of a silent server; 5 s as in `api`, for a slow CI machine (Windows took over 1 s once)
            assert!(begun.elapsed() < std::time::Duration::from_secs(5));
        }
        let names: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!((names, std::fs::read(d.join("old.bin")).unwrap()), (vec!["old.bin".into()], b"old".to_vec()));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_cancel_after_the_last_byte_still_saves_nothing() {
        let d = tmp();
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("old.bin"), "old").unwrap();
        let late = |cancel: &Cancel, f: &mut std::fs::File| {
            f.write_all(b"new")?;
            cancel.cancel(); // while the file is marked as downloaded
            Ok(())
        };
        let (a, b) = (Cancel::default(), Cancel::default());
        assert!(save_with(&d, false, "new.bin", false, &a, |f| late(&a, f)).is_err());
        assert!(save_to(&d.join("old.bin"), &b, |f| late(&b, f)).is_err());
        let names: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!((names, std::fs::read(d.join("old.bin")).unwrap()), (vec!["old.bin".into()], b"old".to_vec()));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn leaving_ends_the_saves_and_an_open_save_dialog_draws_no_frames() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        let (tx, _sent) = std::sync::mpsc::channel();
        app.tx = tx;
        for ask in [true, false] {
            app.fl.busy.clear();
            app.file_start("a1", "a.txt", false, ask);
            let saving = app.fl.busy[0].clone();
            let next = || {
                let mut out = ctx.run_ui(Default::default(), |ui| {
                    note_row(&app.fl, ui);
                });
                out.textures_delta.clear();
                out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
            };
            for _ in 0..5 {
                next();
            }
            assert_eq!(next() > std::time::Duration::from_secs(1), ask);
            app.clean_open_dir();
            assert!(saving.cancel.is_on());
        }
    }

    fn download_in(c: &Client, s: &Saving, dir: &Path) -> io::Result<(PathBuf, bool)> {
        save_with(dir, false, "a.bin", s.open, &s.cancel, |f| s.fill(c, f))
    }

    #[test]
    fn the_size_a_server_claims_is_not_trusted() {
        let said = |done: u64, total: u64| Saving { name: "x".into(), seen: Progress { done: done.into(), total: total.into() }, ..Default::default() }.status();
        assert_eq!(said(0, 5000), ("Saving x…".into(), None)); // (also while the save dialog is open)
        assert_eq!(said(2048, 0), ("Saving x: 2 KB".into(), None));
        assert_eq!(said(2048, 1024), ("Saving x: 2 KB".into(), None));
        assert_eq!(said(1024, 2048), ("Saving x: 1 KB of 2 KB".into(), Some(0.5)));
        assert_eq!(said(u64::MAX, u64::MAX).1, Some(1.0));
    }

    #[test]
    fn a_save_has_a_line_until_its_answer_and_its_cancel_button_reaches_the_thread() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = demo::app(&ctx, "main");
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        app.file_action("a1", "a.txt", false);
        app.file_action("a1", "a.txt", false); // already on its way
        let Some((saving, life)) = sent.try_iter().find_map(|c| if let Cmd::SaveFile { saving, life, .. } = c { Some((saving, life)) } else { None }) else { panic!("not asked for") };
        assert!(app.fl.busy.len() == 1 && app.fl.note.as_ref().unwrap().text().contains("already"));
        let frame = |app: &App, events| {
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                note_row(&app.fl, ui);
            });
            out.textures_delta.clear();
            let nodes = out.platform_output.accesskit_update.unwrap().nodes;
            nodes.iter().find(|(_, n)| n.label() == Some("Cancel")).and_then(|(_, n)| n.bounds()).map(|b| egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
        };
        let pos = frame(&app, vec![]).unwrap();
        let click = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(&app, vec![egui::Event::PointerMoved(pos)]);
        frame(&app, vec![click(true)]);
        frame(&app, vec![click(false)]);
        assert!(saving.cancel.is_on());
        let other = Arc::new(Saving::default());
        let mut fl = State { busy: vec![other.clone()], ..Default::default() };
        fl.reset();
        assert!(other.cancel.is_on() && fl.busy.is_empty(), "a sign-out ends it");
        app.switch_server(crate::servers::Act::Add);
        assert!(app.status.contains("being saved"), "{}", app.status);
        app.on_saved(&Arc::default(), life, Err("not mine".into()));
        app.on_saved(&saving, life + 1, Err("another session".into()));
        assert_eq!(app.fl.busy.len(), 1);
        app.on_saved(&saving, life, Err("cancelled".into()));
        assert!(app.fl.busy.is_empty() && app.fl.note.as_ref().unwrap().text() == "Cancelled: a.txt was not saved.");
        assert!(frame(&app, vec![]).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_planted_link_is_not_followed() {
        let d = tmp();
        std::fs::create_dir_all(&d).unwrap();
        let victim = d.join("victim");
        std::fs::write(&victim, "keep").unwrap();
        std::os::unix::fs::symlink(&victim, d.join("x.txt")).unwrap();
        let p = save_file(&d, true, "x.txt", |f| f.write_all(b"new")).unwrap();
        assert_eq!(p.file_name().unwrap(), "x (1).txt");
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn the_open_folder_is_private_and_new() {
        use std::os::unix::fs::PermissionsExt;
        let d = make_open_dir().unwrap();
        assert_eq!(std::fs::metadata(&d).unwrap().permissions().mode() & 0o777, 0o700);
        assert!(std::fs::DirBuilder::new().create(&d).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_request_asks_for_one_channel_and_a_safe_in_term() {
        let b = search_body("chan1", "town-square", 2);
        assert_eq!((b["terms"].as_str(), b["channel_ids"][0].as_str(), b["page"].as_u64(), b["per_page"].as_u64()), (Some("in:town-square"), Some("chan1"), Some(2), Some(50)));
        assert_eq!(b["is_or_search"], false);
        // a name with other characters (a term could carry operators) is not put into the terms
        for n in ["", "a b", "x from:bob", "Upper", "q\"r", "a".repeat(65).as_str()] {
            assert_eq!(search_body("c", n, 0)["terms"], "", "{n}");
        }
    }

    #[test]
    fn the_answer_is_read_newest_first_bounded_and_hostile_proof() {
        let v = json!({
            "order": ["a", "b", "c", "bad id!", "a", "d", "zzz"],
            "file_infos": {
                "a": {"id": "a", "name": "old.pdf", "size": 10, "user_id": "u1", "post_id": "p1", "create_at": 100, "mime_type": "application/pdf", "channel_id": "ch"},
                "b": {"id": "b", "name": "\u{202E}fdp.exe", "size": -5, "user_id": "u 2", "create_at": 300, "has_preview_image": true, "mime_type": "image/png"},
                "c": {"id": "c", "name": "../../x\n\u{0}", "create_at": 200, "channel_id": "other"},
                "bad id!": {"name": "no"},
                "d": {"id": "d", "name": "n".repeat(1000), "create_at": 50, "size": "big"}
            }
        });
        let p = parse_page(&v, "ch");
        assert_eq!(p.sent, 7);
        let ids: Vec<&str> = p.rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["b", "a", "d"]); // "c" is another channel, "bad id!" unusable, the second "a" a duplicate, "zzz" has no info
        assert_eq!((p.rows[0].size, p.rows[0].user_id.as_str(), p.rows[0].thumb, p.rows[0].name.as_str()), (0, "", true, "fdp.exe"));
        assert!(p.rows[2].name.chars().count() <= NAME_CHARS + 1 && p.rows[2].raw_name.chars().count() == 300);
        assert_eq!((p.rows[2].size, p.rows[1].post.as_str(), p.rows[0].post.as_str()), (0, "p1", ""));
        // not an object, wrong types, no order (the keys are used)
        assert!(parse_page(&json!("x"), "ch").rows.is_empty());
        assert!(parse_page(&json!({"order": 5, "file_infos": []}), "ch").rows.is_empty());
        assert_eq!(parse_page(&json!({"file_infos": {"k": {"name": "n"}}}), "ch").rows.len(), 1);
        // a huge answer is cut
        let many: serde_json::Map<String, serde_json::Value> = (0..400).map(|i| (format!("f{i}"), json!({"name": "n", "create_at": i}))).collect();
        let order: Vec<String> = many.keys().cloned().collect();
        assert!(parse_page(&json!({"order": order, "file_infos": many}), "ch").rows.len() <= PER_PAGE * 2);
    }

    #[test]
    fn a_server_that_does_not_page_is_not_asked_again_and_the_window_says_what_is_missing() {
        let mut app = demo::app(&egui::Context::default(), "main");
        for (sent, more, cut) in [(49, false, false), (50, true, false), (51, false, false), (100, false, true)] {
            app.fl.dlg = Some(Dlg { channel: "ch".into(), title: String::new(), rows: Vec::new(), page: 0, loading: true, more: false, cut: false, error: None });
            app.on_channel_files("ch".into(), 0, app.fl.seq, Ok(Page { rows: Vec::new(), sent }));
            let d = app.fl.dlg.as_ref().unwrap();
            assert_eq!((d.more, d.cut), (more, cut), "{sent}");
        }
    }

    #[test]
    fn the_private_folder_is_never_recreated_by_a_late_save() {
        let d = tmp();
        assert!(save_file(&d, false, "x.txt", |f| f.write_all(b"x")).is_err());
        assert!(!d.exists(), "a missing folder must stay missing");
        std::fs::create_dir_all(&d).unwrap();
        assert!(save_file(&d, false, "x.txt", |f| f.write_all(b"x")).is_ok());
        // "Save as": the chosen name is replaced only by a whole download
        let chosen = d.join("chosen.txt");
        std::fs::write(&chosen, b"old").unwrap();
        assert!(save_to(&chosen, &Cancel::default(), |_| Err(io::Error::other("cut off"))).is_err());
        assert_eq!(std::fs::read(&chosen).unwrap(), b"old");
        assert_eq!(save_to(&chosen, &Cancel::default(), |f| f.write_all(b"new")).unwrap().0, chosen);
        assert_eq!(std::fs::read(&chosen).unwrap(), b"new");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&chosen, std::fs::Permissions::from_mode(0o600)).unwrap();
            save_to(&chosen, &Cancel::default(), |f| f.write_all(b"newer")).unwrap();
            assert_eq!(std::fs::metadata(&chosen).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert!(std::fs::read_dir(&d).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".part")));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn console_device_names_are_reserved_too() {
        for n in ["CONIN$", "conout$.txt", "CLOCK$"] {
            assert!(safe_name(n).starts_with('_'), "{n}");
        }
    }

    #[test]
    fn legacy_and_macro_capable_formats_are_save_only() {
        for e in ["doc", "xls", "ppt", "odt", "ods", "odp", "rtf", "csv", "pages", "numbers", "docm"] {
            assert!(!can_open(&format!("x.{e}")), "{e}");
        }
        for e in ["docx", "xlsx", "pptx", "pdf", "png", "txt", "mp4", "mp3"] {
            assert!(can_open(&format!("x.{e}")), "{e}");
        }
    }

    #[test]
    fn the_sweep_removes_only_our_old_entries_and_never_follows_links() {
        let d = tmp();
        std::fs::create_dir_all(&d).unwrap();
        let old_dir = d.join("matterless-open-12-345");
        std::fs::create_dir_all(old_dir.join("in")).unwrap();
        std::fs::write(old_dir.join("in/f.txt"), "x").unwrap();
        let other = d.join("matterless-open-notes"); // not our pattern
        let other2 = d.join("matterless-open-1-2-3");
        let file_named_like_dir = d.join("matterless-open-9-9"); // a file where a folder is expected
        std::fs::create_dir_all(&other).unwrap();
        std::fs::create_dir_all(&other2).unwrap();
        std::fs::write(&file_named_like_dir, "x").unwrap();
        let outside = d.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("keep"), "x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, d.join("matterless-open-7-7")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        // too young: nothing goes
        assert_eq!(sweep(&d, true, std::time::Duration::from_secs(3600), None), 0);
        assert!(old_dir.exists());
        assert_eq!(sweep(&d, true, std::time::Duration::ZERO, None), 1);
        assert!(!old_dir.exists() && other.exists() && other2.exists() && file_named_like_dir.exists() && outside.join("keep").exists());
        #[cfg(unix)]
        assert!(d.join("matterless-open-7-7").exists());
        // someone else's (a uid that is not ours): left alone
        let theirs = d.join("matterless-open-1-1");
        std::fs::create_dir_all(&theirs).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let me = std::fs::metadata(&d).unwrap().uid();
            assert_eq!(sweep(&d, true, std::time::Duration::ZERO, Some(me.wrapping_add(1))), 0);
            assert!(theirs.exists());
        }
        // part files
        let part = d.join(".matterless-12-345.part");
        std::fs::write(&part, "x").unwrap();
        std::fs::write(d.join(".matterless-x.part"), "x").unwrap();
        std::fs::write(d.join("matterless-12-345.part"), "x").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert_eq!(sweep(&d, false, std::time::Duration::ZERO, None), 1);
        assert!(!part.exists() && d.join(".matterless-x.part").exists() && d.join("matterless-12-345.part").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
