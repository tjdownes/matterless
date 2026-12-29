// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The folders of the saved copies (`offline`): whether they can be trusted, the few things that are done to files in them, and which of the
//! running apps has them.

use crate::offline_key;
use serde::de::DeserializeOwned;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Who owns this file or folder is who runs the app. (As the owner of the home folder: asking the system for my own id needs `unsafe`.)
#[cfg(unix)]
fn mine(m: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    crate::userdirs::home().and_then(|h| std::fs::metadata(h).ok()).is_some_and(|h| h.uid() == m.uid())
}

/// (Windows: not checked. The access list that the user's profile has by default keeps others out.)
#[cfg(not(unix))]
fn mine(_: &std::fs::Metadata) -> bool {
    true
}

/// Nobody but the owner (and root) can put something else into this folder; in one like /tmp (`sticky`) not in the place of what is mine.
#[cfg(unix)]
fn closed(m: &std::fs::Metadata, sticky: bool) -> bool {
    let mode = std::os::unix::fs::MetadataExt::mode(m);
    mode & 0o022 == 0 || sticky && mode & 0o1000 != 0
}

#[cfg(not(unix))]
fn closed(_: &std::fs::Metadata, _: bool) -> bool {
    true
}

#[cfg(unix)]
fn roots(m: &std::fs::Metadata) -> bool {
    std::os::unix::fs::MetadataExt::uid(m) == 0
}

#[cfg(not(unix))]
fn roots(_: &std::fs::Metadata) -> bool {
    false
}

/// The two folders above `root`: the app's (`matterless`) and the system's cache folder.
pub fn above(root: &Path) -> Option<(&Path, &Path)> {
    Some((root.parent()?, root.parent()?.parent()?))
}

/// The cache folder may be a link (somebody has it on another disk), but where it is, only I and root may change what is in it.
fn cache_is_safe(cache: &Path) -> bool {
    std::fs::metadata(cache).is_ok_and(|m| m.is_dir() && (mine(&m) || roots(&m)) && closed(&m, true))
}

/// Whether the folders above `root` can be trusted, asked before any work in it: nobody else can have put a link there, or can now (on Windows
/// only that there is none: `mine` and `closed` check nothing). The app's
/// must be a real folder of mine; if others could write to it (made by a paste, with loose defaults), that ends here. A link in its place stays:
/// it may be there on purpose, and other parts of the app use it.
pub fn base(root: &Path) -> bool {
    let Some((app, cache)) = above(root) else { return false };
    cache_is_safe(cache) && std::fs::symlink_metadata(app).is_ok_and(|m| m.is_dir() && mine(&m) && (closed(&m, false) || private(app)))
}

/// The same, and what is missing is made.
pub fn make_base(root: &Path) -> bool {
    let Some((app, cache)) = above(root) else { return false };
    let _ = std::fs::create_dir_all(cache);
    if cache_is_safe(cache) && std::fs::symlink_metadata(app).is_err() {
        make(app);
    }
    base(root)
}

/// Make this one folder, owner only.
pub fn make(dir: &Path) -> bool {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut b = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir).is_ok()
}

/// Whether there is something to delete in `root`; an error if there may be but it cannot be trusted.
pub fn to_delete(root: &Path) -> Result<bool, String> {
    if base(root) {
        return Ok(ours(root));
    }
    if std::fs::metadata(root).is_err() { Ok(false) } else { Err(format!("Messages saved for reading offline were not deleted: {}. They may be in {}", unsafe_place(root), root.display())) }
}

pub fn unsafe_place(root: &Path) -> String {
    format!("other users of this computer can change {}, or a folder in it is a link or not yours", above(root).map_or(root, |a| a.1).display())
}

/// Whether `dir`, in a folder that `base` or this has accepted, is a real folder of mine: asked before anything in it is listed, read, written
/// or deleted. A link (or a file) in its place is unlinked, never followed. shortcut: between this and the use it could be swapped, but only by
/// a program that runs as me, since nobody else can write to any folder on the way from the cache folder down. (On Windows that is not checked: by
/// anybody who was given access to the cache folder.)
pub fn ours(dir: &Path) -> bool {
    match std::fs::symlink_metadata(dir) {
        Ok(m) if m.is_dir() => mine(&m),
        Ok(_) => {
            let _ = remove(dir);
            false
        }
        Err(_) => false,
    }
}

/// Nobody else may look into this folder of mine. A failure is one: then nothing is written there.
pub fn private(dir: &Path) -> bool {
    #[cfg(unix)]
    return std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).is_ok();
    #[cfg(not(unix))]
    return dir.is_dir();
}

/// What is in a folder of mine; nothing, if it is not.
pub fn entries(dir: &Path) -> Vec<PathBuf> {
    if !ours(dir) {
        return vec![];
    }
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect()
}

/// Delete a file, a link (not what it leads to) or a folder with all that is in it.
pub fn remove(p: &Path) -> std::io::Result<()> {
    let gone = std::fs::symlink_metadata(p).and_then(|m| {
        if m.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p).or_else(|_| std::fs::remove_dir(p)) } // (Windows: a link to a folder)
    });
    gone.or_else(|e| if e.kind() == ErrorKind::NotFound { Ok(()) } else { Err(e) })
}

/// Delete `p`, which was found in a folder of mine, if that still is one: it may have been swapped for a link since it was listed. The link is
/// unlinked then, and nothing behind it touched. shortcut: narrows the race that `ours` tells of, does not close it
pub fn remove_listed(p: &Path) -> std::io::Result<()> {
    let Some(dir) = p.parent() else { return Err(ErrorKind::InvalidInput.into()) };
    if ours(dir) {
        return remove(p);
    }
    if std::fs::symlink_metadata(dir).is_err() { Ok(()) } else { Err(std::io::Error::other("their folder is not yours")) }
}

/// Open an ordinary file: a link is not followed and a pipe not waited for, and what it is, is asked of the open file.
/// (Not for files to upload: on Windows OneDrive and deduplication use such points too, and what is read of the point itself may not be the file.)
pub fn open_plain(o: &mut std::fs::OpenOptions, file: &Path) -> std::io::Result<std::fs::File> {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(o, libc::O_NONBLOCK | libc::O_NOFOLLOW);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(o, 0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT: the link itself, which is no file
    let f = o.open(file)?;
    if f.metadata()?.is_file() { Ok(f) } else { Err(std::io::Error::other("not an ordinary file")) }
}

/// What was sealed into an ordinary file of mine of at most `max` bytes, read strictly.
pub fn read<T: DeserializeOwned>(file: &Path, max: usize) -> Option<T> {
    if !std::fs::symlink_metadata(file).ok()?.is_file() {
        return None;
    }
    let f = open_plain(std::fs::OpenOptions::new().read(true), file).ok()?;
    let m = f.metadata().ok()?;
    if !mine(&m) || m.len() > max as u64 {
        return None;
    }
    let mut data = Vec::new();
    f.take(max as u64 + 1).read_to_end(&mut data).ok()?;
    if data.len() > max { None } else { serde_json::from_slice(&offline_key::open(file, data)?).ok() }
}

/// Which of the running apps has the copies.
#[derive(PartialEq, Debug)]
pub enum Turn {
    Mine,
    /// Another one: its copies are left alone, except by who signs out or switches them off.
    Elsewhere,
    /// The lock cannot be had at all.
    Nobodys,
}

/// What may be the lock: a file, and on Unix not a second name of another one.
fn is_lock(m: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    return m.is_file() && std::os::unix::fs::MetadataExt::nlink(m) == 1;
    #[cfg(not(unix))]
    return m.is_file();
}

/// Why nobody can have the lock, if something else is in its place.
pub fn bad_lock(root: &Path) -> Option<String> {
    let file = lock_file(root);
    std::fs::symlink_metadata(&file).is_ok_and(|m| !is_lock(&m)).then(|| format!("{} is a link or a folder, not the app's own file. Delete it, then turn this on again", file.display()))
}

/// Take the lock that one running app holds until it ends (the system drops it). Its length is changed later, so it must be the file itself.
/// shortcut: on Windows a hard link in its place is taken for it, and `set_len` changes the file it leads to. That needs somebody who can write
/// to the folder; refuse it when the access list is checked (std has no stable count of links there)
pub fn hold(file: &Path) -> Result<std::fs::File, Turn> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let f = open_plain(&mut o, file).map_err(|_| Turn::Nobodys)?;
    // the lock first: a second name added to it while another app holds it must not make it nobody's, whose copies `tidy` may delete
    match f.try_lock() {
        Ok(()) if f.metadata().is_ok_and(|m| is_lock(&m)) => Ok(f),
        Ok(()) => Err(Turn::Nobodys),
        Err(std::fs::TryLockError::WouldBlock) => Err(Turn::Elsewhere),
        Err(_) => Err(Turn::Nobodys),
    }
}

pub fn lock_file(root: &Path) -> PathBuf {
    root.with_file_name("offline.lock")
}

/// The locks this app holds, by their file (there is one; tests have their own).
pub static HELD: Mutex<Vec<(PathBuf, std::fs::File)>> = Mutex::new(vec![]);

/// Tried again each time until it is mine: at a restart the app before may still be ending.
pub fn first(root: &Path) -> Turn {
    let (file, mut held) = (lock_file(root), lock(&HELD));
    if held.iter().any(|h| h.0 == file) {
        return Turn::Mine;
    }
    if !make_base(root) {
        return Turn::Nobodys;
    }
    match hold(&file) {
        Ok(f) => {
            held.push((file, f));
            Turn::Mine
        }
        Err(turn) => turn,
    }
}

/// Another running app has the copies. (Without a lock file nobody has: none is made to find that out.)
pub fn elsewhere(root: &Path) -> bool {
    base(root) && lock_file(root).exists() && first(root) == Turn::Elsewhere
}

/// The lock file is empty while there may be a key in the keychain, and one byte long once it was deleted. It is never deleted itself: two
/// running apps could then each hold one of that name.
fn set_key_deleted(root: &Path, unless: impl FnOnce() -> bool, deleted: bool) {
    let held = lock(&HELD);
    if let Some((_, f)) = held.iter().find(|h| h.0 == lock_file(root)).filter(|_| !unless()) {
        let _ = f.set_len(deleted.into()); // (not noted: the keychain is asked once more than needed)
    }
}

/// Before a key is made or used, and after `offline_key::want(true)`.
pub fn may_have_key(root: &Path) {
    if first(root) == Turn::Mine {
        set_key_deleted(root, || false, false);
    }
}

/// The switch is off: its key goes from the keychain, if it did not when the switch was used. The lock file says that there may be one, so who
/// never used the switch is asked nothing. `settle` and `wanted` are those of `offline_key`.
pub fn end_use(root: &Path, settle: impl FnOnce() -> Result<(), String>, wanted: impl FnOnce() -> bool) {
    let may_be = || std::fs::symlink_metadata(lock_file(root)).is_ok_and(|m| m.len() == 0);
    if base(root) && may_be() && first(root) == Turn::Mine && settle().is_ok() {
        set_key_deleted(root, wanted, true); // (not if the switch was used meanwhile)
    }
}

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}
