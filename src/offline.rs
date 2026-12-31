// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The saved copy of recent messages for reading offline (spec 079): its files, their bounds, and the jobs that change them, one at a time
//! and in order. When it is written and shown is `offline_ui`. It is the only place where message text goes on the disk: what may never be
//! written is refused by `Saved::of`, every file is sealed (`offline_key`), and what is read back is taken for hostile all the same.

use crate::sync::lock;
use crate::api::{Channel, Me, Post, Team, safe_id};
pub use crate::offline_dir::{elsewhere, end_use, may_have_key};
use crate::offline_dir::{Turn, bad_lock, base, entries, first, make, make_base, ours, private, read, remove, remove_listed, to_delete, unsafe_place};
use crate::{offline_key, store, text};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// The newest messages kept of a channel, the threads kept in it (the last opened) and the newest replies of each.
pub const POSTS: usize = 200;
pub const THREADS: usize = 5;
pub const REPLIES: usize = 100;
/// Channels kept of an account: the one opened longest ago goes first.
pub const CHANNELS: usize = 50;
/// Most bytes of a channel's file, and of the list. Nothing longer is written or read.
pub const FILE_MAX: usize = 1 << 20;
const INDEX_MAX: usize = 256 * 1024;
const TEAMS: usize = 100;
/// Seconds a copy may be read after the server last answered for the account: a session that was ended meanwhile cannot say so.
pub const MAX_AGE: i64 = 14 * 24 * 3600;
/// Longest name written (characters); the server allows 64.
const NAME_MAX: usize = 128;

/// A message as it is written. By this list alone: a field that a message gets later is not on the disk until it is added here.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Saved {
    pub id: String,
    pub user: String,
    pub text: String,
    pub at: i64,
    pub edited: i64,
    /// Also moved by the server when a reply is edited or deleted, or a new one comes.
    pub updated: i64,
    pub root: String,
    pub replies: i64,
    pub bot: bool,
    /// A webhook wrote it, perhaps under another name than its owner's, which is the one shown here.
    // (written only when set: an older version refuses a field it does not know, and would delete the page)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub webhook: bool,
    /// How many files and cards it had.
    pub left_out: usize,
}

impl Saved {
    /// `None`: never written. Only the types of ordinary messages are: not burn-on-read ones, nor any type this app does not know, which
    /// could be the next of that kind; notices (also those only I can see) are not worth keeping. Nor is a message, whatever its type, with
    /// anything on it that only burn-on-read ones have.
    pub fn of(p: &Post) -> Option<Saved> {
        if !matches!(p.kind.as_str(), "" | "slack_attachment" | "me" | "system_auto_responder") || p.metadata.expire_at != 0 || p.props.expire_at != 0 || p.props.read_ms != 0 || !p.metadata.recipients.is_empty() {
            return None;
        }
        let left_out = p.metadata.files.len() + p.props.cards.len();
        Some(Saved { id: p.id.clone(), user: p.user_id.clone(), text: p.message.clone(), at: p.create_at, edited: p.edit_at, updated: p.update_at, root: p.root_id.clone(), replies: p.reply_count, bot: p.props.bot.bot, webhook: p.props.bot.webhook, left_out }).filter(Saved::valid) // (one bad id would make the whole file unreadable)
    }

    /// Read like a message from the server, by the same code.
    pub fn post(&self, channel: &str) -> Option<Post> {
        let mut note = if self.webhook { "\n\n*(posted by a webhook)*".into() } else { String::new() };
        match self.left_out {
            0 => {}
            1 => note += "\n\n*(1 attachment, not in the saved copy)*",
            n => note += &format!("\n\n*({n} attachments, not in the saved copy)*"),
        }
        let props = if self.bot { json!({"from_bot": "true"}) } else { json!({}) };
        let post = serde_json::from_value::<Post>(json!({"id": self.id, "user_id": self.user, "channel_id": channel, "message": format!("{}{note}", self.text).trim_start(), "create_at": self.at, "edit_at": self.edited, "update_at": self.updated, "root_id": self.root, "reply_count": self.replies, "props": props}));
        post.ok().map(|p| Post { saved_copy: true, ..p })
    }

    fn valid(&self) -> bool {
        safe_id(&self.id).is_ok() && safe_id(&self.user).is_ok() && (self.root.is_empty() || safe_id(&self.root).is_ok())
    }
}

/// The last `max` of `posts` that may be written.
pub fn newest(posts: &[Post], max: usize) -> Vec<Saved> {
    let mut v: Vec<Saved> = posts.iter().rev().filter_map(Saved::of).take(max).collect();
    v.reverse();
    v
}

/// A name of another person: cleaned as it is read, like the server's.
#[derive(Serialize, Deserialize, Clone)]
pub struct Name(#[serde(deserialize_with = "text::de_name")] pub String);

impl Name {
    pub fn new(s: &str) -> Name {
        Name(s.chars().take(NAME_MAX).collect())
    }
}

/// One channel's file.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    server: String,
    owner: String,
    channel: String,
    /// When it was saved (ms, this computer's clock).
    pub at: i64,
    pub names: HashMap<String, Name>,
    pub posts: Vec<Saved>,
    /// By the id of the first message, the last opened at the end.
    pub threads: Vec<(String, Vec<Saved>)>,
}

impl Page {
    fn valid(&self, place: &Place, channel: &str) -> bool {
        self.server == place.server && self.owner == place.user && self.channel == channel
            && self.posts.len() <= POSTS && self.threads.len() <= THREADS && self.threads.iter().all(|t| t.1.len() <= REPLIES + 1)
            && self.names.len() <= POSTS + THREADS * (REPLIES + 1)
            && self.all().all(Saved::valid)
    }

    fn all(&self) -> impl Iterator<Item = &Saved> {
        self.posts.iter().chain(self.threads.iter().flat_map(|t| &t.1))
    }

    /// Its bytes, once it is small enough: the threads go first, then the oldest messages, half of them at a time.
    fn bytes(&mut self) -> Option<Vec<u8>> {
        loop {
            let authors: HashSet<String> = self.all().map(|s| s.user.clone()).collect();
            self.names.retain(|id, _| authors.contains(id));
            let b = serde_json::to_vec(self).ok()?;
            if b.len() + offline_key::EXTRA <= FILE_MAX {
                return Some(b);
            }
            if !self.threads.is_empty() {
                self.threads.remove(0);
            } else if self.posts.is_empty() {
                return None;
            } else {
                self.posts.drain(..self.posts.len().div_ceil(2));
            }
        }
    }
}

/// A channel that has a file, as the sidebar needs it.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub id: String,
    /// Empty for a direct or group message.
    pub team: String,
    pub kind: String,
    pub name: String,
    /// What the sidebar called it (for a direct message the other's user name).
    pub title: String,
}

impl Entry {
    pub fn channel(&self) -> Option<Channel> {
        serde_json::from_value(json!({"id": self.id, "team_id": self.team, "type": self.kind, "name": self.name, "display_name": self.title})).ok()
    }

    fn valid(&self) -> bool {
        safe_id(&self.id).is_ok() && (self.team.is_empty() || safe_id(&self.team).is_ok()) && matches!(self.kind.as_str(), "O" | "P" | "D" | "G")
    }
}

/// The account's list: what a start without a connection needs.
#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Index {
    server: String,
    owner: String,
    username: String,
    /// When the server last answered for this account (seconds, this computer's clock).
    confirmed: i64,
    /// Id, URL name, name.
    teams: Vec<(String, String, String)>,
    /// The one opened longest ago first.
    pub channels: Vec<Entry>,
}

impl Index {
    fn valid(&self, place: &Place) -> bool {
        // (a time in the future: the clock was set back, so the age is not known)
        let fresh = (-24 * 3600..=MAX_AGE).contains(&store::unix_now().saturating_sub(self.confirmed));
        fresh && self.server == place.server && self.owner == place.user && self.teams.len() <= TEAMS && self.channels.len() <= CHANNELS
            && self.teams.iter().all(|t| safe_id(&t.0).is_ok()) && self.channels.iter().all(Entry::valid)
    }

    #[cfg(test)]
    pub fn confirmed(&self) -> i64 {
        self.confirmed
    }

    pub fn me(&self) -> Option<Me> {
        serde_json::from_value(json!({"id": self.owner, "username": self.username})).ok()
    }

    pub fn teams(&self) -> Vec<Team> {
        self.teams.iter().filter_map(|(id, name, title)| serde_json::from_value(json!({"id": id, "name": name, "display_name": title})).ok()).collect()
    }
}

/// Everything known of the open channel, as `App` hands it over to be written.
pub struct Open {
    pub entry: Entry,
    pub at: i64,
    pub names: HashMap<String, Name>,
    pub posts: Vec<Saved>,
    /// These are all the messages the channel has.
    pub whole: bool,
    /// Replies stand among them (not with collapsed threads).
    pub replies: bool,
    pub thread: Option<(String, Vec<Saved>)>,
    pub username: String,
    pub confirmed: i64,
    pub teams: Vec<Team>,
}

/// What happened to a message: its channel ("": not known), and its new text and time of the edit (`None`: it is gone).
pub type Change = (String, Option<(String, i64)>);

/// Where the copies of one account are.
#[derive(Clone)]
pub struct Place {
    root: PathBuf,
    /// The server's folder in it.
    home: PathBuf,
    dir: PathBuf,
    server: String,
    user: String,
}

/// The folder of all accounts on `server`. A hash: an address is no file name.
pub fn of_server(root: &Path, server: &str) -> PathBuf {
    let hash: String = update_core::hex(&sha2::Digest::finalize(sha2::Digest::chain_update(<sha2::Sha256 as sha2::Digest>::new(), server))[..16]);
    root.join(hash)
}

impl Place {
    pub fn new(root: &Path, server: &str, user: &str) -> Option<Place> {
        let home = of_server(root, server);
        let dir = home.join(format!("u-{}", safe_id(user).ok()?));
        (!server.is_empty()).then(|| Place { root: root.into(), home, dir, server: server.into(), user: user.into() })
    }

    fn index_file(&self) -> PathBuf {
        self.dir.join("index.bin")
    }

    /// (The letters in front keep a channel called "index", or "con" on Windows, from being anything else.)
    fn file(&self, channel: &str) -> Option<PathBuf> {
        Some(self.dir.join(format!("c-{}.bin", safe_id(channel).ok()?)))
    }

    /// Every folder down to the files is a real one of mine.
    fn usable(&self) -> bool {
        base(&self.root) && [&self.root, &self.home, &self.dir].into_iter().all(|d| ours(d))
    }

    /// The same before a write: what is missing is made, owner only.
    fn prepare(&self) -> bool {
        make_base(&self.root) && [&self.root, &self.home, &self.dir].into_iter().all(|d| (ours(d) || make(d) && ours(d)) && private(d))
    }

    /// The account's list, if it may still be read. Nothing usable: whatever is there is deleted.
    /// This and `page` are for the window's thread and wait for nobody (files are replaced as a whole).
    pub fn index(&self) -> Option<Index> {
        self.look().or_else(|| self.unless_busy(Place::read_index))
    }

    /// A channel's file, if the list has it.
    pub fn page(&self, channel: &str) -> Option<Page> {
        if !self.index()?.channels.iter().any(|c| c.id == channel) {
            return None;
        }
        let id = channel.to_string();
        self.look_at(channel).or_else(|| self.unless_busy(move |p| p.read_page(&id)))
    }

    /// Look again with the files to myself, which deletes what is not usable. If somebody is at work on them, that is done after it.
    fn unless_busy<T>(&self, look: impl FnOnce(&Place) -> Option<T> + Send + 'static) -> Option<T> {
        if !self.usable() {
            return None; // nothing there
        }
        if let Ok(_disk) = DISK.try_lock() {
            return look(self);
        }
        push(self, |p| drop(look(p)));
        std::thread::spawn(run);
        None
    }

    fn look(&self) -> Option<Index> {
        if !self.usable() {
            return None;
        }
        read(&self.index_file(), INDEX_MAX).filter(|ix: &Index| ix.valid(self))
    }

    fn look_at(&self, channel: &str) -> Option<Page> {
        read(&self.file(channel).filter(|_| self.usable())?, FILE_MAX).filter(|p: &Page| p.valid(self, channel))
    }

    fn read_index(&self) -> Option<Index> {
        let ix = self.look();
        if ix.is_none() {
            self.give_up();
        }
        ix
    }

    fn read_page(&self, channel: &str) -> Option<Page> {
        let page = self.look_at(channel);
        if page.is_none() && self.usable() {
            let _ = self.file(channel).map(|f| remove(&f));
        }
        page
    }

    fn write_index(&self, ix: &Index) {
        let done = self.prepare() && serde_json::to_vec(ix).ok().filter(|b| b.len() + offline_key::EXTRA <= INDEX_MAX).is_some_and(|b| write(&self.index_file(), b));
        if !done {
            self.give_up(); // rather no copy than one that lists what is gone
        }
    }

    /// Delete the account's copy, one by one: `remove` ends at the first file that it cannot delete. The list goes first: what cannot be deleted
    /// now (on Windows, because another program has it open) is then not shown, and is tried again with the next look, write or start. If the
    /// list cannot be deleted either, it and the files that stayed count again once that program lets go.
    fn give_up(&self) {
        if self.usable() {
            let _ = remove(&self.index_file());
            self.sweep(&Index::default());
            let _ = remove(&self.dir);
        }
    }

    /// A file that cannot be written goes: the old one may hold a message that was deleted.
    fn write_page(&self, page: &mut Page) -> bool {
        let Some(file) = self.file(&page.channel).filter(|_| self.prepare()) else { return false };
        let done = page.bytes().is_some_and(|b| write(&file, b));
        if !done {
            let _ = remove(&file);
        }
        done
    }

    /// The server has just answered for this account.
    pub fn confirm(&self, now: i64) {
        if let Some(mut ix) = self.read_index() {
            ix.confirmed = now;
            self.write_index(&ix);
        }
    }

    /// The open channel, as it is now, becomes the newest. Only what was loaded in this session is written, so a message that was deleted
    /// unnoticed goes. Threads opened before take the new text of what is among these, and lose the replies that should be and are not. One
    /// goes as a whole when its first message is missing so, counts fewer replies, or was updated since: the server does that when a reply
    /// is edited, deleted or added, and with collapsed threads nothing else tells of it.
    pub fn save(&self, open: Open) {
        let mut ix = self.read_index().unwrap_or_default();
        let old = ix.channels.iter().any(|c| c.id == open.entry.id).then(|| self.read_page(&open.entry.id)).flatten(); // (else a left-over)
        let mut page = Page { server: self.server.clone(), owner: self.user.clone(), channel: open.entry.id.clone(), at: open.at, names: open.names, posts: open.posts, threads: vec![] };
        if let Some(old) = old {
            let now: HashMap<&str, &Saved> = page.posts.iter().map(|p| (p.id.as_str(), p)).collect();
            let oldest = if open.whole { i64::MIN } else { page.posts.first().map_or(i64::MAX, |p| p.at) };
            let stays = |p: &Saved| now.get(p.id.as_str()).map_or(p.at < oldest, |n| n.replies >= p.replies && n.updated <= p.updated);
            page.threads = old.threads;
            page.threads.retain_mut(|(root, posts)| {
                let first = posts.iter().find(|p| p.id == *root).is_some_and(stays);
                posts.retain(|p| p.id == *root || !open.replies || now.contains_key(p.id.as_str()) || p.at < oldest);
                for p in posts {
                    if let Some(n) = now.get(p.id.as_str()) {
                        p.clone_from(n);
                    }
                }
                first && open.thread.as_ref().is_none_or(|n| n.0 != *root)
            });
            for (id, name) in old.names {
                page.names.entry(id).or_insert(name);
            }
        }
        page.threads.extend(open.thread);
        page.threads.drain(..page.threads.len().saturating_sub(THREADS));
        ix.channels.retain(|c| c.id != open.entry.id);
        if self.write_page(&mut page) {
            ix.channels.push(open.entry);
        }
        ix.channels.drain(..ix.channels.len().saturating_sub(CHANNELS));
        (ix.server, ix.owner, ix.username, ix.confirmed) = (self.server.clone(), self.user.clone(), open.username, open.confirmed);
        ix.teams = open.teams.iter().take(TEAMS).map(|t| (t.id.clone(), Name::new(&t.name).0, Name::new(&t.display_name).0)).collect();
        self.write_index(&ix);
        self.sweep(&ix);
    }

    /// Keep only the channels that `keep` says.
    pub fn retain(&self, keep: impl Fn(&Entry) -> bool) {
        let Some(mut ix) = self.read_index() else { return };
        let before = ix.channels.len();
        ix.channels.retain(keep);
        if ix.channels.len() != before {
            self.write_index(&ix);
        }
        self.sweep(&ix);
    }

    /// Messages were deleted, burned or edited, whichever channel is open. Each file is a job of its own, the next in line, so that who waits
    /// for the disk waits for one of them at most.
    /// shortcut: a delete does not say in which channel, so up to 50 files are read, in the background; note the ids if that is ever slow
    pub fn change(&self, changes: HashMap<String, Change>) {
        let Some(ix) = self.read_index() else { return };
        self.sweep(&ix);
        let changes = Arc::new(changes);
        let mut jobs = lock(&JOBS);
        for c in ix.channels.into_iter().filter(|c| changes.values().any(|(channel, _)| channel.is_empty() || *channel == c.id)) {
            let (place, changes) = (self.clone(), changes.clone());
            jobs.push_front((self.dir.clone(), Box::new(move || place.change_page(&c.id, &changes))));
        }
    }

    fn change_page(&self, id: &str, changes: &HashMap<String, Change>) {
        let here = |channel: &str| channel.is_empty() || channel == id;
        // neither read, nor written, nor deleted: it may still have what is gone
        let stuck = || if self.file(id).is_some_and(|f| f.symlink_metadata().is_ok()) { self.give_up() };
        let Some(mut page) = self.read_page(id) else { return stuck() };
        let gone = |id: &str| changes.get(id).is_some_and(|(channel, new)| here(channel) && new.is_none());
        let threads = page.threads.len();
        page.threads.retain(|t| !gone(&t.0));
        let mut changed = page.threads.len() != threads;
        for posts in std::iter::once(&mut page.posts).chain(page.threads.iter_mut().map(|t| &mut t.1)) {
            let before = posts.len();
            posts.retain(|p| !gone(&p.id) && !gone(&p.root));
            changed |= posts.len() != before;
            for p in posts {
                if let Some((channel, Some((new, at)))) = changes.get(&p.id) && here(channel) && *at >= p.edited && *new != p.text {
                    (p.text, p.edited, changed) = (new.clone(), *at, true);
                }
            }
        }
        if changed && !self.write_page(&mut page) {
            stuck();
        }
    }

    /// Delete the files that the list does not have: channels that are gone, and what a crash left while it was written.
    fn sweep(&self, ix: &Index) {
        let keep: HashSet<PathBuf> = ix.channels.iter().filter_map(|c| self.file(&c.id)).chain([self.index_file()]).collect();
        if self.usable() {
            entries(&self.dir).iter().filter(|e| !keep.contains(*e)).for_each(|e| drop(remove_listed(e)));
        }
    }
}

/// The only way to a file: sealed.
fn write(file: &Path, data: Vec<u8>) -> bool {
    offline_key::seal(file, data).is_some_and(|b| store::write_private(file, &b, false).is_ok())
}

/// Work on the files below a folder.
type Job = (PathBuf, Box<dyn FnOnce() + Send>);

/// The jobs that wait, in order, and the lock that whoever changes the files holds. For the whole app: a job of the account that was just
/// left is still in line with the next one's.
static JOBS: Mutex<VecDeque<Job>> = Mutex::new(VecDeque::new());
static DISK: Mutex<()> = Mutex::new(());
/// How many wait for `DISK` on the window's thread: they are next.
static URGENT: AtomicUsize = AtomicUsize::new(0);

/// `DISK` for work in the background, held for one job or one step.
fn disk() -> MutexGuard<'static, ()> {
    while URGENT.load(Ordering::SeqCst) > 0 {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    lock(&DISK)
}

/// `DISK` for the window's thread.
fn disk_now() -> MutexGuard<'static, ()> {
    URGENT.fetch_add(1, Ordering::SeqCst);
    let disk = lock(&DISK);
    URGENT.fetch_sub(1, Ordering::SeqCst);
    disk
}

/// Do `job` after those that wait; the caller has a thread call `run`.
pub fn push(place: &Place, job: impl FnOnce(&Place) + Send + 'static) {
    let p = place.clone();
    lock(&JOBS).push_back((place.dir.clone(), Box::new(move || job(&p))));
}

pub fn idle() -> bool {
    lock(&JOBS).is_empty()
}

/// Do what waits.
pub fn run() {
    loop {
        let _disk = disk(); // (a job is taken and done under it: `wipe` finds each either in line or done)
        let job = lock(&JOBS).pop_front(); // (not held while the job runs)
        let Some((_, job)) = job else { return };
        job();
    }
}

/// Delete all copies of `server` (`None`: of every server) now, and whatever was still to be written there.
pub fn wipe(root: &Path, server: Option<&str>) -> Result<(), String> {
    let dir = server.map_or_else(|| root.to_path_buf(), |s| of_server(root, s));
    let _disk = disk_now();
    lock(&JOBS).retain(|j| !j.0.starts_with(&dir));
    if !to_delete(root)? {
        return Ok(());
    }
    remove(&dir).map_err(|e| format!("The messages saved for reading offline could not be deleted: {e}. They are in {}", dir.display()))
}

/// `user` has signed in on `server`: nobody else's copies stay there (`None`: nobody's).
pub fn claim(root: &Path, server: &str, user: Option<&str>) -> Result<(), String> {
    let Some(mine) = user.and_then(|u| Place::new(root, server, u)) else { return wipe(root, Some(server)) };
    let _disk = disk_now();
    lock(&JOBS).retain(|j| !j.0.starts_with(&mine.home) || j.0 == mine.dir);
    if !to_delete(root)? {
        return Ok(());
    }
    entries(&mine.home).iter().filter(|p| **p != mine.dir || !ours(p)).try_for_each(|p| remove_listed(p)).map_err(|e| format!("Messages that somebody else saved for reading offline could not be deleted: {e}. They are in {}", mine.home.display()))
}

/// At the start: only the copies of these users on these servers stay, unless they are too old. The rest is what a crash or a failed deletion
/// left, half-written files too. Not while another app is at work on them.
pub fn tidy(root: &Path, keep: &[(String, String)]) {
    if !base(root) || !ours(root) || first(root) == Turn::Elsewhere {
        return;
    }
    let keep: Vec<Place> = keep.iter().filter_map(|(server, user)| Place::new(root, server, user)).collect();
    let drop_others = |dir: &Path, stays: &dyn Fn(&PathBuf) -> bool| {
        for e in entries(dir).iter().filter(|e| !stays(e)) {
            let _disk = disk();
            let _ = remove_listed(e);
        }
    };
    drop_others(root, &|e| keep.iter().any(|p| p.home == *e));
    for p in keep {
        drop_others(&p.home, &|e| *e == p.dir);
        let _disk = disk();
        if let Some(ix) = p.read_index() {
            p.sweep(&ix);
        }
    }
}

#[cfg(test)]
thread_local! {
    /// A test that wants copies says where, and what `store::storage` would say.
    pub static TEST: std::cell::RefCell<Option<(PathBuf, store::Storage)>> = const { std::cell::RefCell::new(None) };
}

/// Where copies are, whether or not they may be written now; the demo and other tests have none.
pub fn folder() -> Option<PathBuf> {
    #[cfg(test)]
    return TEST.with_borrow(|t| t.as_ref().map(|t| t.0.clone()));
    #[cfg(not(test))]
    crate::userdirs::cache().filter(|_| !store::demo()).map(|d| d.join("matterless").join("offline"))
}

/// `folder`, if the app may use the keychain: the key is only there, and what is not to leave the sign-in on this computer leaves no messages either.
pub fn allowed() -> Option<PathBuf> {
    #[cfg(test)]
    let storage = TEST.with_borrow(|t| t.as_ref().map_or(store::Storage::Off, |t| t.1));
    #[cfg(not(test))]
    let storage = store::storage();
    folder().filter(|_| storage == store::Storage::Keychain)
}

/// Where this app may write and show copies. Of several apps that run at once only the first has it, so none writes what another has just
/// deleted (on macOS nothing else keeps a second one from running).
pub fn root() -> Option<PathBuf> {
    allowed().filter(|root| first(root) == Turn::Mine)
}

/// Why nothing can be kept although it is switched on: there is no place for the key, or the folder or the lock in it cannot be trusted.
/// (The lock is looked at, not taken.)
pub fn trouble() -> Option<String> {
    let folder = folder()?;
    let why = if allowed().is_none() {
        store::NO_KEY_PLACE.into()
    } else if !make_base(&folder) {
        unsafe_place(&folder)
    } else {
        bad_lock(&folder)?
    };
    Some(format!("Messages are not kept for reading offline: {why}"))
}

#[cfg(test)]
pub mod tests;
