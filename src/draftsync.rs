// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Drafts shared with the server (and so with my other devices). The text stays where it always was (see `drafts`); this module remembers
//! what the server holds for each key (`c:<channel>` / `t:<root>`) and brings the two together. A difference on one side only travels to
//! the other. When both changed, the box keeps my text and the other one is added below it: text is never thrown away.
//! Burn-on-read text is never sent, and a server copy made before the switch was turned on is deleted.
//! shortcut: no attachments, they would have to be downloaded and re-uploaded; when someone needs it.
//! (This module is a child of the crate root, so it can reach `App`'s private fields.)

use super::*;
use priority::{Prio, SendOpts};
use serde_json::Value;

/// One draft as written to or read from the server.
#[derive(Clone, Default, PartialEq)]
pub struct Remote {
    pub text: String,
    pub prio: Prio,
    /// Files another device attached: not shown here, but sent back so that editing the text does not drop them.
    pub files: Vec<String>,
}

/// The server's copy of one draft, as last known.
#[derive(Clone, Default, PartialEq)]
pub struct Base {
    /// `hash` of its text (only this survives a restart).
    pub text: u64,
    pub prio: Prio,
    pub files: Vec<String>,
}

impl From<&Remote> for Base {
    fn from(r: &Remote) -> Base {
        Base { text: hash(&r.text), prio: r.prio, files: r.files.clone() }
    }
}

/// FNV-1a: it is written to disk, so it must not change between builds (`DefaultHasher` may).
fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

/// One draft as the server sends it.
#[derive(Clone)]
pub struct ServerDraft {
    pub channel: String,
    /// Empty for the channel's own box.
    pub root: String,
    pub copy: Remote,
    /// Written as burn-on-read elsewhere: it must never turn into a plain message here.
    pub burn: bool,
}

/// Longest server draft taken (bytes); a longer one is left alone rather than cut.
const MAX_BYTES: usize = 262_144;
/// Most drafts read from one answer.
pub const MAX_LIST: usize = 500;
/// A changed draft is sent after this long without another change (seconds); an emptied one at once.
const DEBOUNCE: f64 = 2.0;
/// The wait after a failed list request.
const RETRY: f64 = 60.0;
/// A delete that failed is tried again after this long (other writes wait for the next change or reconnect).
const RETRY_DELETE: f64 = 30.0;
/// Most server copies noted on disk.
const MAX_NOTES: usize = 200;
/// Writes out at once (the open boxes and burn-on-read deletes go whatever this says); the rest wait for an answer.
const MAX_WRITES: usize = 4;
/// Most draft text held for the boxes (bytes): a server draft that would grow it past this is left on the server.
/// shortcut: a fixed total, drafts past it are not shown here; page them in if anyone has that much unsent.
const MAX_TOTAL: usize = 4 << 20;

impl ServerDraft {
    pub fn key(&self) -> String {
        if self.root.is_empty() { format!("c:{}", self.channel) } else { format!("t:{}", self.root) }
    }

    /// Server data is hostile: odd ids, no text or an oversized text give nothing.
    pub fn parse(v: &Value) -> Option<ServerDraft> {
        let channel = safe_id(v["channel_id"].as_str()?).ok()?.to_string();
        let root = v["root_id"].as_str().unwrap_or("");
        if !root.is_empty() && safe_id(root).is_err() {
            return None;
        }
        let text = v["message"].as_str().filter(|t| !t.trim().is_empty() && t.len() <= MAX_BYTES)?.to_string();
        let files = v["file_ids"].as_array().into_iter().flatten().filter_map(|f| safe_id(f.as_str()?).ok().map(String::from)).take(10).collect();
        let prio = Prio::from_json(&v["priority"]).unwrap_or_default();
        Some(ServerDraft { channel, root: root.to_string(), copy: Remote { text, prio, files }, burn: v["type"] == "burn_on_read" })
    }
}

/// What is known about the server's drafts. Reset with the session.
#[derive(Default)]
pub struct SyncState {
    /// What the server holds, as far as known.
    pub base: HashMap<String, Base>,
    /// The channel of each thread draft, by root id (a root id alone does not say).
    pub threads: HashMap<String, String>,
    /// Changed and waiting for the pause: what to send and since when.
    waiting: HashMap<String, (Remote, f64)>,
    /// A write is out (one per key, so two can never overtake each other).
    busy: HashSet<String>,
    /// Writes that failed (the text, `None` for a delete) and when to try again (never, for a text).
    refused: HashMap<String, (Option<String>, f64)>,
    /// The connection came back while the list was being read: read it again.
    again: bool,
    /// The channels that had burn-on-read on: when one loses it, the list is read again before anything is written there.
    burning: HashSet<String>,
    pub prefs_retry_at: Option<f64>,
    /// Keys nothing is written over. `true`: theirs is a plain draft held back here, which turning burn-on-read on still deletes;
    /// `false`: it is burn-on-read, written elsewhere.
    foreign: HashMap<String, bool>,
    /// The ones of `foreign` held because theirs and mine are too long for one box: merged once mine leaves room.
    long: HashMap<String, ServerDraft>,
    /// Keys written or changed by an event while the list was being read: the list's word on them is old.
    touched: HashSet<String>,
    /// The team whose drafts were read; nothing is written before (my old copy could overwrite a newer one).
    team: Option<String>,
    fetching: bool,
    retry_at: f64,
    /// Whether I turned sync off on the account is only known once my preferences are in.
    pub prefs_known: bool,
    /// Something changed: look at the drafts again.
    pub dirty: bool,
    /// Which drafts to look at: these keys, the open boxes (now and at the last look), or `all` of them.
    check: HashSet<String>,
    open: Vec<String>,
    all: bool,
}

/// Seconds until a waiting draft can be written: one whose pause is over counts only while there is room for it.
fn next_wake(since: impl Iterator<Item = f64>, now: f64, room: bool) -> Option<f64> {
    since.map(|s| (s + DEBOUNCE - now).max(0.0)).filter(|left| *left > 0.0 || room).reduce(f64::min)
}

/// My text and theirs, both changed: the longer one if it holds the other. If theirs is the last copy seen (`seen`, its hash) typed
/// further, it takes that copy's place at the end of mine. Else both (mine first).
/// shortcut: with both devices typing on (text added here after their copy, or theirs not yet seen), text can still repeat; never lost.
/// shortcut: an earlier copy of more than 200 lines is not looked for and is repeated; keep its length in `Base` if that shows up.
fn merge(mine: &str, theirs: &str, seen: Option<u64>) -> String {
    let grown = |(at, _): &(usize, &str)| {
        let old = &mine[at + 1..];
        theirs.starts_with(old) && seen == Some(hash(old))
    };
    if mine.contains(theirs) {
        mine.to_string()
    } else if theirs.contains(mine) {
        theirs.to_string()
    } else if let Some((at, _)) = mine.rmatch_indices('\n').take(200).find(grown) {
        format!("{}{theirs}", &mine[..=at])
    } else {
        format!("{mine}\n{theirs}")
    }
}

impl App {
    fn draft_sync_on(&self) -> bool {
        self.logged_in && self.caps.sync_drafts && self.dsync.prefs_known && !self.settings.local_drafts_only && !self.my_id().is_empty()
    }

    fn box_text(&self, key: &str) -> &str {
        let (kind, id) = key.split_at(2.min(key.len()));
        let text = if kind == "c:" {
            if self.current.as_deref() == Some(id) { Some(&self.draft) } else { self.drafts.get(id) }
        } else {
            self.thread.as_ref().filter(|t| t.root == id).map(|t| &t.draft).or_else(|| self.thread_drafts.get(id))
        };
        text.map_or("", |t| if t.trim().is_empty() { "" } else { t.as_str() })
    }

    fn set_box(&mut self, key: &str, text: String) {
        let (kind, id) = key.split_at(2.min(key.len()));
        let open = if kind == "c:" {
            (self.current.as_deref() == Some(id)).then_some(&mut self.draft)
        } else {
            self.thread.as_mut().filter(|t| t.root == id).map(|t| &mut t.draft)
        };
        match open {
            Some(d) => *d = text,
            None => {
                let map = if kind == "c:" { &mut self.drafts } else { &mut self.thread_drafts };
                if text.is_empty() {
                    map.remove(id);
                } else {
                    map.insert(id.to_string(), text);
                }
            }
        }
    }

    /// Whether putting `new` in the box holding `mine` would take the draft text past `MAX_TOTAL`. Then the server's copy stays there and
    /// nothing is written over it.
    fn over_total(&mut self, key: &str, mine: &str, new: &str) -> bool {
        let held = || self.drafts.values().chain(self.thread_drafts.values()).chain(self.thread.as_ref().map(|t| &t.draft)).chain([&self.draft]).map(String::len).sum::<usize>();
        let over = new.len() > mine.len() && held() + new.len() - mine.len() > MAX_TOTAL;
        if over {
            self.dsync.foreign.insert(key.to_string(), true);
            self.status = "Too much draft text: some drafts from your other devices are not shown here.".into();
        }
        over
    }

    pub(crate) fn key_channel(&self, key: &str) -> Option<String> {
        if let Some(c) = key.strip_prefix("c:") {
            return Some(c.to_string());
        }
        let root = key.strip_prefix("t:")?;
        self.thread.as_ref().filter(|t| t.root == root).map(|t| t.channel.clone()).or_else(|| self.dsync.threads.get(root).cloned())
    }

    fn burns(&self, key: &str) -> bool {
        key.strip_prefix("c:").is_some_and(|c| self.send.burn_channels().any(|b| b == c))
    }

    /// The priority that goes with a channel's draft (thread replies have none).
    fn box_prio(&self, key: &str) -> Prio {
        let Some(c) = key.strip_prefix("c:") else { return Prio::default() };
        if self.send.opts.channel == c { self.send.opts.prio } else { self.send.kept.get(c).map_or_else(Prio::default, |o| o.prio) }
    }

    fn set_prio(&mut self, key: &str, prio: Prio) {
        let Some(c) = key.strip_prefix("c:") else { return };
        if self.send.opts.channel == c {
            self.send.opts.prio = prio;
        } else if prio.is_set() || self.send.kept.contains_key(c) {
            self.send.kept.entry(c.to_string()).or_insert_with(|| SendOpts { channel: c.to_string(), ..Default::default() }).prio = prio;
        }
    }

    /// Take the server's word about one draft (`None`: it is gone there).
    fn take_remote(&mut self, key: String, theirs: Option<ServerDraft>) {
        if self.burns(&key) {
            return; // nothing from elsewhere goes into a burn-on-read box, and nothing in it is compared
        }
        self.dsync.long.remove(&key); // newer word than the one held back
        self.dsync.dirty = true;
        self.dsync.check.insert(key.clone());
        self.drafts_fp = None; // the saved copy notes what the server holds
        let base = self.dsync.base.get(&key).cloned();
        let mine = self.box_text(&key).to_string();
        let unchanged = base.as_ref().map_or(mine.is_empty(), |b| b.text == hash(&mine));
        let Some(theirs) = theirs else {
            self.dsync.foreign.remove(&key);
            if self.dsync.base.remove(&key).is_some() && unchanged && !mine.is_empty() {
                self.set_box(&key, String::new()); // sent or deleted elsewhere
                self.set_prio(&key, Prio::default());
            }
            return;
        };
        if theirs.burn {
            self.dsync.base.remove(&key);
            self.dsync.foreign.insert(key, false);
            return;
        }
        self.dsync.foreign.remove(&key);
        if !theirs.root.is_empty() {
            self.dsync.threads.insert(theirs.root.clone(), theirs.channel.clone());
        }
        let c = &theirs.copy;
        let prio_unchanged = self.box_prio(&key) == base.as_ref().map_or_else(Prio::default, |b| b.prio);
        let server_unchanged = base.as_ref().is_some_and(|b| b.text == hash(&c.text));
        if c.text != mine {
            if unchanged {
                if self.over_total(&key, &mine, &c.text) {
                    return;
                }
                self.set_box(&key, c.text.clone());
            } else if !server_unchanged {
                let both = merge(&mine, &c.text, base.as_ref().map(|b| b.text));
                if both != mine && both.len() > MAX_BYTES {
                    // mine stays here, theirs stays there: nothing is written over it
                    self.dsync.foreign.insert(key.clone(), true);
                    self.dsync.long.insert(key, theirs);
                    self.status = "A draft was also changed on another device. Both are too long for one box: this one is not synced.".into();
                    return;
                }
                if self.over_total(&key, &mine, &both) {
                    return;
                }
                if both != mine && !mine.is_empty() {
                    self.status = "A draft was also changed on another device: both texts are in the message box.".into();
                }
                self.set_box(&key, both);
            }
        }
        if prio_unchanged && !self.box_text(&key).is_empty() {
            self.set_prio(&key, c.prio);
        }
        self.dsync.base.insert(key, Base::from(c));
    }

    pub(crate) fn on_draft_live(&mut self, deleted: bool, d: ServerDraft) {
        if !self.draft_sync_on() || !self.channels.iter().any(|c| c.id == d.channel) {
            return; // another team's: read when that team is opened
        }
        let key = d.key();
        self.dsync.touched.insert(key.clone());
        self.take_remote(key, (!deleted).then_some(d));
    }

    pub(crate) fn on_drafts_fetched(&mut self, team: String, result: Result<Vec<ServerDraft>, String>) {
        self.dsync.fetching = false;
        if std::mem::take(&mut self.dsync.again) {
            return; // older than the reconnect: the next tick reads again
        }
        let Ok(list) = result else {
            self.dsync.retry_at = self.now + RETRY; // quiet: the drafts are safe here
            return;
        };
        if !self.draft_sync_on() || self.team_id() != Some(team.as_str()) {
            return;
        }
        let complete = list.len() < MAX_LIST;
        let mut seen = HashSet::new();
        for d in list {
            let key = d.key();
            if self.channels.iter().any(|c| c.id == d.channel) && seen.insert(key.clone()) && !self.dsync.touched.contains(&key) {
                self.take_remote(key, Some(d));
            }
        }
        // what was in step with the server and is not in its list any more was sent or deleted elsewhere
        let gone: Vec<String> = self.dsync.base.keys().filter(|k| complete && !seen.contains(*k) && !self.dsync.touched.contains(*k) && self.key_channel(k).is_some_and(|c| self.channels.iter().any(|x| x.id == c))).cloned().collect();
        for key in gone {
            self.take_remote(key, None);
        }
        self.dsync.team = Some(team);
        (self.dsync.dirty, self.dsync.all) = (true, true);
    }

    pub(crate) fn on_draft_saved(&mut self, key: String, sent: Option<Remote>, error: Option<String>) {
        if !self.dsync.busy.remove(&key) {
            return; // not ours (a session that ended)
        }
        self.dsync.dirty = true;
        self.dsync.check.insert(key.clone());
        self.drafts_fp = None;
        match error {
            Some(_) => {
                let at = if sent.is_none() { self.now + RETRY_DELETE } else { f64::INFINITY };
                if sent.is_none() {
                    self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(RETRY_DELETE + 0.5));
                }
                self.dsync.refused.insert(key, (sent.map(|s| s.text), at));
            }
            None => {
                self.dsync.refused.remove(&key);
                if sent.is_none() && self.burns(&key) {
                    // the held-back copy is gone too: nothing to merge when burn-on-read goes off
                    self.dsync.foreign.remove(&key);
                    self.dsync.long.remove(&key);
                }
                match sent {
                    Some(s) => drop(self.dsync.base.insert(key, Base::from(&s))),
                    None => drop(self.dsync.base.remove(&key)),
                }
            }
        }
    }

    /// The connection came back: events may have been missed.
    pub(crate) fn drafts_stale(&mut self) {
        (self.dsync.team, self.dsync.retry_at, self.dsync.again) = (None, 0.0, self.dsync.fetching);
    }

    /// Once a frame: read the team's drafts when due, and send what differs. Cheap when nothing changed.
    pub(crate) fn draft_sync_tick(&mut self) {
        if self.logged_in && !self.dsync.prefs_known && self.dsync.prefs_retry_at.is_some_and(|t| self.now >= t) {
            self.dsync.prefs_retry_at = None;
            self.load_prefs();
        }
        if !self.draft_sync_on() {
            self.dsync.team = None; // switched on again: read first
            return;
        }
        if self.dsync.dirty {
            let burning: HashSet<String> = self.send.burn_channels().map(String::from).collect();
            if self.dsync.burning.difference(&burning).next().is_some() {
                self.drafts_stale(); // another device may have written meanwhile
            }
            self.dsync.check.extend(self.dsync.burning.symmetric_difference(&burning).map(|c| format!("c:{c}")));
            self.dsync.burning = burning;
        }
        let Some(team) = self.team_id() else { return };
        let team_read = self.dsync.team.as_deref() == Some(team);
        if !team_read && !self.dsync.fetching && self.dsync.busy.is_empty() && self.now >= self.dsync.retry_at && !self.channels.is_empty() {
            let team = team.to_string();
            self.dsync.fetching = true;
            self.dsync.touched.clear();
            self.dsync.refused.clear();
            self.dsync.foreign.clear(); // the list says which are still there
            self.dsync.long.clear();
            self.cmd(Cmd::DraftsFetch(team));
            return;
        }
        let due = self.dsync.refused.values().any(|(_, at)| self.now >= *at);
        if !std::mem::take(&mut self.dsync.dirty) && self.dsync.waiting.is_empty() && !due {
            return;
        }
        // sent or shortened since it was held back: there may be room for theirs now
        let fits: Vec<String> = self.dsync.long.iter().filter(|(k, d)| !self.burns(k) && self.box_text(k).len() + d.copy.text.len() < MAX_BYTES).map(|(k, _)| k.clone()).collect();
        for key in fits {
            if let Some(d) = self.dsync.long.remove(&key) {
                self.take_remote(key, Some(d));
            }
        }
        if let Some(th) = &self.thread {
            self.dsync.threads.insert(th.root.clone(), th.channel.clone());
        }
        // only what can have changed is looked at: comparing every draft on every frame cost too much
        let now = self.now;
        let open: Vec<String> = self.current.iter().map(|c| format!("c:{c}")).chain(self.thread.iter().map(|t| format!("t:{}", t.root))).collect();
        let mut keys = std::mem::take(&mut self.dsync.check);
        keys.extend(std::mem::replace(&mut self.dsync.open, open.clone()));
        keys.extend(open.iter().cloned());
        keys.extend(self.drafts.take_changed().into_iter().map(|c| format!("c:{c}")));
        keys.extend(self.thread_drafts.take_changed().into_iter().map(|r| format!("t:{r}")));
        if std::mem::take(&mut self.dsync.all) {
            keys.extend(self.dsync.base.keys().cloned());
            keys.extend(self.drafts.keys().map(|c| format!("c:{c}")));
            keys.extend(self.thread_drafts.keys().map(|r| format!("t:{r}")));
        }
        keys.extend(self.dsync.refused.iter().filter(|(_, (_, at))| now >= *at).map(|(k, _)| k.clone()));
        let room = MAX_WRITES.saturating_sub(self.dsync.busy.len());
        keys.extend(self.dsync.waiting.iter().filter(|(_, (_, since))| since + DEBOUNCE - now <= 0.0).take(room).map(|(k, _)| k.clone()));
        for key in keys {
            let base = self.dsync.base.get(&key);
            let burn = self.burns(&key);
            let text = if burn { "" } else { self.box_text(&key) };
            let prio = if text.is_empty() { Prio::default() } else { self.box_prio(&key) };
            // held back here, but on the server: burn-on-read takes it away like any other
            let kept_back = burn && self.dsync.foreign.get(&key) == Some(&true);
            let same = !kept_back && base.map_or(text.is_empty(), |b| b.text == hash(text) && b.prio == prio);
            // turning burn-on-read on takes the server's copy away even before the list is read
            let held = !(team_read || burn) || self.dsync.busy.contains(&key) || (self.dsync.foreign.contains_key(&key) && !kept_back);
            let refused = self.dsync.refused.get(&key).is_some_and(|(r, at)| r.as_deref().unwrap_or("") == text && now < *at);
            // the pause counts from the last change: only a new text starts it again, and is copied
            let files = base.map_or(&[][..], |b| b.files.as_slice());
            let changed = !(same || held || refused) && !self.dsync.waiting.get(&key).is_some_and(|(w, _)| w.text == text && w.prio == prio && w.files == files);
            let new = changed.then(|| Remote { text: text.to_string(), prio, files: files.to_vec() });
            if same {
                self.dsync.refused.remove(&key);
            }
            if same || held || refused {
                self.dsync.waiting.remove(&key);
                continue;
            }
            let Some(channel) = self.key_channel(&key).filter(|c| self.channels.iter().any(|x| x.id == *c)) else {
                self.dsync.waiting.remove(&key); // another team: written when it is open
                self.dsync.refused.remove(&key);
                continue;
            };
            if let Some(want) = new {
                let since = if want.text.is_empty() { f64::NEG_INFINITY } else { now }; // a delete does not wait for the pause
                self.dsync.waiting.insert(key.clone(), (want, since));
            }
            let full = self.dsync.busy.len() >= MAX_WRITES && !burn && !open.contains(&key);
            if full || self.dsync.waiting.get(&key).is_none_or(|(_, since)| since + DEBOUNCE - now > 0.0) {
                continue;
            }
            let Some((want, _)) = self.dsync.waiting.remove(&key) else { continue };
            self.dsync.busy.insert(key.clone());
            self.dsync.refused.remove(&key);
            let root = key.strip_prefix("t:").unwrap_or("").to_string();
            let draft = (!want.text.is_empty()).then_some(want);
            self.cmd(Cmd::DraftSave { key, channel, root, draft });
        }
        // wake when the next pause ends; with no room left, an answer wakes us
        let room = self.dsync.busy.len() < MAX_WRITES;
        if let Some(wait) = next_wake(self.dsync.waiting.values().map(|(_, since)| *since), now, room) {
            self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
    }

    /// What to note on disk about the server's copies, so that after a restart an old text here is not mistaken for a new one and a
    /// deletion that was not confirmed is still made. `deleted_only`: drafts are not being saved.
    pub(crate) fn server_copies(&self, deleted_only: bool) -> Vec<store::Synced> {
        let mut notes: Vec<store::Synced> = self
            .dsync
            .base
            .iter()
            .map(|(key, b)| {
                let channel = key.strip_prefix("t:").and_then(|r| self.dsync.threads.get(r)).cloned().unwrap_or_default();
                store::Synced { key: key.clone(), channel, hash: b.text, deleted: self.burns(key) || self.box_text(key).is_empty() }
            })
            .filter(|n| n.deleted || !deleted_only)
            .collect();
        notes.sort_by(|a, b| (!a.deleted, &a.key).cmp(&(!b.deleted, &b.key)));
        notes.truncate(MAX_NOTES);
        notes
    }

    /// The other half, at sign-in. A copy counts again when its text is restored with it, or when it is a deletion still to be made.
    /// Text that was cut when saved, or saved for a message that failed to send, is not compared with the server's copy.
    pub(crate) fn restore_server_copies(&mut self, saved: &[store::Draft]) {
        for n in self.draft_store.server.iter().take(MAX_NOTES) {
            let Some(id) = n.key.strip_prefix("c:").or_else(|| n.key.strip_prefix("t:")).filter(|id| safe_id(id).is_ok()) else { continue };
            let text = saved.iter().find(|d| d.key == n.key);
            let counts = if n.deleted { text.is_none() } else { text.is_some_and(|d| d.text.chars().count() < store::MAX_DRAFT_CHARS) };
            if !counts {
                continue;
            }
            if n.key.starts_with("t:") {
                if safe_id(&n.channel).is_err() {
                    continue;
                }
                self.dsync.threads.insert(id.to_string(), n.channel.clone());
            }
            self.dsync.base.insert(n.key.clone(), Base { text: n.hash, ..Default::default() });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: &str = "c-engineering";

    /// An app with sync on and the team's (empty) list already read; returns the commands it sends.
    fn app() -> (App, std::sync::mpsc::Receiver<Cmd>) {
        let mut app = App::new(egui::Context::default(), Default::default(), Some(demo::Run::for_scene("main")));
        app.me = Some(demo::me());
        (*app.channels, app.teams, app.team) = (demo::channels(), demo::teams(), 0);
        (app.logged_in, app.stay, app.server) = (true, true, "https://x.test".into());
        (app.caps.sync_drafts, app.dsync.prefs_known) = (true, true);
        app.open_channel(C.into());
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        app.draft_sync_tick();
        assert!(matches!(rx.try_recv(), Ok(Cmd::DraftsFetch(_))));
        let team = app.team_id().unwrap().to_string();
        app.on_drafts_fetched(team, Ok(vec![]));
        (app, rx)
    }

    fn step(app: &mut App, later: f64) {
        app.now += later;
        app.sync_drafts();
        app.dsync.dirty = true;
        app.draft_sync_tick();
    }

    /// The writes asked for: (key, text or None for a delete).
    fn writes(rx: &std::sync::mpsc::Receiver<Cmd>) -> Vec<(String, Option<String>)> {
        rx.try_iter().filter_map(|c| match c { Cmd::DraftSave { key, draft, .. } => Some((key, draft.map(|d| d.text))), _ => None }).collect()
    }

    fn saved(app: &mut App, text: Option<&str>) {
        app.on_draft_saved(format!("c:{C}"), text.map(|t| Remote { text: t.into(), ..Default::default() }), None);
    }

    fn theirs(text: &str) -> ServerDraft {
        ServerDraft { channel: C.into(), root: String::new(), copy: Remote { text: text.into(), ..Default::default() }, burn: false }
    }

    #[test]
    fn a_reply_is_not_added_to_the_total_under_collapsed_threads() {
        let (mut app, _rx) = app();
        let total = |app: &App| app.channels.iter().find(|x| x.id == C).map_or(0, |c| c.total_msg_count);
        let before = total(&app);
        let post = |id: &str, root: &str| serde_json::from_value::<api::Post>(serde_json::json!({"id": id, "channel_id": C, "root_id": root, "user_id": "u-other", "message": "hi"})).unwrap();
        app.caps.crt = true; // the reconnect summary compares with the server's root-only totals
        app.on_posted(post("p-reply", "p-root"), Some("O".into()));
        app.on_posted(post("p-new", ""), Some("O".into()));
        assert_eq!(total(&app), before + 1);
    }

    #[test]
    fn typed_text_goes_after_a_pause_and_sending_deletes_at_once() {
        let (mut app, rx) = app();
        app.draft = "hel".into();
        step(&mut app, 0.0);
        app.draft = "hello".into();
        step(&mut app, 1.5);
        step(&mut app, 1.0);
        assert!(writes(&rx).is_empty(), "still typing");
        step(&mut app, 1.5);
        assert_eq!(writes(&rx), [(format!("c:{C}"), Some("hello".into()))]);
        app.draft.clear();
        step(&mut app, 0.0);
        assert!(writes(&rx).is_empty(), "one write per draft at a time");
        saved(&mut app, Some("hello"));
        step(&mut app, 0.0);
        assert_eq!(writes(&rx), [(format!("c:{C}"), None)]);
    }

    #[test]
    fn one_sided_changes_travel_and_two_sided_ones_keep_both_texts() {
        let (mut app, _rx) = app();
        app.on_draft_live(false, theirs("from my phone"));
        assert_eq!(app.draft, "from my phone");
        app.on_draft_live(true, theirs("x"));
        assert!(app.draft.is_empty(), "sent elsewhere");
        app.draft = "mine".into();
        app.on_draft_live(false, theirs("theirs"));
        assert_eq!(app.draft, "mine\ntheirs");
        assert!(app.status.contains("both texts"));
        app.on_draft_live(true, theirs("x"));
        assert_eq!(app.draft, "mine\ntheirs", "a delete elsewhere never takes text that was changed here");
        assert_eq!(merge("abc", "ab", None), "abc");
        assert_eq!(merge("ab", "abc", None), "abc");
        // the other device typed on: its copy is replaced, not repeated
        assert_eq!(merge("a\nb\nc", "b\ncd", Some(hash("b\nc"))), "a\nb\ncd");
        assert_eq!(merge("a\nb", "bX", None), "a\nb\nbX", "not the copy that was seen");
        // too long together: mine is kept and nothing is written over theirs
        app.draft = "m".repeat(MAX_BYTES);
        app.on_draft_live(false, theirs("other"));
        assert_eq!(app.draft.len(), MAX_BYTES);
        assert!(app.dsync.foreign.contains_key(&theirs("other").key()));
        // shortened: theirs is merged in after all
        app.draft = "short".into();
        app.dsync.dirty = true;
        app.draft_sync_tick();
        assert_eq!(app.draft, "short\nother");
        assert!(!app.dsync.foreign.contains_key(&theirs("other").key()));
    }

    #[test]
    fn burn_on_read_text_never_leaves_and_priority_stays_with_its_draft() {
        let (mut app, rx) = app();
        app.draft = "hello".into();
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        saved(&mut app, Some("hello"));
        writes(&rx);
        app.send.opts.burn = true;
        app.draft = "secret".into();
        step(&mut app, 0.0);
        assert_eq!(writes(&rx), [(format!("c:{C}"), None)], "the server copy goes away at once");
        saved(&mut app, None);
        step(&mut app, 9.0);
        app.on_draft_live(false, theirs("other"));
        assert!(writes(&rx).is_empty() && app.draft == "secret");
        app.send.opts.burn = false;
        app.draft.clear();
        // a burn-on-read draft from elsewhere is neither shown nor overwritten
        app.on_draft_live(false, ServerDraft { burn: true, ..theirs("their secret") });
        assert!(app.draft.is_empty());
        app.draft = "plain".into();
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert!(writes(&rx).is_empty());
        app.on_draft_live(true, theirs("x"));
        // priority comes with the text and stays with the channel
        app.draft.clear();
        let mut urgent = theirs("now");
        urgent.copy.prio = Prio { level: priority::Level::Urgent, ..Default::default() };
        app.on_draft_live(false, urgent);
        assert_eq!(app.send.opts.prio.level, priority::Level::Urgent);
        app.open_channel("c-design".into());
        assert!(!app.send.opts.prio.is_set());
        assert_eq!(app.box_prio(&format!("c:{C}")).level, priority::Level::Urgent);
    }

    #[test]
    fn after_a_restart_an_old_saved_copy_is_replaced_and_an_unsent_one_is_kept() {
        for (synced, gone_shows) in [(true, ""), (false, "offline edit")] {
            let (mut app, rx) = app();
            app.draft = "offline edit".into();
            if synced {
                app.dsync.base.insert(format!("c:{C}"), Base::from(&Remote { text: "offline edit".into(), ..Default::default() }));
            }
            app.sync_drafts();
            assert_eq!(!app.draft_store.server.is_empty(), synced);
            let stored = app.draft_store.clone();
            (app.dsync, app.draft_store) = (Default::default(), stored);
            app.draft.clear();
            app.restore_drafts();
            (app.draft, app.dsync.prefs_known) = (app.drafts.remove(C).unwrap(), true);
            step(&mut app, 0.0);
            assert!(writes(&rx).is_empty(), "nothing is written before the list is read");
            let team = app.team_id().unwrap().to_string();
            app.on_drafts_fetched(team, Ok(vec![]));
            assert_eq!(app.draft, gone_shows, "synced {synced}");
        }
    }

    /// Quit and start again with what is on disk.
    fn restart(app: &mut App) {
        let stored = app.config("https://x.test").drafts;
        let stored: store::Drafts = serde_json::from_str(&serde_json::to_string(&stored).unwrap()).unwrap();
        (app.dsync, app.draft_store, app.drafts_fp) = (Default::default(), stored, None);
        (app.draft, app.current, app.send) = (String::new(), None, Default::default());
        app.drafts.clear();
        app.restore_drafts();
        app.open_channel(C.into());
        app.dsync.prefs_known = true;
    }

    fn fetched(app: &mut App, list: Vec<ServerDraft>) {
        let team = app.team_id().unwrap().to_string();
        app.on_drafts_fetched(team, Ok(list));
    }

    /// "hello" is typed, sent to the server and confirmed.
    fn synced_hello() -> (App, std::sync::mpsc::Receiver<Cmd>) {
        let (mut app, rx) = app();
        app.draft = "hello".into();
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        saved(&mut app, Some("hello"));
        step(&mut app, 0.0);
        writes(&rx);
        (app, rx)
    }

    #[test]
    fn a_failed_delete_is_retried_and_success_forgets_the_failure() {
        let (mut app, rx) = synced_hello();
        let fail = |app: &mut App| app.on_draft_saved(format!("c:{C}"), None, Some("offline".into()));
        app.draft.clear();
        step(&mut app, 0.0);
        assert_eq!(writes(&rx).len(), 1);
        fail(&mut app);
        step(&mut app, 1.0);
        assert!(writes(&rx).is_empty());
        app.now += RETRY_DELETE;
        app.draft_sync_tick();
        assert_eq!(writes(&rx), [(format!("c:{C}"), None)], "tried again without anything changing");
        fail(&mut app);
        app.draft = "next".into();
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        saved(&mut app, Some("next"));
        app.draft.clear();
        step(&mut app, 0.0);
        assert_eq!(writes(&rx).last(), Some(&(format!("c:{C}"), None)), "the earlier failed delete does not hold this one back");
    }

    #[test]
    fn a_quit_right_after_an_edit_does_not_double_the_text() {
        let (mut app, rx) = synced_hello();
        app.draft = "help".into();
        app.sync_drafts();
        restart(&mut app);
        fetched(&mut app, vec![theirs("hello")]);
        assert_eq!(app.draft, "help");
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert_eq!(writes(&rx), [(format!("c:{C}"), Some("help".into()))]);
    }

    #[test]
    fn a_sent_or_burned_draft_does_not_come_back_after_a_restart() {
        for (burn, forget) in [(false, false), (true, false), (false, true)] {
            let (mut app, rx) = synced_hello();
            app.settings.forget_drafts = forget;
            if burn {
                app.send.opts.burn = true;
            } else {
                app.draft.clear();
            }
            app.sync_drafts();
            assert!(app.draft_store.server[0].deleted && app.draft_store.items.is_empty(), "no text kept (burn {burn})");
            restart(&mut app);
            step(&mut app, 0.0);
            writes(&rx);
            app.dsync.fetching = false;
            fetched(&mut app, vec![theirs("hello")]);
            step(&mut app, 0.0);
            assert_eq!((app.draft.as_str(), writes(&rx)), ("", vec![(format!("c:{C}"), None)]), "burn {burn} forget {forget}");
        }
        // signing out on purpose deletes nothing on the account
        let (mut app, _rx) = synced_hello();
        app.wipe_drafts();
        app.sync_drafts();
        assert!(app.draft_store.server.is_empty());
    }

    #[test]
    fn an_unconfirmed_delete_leaves_no_priority_on_the_empty_box() {
        let (mut app, _rx) = synced_hello();
        app.draft.clear();
        app.sync_drafts();
        restart(&mut app);
        let mut urgent = theirs("hello");
        urgent.copy.prio = Prio { level: priority::Level::Urgent, ..Default::default() };
        fetched(&mut app, vec![urgent]);
        assert!(app.draft.is_empty() && !app.box_prio(&format!("c:{C}")).is_set());
    }

    #[test]
    fn a_reply_typed_offline_is_sent_after_a_restart_without_opening_its_thread() {
        let (mut app, rx) = app();
        app.thread_drafts.insert("root1".into(), "reply".into());
        app.dsync.threads.insert("root1".into(), C.into());
        app.sync_drafts();
        assert_eq!(app.draft_store.items[0].channel, C);
        app.thread_drafts.clear();
        restart(&mut app);
        step(&mut app, 0.0);
        app.dsync.fetching = false;
        fetched(&mut app, vec![]);
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert_eq!(writes(&rx), [("t:root1".to_string(), Some("reply".into()))]);
    }

    #[test]
    fn switching_burn_off_reads_the_list_before_writing() {
        let (mut app, rx) = synced_hello();
        app.send.opts.burn = true;
        step(&mut app, 0.0);
        saved(&mut app, None);
        app.on_draft_live(false, theirs("their words"));
        app.send.opts.burn = false;
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert!(matches!(rx.try_iter().last(), Some(Cmd::DraftsFetch(_))));
        fetched(&mut app, vec![theirs("their words")]);
        assert_eq!(app.draft, "hello\ntheir words");
    }

    #[test]
    fn a_reconnect_during_a_read_reads_again_and_a_vanished_burn_draft_frees_its_box() {
        let (mut app, rx) = app();
        app.on_draft_live(false, ServerDraft { burn: true, ..theirs("x") });
        app.drafts_stale();
        step(&mut app, 0.0);
        app.drafts_stale();
        fetched(&mut app, vec![theirs("old answer")]);
        step(&mut app, 0.0);
        assert!(app.draft.is_empty());
        assert_eq!(rx.try_iter().filter(|c| matches!(c, Cmd::DraftsFetch(_))).count(), 2);
        fetched(&mut app, vec![]);
        app.draft = "mine".into();
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert_eq!(writes(&rx), [(format!("c:{C}"), Some("mine".into()))]);
    }

    #[test]
    fn preferences_that_failed_to_load_are_asked_again() {
        let (mut app, rx) = app();
        app.dsync.prefs_known = false;
        app.on_prefs(Err("offline".into()));
        app.draft_sync_tick();
        assert!(rx.try_recv().is_err());
        app.now += 61.0;
        app.draft_sync_tick();
        assert!(matches!(rx.try_recv(), Ok(Cmd::Prefs)));
    }

    #[test]
    fn only_a_reconnect_with_a_channel_list_has_something_to_compare_with() {
        let (mut app, _rx) = app();
        app.on_resync();
        assert!(app.missed.take().is_some());
        app.channels.clear();
        app.on_resync();
        assert!(app.missed.is_none(), "the start: the waiting backlog is not announced");
    }

    #[test]
    fn many_unsent_drafts_go_a_few_at_a_time_and_all_of_them() {
        let (mut app, rx) = app();
        app.draft_sync_tick();
        let ids: Vec<String> = app.channels.iter().map(|c| c.id.clone()).filter(|c| c != C).collect();
        assert!(ids.len() > MAX_WRITES);
        for id in &ids {
            app.drafts.insert(id.clone(), "offline".into());
        }
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        let mut sent = writes(&rx);
        assert_eq!(sent.len(), MAX_WRITES);
        app.draft = "typing".into();
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert_eq!(writes(&rx), [(format!("c:{C}"), Some("typing".into()))], "the open box does not queue behind them");
        saved(&mut app, Some("typing"));
        let mut done = 0;
        while done < sent.len() {
            let (key, text) = sent[done].clone();
            app.on_draft_saved(key, text.map(|t| Remote { text: t, ..Default::default() }), None);
            done += 1;
            step(&mut app, 0.0);
            sent.extend(writes(&rx));
            assert!(sent.len() - done <= MAX_WRITES);
        }
        assert_eq!(sent.len(), ids.len(), "each once");
        // one that is not open and changes later is noticed
        app.drafts.remove(&ids[0]);
        step(&mut app, 0.0);
        assert_eq!(writes(&rx), [(format!("c:{}", ids[0]), None)]);
    }

    #[test]
    fn server_drafts_past_the_total_cap_stay_on_the_server() {
        let (mut app, rx) = app();
        app.drafts.insert("other".into(), "x".repeat(MAX_TOTAL));
        app.on_draft_live(false, theirs("from my phone"));
        assert!(app.draft.is_empty() && app.dsync.foreign.contains_key(&theirs("x").key()));
        app.draft = "mine".into();
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert!(writes(&rx).iter().all(|(k, _)| *k != theirs("x").key()), "never written over");
    }

    #[test]
    fn burn_on_read_deletes_a_draft_that_was_held_back() {
        // held back as too long, and over the total cap (never in step with the server: there is no base)
        for over_total in [false, true] {
            let (mut app, rx) = app();
            if over_total {
                app.drafts.insert("other".into(), "x".repeat(MAX_TOTAL));
            } else {
                app.draft = "m".repeat(MAX_BYTES);
            }
            app.on_draft_live(false, theirs("from my phone"));
            app.send.opts.burn = true;
            step(&mut app, 0.0);
            assert_eq!(writes(&rx).into_iter().filter(|(k, _)| *k == theirs("x").key()).collect::<Vec<_>>(), [(format!("c:{C}"), None)], "over total {over_total}");
            saved(&mut app, None);
            step(&mut app, 0.0);
            assert!(app.dsync.foreign.is_empty() && app.dsync.long.is_empty() && writes(&rx).iter().all(|(k, _)| *k != theirs("x").key()));
        }
        // one written as burn-on-read elsewhere is left alone
        let (mut app, rx) = app();
        app.on_draft_live(false, ServerDraft { burn: true, ..theirs("their secret") });
        app.send.opts.burn = true;
        step(&mut app, 0.0);
        assert!(writes(&rx).is_empty());
    }

    #[test]
    fn the_total_cap_holds_nothing_that_would_not_grow_a_box() {
        let (mut app, rx) = synced_hello();
        app.drafts.insert("other".into(), "x".repeat(MAX_TOTAL));
        app.on_draft_live(false, theirs("hello")); // my own words coming back
        app.draft = "hello, more".into();
        app.on_draft_live(false, theirs("hello"));
        app.draft.clear();
        step(&mut app, 0.0);
        assert!(writes(&rx).contains(&(format!("c:{C}"), None)), "sent: the server draft goes");
    }

    #[test]
    fn a_draft_left_waiting_is_sent_after_a_team_switch_and_back() {
        let (mut app, rx) = app();
        app.draft = "unsent".into();
        step(&mut app, 0.0);
        let channels = (*app.channels).clone();
        app.drop_team_view();
        app.channels.clear(); // the other team's list
        step(&mut app, 0.5);
        *app.channels = channels;
        step(&mut app, 0.5);
        assert!(matches!(rx.try_iter().last(), Some(Cmd::DraftsFetch(_))));
        fetched(&mut app, vec![]);
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert_eq!(writes(&rx), [(format!("c:{C}"), Some("unsent".into()))]);
    }

    #[test]
    fn a_queued_delete_does_not_stop_the_wake_up() {
        let at = |s: &[f64], room| next_wake(s.iter().copied(), 10.0, room);
        assert_eq!(at(&[f64::NEG_INFINITY, 9.0], true), Some(0.0));
        assert_eq!(at(&[f64::NEG_INFINITY, 9.0], false), Some(DEBOUNCE - 1.0));
        assert_eq!((at(&[f64::NEG_INFINITY], false), at(&[], true)), (None, None));
    }

    #[test]
    fn server_data_is_checked() {
        let ok = serde_json::json!({"channel_id": "abc", "root_id": "", "message": "hi", "file_ids": ["f1", "../x"], "priority": {"priority": "urgent"}, "type": ""});
        let d = ServerDraft::parse(&ok).unwrap();
        assert_eq!((d.key(), d.copy.files.len(), d.copy.prio.level, d.burn), ("c:abc".to_string(), 1, priority::Level::Urgent, false));
        for (k, v) in [("channel_id", "../a"), ("root_id", "a/b"), ("message", "  ")] {
            let mut bad = ok.clone();
            bad[k] = v.into();
            assert!(ServerDraft::parse(&bad).is_none(), "{k}");
        }
        let mut long = ok.clone();
        long["message"] = "x".repeat(MAX_BYTES + 1).into();
        assert!(ServerDraft::parse(&long).is_none());
    }
}
