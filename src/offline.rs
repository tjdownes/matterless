// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The saved copy of recent messages for reading offline (spec 079): its files, their bounds, and the jobs that change them, one at a time
//! and in order. When it is written and shown is `offline_ui`. It is the only place where message text goes on the disk: what may never be
//! written is refused by `Saved::of`, every file is sealed (`offline_key`), and what is read back is taken for hostile all the same.

use crate::api::{Channel, Me, Post, Team, safe_id};
pub use crate::offline_dir::{elsewhere, end_use, may_have_key};
use crate::offline_dir::{Turn, bad_lock, base, entries, first, lock, make, make_base, ours, private, read, remove, remove_listed, to_delete, unsafe_place};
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
    let hash: String = sha2::Digest::finalize(sha2::Digest::chain_update(<sha2::Sha256 as sha2::Digest>::new(), server)).iter().take(16).map(|b| format!("{b:02x}")).collect();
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
pub mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::offline_dir::open_plain;
    use crate::offline_dir::{HELD, above, hold, lock_file};

    /// A folder of this test's own, set as the place for copies on this thread.
    pub fn place_for_copies(name: &str) -> PathBuf {
        let root = crate::userdirs::cache().unwrap().join(format!("offline-{name}/matterless/offline"));
        let _ = std::fs::remove_dir_all(&root);
        assert!(make_base(&root));
        TEST.set(Some((root.clone(), store::Storage::Keychain)));
        root
    }

    /// This process lets go of the lock of `root`, as if it had not started yet. Unlocked before it is closed: a program that another test
    /// starts at this moment shares the open file until it runs, and would hold the lock for that long.
    pub fn let_go(root: &Path) {
        lock(&HELD).retain(|h| h.0 != lock_file(root) || h.1.unlock().is_err());
    }

    /// Another running app has the copies in `root`, until this is dropped.
    pub fn other_app(root: &Path) -> std::fs::File {
        let_go(root);
        assert!(make_base(root));
        // (the one before may have been closed only, and be shared like that)
        (0..2000).find_map(|_| hold(&lock_file(root)).ok().or_else(|| { std::thread::sleep(std::time::Duration::from_millis(5)); None })).unwrap()
    }

    /// What a file holds, opened if it can be.
    fn text_of(file: &Path) -> String {
        let data = std::fs::read(file).unwrap();
        String::from_utf8_lossy(&offline_key::open(file, data.clone()).unwrap_or(data)).into_owned()
    }

    /// How many jobs wait for the files in `root`.
    pub fn jobs(root: &Path) -> usize {
        lock(&JOBS).iter().filter(|j| j.0.starts_with(root)).count()
    }

    /// Everything written below `dir`, sealed or not, names of files included. With the files to itself: a thread may be deleting them.
    pub fn on_disk(dir: &Path) -> String {
        fn all(dir: &Path) -> String {
            let mut text = String::new();
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                text += &format!("{}\n", e.path().display());
                text += &if e.path().is_dir() { all(&e.path()) } else { text_of(&e.path()) };
            }
            text
        }
        let _disk = disk();
        all(dir)
    }

    pub fn post(channel: &str, id: &str, at: i64, more: serde_json::Value) -> Post {
        let mut v = json!({"id": id, "user_id": "u2", "channel_id": channel, "message": format!("text of {id}"), "create_at": at});
        v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        serde_json::from_value(v).unwrap()
    }

    /// Changes, made at once.
    fn now(p: &Place, changes: HashMap<String, Change>) {
        push(p, move |p| p.change(changes));
        run();
    }

    fn mine(root: &Path) -> Place {
        Place::new(root, "https://a.test", "me1").unwrap()
    }

    fn entry(id: &str, team: &str) -> Entry {
        Entry { id: id.into(), team: team.into(), kind: if team.is_empty() { "D" } else { "O" }.into(), name: id.into(), title: format!("Title {id}") }
    }

    fn open(channel: &str, posts: &[Post], thread: Option<(&str, &[Post])>) -> Open {
        let thread = thread.map(|(root, p)| (root.to_string(), newest(p, REPLIES + 1)));
        Open { entry: entry(channel, "t1"), at: 7, names: HashMap::from([("u2".into(), Name::new("bob")), ("u9".into(), Name::new("not an author"))]), posts: newest(posts, POSTS), whole: false, replies: true, thread, username: "me".into(), confirmed: store::unix_now(), teams: vec![] }
    }

    fn plain(channel: &str, ids: std::ops::Range<i64>) -> Vec<Post> {
        ids.map(|n| post(channel, &format!("p{n}"), n, json!({}))).collect()
    }

    fn ids(posts: &[Saved]) -> Vec<&str> {
        posts.iter().map(|p| p.id.as_str()).collect()
    }

    #[test]
    fn a_channel_keeps_its_newest_messages_and_last_threads() {
        let p = mine(&place_for_copies("bounds"));
        let posts = plain("c1", 1000..1300);
        for t in 0..7 {
            let root = format!("r{t}");
            let mut thread = vec![post("c1", &root, 1, json!({}))];
            thread.extend((0..REPLIES as i64).map(|n| post("c1", &format!("r{t}-{n}"), 10 + n, json!({"root_id": root}))));
            p.save(open("c1", &posts, Some((&root, &thread))));
        }
        let page = p.page("c1").unwrap();
        assert_eq!((page.posts.len(), page.posts[0].id.as_str(), page.posts[199].id.as_str()), (200, "p1100", "p1299"));
        assert_eq!(page.threads.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["r2", "r3", "r4", "r5", "r6"]);
        assert!(page.names.contains_key("u2") && !page.names.contains_key("u9"));
    }

    #[test]
    fn a_file_never_passes_its_limit_and_loses_the_oldest_first() {
        let p = mine(&place_for_copies("size"));
        let long: Vec<Post> = (0..200).map(|n| post("c1", &format!("p{n}"), n, json!({"message": "\u{1F600}".repeat(16_383)}))).collect();
        p.save(open("c1", &long, Some(("p1", &long[1..3]))));
        assert!(std::fs::metadata(p.file("c1").unwrap()).unwrap().len() <= FILE_MAX as u64);
        let page = p.page("c1").unwrap();
        assert!(page.threads.is_empty() && !page.posts.is_empty());
        assert_eq!(page.posts.last().unwrap().id, "p199");
    }

    #[test]
    fn the_channel_opened_longest_ago_goes_first() {
        let p = mine(&place_for_copies("evict"));
        for n in 0..CHANNELS {
            p.save(open(&format!("c{n}"), &plain("x", 0..1), None));
        }
        p.save(open("c0", &plain("x", 0..1), None)); // opened again
        p.save(open("new", &plain("x", 0..1), None));
        let ix = p.index().unwrap();
        assert_eq!((ix.channels.len(), ix.channels[0].id.as_str(), ix.channels[48].id.as_str(), ix.channels[49].id.as_str()), (CHANNELS, "c2", "c0", "new"));
        assert!(!p.file("c1").unwrap().exists() && p.file("c0").unwrap().exists());
        assert_eq!(std::fs::read_dir(&p.dir).unwrap().count(), CHANNELS + 1); // so at most 50 MiB and the list
    }

    #[test]
    fn what_may_not_be_written_is_not() {
        let root = place_for_copies("never");
        let p = mine(&root);
        let posts = [
            post("c1", "secret1", 1, json!({"type": "burn_on_read", "user_id": "burner"})),
            post("c1", "notice1", 2, json!({"type": "system_ephemeral"})),
            post("c1", "notice2", 3, json!({"type": "system_join_channel"})),
            post("c1", "later1", 3, json!({"type": "burn_after_reading"})),
            post("c1", "plugin1", 3, json!({"type": "custom_secret"})),
            post("c1", "marked1", 3, json!({"metadata": {"expire_at": 99}})),
            post("c1", "marked2", 3, json!({"props": {"expire_at": 99}})),
            post("c1", "marked3", 3, json!({"props": {"read_duration": 600}})),
            post("c1", "marked4", 3, json!({"metadata": {"recipients": ["u3"]}})),
            post("c1", "shown", 4, json!({"pending_post_id": "pend", "metadata": {"files": [{"id": "file1", "name": "salary.pdf"}], "embeds": [{"type": "image", "url": "https://pic.test/x.png"}], "reactions": [{"user_id": "u7", "post_id": "shown", "emoji_name": "tada"}]},
                "props": {"from_webhook": "true", "override_icon_url": "https://pic.test/i.png", "attachments": [{"title": "card title", "text": "card text"}]}})),
        ];
        p.save(open("c1", &posts, Some(("shown", &posts))));
        let all = on_disk(&root);
        assert!(all.contains("text of shown"));
        for never in ["secret1", "burner", "burn", "later1", "plugin1", "marked", "notice", "pend", "file1", "salary", "pic.test", "tada", "u7", "card t"] {
            assert!(!all.contains(never), "{never}: {all}");
        }
        let back = p.page("c1").unwrap().posts[0].post("c1").unwrap();
        assert_eq!(back.message, "text of shown\n\n*(posted by a webhook)*\n\n*(2 attachments, not in the saved copy)*");
        for kind in ["", "slack_attachment", "me", "system_auto_responder"] {
            assert!(Saved::of(&post("c1", "p1", 1, json!({"type": kind}))).is_some(), "{kind}");
        }
        assert!(Saved::of(&post("c1", "../x", 1, json!({}))).is_none());
        assert!(back.props.bot.bot && back.metadata.files.is_empty() && back.metadata.embeds.is_empty() && back.props.cards.is_empty());
    }

    #[test]
    fn a_message_comes_back_as_the_server_sent_it() {
        let hook = post("c1", "w1", 1, json!({"props": {"from_webhook": "true", "override_username": "Builds", "attachments": [{"text": "x"}]}}));
        let saved = Saved::of(&hook).unwrap();
        let text = saved.post("c1").unwrap().message;
        assert_eq!(text, "text of w1\n\n*(posted by a webhook)*\n\n*(1 attachment, not in the saved copy)*");
        // a copy made before this was noted
        let mut old = serde_json::to_value(&saved).unwrap();
        old.as_object_mut().unwrap().remove("webhook");
        assert!(!serde_json::from_value::<Saved>(old).unwrap().webhook);
        let hostile = json!({"message": "a\u{202e}b", "edit_at": 9, "update_at": 11, "root_id": "r1", "reply_count": 2});
        let (sent, p) = (post("c1", "p1", 5, hostile), mine(&place_for_copies("same")));
        p.save(open("c1", std::slice::from_ref(&sent), None));
        let back = p.page("c1").unwrap().posts[0].post("c1").unwrap();
        assert!(back.saved_copy && !sent.saved_copy);
        assert_eq!(format!("{:?}", Post { saved_copy: false, ..back }), format!("{sent:?}")); // (cleaned where it is drawn, like every message)
    }

    #[test]
    fn deleted_and_edited_messages_change_in_every_file() {
        let root = place_for_copies("change");
        let p = mine(&root);
        let thread = [post("c1", "p2", 2, json!({})), post("c1", "reply1", 9, json!({"root_id": "p2"}))];
        p.save(open("c1", &plain("c1", 1..5), Some(("p2", &thread))));
        p.save(open("c2", &plain("c2", 11..13), Some(("r", &[post("c2", "r", 1, json!({})), post("c2", "p1", 2, json!({"root_id": "r"}))]))));
        let gone = |id: &str| (id.to_string(), (String::new(), None));
        let edit = |id: &str, channel: &str, text: &str, at| (id.to_string(), (channel.to_string(), Some((text.to_string(), at))));
        now(&p, HashMap::from([gone("p2"), gone("p11"), edit("p1", "c1", "better", 50), edit("p3", "c2", "of another channel", 50)]));
        let (one, two) = (p.page("c1").unwrap(), p.page("c2").unwrap());
        assert_eq!((ids(&one.posts), one.threads.len()), (vec!["p1", "p3", "p4"], 0), "the thread goes with its first message");
        assert_eq!((one.posts[0].text.as_str(), one.posts[0].edited, one.posts[1].text.as_str()), ("better", 50, "text of p3"));
        assert_eq!((ids(&two.posts), two.threads[0].1[1].text.as_str()), (vec!["p12"], "text of p1"));
        assert!(!on_disk(&root).contains("text of p2") && !on_disk(&root).contains("text of reply1"));
        now(&p, HashMap::from([edit("p1", "c1", "an older edit", 49)]));
        assert_eq!(p.page("c1").unwrap().posts[0].text, "better");
    }

    #[test]
    fn a_deletion_that_was_missed_goes_when_the_channel_is_loaded_again() {
        let root = place_for_copies("missed");
        let p = mine(&root);
        for (r, at) in [("p3", 3), ("old", 0)] {
            p.save(open("c1", &plain("c1", 1..6), Some((r, &[post("c1", r, at, json!({})), post("c1", &format!("to-{r}"), 9, json!({"root_id": r}))]))));
        }
        let mut now = plain("c1", 2..7);
        now.remove(1); // p3
        p.save(open("c1", &now, None));
        let page = p.page("c1").unwrap();
        assert_eq!((ids(&page.posts), page.threads.len(), page.threads[0].0.as_str()), (vec!["p2", "p4", "p5", "p6"], 1, "old"));
        assert!(!on_disk(&root).contains("p3"));
        p.save(Open { whole: true, ..open("c1", &now, None) });
        assert!(p.page("c1").unwrap().threads.is_empty(), "the channel has no such message any more");
    }

    #[test]
    fn a_reply_whose_deletion_was_missed_goes_too() {
        let root = place_for_copies("missed-reply");
        let p = mine(&root);
        let first = |n: i64| post("c1", "p1", 1, json!({"reply_count": n}));
        let reply = |id: &str, at| post("c1", id, at, json!({"root_id": "p1"}));
        let thread = [first(3), reply("early", 2), reply("kept", 5), reply("gone", 6)];
        let left = |now: &[Post], replies| {
            wipe(&root, None).unwrap();
            p.save(open("c1", &thread, Some(("p1", &thread))));
            p.save(Open { replies, ..open("c1", now, None) });
            p.page("c1").unwrap().threads.iter().flat_map(|t| ids(&t.1).iter().map(|s| s.to_string()).collect::<Vec<_>>()).collect::<Vec<_>>()
        };
        // the page has the replies: from its oldest message on they are all there. (Its first message is older than the page.)
        assert_eq!(left(&[post("c1", "p4", 4, json!({})), reply("kept", 5)], true), ["p1", "early", "kept"]);
        assert!(!on_disk(&root).contains("text of gone"));
        // one deleted and one new: the count is the same, the reply is not there
        assert_eq!(left(&[first(3), reply("early", 2), reply("kept", 5), reply("new", 7)], true), ["p1", "early", "kept"]);
        // with collapsed threads the page has none, but their number
        assert_eq!(left(&[first(3)], false).len(), 4);
        assert!(left(&[first(2)], false).is_empty() && !on_disk(&root).contains("text of kept"));
    }

    #[test]
    fn a_channel_i_am_not_in_loses_its_file() {
        let root = place_for_copies("left");
        let p = mine(&root);
        p.retain(|_| false);
        assert!(!root.exists(), "nothing is made for it");
        ["c1", "c2"].iter().for_each(|c| p.save(open(c, &plain(c, 0..2), None)));
        std::fs::write(p.dir.join("c-c3.tmp123"), "left by a crash").unwrap();
        p.retain(|c| c.id != "c1");
        assert!(p.index().unwrap().channels == [entry("c2", "t1")]);
        assert!(!on_disk(&root).contains("c-c1") && !on_disk(&root).contains("\"c1\"") && !on_disk(&root).contains("crash"));
    }

    #[test]
    fn a_copy_belongs_to_one_user_on_one_server() {
        let root = place_for_copies("owner");
        let p = mine(&root);
        p.save(open("c1", &plain("c1", 0..2), None));
        for (server, user) in [("https://a.test", "me2"), ("https://b.test", "me1")] {
            let other = Place::new(&root, server, user).unwrap();
            assert!(other.index().is_none() && other.page("c1").is_none());
            // not even with the files put in its place
            std::fs::create_dir_all(&other.dir).unwrap();
            for f in ["index.bin", "c-c1.bin"] {
                std::fs::copy(p.dir.join(f), other.dir.join(f)).unwrap();
            }
            assert!(other.page("c1").is_none() && other.index().is_none());
            run(); // (while another test is at work on its files, the deletion waits in line)
            assert!(!other.dir.exists());
        }
        assert!(p.page("c1").is_some());
        assert!(Place::new(&root, "https://a.test", "../me1").is_none() && Place::new(&root, "https://a.test", "").is_none() && Place::new(&root, "", "me1").is_none());
        assert!(p.file("../x").is_none() && p.file("index").unwrap() != p.index_file());

        // somebody else signs in
        Place::new(&root, "https://b.test", "me1").unwrap().save(open("c1", &plain("c1", 0..2), None));
        claim(&root, "https://a.test", Some("me1")).unwrap();
        assert!(p.index().is_some());
        claim(&root, "https://a.test", Some("me2")).unwrap();
        assert!(!p.dir.exists() && Place::new(&root, "https://b.test", "me1").unwrap().index().is_some());
        p.save(open("c1", &plain("c1", 0..2), None));
        Place::new(&root, "https://a.test", "me3").unwrap().save(open("c1", &plain("c1", 0..2), None));
        tidy(&root, &[("https://a.test".into(), "me1".into()), ("https://b.test".into(), String::new())]);
        assert!(p.page("c1").is_some() && std::fs::read_dir(&p.home).unwrap().count() == 1 && !of_server(&root, "https://b.test").exists());
    }

    #[test]
    fn a_file_that_is_not_as_it_was_written_is_deleted_and_ignored() {
        let p = mine(&place_for_copies("hostile"));
        let good = |channel: &str| {
            p.save(open(channel, &plain(channel, 0..3), None));
            serde_json::from_str::<serde_json::Value>(&text_of(&p.file(channel).unwrap())).unwrap()
        };
        let with = |path: &str, v: serde_json::Value| {
            let mut page = good("c1");
            *page.pointer_mut(path).unwrap() = v;
            serde_json::to_vec(&page).unwrap()
        };
        let plant = |file: PathBuf, data: &[u8]| assert!(write(&file, data.to_vec()));
        let mut unknown = good("c1");
        unknown["token"] = json!("x");
        let mut long = serde_json::to_vec(&good("c1")).unwrap();
        long.resize(FILE_MAX + 1, b' ');
        let many: Vec<_> = (0..=POSTS).map(|_| good("c1")["posts"][0].clone()).collect();
        let bad: Vec<Vec<u8>> = vec![b"".to_vec(), b"{".to_vec(), vec![0xff; 100], b"[".repeat(500_000), long, serde_json::to_vec(&unknown).unwrap(), with("/posts/0/id", json!("../../x")), with("/posts/0/user", json!("a/b")), with("/posts/0/root", json!("?")), with("/posts/0/text", json!(5)), with("/posts", json!(many)), with("/channel", json!("c2")), with("/owner", json!("me2"))];
        for (n, data) in bad.iter().enumerate() {
            plant(p.file("c1").unwrap(), data);
            assert!(p.page("c1").is_none(), "{n}");
            run();
            assert!(!p.file("c1").unwrap().exists(), "{n}");
        }
        // names are cleaned as they are read
        plant(p.file("c1").unwrap(), &with("/names/u2", json!("b\u{202e}o\nb")));
        assert_eq!(p.page("c1").unwrap().names["u2"].0, "bob");
        // a damaged list takes all of the account with it
        for data in [&b"{"[..], &vec![b' '; INDEX_MAX + 1], format!(r#"{{"server":"https://a.test","owner":"me1","username":"me","confirmed":{},"teams":[["../t","n","N"]],"channels":[]}}"#, store::unix_now()).as_bytes(), format!(r#"{{"server":"https://a.test","owner":"me1","username":"me","confirmed":{},"teams":[],"channels":[]}}"#, i64::MIN).as_bytes()] {
            good("c1");
            plant(p.index_file(), data);
            assert!(p.index().is_none());
            run();
            assert!(!p.dir.exists());
        }
    }

    #[test]
    fn nothing_on_the_disk_can_be_read_or_changed_without_the_key() {
        let root = place_for_copies("sealed");
        let p = mine(&root);
        let save = || ["c1", "c2"].iter().for_each(|c| p.save(open(c, &plain(c, 0..3), None)));
        save();
        let files = [p.file("c1").unwrap(), p.index_file()];
        for file in &files {
            let raw = String::from_utf8_lossy(&std::fs::read(file).unwrap()).into_owned();
            assert!(["text of", "bob", "a.test", "Title", "\"id\"", "me1"].iter().all(|t| !raw.contains(t)), "{raw}");
        }
        // one bit; another channel's file; the plain text that an attacker, or an earlier build, wrote
        let flipped = |f: &Path| { let mut b = std::fs::read(f).unwrap(); let n = b.len() / 2; b[n] ^= 1; b };
        for data in [flipped(&files[0]), std::fs::read(p.file("c2").unwrap()).unwrap(), text_of(&files[0]).into_bytes()] {
            std::fs::write(&files[0], data).unwrap();
            assert!(p.page("c1").is_none() && p.page("c2").is_some());
            run();
            assert!(!files[0].exists());
            save();
        }
        for data in [flipped(&files[1]), text_of(&files[1]).into_bytes()] {
            std::fs::write(&files[1], data).unwrap();
            assert!(p.index().is_none());
            run();
            assert!(!p.dir.exists());
            save();
        }
    }

    #[cfg(unix)]
    #[test]
    fn files_are_the_owners_only_and_a_link_is_not_followed() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let p = mine(&place_for_copies("private"));
        p.save(open("c1", &plain("c1", 0..3), None));
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!([&p.dir, p.dir.parent().unwrap(), &p.index_file(), &p.file("c1").unwrap()].map(mode), [0o700, 0o700, 0o600, 0o600]);
        let elsewhere = p.dir.with_file_name("elsewhere");
        std::fs::rename(p.file("c1").unwrap(), &elsewhere).unwrap();
        symlink(&elsewhere, p.file("c1").unwrap()).unwrap();
        assert!(p.page("c1").is_none() && elsewhere.exists());
    }

    #[test]
    fn a_deleted_folder_does_not_come_back_with_a_late_job() {
        let root = place_for_copies("late");
        let p = mine(&root);
        p.save(open("c1", &plain("c1", 0..3), None));
        push(&p, |p| p.save(open("c1", &plain("c1", 0..3), None)));
        wipe(&root, Some("https://a.test")).unwrap();
        run();
        assert_eq!(on_disk(&root), "");
        wipe(&root, None).unwrap();
        wipe(&root, None).unwrap(); // (nothing there is no error)
    }

    #[test]
    fn copies_need_a_place_where_a_sign_in_may_be_kept() {
        let place = place_for_copies("allowed");
        assert_eq!(root(), Some(place.clone()));
        for no in [store::Storage::Off, store::Storage::File] { // `MATTERLESS_NO_KEYCHAIN=1` and the demo; `MATTERLESS_TOKEN_FILE=1`
            TEST.set(Some((place.clone(), no)));
            assert_eq!((root(), folder()), (None, Some(place.clone())));
            assert!(trouble().is_some_and(|t| t.contains("keychain")));
        }
        TEST.set(None);
        assert_eq!((root(), folder()), (None, None), "no other test has any");
    }

    #[test]
    fn a_key_that_was_not_deleted_is_asked_for_again_and_only_where_there_was_one() {
        let root = place_for_copies("end-use");
        end_use(&root, || panic!("the switch was never used"), || false);
        mine(&root).save(open("c1", &plain("c1", 0..2), None));
        assert_eq!(super::root(), Some(root.clone()));
        wipe(&root, None).unwrap();
        let asked = |answer: Result<(), String>, wanted| {
            let mut n = 0;
            end_use(&root, || { n += 1; answer }, || wanted);
            n == 1
        };
        assert!(asked(Err("refused".into()), false));
        assert!(asked(Ok(()), true), "the next start tries again");
        assert!(asked(Ok(()), false), "switched on meanwhile: there is a key again");
        assert!(!asked(Ok(()), false), "deleted");
        may_have_key(&root);
        assert!(asked(Ok(()), false), "it was used again");
        // the file stays: were it deleted, two apps could each hold one of that name
        assert!(lock_file(&root).exists() && lock(&HELD).iter().any(|h| h.0 == lock_file(&root)));
        // another running app has it
        may_have_key(&root);
        let_go(&root);
        let _other = other_app(&root);
        assert!(!asked(Ok(()), false), "not mine to delete");
    }

    #[cfg(unix)]
    type Work = (&'static str, Box<dyn Fn()>);

    /// Every kind of work on the files, by its name.
    #[cfg(unix)]
    fn all_work(root: &Path) -> Vec<Work> {
        fn on(root: &Path, f: impl Fn(&Place) + 'static) -> Box<dyn Fn()> {
            let p = mine(root);
            Box::new(move || f(&p))
        }
        let (r, me) = (root.to_path_buf(), || vec![("https://a.test".to_string(), "me1".to_string())]);
        let at = |f: fn(&Path)| { let r = r.clone(); Box::new(move || f(&r)) as Box<dyn Fn()> };
        vec![
            ("tidy, switch off", at(|r| tidy(r, &[]))),
            ("tidy", { let r = r.clone(); Box::new(move || tidy(&r, &me())) }),
            ("claim", at(|r| drop(claim(r, "https://a.test", Some("me1"))))),
            ("claim, switch off", at(|r| drop(claim(r, "https://a.test", None)))),
            ("sign-out", at(|r| drop(wipe(r, Some("https://a.test"))))),
            ("switch off", at(|r| drop(wipe(r, None)))),
            ("save", on(root, |p| p.save(open("c1", &plain("c1", 0..2), None)))),
            ("index", on(root, |p| drop(p.index()))),
            ("page", on(root, |p| drop(p.page("c1")))),
            ("read_page", on(root, |p| drop(p.read_page("c1")))),
            ("retain", on(root, |p| p.retain(|_| false))),
            ("change", on(root, |p| now(p, HashMap::from([("p1".to_string(), (String::new(), None))])))),
            ("confirm", on(root, |p| p.confirm(store::unix_now()))),
        ]
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_place_of_a_folder_is_never_followed() {
        for level in 0..4 {
            let works = all_work(&place_for_copies("links")).len();
            for n in 0..works {
                let root = place_for_copies("links");
                let p = mine(&root);
                // what a link leads to: a folder that looks like a copy, with more in it
                p.save(open("c1", &plain("c1", 0..3), None));
                let (link, target) = ([&p.root, &p.home, &p.dir, root.parent().unwrap()][level].to_path_buf(), above(&root).unwrap().1.join("elsewhere"));
                let _ = std::fs::remove_dir_all(&target);
                std::fs::rename(&link, &target).unwrap();
                std::fs::create_dir(target.join("photos")).unwrap();
                for f in ["thesis.txt", "photos/cat.txt"] {
                    std::fs::write(target.join(f), "mine").unwrap();
                }
                let before = on_disk(&target);
                let_go(&root); // (as at a start)
                std::os::unix::fs::symlink(&target, &link).unwrap();
                let (what, work) = all_work(&root).swap_remove(n);
                work();
                run();
                assert_eq!(on_disk(&target), before, "{what}, level {level}");
                if level == 3 {
                    // `matterless` itself: others use it too, so it stays, and nothing is done behind it
                    assert!(link.is_symlink() && root.exists() && wipe(&root, None).is_err() && !elsewhere(&root) && trouble().is_some(), "{what}");
                    std::fs::remove_file(&link).unwrap();
                    continue;
                }
                assert!(!link.is_symlink(), "{what}, level {level}: the link stays");
                assert_eq!(link.exists(), what == "save", "{what}, level {level}");
            }
        }
    }

    #[cfg(unix)]
    fn link_folder(target: &Path, link: &Path) {
        std::os::unix::fs::symlink(target, link).unwrap();
    }

    /// A junction: anybody may make one.
    #[cfg(windows)]
    fn link_folder(target: &Path, link: &Path) {
        let path = |p: &Path| p.components().collect::<PathBuf>(); // (`mklink` takes a / for a switch)
        let out = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).args([path(link), path(target)]).output().unwrap();
        assert!(out.status.success(), "{out:?}");
    }

    #[test]
    fn the_clean_up_unlinks_a_link_to_a_folder_and_leaves_what_is_behind_it() {
        let root = place_for_copies("junction");
        let p = mine(&root);
        let target = above(&root).unwrap().1.join("elsewhere");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("thesis.txt"), "mine").unwrap();
        let works: [(&Path, &dyn Fn()); 4] = [
            (&root.join("photos"), &|| tidy(&root, &[])),
            (&p.home, &|| tidy(&root, &[("https://a.test".into(), "me1".into())])),
            (&root, &|| tidy(&root, &[])),
            (&root, &|| remove_listed(&root.join("thesis.txt")).unwrap()), // (listed, and then the folder was swapped)
        ];
        for (n, (link, work)) in works.into_iter().enumerate() {
            p.save(open("c1", &plain("c1", 0..2), None));
            remove(link).unwrap();
            link_folder(&target, link);
            work();
            assert!(link.symlink_metadata().is_err(), "{n}: the link stays");
            assert_eq!(std::fs::read_to_string(target.join("thesis.txt")).unwrap(), "mine", "{n}");
        }
    }

    #[test]
    fn a_link_in_the_place_of_the_lock_is_not_written_through() {
        let root = place_for_copies("lock-link");
        let (file, target) = (lock_file(&root), above(&root).unwrap().1.join("thesis.txt"));
        std::fs::write(&target, "mine").unwrap();
        #[cfg(unix)]
        {
            assert_eq!(hold(Path::new("/dev/null")).err(), Some(Turn::Nobodys), "no ordinary file");
            std::os::unix::fs::symlink(&target, &file).unwrap();
        }
        #[cfg(windows)]
        if let Err(e) = std::os::windows::fs::symlink_file(&target, &file) {
            return println!("not tested, this account may not make links: {e}");
        }
        let refused = || {
            may_have_key(&root);
            assert_eq!((first(&root), super::root()), (Turn::Nobodys, None));
            assert_eq!(std::fs::read_to_string(&target).unwrap(), "mine");
            assert!(trouble().is_some_and(|t| t.contains("offline.lock")));
        };
        refused();
        #[cfg(unix)]
        {
            std::fs::remove_file(&file).unwrap();
            std::fs::hard_link(&target, &file).unwrap();
            refused();
        }
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        refused();
        std::fs::remove_dir(&file).unwrap();
        #[cfg(unix)]
        {
            // a second name given to the lock while another app holds it: still that app's
            let held = other_app(&root);
            std::fs::hard_link(&file, file.with_extension("2")).unwrap();
            assert_eq!(hold(&file).err(), Some(Turn::Elsewhere));
            drop(held);
            std::fs::remove_file(file.with_extension("2")).unwrap();
            std::fs::remove_file(&file).unwrap();
        }
        assert!(trouble().is_none() && !file.exists(), "looked at, not made");
    }

    /// Until this is dropped the file can be neither replaced nor deleted (on Windows not read either).
    #[cfg(target_os = "macos")]
    struct Stuck(PathBuf);

    #[cfg(target_os = "macos")]
    impl Stuck {
        fn new(file: PathBuf) -> Stuck {
            assert!(std::process::Command::new("chflags").arg("uchg").arg(&file).status().unwrap().success());
            Stuck(file)
        }
    }

    #[cfg(target_os = "macos")]
    impl Drop for Stuck {
        fn drop(&mut self) {
            let _ = std::process::Command::new("chflags").arg("nouchg").arg(&self.0).status();
        }
    }

    #[cfg(windows)]
    struct Stuck(#[allow(dead_code)] std::fs::File);

    #[cfg(windows)]
    impl Stuck {
        fn new(file: PathBuf) -> Stuck {
            // (tried again: a virus scanner may have the new file open for a moment)
            let open = || std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 0).open(&file).ok();
            Stuck((0..200).find_map(|_| open().or_else(|| { std::thread::sleep(std::time::Duration::from_millis(10)); None })).expect("somebody else has the file open"))
        }
    }

    /// (Linux: only root can make a file like that.)
    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn a_file_that_can_be_neither_changed_nor_deleted_is_not_shown_again() {
        let root = place_for_copies("stuck");
        let p = mine(&root);
        let thread = [post("c1", "r", 1, json!({})), post("c1", "secret", 2, json!({"root_id": "r"}))];
        p.save(open("c1", &plain("c1", 10..12), Some(("r", &thread))));
        p.save(open("c2", &plain("c2", 10..12), Some(("r", &thread))));
        // the one that the folder lists first gets stuck, so that the other comes after it, whatever order that is
        let listed = entries(&p.dir);
        let (a, b) = if listed.iter().position(|f| Some(f) == p.file("c1").as_ref()) < listed.iter().position(|f| Some(f) == p.file("c2").as_ref()) { ("c1", "c2") } else { ("c2", "c1") };
        let stuck = Stuck::new(p.file(a).unwrap());
        now(&p, HashMap::from([("secret".to_string(), (String::new(), None))]));
        assert!(p.file(a).unwrap().exists() && !p.index_file().exists());
        assert!(!p.file(b).unwrap().exists(), "the files after the stuck one go too");
        assert!(p.index().is_none() && p.page("c1").is_none() && p.page("c2").is_none());
        run();
        // what is written meanwhile does not take it up again
        p.save(open(a, &plain(a, 10..12), None));
        p.save(open(b, &plain(b, 10..12), None));
        assert!(p.page(a).is_none() && p.page(b).is_some());
        drop(stuck);
        p.save(open(a, &plain(a, 10..12), None));
        assert!(p.page(a).is_some_and(|page| page.threads.is_empty()) && !on_disk(&root).contains("secret"));
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_in_the_place_of_a_file_holds_nobody_up() {
        let root = place_for_copies("pipe");
        let p = mine(&root);
        for file in [p.file("c1").unwrap(), p.index_file()] {
            p.save(open("c1", &plain("c1", 0..3), None));
            let pipe = || {
                let _ = std::fs::remove_file(&file);
                assert!(std::process::Command::new("mkfifo").arg(&file).status().unwrap().success());
            };
            pipe();
            let (tx, rx) = std::sync::mpsc::channel();
            let (p2, f2) = (p.clone(), file.clone());
            std::thread::spawn(move || {
                let opened = open_plain(std::fs::OpenOptions::new().read(true), &f2); // (swapped in after the first look at it)
                let _ = tx.send((opened.is_ok(), p2.page("c1").is_some()));
            });
            assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(20)), Ok((false, false)));
            run();
            assert!(!file.exists());
        }
        p.save(open("c1", &plain("c1", 0..3), None));
        assert!(p.page("c1").is_some());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_of_somebody_else_is_not_mine() {
        let system = Path::new("/");
        assert!(ours(&place_for_copies("mine").with_file_name("")));
        if std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(crate::userdirs::home().unwrap()).unwrap()) != 0 {
            assert!(!ours(system) && entries(system).is_empty() && !private(system));
        }
    }

    #[test]
    fn a_copy_ends_two_weeks_after_the_servers_last_word() {
        let root = place_for_copies("age");
        let p = mine(&root);
        let day = 24 * 3600;
        let saved = |days: i64| p.save(Open { confirmed: store::unix_now() - days * day, ..open("c1", &plain("c1", 0..3), None) });
        saved(13);
        assert!(p.index().is_some() && p.page("c1").is_some());
        for (days, look) in [(15, 0), (15, 1), (15, 2), (15, 3), (-3, 0)] {
            saved(days); // (-3: the clock was set back)
            match look {
                0 => assert!(p.page("c1").is_none()),
                1 => assert!(p.index().is_none()),
                2 => tidy(&root, &[("https://a.test".into(), "me1".into())]),
                _ => p.confirm(store::unix_now()), // too late
            }
            run();
            assert!(!p.dir.exists(), "{days} {look}");
        }
        saved(13);
        p.confirm(store::unix_now());
        assert!(p.index().unwrap().confirmed >= store::unix_now() - 5);
    }

    #[test]
    fn an_edit_that_was_missed_leaves_the_old_text_nowhere() {
        let root = place_for_copies("missed-edit");
        let p = mine(&root);
        let first = |updated: i64| post("c1", "p1", 1, json!({"reply_count": 2, "update_at": updated}));
        let reply = |id: &str, at: i64, more| post("c1", id, at, more);
        let old = [first(5), reply("r1", 2, json!({"root_id": "p1", "message": "the password is hunter2", "update_at": 2})), reply("r2", 3, json!({"root_id": "p1"}))];
        let edited = reply("r1", 2, json!({"root_id": "p1", "message": "(removed)", "edit_at": 9, "update_at": 9}));
        // the thread is kept, its first message is older than the page: the edited reply is on it, with and without collapsed threads
        p.save(open("c1", &old, Some(("p1", &old))));
        p.save(open("c1", &[edited.clone(), old[2].clone()], None));
        let page = p.page("c1").unwrap();
        assert_eq!((ids(&page.threads[0].1), page.threads[0].1[1].text.as_str(), page.threads[0].1[1].edited), (vec!["p1", "r1", "r2"], "(removed)", 9));
        assert!(!on_disk(&root).contains("hunter2"));
        // collapsed: the page has the first message only, which the server marked as updated
        p.save(Open { replies: false, ..open("c1", &old[..1], Some(("p1", &old))) });
        p.save(Open { replies: false, ..open("c1", &[first(5)], None) });
        assert_eq!(p.page("c1").unwrap().threads.len(), 1, "nothing changed");
        p.save(Open { replies: false, ..open("c1", &[first(9)], None) });
        assert!(p.page("c1").unwrap().threads.is_empty() && !on_disk(&root).contains("hunter2"));
        // the first message itself
        p.save(Open { replies: false, ..open("c1", &old[..1], Some(("p1", &old))) });
        p.save(Open { replies: false, ..open("c1", &[post("c1", "p1", 1, json!({"message": "(removed too)", "reply_count": 2, "edit_at": 9, "update_at": 9}))], None) });
        assert!(!on_disk(&root).contains("text of p1") && on_disk(&root).contains("(removed too)"));
    }

    #[test]
    fn what_a_crash_left_half_written_goes() {
        let root = place_for_copies("crash");
        let p = mine(&root);
        let work: [(&str, &dyn Fn()); 3] = [
            ("start", &|| tidy(&root, &[("https://a.test".into(), "me1".into())])),
            ("a message is deleted", &|| now(&p, HashMap::from([("other".to_string(), (String::new(), None))]))),
            ("the team list", &|| p.retain(|_| true)),
        ];
        for (what, work) in work {
            p.save(open("c1", &plain("c1", 0..2), None));
            std::fs::write(p.dir.join("c-c1.tmp4711"), "half a secret").unwrap();
            work();
            assert!(!on_disk(&root).contains("half a secret") && p.page("c1").is_some(), "{what}");
        }
    }

    #[test]
    fn only_the_first_of_two_apps_has_copies() {
        let place = place_for_copies("two");
        let p = mine(&place);
        assert!(!elsewhere(&place) && !lock_file(&place).exists(), "nothing is made to find out");
        p.save(open("c1", &plain("c1", 0..2), None));
        std::fs::write(p.dir.join("c-c1.tmp4711"), "it is writing this").unwrap();
        let other = other_app(&place);
        let before = on_disk(&place);
        assert!(hold(&lock_file(&place)).is_err_and(|e| e == Turn::Elsewhere));
        assert_eq!((root(), elsewhere(&place)), (None, true));
        tidy(&place, &[]);
        assert_eq!(on_disk(&place), before);
        drop(other);
        let t = std::time::Instant::now();
        while root().is_none() {
            assert!(t.elapsed().as_secs() < 20, "the lock goes with the app that has it");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!elsewhere(&place));
        tidy(&place, &[]);
        assert_eq!(on_disk(&place), "");
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_others_can_change_is_not_used() {
        use std::os::unix::fs::PermissionsExt;
        let place = place_for_copies("shared");
        let p = mine(&place);
        let (app, cache) = above(&place).unwrap();
        let mode = |d: &Path, m| std::fs::set_permissions(d, std::fs::Permissions::from_mode(m)).unwrap();
        let save = || p.save(open("c1", &plain("c1", 0..2), None));
        for m in [0o777, 0o770, 0o722] {
            mode(cache, 0o700);
            save();
            let before = on_disk(&place);
            mode(cache, m);
            p.save(open("c2", &plain("c2", 0..2), None));
            p.retain(|_| false);
            tidy(&place, &[]);
            assert!(p.index().is_none() && p.page("c1").is_none() && trouble().is_some());
            assert!(wipe(&place, None).unwrap_err().contains("not deleted") && claim(&place, "https://a.test", Some("me1")).is_err());
            assert_eq!(on_disk(&place), before, "{m:o}");
        }
        // like /tmp: what is mine there stays mine
        mode(cache, 0o1777);
        assert!(p.page("c1").is_some() && trouble().is_none());
        // my own folder is closed, and then used
        mode(app, 0o777);
        assert!(p.page("c1").is_some());
        assert_eq!(std::fs::metadata(app).unwrap().permissions().mode() & 0o777, 0o700);
        // with nothing there, a sign-out has nothing to say
        wipe(&place, None).unwrap();
        mode(cache, 0o777);
        assert!(wipe(&place, None).is_ok());
        mode(cache, 0o700);
    }

    #[test]
    fn who_waits_at_the_window_does_not_wait_for_the_work_in_the_background() {
        let root = place_for_copies("waits");
        let p = mine(&root);
        // a look waits for nobody
        p.save(open("c1", &plain("c1", 0..2), None));
        let (tx, rx) = std::sync::mpsc::channel();
        let busy = lock(&DISK);
        let look = p.clone();
        std::thread::spawn(move || tx.send((look.index().is_some(), look.page("c1").is_some(), look.page("c9").is_none())));
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(20)), Ok((true, true, true)));
        drop(busy);
        // a deletion waits for one file, not for all (tried again: the system may leave this thread waiting for longer than all of it takes)
        let long = |c: &str| (0..POSTS as i64).map(|n| post(c, &format!("p{n}"), n, json!({"message": "words ".repeat(700)}))).collect::<Vec<_>>();
        let between = (0..20).any(|_| {
            (0..CHANNELS).for_each(|n| p.save(open(&format!("c{n}"), &long(&format!("c{n}")), None)));
            push(&p, |p| p.change(HashMap::from([("p199".to_string(), (String::new(), None))])));
            let worker = std::thread::spawn(run);
            let has = |n: usize| text_of(&p.file(&format!("c{n}")).unwrap()).contains("\"p199\"");
            while has(CHANNELS - 1) {
                std::thread::yield_now();
            }
            let disk = disk_now();
            let early = has(0);
            drop(disk);
            wipe(&root, Some("https://a.test")).unwrap();
            worker.join().unwrap();
            assert_eq!(on_disk(&root), "", "what was still in line went with it");
            early
        });
        assert!(between);
    }

    /// `cargo test --release perf_offline -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement"]
    fn perf_offline_copy() {
        let p = mine(&place_for_copies("perf"));
        let posts: Vec<Post> = (0..500).map(|n| post("c1", &format!("p{n}"), n, json!({"message": "words ".repeat(50)}))).collect();
        let time = |what: &str, f: &dyn Fn()| {
            let t = std::time::Instant::now();
            (0..100).for_each(|_| f());
            println!("{what}: {:.3} ms", t.elapsed().as_secs_f64() * 10.0);
        };
        time("take 200 messages of the open channel (window's thread, at most every 5 s)", &|| drop(newest(&posts, POSTS)));
        time("write them (background)", &|| p.save(open("c1", &posts, None)));
        time("read them at a click (window's thread)", &|| drop(p.page("c1").unwrap().posts.iter().filter_map(|s| s.post("c1")).collect::<Vec<_>>()));
    }
}
