// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! What survives a restart: server + username in a config file, the session token in the OS keychain.
//! The password is never stored.
use crate::sync::lock;
use serde::{Deserialize, Serialize};
use std::{fs, io, path::{Path, PathBuf}};

#[derive(Serialize, Deserialize, PartialEq, Debug)]
pub struct Config {
    pub server: String,
    pub username: String,
    pub stay_signed_in: bool,
    /// Desktop notifications for DMs and mentions.
    #[serde(default = "yes")]
    pub notifications: bool,
    /// The last sign-in used a personal access token (not a password), so a saved token must not be revoked on sign-out.
    #[serde(default)]
    pub token_login: bool,
    /// The team and, per team, the channel that were open when the app was last used: the next launch opens them again (ids only).
    #[serde(default)]
    pub last_team: String,
    #[serde(default)]
    pub last_channels: std::collections::HashMap<String, String>,
    /// Unsent message text, so a draft survives a channel switch and a restart (spec 049). Private to the signed-in user (see `Drafts`).
    #[serde(default)]
    pub drafts: Drafts,
    /// The last searches typed in the search window (cleaned and bounded when loaded).
    #[serde(default)]
    pub recent_searches: Vec<String>,
    /// Whose searches those are (server and user id); for anyone else the list is dropped.
    #[serde(default)]
    pub recent_owner: String,
    /// Who signed in last (user id): whose saved copy may be shown at a start without a connection (see `offline`).
    #[serde(default)]
    pub offline_user: String,
    #[serde(default, deserialize_with = "crate::settings::lenient")]
    pub settings: crate::settings::Settings,
    /// The update check (spec 072): when it last got an answer (seconds since 1970) and the version the user chose to skip.
    #[serde(default, deserialize_with = "crate::settings::lenient")]
    pub last_check: i64,
    #[serde(default, deserialize_with = "crate::settings::lenient")]
    pub skipped_version: String,
    /// `update::State::seen`.
    #[serde(default, deserialize_with = "crate::settings::lenient")]
    pub update_seen: String,
    /// The current server's name in the server list ("": shown by address), and the other servers (spec 077). The fields above are the
    /// current server's (app-wide: `notifications`, `settings`, the update check).
    #[serde(default)]
    pub name: String,
    #[serde(default, deserialize_with = "crate::settings::lenient")]
    pub others: Vec<Profile>,
}

/// Where I was when the app was last used, and when that is saved.
#[derive(Default)]
pub struct Last {
    /// Where I was when the app was last used (see `Config`), and whether the next channel list should reopen it.
    pub team: String,
    pub channels: std::collections::HashMap<String, String>,
    pub restore: bool,
    pub dirty: bool,
    pub saved_at: f64,
    pub warned: bool,
}

/// What is kept of a server that is not the current one: the same fields as in `Config`.
#[derive(Serialize, Deserialize, PartialEq, Debug, Clone, Default)]
#[serde(default)]
pub struct Profile {
    pub server: String,
    pub name: String,
    pub username: String,
    pub stay_signed_in: bool,
    pub token_login: bool,
    pub last_team: String,
    pub last_channels: std::collections::HashMap<String, String>,
    pub drafts: Drafts,
    pub recent_searches: Vec<String>,
    pub recent_owner: String,
    pub offline_user: String,
}

/// One unsent message: `key` is `c:<channel id>` for a channel's message box and `t:<thread root id>` for a thread's reply box.
#[derive(Serialize, Deserialize, PartialEq, Clone)]
pub struct Draft {
    pub key: String,
    pub text: String,
    /// When it was last changed (seconds since 1970); a draft untouched for `MAX_DRAFT_AGE_DAYS` days is not restored.
    #[serde(default)]
    pub at: i64,
    /// The channel of a thread draft (empty for a channel draft): a reply typed offline can be sent without opening its thread.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub channel: String,
    /// The app that wrote it kept burn-on-read text out of this file. 0.5.0 and older did not, and lack the field (anything odd counts as
    /// lacking): such a text may have been meant to burn, so it stays off the server until it is changed (`draftsync::Hold`).
    #[serde(default, deserialize_with = "crate::settings::lenient")]
    pub plain: bool,
}

// by hand: a stray `{:?}` (a log line, a failed assert) must never print what someone wrote
impl std::fmt::Debug for Draft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Draft {{ key: {:?}, {} characters }}", self.key, self.text.chars().count())
    }
}

impl std::fmt::Debug for Drafts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Drafts {{ {} drafts }}", self.items.len())
    }
}

pub const MAX_DRAFT_AGE_DAYS: i64 = 30;

/// Seconds since 1970, by this computer's clock.
pub fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// The same in milliseconds.
pub fn unix_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0))
}

/// What the server was last known to hold for one draft (see `draftsync`): a hash of the text, never the text.
#[derive(Serialize, Deserialize, PartialEq, Clone, Debug, Default)]
pub struct Synced {
    pub key: String,
    /// The channel of a thread draft (empty for a channel draft).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub channel: String,
    pub hash: u64,
    /// The box was emptied (sent, cleared, burn-on-read) and the server has not confirmed the deletion.
    #[serde(default)]
    pub deleted: bool,
}

/// The unsent messages of one user on one server, oldest first. At most `MAX_DRAFTS`, each at most `MAX_DRAFT_BYTES` (cut), none blank.
/// They are only loaded for the same `owner` (server and user id) that wrote them. They live in the settings file, which is private to
/// this user (folder 0700, file 0600, see `write_private`); never in the keychain.
#[derive(Serialize, Deserialize, PartialEq, Clone, Default)]
pub struct Drafts {
    pub owner: String,
    pub items: Vec<Draft>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub server: Vec<Synced>,
    /// Texts typed here that a version from another device took words out of: one per draft, until it is restored or dismissed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<Draft>,
    /// Drafts not written to the server until their text changes (key, hash of the text), see `draftsync::SyncState::held`.
    #[serde(default, skip_serializing_if = "std::collections::HashMap::is_empty")]
    pub held: std::collections::HashMap<String, u64>,
    /// Drafts that were pushed out by the limit and are still in a box: not saved again until their text changes (else the limit would churn).
    #[serde(skip)]
    pushed_out: std::collections::HashMap<String, String>,
}

pub const MAX_DRAFTS: usize = 50;
/// As much as a box takes from another device (`draftsync::MAX_BYTES`), so a merged text comes back whole.
pub const MAX_DRAFT_BYTES: usize = 65_536;

/// `s` cut to `MAX_DRAFT_BYTES`, between two code points (no copy).
fn cut(s: &str) -> &str {
    &s[..s.floor_char_boundary(MAX_DRAFT_BYTES)]
}

impl Drafts {
    /// Make the saved drafts match `live` (key, text in the box now) for `owner`: a draft whose box is empty or blank is dropped, one that
    /// changed moves to the newest end, unchanged ones keep their place; when there are too many the oldest go. Another owner's drafts are
    /// dropped. Returns whether anything changed (so the caller knows to write the file).
    pub fn update(&mut self, owner: &str, live: &[(String, &str)]) -> bool {
        let mut changed = false;
        if self.owner != owner {
            changed = !self.items.is_empty() || !self.owner.is_empty();
            self.owner = owner.to_string();
            self.items.clear();
            self.server.clear();
            self.kept.clear();
            self.held.clear();
            self.pushed_out.clear();
        }
        let now: std::collections::HashMap<&str, &str> = live.iter().filter(|(_, t)| !t.trim().is_empty()).map(|(k, t)| (k.as_str(), cut(t))).collect();
        let before = self.items.len();
        self.items.retain(|d| now.contains_key(d.key.as_str())); // a changed one is moved to the end below
        changed |= self.items.len() != before;
        for (k, _) in live {
            changed |= now.get(k.as_str()).is_some_and(|text| self.put(k, text));
        }
        changed
    }

    /// One draft that is not blank; whether that changed anything.
    pub fn put(&mut self, key: &str, text: &str) -> bool {
        let text = cut(text);
        if self.pushed_out.get(key).is_some_and(|t| t == text) {
            return false;
        }
        self.pushed_out.remove(key);
        let found = self.items.iter().position(|d| d.key == key);
        if found.is_some_and(|i| self.items[i].text == text) {
            return false;
        }
        let channel = found.map(|i| self.items.remove(i).channel).unwrap_or_default();
        self.items.push(Draft { key: key.to_string(), text: text.to_string(), at: unix_now(), channel, plain: true });
        while self.items.len() > MAX_DRAFTS {
            let old = self.items.remove(0);
            self.pushed_out.insert(old.key, old.text);
        }
        true
    }

    /// Note the recoverable texts (cut and bounded like the drafts, the newest stay). `(changed, some of them went)`.
    pub fn set_kept(&mut self, mut kept: Vec<&Draft>) -> (bool, bool) {
        kept.sort_by(|a, b| (a.at, &a.key).cmp(&(b.at, &b.key)));
        let new: Vec<Draft> = kept.iter().skip(kept.len().saturating_sub(MAX_DRAFTS)).map(|d| Draft { text: cut(&d.text).to_string(), ..(*d).clone() }).collect();
        let went = self.kept.iter().any(|d| !new.contains(d));
        let changed = self.kept != new;
        self.kept = new;
        (changed, went)
    }

    /// Only the deletions still to be confirmed: what may be kept when drafts themselves may not.
    pub fn without_text(&self) -> Drafts {
        let server: Vec<Synced> = self.server.iter().filter(|s| s.deleted).cloned().collect();
        if server.is_empty() { Drafts::default() } else { Drafts { owner: self.owner.clone(), server, ..Default::default() } }
    }

    /// The saved drafts, when they are `owner`'s.
    pub fn for_owner(&self, owner: &str) -> Vec<&Draft> {
        let oldest = unix_now() - MAX_DRAFT_AGE_DAYS * 86_400;
        if self.owner == owner { self.items.iter().filter(|d| d.at >= oldest).collect() } else { vec![] }
    }
}

fn yes() -> bool {
    true
}

impl Default for Config {
    fn default() -> Self {
        Self { server: String::new(), username: String::new(), stay_signed_in: true, notifications: true, token_login: false, last_team: String::new(), last_channels: Default::default(), recent_searches: Vec::new(), recent_owner: String::new(), offline_user: String::new(), settings: Default::default(), drafts: Drafts::default(), last_check: 0, skipped_version: String::new(), update_seen: String::new(), name: String::new(), others: Vec::new() }
    }
}

/// Write `data` to `p` so that a crash never leaves half a file and nobody else can read it: parent folder 0700, temp file 0600, fsync, rename.
pub(crate) fn write_private(p: &Path, data: &[u8], durable: bool) -> io::Result<()> {
    use std::io::Write;
    if let Some(d) = p.parent() {
        let mut b = fs::DirBuilder::new();
        b.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        b.create(d)?;
        #[cfg(unix)]
        {
            // the folder may already exist from an earlier version with looser permissions; it is ours, so tighten it
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(d, fs::Permissions::from_mode(0o700));
        }
    }
    // per-process temp name (two instances must not clobber each other's), and `create_new` so a pre-planted file or symlink is refused
    let tmp = p.with_extension(format!("tmp{}", std::process::id()));
    let _ = fs::remove_file(&tmp);
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut f = opts.open(&tmp)?;
    // whatever fails from here on, the temp file (which holds the data) must not be left behind
    // `durable` (the sign-in file): flushed before the rename, so a power cut cannot leave an empty file. config.json skips the flush
    // (F_FULLFSYNC costs tens of ms on macOS and it is written from the UI thread); temp+rename keeps it whole after a crash of the app,
    // and a power cut can at worst lose the last few seconds of settings or an unsent draft.
    let done = f.write_all(data).and_then(|()| if durable { f.sync_all() } else { Ok(()) }).and_then(|()| fs::rename(&tmp, p));
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    done
}

/// Remove temp files that a crashed run left next to the settings (`config.tmp1234`, `session.tmp1234`), unless they are recent
/// (another running instance may be writing one right now).
fn remove_stale_temp_files(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let ours = name.starts_with("config.tmp") || name.starts_with("config.prev.tmp") || name.starts_with("session.tmp") || name.starts_with("forget.tmp");
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > std::time::Duration::from_secs(60));
        if ours && old {
            let _ = fs::remove_file(e.path());
        }
    }
}

fn path() -> Option<PathBuf> {
    crate::userdirs::config().map(|d| d.join("matterless").join("config.json"))
}

/// A development aid: `MATTERLESS_DEBUG=1` prints these to the terminal. No secrets, no addresses or text of messages.
pub fn debug(msg: impl FnOnce() -> String) {
    if std::env::var_os("MATTERLESS_DEBUG").is_some() {
        eprintln!("matterless: {}", msg());
    }
}

#[cfg(any(test, feature = "demo"))]
thread_local! {
    static DEMO: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Demo mode (`src/demo.rs`): the config is never read or written and nothing goes to the keychain. Per thread (the window's thread is the
/// only one that matters: demo mode starts no worker), so a test that switches it on does not affect the others. One-way: no way to switch it off.
#[cfg(any(test, feature = "demo"))]
pub fn set_demo() {
    DEMO.set(true);
}

pub fn demo() -> bool {
    #[cfg(any(test, feature = "demo"))]
    return DEMO.get();
    #[cfg(not(any(test, feature = "demo")))]
    false
}

impl Config {
    pub fn load() -> Self {
        // (a test run is never the user's app: it neither reads nor writes their settings file; tests use `load_from` and `save_to`)
        if demo() || cfg!(test) {
            return Self::default();
        }
        if let Some(d) = path().as_deref().and_then(Path::parent) {
            remove_stale_temp_files(d);
        }
        path().map(|p| Self::load_from(&p)).unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        if demo() || cfg!(test) {
            return Ok(());
        }
        let p = path().ok_or("no config folder on this system")?;
        self.save_to(&p).map_err(|e| format!("could not save settings: {e}"))
    }

    /// The file, or when it is missing, empty or damaged, the backup copy (`prev_path`), else the defaults.
    fn load_from(p: &Path) -> Self {
        let read = |p: &Path| fs::read_to_string(p).ok().filter(|s| !s.trim().is_empty()).and_then(|s| serde_json::from_str::<Self>(&s).ok());
        read(p).or_else(|| read(&prev_path(p))).unwrap_or_default()
    }

    fn save_to(&self, p: &Path) -> io::Result<()> {
        write_private(p, serde_json::to_string_pretty(self)?.as_bytes(), false)?;
        // A second copy for the day the file is damaged: server, name and settings, but never the drafts or searches (so that signing out,
        // which empties them, leaves nothing of them here). Only written when it differs; a failure is ignored.
        if let Ok(mut v) = serde_json::to_value(self) {
            v["drafts"] = serde_json::to_value(Drafts::default()).unwrap_or_default();
            v["recent_searches"] = serde_json::json!([]);
            v["recent_owner"] = serde_json::json!("");
            for o in v["others"].as_array_mut().into_iter().flatten() {
                o["drafts"] = serde_json::to_value(Drafts::default()).unwrap_or_default();
                o["recent_searches"] = serde_json::json!([]);
                o["recent_owner"] = serde_json::json!("");
            }
            if let Ok(bytes) = serde_json::to_string_pretty(&v) {
                let prev = prev_path(p);
                if fs::read(&prev).ok().as_deref() != Some(bytes.as_bytes()) {
                    let _ = write_private(&prev, bytes.as_bytes(), false);
                }
            }
        }
        Ok(())
    }
}

/// `config.json` -> `config.prev.json`.
fn prev_path(p: &Path) -> PathBuf {
    p.with_extension("prev.json")
}

/// Where a saved sign-in lives.
#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub enum Storage {
    /// The operating system's keychain (the normal, default place).
    Keychain,
    /// Nowhere: the app never reads, writes or deletes saved sign-ins (`MATTERLESS_NO_KEYCHAIN=1`). For keychain trouble.
    Off,
    /// An owner-only file in the settings folder (`MATTERLESS_TOKEN_FILE=1`). A development convenience: a rebuilt, unsigned
    /// development binary is a stranger to the keychain and would be asked about on every build. Any program running as the same
    /// user can read the file, which the keychain would not allow, so it is never the default and cannot be switched on from the UI.
    File,
}

pub fn storage() -> Storage {
    // A test run is never the user's app: it must not read, change or ask about their saved sign-ins (the integration tests sign in for real).
    if demo() || cfg!(test) {
        return Storage::Off;
    }
    storage_from(std::env::var_os("MATTERLESS_NO_KEYCHAIN").as_deref(), std::env::var_os("MATTERLESS_TOKEN_FILE").as_deref())
}

/// "Off" wins over "File": if you said never store anything, nothing is stored.
fn storage_from(no_keychain: Option<&std::ffi::OsStr>, token_file: Option<&std::ffi::OsStr>) -> Storage {
    let set = |v: Option<&std::ffi::OsStr>| v.is_some_and(|v| !v.is_empty() && v != "0");
    if set(no_keychain) {
        Storage::Off
    } else if set(token_file) {
        Storage::File
    } else {
        Storage::Keychain
    }
}

fn session_file() -> Option<PathBuf> {
    crate::userdirs::config().map(|d| d.join("matterless").join("session.json"))
}

type Sessions = std::collections::BTreeMap<String, String>;

/// A missing file is simply empty. A file that exists but cannot be read or parsed is an error: it is never silently replaced,
/// because that would throw away the other servers' sign-ins.
fn file_read(p: &Path) -> io::Result<Sessions> {
    match fs::read_to_string(p) {
        Ok(s) => serde_json::from_str(&s).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("{} is damaged ({e}); delete it to start over", p.display()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Sessions::new()),
        Err(e) => Err(e),
    }
}

fn file_get(p: &Path, server: &str) -> io::Result<Option<String>> {
    Ok(file_read(p)?.remove(server))
}

/// Held while the session file is read, changed and written back: a removal does that on a thread of its own.
static FILE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn file_set(p: &Path, server: &str, value: &str) -> io::Result<()> {
    let _held = lock(&FILE);
    let mut all = file_read(p)?;
    all.insert(server.to_string(), value.to_string());
    write_private(p, serde_json::to_string_pretty(&all)?.as_bytes(), true)
}

/// `only`: not when another value is there by now.
fn file_clear(p: &Path, server: &str, only: Option<&str>) -> io::Result<()> {
    let _held = lock(&FILE);
    let mut all = file_read(p)?;
    if !all.get(server).is_some_and(|v| only.is_none_or(|o| o == v)) {
        return Ok(());
    }
    all.remove(server);
    if all.is_empty() {
        return match fs::remove_file(p) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    write_private(p, serde_json::to_string_pretty(&all)?.as_bytes(), true)
}

/// The servers whose saved sign-in must go from the keychain, until the keychain says it is gone: the system may ask the user first, and
/// the app may quit with that question open. Addresses only, each with a number that tells one request from a later one. (The other
/// stores ask nobody, so their deletes are never left waiting.)
fn forget_file() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(p) = FORGET.with_borrow(Clone::clone) {
        return Some(p);
    }
    (storage() == Storage::Keychain).then(|| Some(crate::userdirs::config()?.join("matterless").join("forget.json")))?
}

#[cfg(test)]
thread_local! {
    /// The scratch file a test uses for `forget.json`. The keychain stays off (`storage`).
    pub static FORGET: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// The delete of a saved sign-in, noted on disk before the keychain is asked. Unanswered or refused, it is made again at the next start;
/// until then `token_get` finds nothing for that server.
pub struct Forget {
    file: Option<PathBuf>,
    server: String,
    mark: Option<String>,
}

impl Forget {
    /// `Err` with it when it could not be noted: the delete is still to be made now.
    pub fn ask(server: &str) -> (Self, Result<(), String>) {
        Self::ask_in(forget_file(), server)
    }

    fn ask_in(file: Option<PathBuf>, server: &str) -> (Self, Result<(), String>) {
        let mark = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()).to_string();
        let noted = file.as_deref().map_or(Ok(()), |p| file_set(p, server, &mark)).map_err(|e| format!("could not note that your saved sign-in is to be deleted, so answer the keychain's question before you quit: {e}"));
        (Self { file, server: server.to_string(), mark: Some(mark) }, noted)
    }

    /// What is still to be deleted for `server`, if anything: a sign-in saved over it is its end too.
    pub fn waiting(server: &str) -> Self {
        Self::waiting_in(forget_file(), server)
    }

    fn waiting_in(file: Option<PathBuf>, server: &str) -> Self {
        let mark = file.as_deref().and_then(|p| file_get(p, server).ok()?);
        Self { file, server: server.to_string(), mark }
    }

    /// `clear` is `token_clear`.
    pub fn run(self, clear: impl FnOnce(&str) -> Result<(), String>) -> Result<(), String> {
        clear(&self.server)?;
        self.done()
    }

    /// The entry is gone or replaced. A delete asked for since then still counts.
    pub fn done(self) -> Result<(), String> {
        let (Some(p), Some(mark)) = (&self.file, &self.mark) else { return Ok(()) };
        file_clear(p, &self.server, Some(mark)).map_err(|e| format!("could not note that your saved sign-in was changed: {e}"))
    }
}

/// The servers whose delete was not confirmed in an earlier run.
pub fn to_forget() -> Vec<String> {
    forget_file().and_then(|p| file_read(&p).ok()).unwrap_or_default().into_keys().collect()
}

/// An unreadable list is an error: the sign-in could be one that must not be used again.
fn unless_forgotten<T>(file: Option<&Path>, server: &str, get: impl FnOnce() -> Result<Option<T>, String>) -> Result<Option<T>, String> {
    match file.map_or(Ok(None), |p| file_get(p, server)) {
        Ok(None) => get(),
        Ok(Some(_)) => Ok(None),
        Err(e) => Err(format!("could not read which saved sign-ins to delete: {e}")),
    }
}

#[allow(clippy::disallowed_methods)] // every caller asks `storage` first
fn entry(server: &str) -> keyring::Result<keyring::Entry> {
    keyring::Entry::new("matterless", server)
}

/// What the keychain holds is `pat:<token>` or `tok:<token>`, so the kind of credential is stored together with the secret and the two
/// can never disagree. A bare value (saved by an earlier version) is a session token.
fn encode(token: &str, pat: bool) -> String {
    format!("{}:{token}", if pat { "pat" } else { "tok" })
}

fn decode(stored: &str) -> (String, bool) {
    match stored.split_once(':') {
        Some(("pat", t)) => (t.to_string(), true),
        Some(("tok", t)) => (t.to_string(), false),
        _ => (stored.to_string(), false),
    }
}

/// `Ok(None)` when nothing is saved, or it is to be deleted (`Forget`); `Err` when the keychain itself failed (locked, denied, unavailable).
/// On success: the token and whether it is a personal access token.
pub fn token_get(server: &str) -> Result<Option<(String, bool)>, String> {
    match storage() {
        Storage::Off => return Ok(None),
        Storage::File => {
            let Some(p) = session_file() else { return Ok(None) };
            return file_get(&p, server).map(|v| v.map(|v| decode(&v))).map_err(|e| format!("could not read your saved sign-in from the session file: {e}"));
        }
        Storage::Keychain => {}
    }
    unless_forgotten(forget_file().as_deref(), server, || match entry(server).and_then(|e| e.get_password()) {
        Ok(t) => Ok(Some(decode(&t))),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(format!("could not read your saved sign-in from the keychain: {e}")),
    })
}

pub fn token_set(server: &str, token: &str, pat: bool) -> Result<(), String> {
    match storage() {
        Storage::Off => return Ok(()),
        Storage::File => {
            let p = session_file().ok_or("no settings folder on this system")?;
            return file_set(&p, server, &encode(token, pat)).map_err(|e| format!("could not save your sign-in to the session file: {e}"));
        }
        Storage::Keychain => {}
    }
    entry(server).and_then(|e| e.set_password(&encode(token, pat))).map_err(|e| format!("could not save your sign-in to the keychain: {e}"))
}

/// A missing entry counts as success.
pub fn token_clear(server: &str) -> Result<(), String> {
    match storage() {
        Storage::Off => return Ok(()),
        Storage::File => {
            let p = session_file().ok_or("no settings folder on this system")?;
            return file_clear(&p, server, None).map_err(|e| format!("could not remove your saved sign-in from the session file: {e}"));
        }
        Storage::Keychain => {
            // A sign-in left in the development session file by an earlier run must not outlive a sign-out here. (Never the reverse.)
            if let Some(p) = session_file().filter(|p| p.exists()) {
                let _ = file_clear(&p, server, None);
            }
        }
    }
    match entry(server).and_then(|e| e.delete_credential()) {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(format!("could not remove your saved sign-in from the keychain: {e}")),
    }
}

/// The name of the key of the offline copies (`offline_key`) in the keychain; no server's, those are addresses.
const COPY_KEY: &str = "offline copy key";
pub const NO_KEY_PLACE: &str = "the key that encrypts them can only be kept in the keychain, which this run of the app does not use";

/// Only ever in the keychain: with the sign-in in a file, or nowhere, there is no key and so no copy.
fn copy_key<T>(what: &str, ask: impl FnOnce(keyring::Entry) -> keyring::Result<T>) -> Result<Option<T>, String> {
    if storage() != Storage::Keychain {
        return Err(NO_KEY_PLACE.into());
    }
    match entry(COPY_KEY).and_then(ask) {
        Ok(v) => Ok(Some(v)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(format!("could not {what} their key in the keychain: {e}")),
    }
}

pub fn copy_key_get() -> Result<Option<Vec<u8>>, String> {
    copy_key("read", |e| e.get_secret())
}

pub fn copy_key_set(key: &[u8]) -> Result<(), String> {
    copy_key("save", |e| e.set_secret(key)).map(drop)
}

/// A missing entry counts as success, and so does a keychain that is not used.
pub fn copy_key_clear() -> Result<(), String> {
    if storage() == Storage::Keychain { copy_key("delete", |e| e.delete_credential()).map(drop).map_err(|e| format!("Messages saved for reading offline: the app {e}. It tries again at the next start")) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A test run is not the user's app: whatever a test does, the real keychain is out of reach.
    #[test]
    fn a_test_run_never_reaches_the_keychain() {
        assert_eq!(storage(), Storage::Off);
        // nor their settings file: nothing is read, and a save writes nothing
        assert_eq!(serde_json::to_value(Config::load()).unwrap(), serde_json::to_value(Config::default()).unwrap());
        assert_eq!(Config::default().save(), Ok(()));
        assert_eq!(token_get("https://example.test"), Ok(None));
        assert!(forget_file().is_none() && to_forget().is_empty());
    }

    #[test]
    fn the_storage_switches_only_count_real_values_and_off_wins() {
        use std::ffi::OsStr;
        let s = |a: Option<&str>, b: Option<&str>| storage_from(a.map(OsStr::new), b.map(OsStr::new));
        assert_eq!(s(None, None), Storage::Keychain);
        assert_eq!(s(Some(""), Some("0")), Storage::Keychain);
        assert_eq!(s(Some("1"), None), Storage::Off);
        assert_eq!(s(None, Some("1")), Storage::File);
        assert_eq!(s(Some("yes"), Some("1")), Storage::Off); // "never store" beats "store in a file"
    }

    #[test]
    fn the_session_file_round_trips_per_server_and_is_private() {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("matterless-session-test-{}-{nanos}", std::process::id()));
        let file = dir.join("nested").join("session.json");
        assert_eq!(file_get(&file, "https://a").unwrap(), None); // missing file
        file_set(&file, "https://a", "tok:AAA").unwrap();
        file_set(&file, "https://b", "pat:BBB").unwrap();
        assert_eq!(file_get(&file, "https://a").unwrap().as_deref(), Some("tok:AAA"));
        assert_eq!(decode(&file_get(&file, "https://b").unwrap().unwrap()), ("BBB".to_string(), true));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(fs::metadata(file.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
        }
        file_clear(&file, "https://a", None).unwrap();
        assert_eq!(file_get(&file, "https://a").unwrap(), None);
        assert!(file_get(&file, "https://b").unwrap().is_some());
        file_clear(&file, "https://b", None).unwrap();
        assert!(!file.exists()); // nothing left: no empty file lying around
        file_clear(&file, "https://b", None).unwrap(); // clearing again is fine
        // a damaged file is reported, never silently replaced (that would lose the other servers' sign-ins)
        let bad = file.parent().unwrap().join("bad.json");
        fs::write(&bad, "not json").unwrap();
        assert!(file_get(&bad, "https://a").is_err());
        assert!(file_set(&bad, "https://a", "tok:X").is_err());
        assert_eq!(fs::read_to_string(&bad).unwrap(), "not json");
        // a pre-existing, looser folder is tightened
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let loose = dir.join("loose");
            fs::create_dir_all(&loose).unwrap();
            fs::set_permissions(&loose, fs::Permissions::from_mode(0o755)).unwrap();
            file_set(&loose.join("session.json"), "https://a", "tok:Z").unwrap();
            assert_eq!(fs::metadata(&loose).unwrap().permissions().mode() & 0o777, 0o700);
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_delete_nobody_answered_is_made_later_and_its_sign_in_never_used() {
        let d = crate::userdirs::temp().join("forget-test");
        let (p, a) = (d.join("matterless").join("forget.json"), "https://a.example");
        let file = || Some(p.clone());
        let saved = || unless_forgotten(Some(&p), a, || Ok(Some("token")));
        assert_eq!(saved(), Ok(Some("token")));
        // asked for, and the app quits, or the user says no: noted, with nothing secret, for the owner only
        drop(Forget::ask_in(file(), a));
        assert_eq!(saved(), Ok(None));
        assert!(Forget::ask_in(file(), a).0.run(|_| Err("denied".into())).is_err());
        assert_eq!(saved(), Ok(None));
        let text = fs::read_to_string(&p).unwrap();
        let noted: Sessions = serde_json::from_str(&text).unwrap();
        assert!(noted.len() == 1 && noted[a].parse::<u128>().is_ok(), "{text}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!((mode(&p), mode(p.parent().unwrap())), (0o600, 0o700));
        }
        // the next start makes it
        Forget::ask_in(file(), a).0.run(|s| { assert_eq!(s, a); Ok(()) }).unwrap();
        assert!(!p.exists() && saved() == Ok(Some("token")));
        // a new sign-in saved over it ends it, unless I signed out again before that was saved
        for again in [false, true] {
            drop(Forget::ask_in(file(), a));
            let save = Forget::waiting_in(file(), a);
            if again {
                drop(Forget::ask_in(file(), a));
            }
            save.done().unwrap();
            assert_eq!(saved().unwrap().is_none(), again);
        }
        // a sign-in that nothing was waiting for leaves a later delete alone
        fs::remove_file(&p).unwrap();
        let save = Forget::waiting_in(file(), a);
        drop(Forget::ask_in(file(), a));
        save.done().unwrap();
        assert_eq!(saved(), Ok(None));
        // unreadable: no sign-in is used
        fs::write(&p, "{").unwrap();
        assert!(saved().is_err() && Forget::ask_in(file(), a).1.is_err());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn keychain_value_carries_its_kind() {
        assert_eq!(decode(&encode("abc:def", true)), ("abc:def".to_string(), true));
        assert_eq!(decode(&encode("abc", false)), ("abc".to_string(), false));
        assert_eq!(decode("legacybare"), ("legacybare".to_string(), false)); // saved before the prefix existed
        assert_eq!(decode("pat:"), (String::new(), true));
    }

    #[test]
    fn config_round_trips_and_defaults_when_missing_or_corrupt() {
        let dir = std::env::temp_dir().join(format!("matterless-test-{}", std::process::id()));
        let file = dir.join("nested").join("config.json");
        assert_eq!(Config::load_from(&file), Config::default()); // missing file
        let c = Config { server: "https://chat.example.com".into(), username: "tj".into(), stay_signed_in: false, notifications: false, token_login: true, last_team: "t1".into(), last_channels: [("t1".to_string(), "c1".to_string())].into(), recent_searches: vec!["from:ann hi".into()], recent_owner: "s|u".into(), offline_user: "u1".into(), settings: crate::settings::Settings { theme: crate::settings::Theme::Light, sound: true, ..Default::default() }, drafts: Drafts { owner: "https://chat.example.com\nu1".into(), items: vec![Draft { key: "c:c1".into(), text: "half a thought\nsecond line".into(), at: 1_700_000_000, channel: String::new(), plain: true }], ..Default::default() }, last_check: 1_800_000_000, skipped_version: "0.5.0".into(), update_seen: "2026-12-21T10:00:00Z".into(), name: "Work".into(), others: vec![Profile { server: "https://other.example.com".into(), ..Default::default() }] };
        c.save_to(&file).unwrap();
        assert_eq!(Config::load_from(&file), c);
        // a config written before notifications existed still loads, with alerts on
        fs::write(&file, r#"{"server":"https://x","username":"u","stay_signed_in":true}"#).unwrap();
        assert!(Config::load_from(&file).notifications);
        assert!(!Config::load_from(&file).token_login);
        assert_eq!(Config::load_from(&file).drafts, Drafts::default()); // and without drafts
        assert_eq!(Config::load_from(&file).settings, Default::default());
        // a setting this version does not know (written by a newer one), or a garbage settings object, must not lose the sign-in details
        for bad in [r#""settings":{"theme":"Purple"}"#, r#""settings":"garbage""#, r#""settings":{"sound":"loud"}"#] {
            fs::write(&file, format!(r#"{{"server":"https://x","username":"u","stay_signed_in":true,"last_team":"t9",{bad}}}"#)).unwrap();
            let c = Config::load_from(&file);
            assert!(c.server == "https://x" && c.username == "u" && c.last_team == "t9", "{bad}");
        }
        fs::write(&file, "not json").unwrap();
        let _ = fs::remove_file(prev_path(&file)); // (no backup copy: defaults)
        assert_eq!(Config::load_from(&file), Config::default()); // corrupt file
        let _ = fs::remove_dir_all(dir);
    }

    fn live<'a>(v: &[(&str, &'a str)]) -> Vec<(String, &'a str)> {
        v.iter().map(|(k, t)| (k.to_string(), *t)).collect()
    }

    #[test]
    fn drafts_follow_the_boxes_and_stay_bounded() {
        let mut d = Drafts::default();
        assert!(!d.update("", &[])); // nothing to do
        assert!(d.update("o1", &live(&[("c:a", "hello"), ("t:r", "reply"), ("c:blank", "  \n ")])));
        assert_eq!(d.items.iter().map(|x| x.key.as_str()).collect::<Vec<_>>(), ["c:a", "t:r"]); // a blank box is no draft
        assert!(!d.update("o1", &live(&[("c:a", "hello"), ("t:r", "reply")]))); // unchanged: nothing to write
        // an edited draft moves to the newest end
        assert!(d.update("o1", &live(&[("c:a", "hello again"), ("t:r", "reply")])));
        assert_eq!(d.items.iter().map(|x| x.key.as_str()).collect::<Vec<_>>(), ["t:r", "c:a"]);
        // emptied or sent: gone
        assert!(d.update("o1", &live(&[("c:a", "hello again"), ("t:r", "")])));
        assert_eq!(d.items.len(), 1);
        assert!(d.update("o1", &[]));
        assert!(d.items.is_empty());
        // at most 50, the oldest dropped
        let many: Vec<(String, String)> = (0..60).map(|i| (format!("c:{i}"), format!("text {i}"))).collect();
        let l: Vec<(String, &str)> = many.iter().map(|(k, t)| (k.clone(), t.as_str())).collect();
        assert!(d.update("o1", &l));
        assert_eq!(d.items.len(), MAX_DRAFTS);
        assert_eq!(d.items[0].key, "c:10");
        assert_eq!(d.items.last().unwrap().key, "c:59");
        assert!(!d.update("o1", &l), "a second look at the same boxes must change nothing");
        assert_eq!(d.items[0].key, "c:10");
        // each at most 64 KiB, cut on a character boundary
        let long = format!("a{}", "é".repeat(MAX_DRAFT_BYTES));
        let mut d = Drafts::default();
        d.update("o", &[("c:x".to_string(), long.as_str())]);
        assert_eq!(d.items[0].text.len(), MAX_DRAFT_BYTES - 1);
        assert!(!d.update("o", &[("c:x".to_string(), long.as_str())])); // the same long text is not "changed" every frame
    }

    #[test]
    fn drafts_belong_to_one_user_on_one_server() {
        let mut d = Drafts::default();
        d.update("https://a\nu1", &live(&[("c:1", "mine")]));
        assert_eq!(d.for_owner("https://a\nu1").len(), 1);
        d.items[0].at = 1; // untouched for years: not restored
        assert!(d.for_owner("https://a\nu1").is_empty());
        d.items[0].at = unix_now();
        assert!(d.for_owner("https://a\nu2").is_empty());
        assert!(d.for_owner("https://b\nu1").is_empty());
        // someone else signs in: their start is empty and the earlier drafts are gone
        assert!(d.update("https://a\nu2", &live(&[])));
        assert!(d.items.is_empty());
    }

    #[test]
    fn a_damaged_config_falls_back_to_the_backup_copy_without_drafts() {
        let dir = std::env::temp_dir().join(format!("matterless-prev-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.json");
        let mut c = Config { server: "https://chat.example.com".into(), username: "tj".into(), recent_searches: vec!["secret".into()], recent_owner: "o".into(), ..Config::default() };
        c.drafts.update("o", &[("c:1".to_string(), "private words")]);
        c.save_to(&p).unwrap();
        assert!(fs::read_to_string(&p).unwrap().contains("private words"));
        let backup = fs::read_to_string(prev_path(&p)).unwrap();
        assert!(!backup.contains("private words") && !backup.contains("secret"), "{backup}");
        for damage in [&b""[..], b"  \n", b"{ not json", b"[1,2]"] {
            fs::write(&p, damage).unwrap();
            let l = Config::load_from(&p);
            assert_eq!((l.server.as_str(), l.username.as_str()), ("https://chat.example.com", "tj"));
            assert!(l.drafts.items.is_empty() && l.recent_searches.is_empty());
        }
        fs::remove_file(&p).unwrap();
        assert_eq!(Config::load_from(&p).server, "https://chat.example.com"); // missing file: the copy too
        fs::remove_file(prev_path(&p)).unwrap();
        assert_eq!(Config::load_from(&p), Config::default()); // nothing at all: defaults
        // a bad value for one setting does not reset the rest of the file
        fs::write(&p, r#"{"server":"s","username":"u","stay_signed_in":true,"settings":{"theme":"Light","sound":true,"ask_before_direct_pictures":"banana"},"last_team":"t1"}"#).unwrap();
        let l = Config::load_from(&p);
        assert!((l.server.as_str(), l.last_team.as_str()) == ("s", "t1"), "{l:?}");
        assert!(l.settings.theme == crate::settings::Theme::Light && l.settings.sound && !l.settings.ask_before_direct_pictures);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_backup_copy_has_no_drafts_or_searches_of_any_server() {
        let dir = std::env::temp_dir().join(format!("matterless-others-{}", std::process::id()));
        let file = dir.join("config.json");
        let mut drafts = Drafts { owner: "o".into(), ..Default::default() };
        drafts.update("o", &[("c:1".into(), "unsent words")]);
        let other = Profile { server: "https://b".into(), drafts, recent_searches: vec!["looked for".into()], recent_owner: "b|u".into(), ..Default::default() };
        Config { server: "https://a".into(), others: vec![other], ..Default::default() }.save_to(&file).unwrap();
        let prev = fs::read_to_string(prev_path(&file)).unwrap();
        assert!(prev.contains("https://b") && !prev.contains("unsent words") && !prev.contains("looked for") && !prev.contains("b|u"), "{prev}");
        assert!(fs::read_to_string(&file).unwrap().contains("unsent words"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn debug_output_never_shows_draft_text() {
        let mut d = Drafts::default();
        d.update("o", &live(&[("c:1", "my secret plan")]));
        let shown = format!("{d:?} {:?} {:?}", d.items[0], Config { drafts: d.clone(), ..Config::default() });
        assert!(!shown.contains("secret") && shown.contains("14 characters"), "{shown}");
    }

    #[test]
    fn a_failed_write_leaves_no_temp_file_and_stale_ones_are_removed() {
        let dir = std::env::temp_dir().join(format!("matterless-tmp-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("config.json");
        fs::create_dir(&target).unwrap(); // a rename onto a directory fails
        assert!(write_private(&target, b"secret", true).is_err());
        let left: Vec<_> = fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(left, ["config.json"], "temp file left behind: {left:?}");
        // stale temp files go, recent ones (a running instance) and other files stay
        let old = dir.join("config.tmp999999");
        let recent = dir.join("config.tmp888888");
        let other = dir.join("notes.txt");
        for f in [&old, &recent, &other] {
            fs::write(f, "x").unwrap();
        }
        fs::File::options().write(true).open(&old).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600)).unwrap();
        remove_stale_temp_files(&dir);
        assert!(!old.exists() && recent.exists() && other.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn drafts_are_saved_in_the_private_settings_file() {
        let dir = std::env::temp_dir().join(format!("matterless-drafts-{}", std::process::id()));
        let file = dir.join("config.json");
        let mut c = Config::default();
        c.drafts.update("o", &live(&[("c:1", "secret plans")]));
        c.save_to(&file).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(Config::load_from(&file).drafts.items[0].text, "secret plans");
        let _ = fs::remove_dir_all(dir);
    }
}
