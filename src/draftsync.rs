// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Drafts shared with the server (and so with my other devices). The text stays where it always was (see `drafts`); this module remembers
//! what the server holds for each key (`c:<channel>` / `t:<root>`) and brings the two together. A difference on one side only travels to
//! the other. When both changed, the box keeps my text and the other one is added below it: text is never thrown away.
//! Burn-on-read text is never sent, and a server copy made before the switch was turned on is deleted.
//! shortcut: no attachments, and a burn-on-read switch turned on while offline leaves the earlier plain copy on the server if the app quits
//! before reconnecting; both want a stored queue, when someone needs it.
//! (This module is a child of the crate root, so it can reach `App`'s private fields.)

use super::*;
use priority::{Prio, SendOpts};
use serde_json::Value;

/// The server's copy of one draft, as last known.
#[derive(Clone, Default, PartialEq)]
pub struct Remote {
    pub text: String,
    pub prio: Prio,
    /// Files another device attached: not shown here, but sent back so that editing the text does not drop them.
    pub files: Vec<String>,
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
    pub base: HashMap<String, Remote>,
    /// The channel of each thread draft, by root id (a root id alone does not say).
    pub threads: HashMap<String, String>,
    /// Changed and waiting for the pause: what to send and since when.
    waiting: HashMap<String, (Remote, f64)>,
    /// A write is out (one per key, so two can never overtake each other).
    busy: HashSet<String>,
    /// What the server refused: not sent again until it changes or the list is read again.
    refused: HashMap<String, Option<String>>,
    /// Keys holding a burn-on-read draft written elsewhere: nothing is written over it.
    foreign: HashSet<String>,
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
}

/// My text and theirs, both changed: the longer one if it holds the other, else both (mine first).
fn merge(mine: &str, theirs: &str) -> String {
    if mine.contains(theirs) {
        mine.to_string()
    } else if theirs.contains(mine) {
        theirs.to_string()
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

    fn key_channel(&self, key: &str) -> Option<String> {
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
        self.dsync.dirty = true;
        self.drafts_fp = None; // the saved copy notes what is in step with the server
        let base = self.dsync.base.get(&key).cloned();
        let mine = self.box_text(&key).to_string();
        let unchanged = mine == base.as_ref().map_or("", |b| b.text.as_str());
        let Some(theirs) = theirs else {
            self.dsync.foreign.remove(&key);
            if self.dsync.base.remove(&key).is_some() && unchanged {
                self.set_box(&key, String::new()); // sent or deleted elsewhere
                self.set_prio(&key, Prio::default());
            }
            return;
        };
        if theirs.burn {
            self.dsync.base.remove(&key);
            self.dsync.foreign.insert(key);
            return;
        }
        self.dsync.foreign.remove(&key);
        if !theirs.root.is_empty() {
            self.dsync.threads.insert(theirs.root.clone(), theirs.channel.clone());
        }
        let c = theirs.copy;
        let prio_unchanged = self.box_prio(&key) == base.as_ref().map_or_else(Prio::default, |b| b.prio);
        if c.text == mine {
            if prio_unchanged {
                self.set_prio(&key, c.prio);
            }
        } else if unchanged {
            self.set_box(&key, c.text.clone());
            self.set_prio(&key, c.prio);
        } else if base.as_ref().is_none_or(|b| b.text != c.text) {
            let both = merge(&mine, &c.text);
            if both != mine && !mine.is_empty() {
                self.status = "A draft was also changed on another device: both texts are in the message box.".into();
            }
            self.set_box(&key, both);
        }
        self.dsync.base.insert(key, c);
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
        self.dsync.dirty = true;
    }

    pub(crate) fn on_draft_saved(&mut self, key: String, sent: Option<Remote>, error: Option<String>) {
        if !self.dsync.busy.remove(&key) {
            return; // not ours (a session that ended)
        }
        self.dsync.dirty = true;
        self.drafts_fp = None;
        match (error, sent) {
            (Some(_), sent) => drop(self.dsync.refused.insert(key, sent.map(|s| s.text))),
            (None, Some(s)) => drop(self.dsync.base.insert(key, s)),
            (None, None) => drop(self.dsync.base.remove(&key)),
        }
    }

    /// The connection came back: events may have been missed.
    pub(crate) fn drafts_stale(&mut self) {
        (self.dsync.team, self.dsync.retry_at) = (None, 0.0);
    }

    /// Once a frame: read the team's drafts when due, and send what differs. Cheap when nothing changed.
    pub(crate) fn draft_sync_tick(&mut self) {
        if !self.draft_sync_on() {
            self.dsync.team = None; // switched on again: read first
            return;
        }
        let Some(team) = self.team_id() else { return };
        let team_read = self.dsync.team.as_deref() == Some(team);
        if !team_read && !self.dsync.fetching && self.now >= self.dsync.retry_at && !self.channels.is_empty() {
            let team = team.to_string();
            self.dsync.fetching = true;
            self.dsync.touched = self.dsync.busy.clone();
            self.dsync.refused.clear();
            self.cmd(Cmd::DraftsFetch(team));
            return;
        }
        if !std::mem::take(&mut self.dsync.dirty) && self.dsync.waiting.is_empty() {
            return;
        }
        if let Some(th) = &self.thread {
            self.dsync.threads.insert(th.root.clone(), th.channel.clone());
        }
        let mut keys: HashSet<String> = self.dsync.base.keys().cloned().collect();
        keys.extend(self.drafts.keys().chain(self.current.as_ref()).map(|c| format!("c:{c}")));
        keys.extend(self.thread_drafts.keys().chain(self.thread.as_ref().map(|t| &t.root)).map(|r| format!("t:{r}")));
        let mut next = None::<f64>;
        self.dsync.waiting.retain(|k, _| keys.contains(k));
        for key in keys {
            let base = self.dsync.base.get(&key);
            let burn = self.burns(&key);
            let text = if burn { "" } else { self.box_text(&key) };
            let prio = if text.is_empty() { Prio::default() } else { self.box_prio(&key) };
            let same = base.map_or(text.is_empty(), |b| b.text == text && b.prio == prio);
            // turning burn-on-read on takes the server's copy away even before the list is read
            let held = !(team_read || burn) || self.dsync.busy.contains(&key) || self.dsync.foreign.contains(&key);
            if same || held || self.dsync.refused.get(&key).is_some_and(|r| r.as_deref().unwrap_or("") == text) {
                self.dsync.waiting.remove(&key);
                continue;
            }
            let Some(channel) = self.key_channel(&key).filter(|c| self.channels.iter().any(|x| x.id == *c)) else {
                self.dsync.waiting.remove(&key); // another team: written when it is open
                continue;
            };
            let want = Remote { text: text.to_string(), prio, files: base.map(|b| b.files.clone()).unwrap_or_default() };
            if !want.text.is_empty() {
                let since = match self.dsync.waiting.get(&key) {
                    Some((w, since)) if *w == want => *since,
                    _ => {
                        self.dsync.waiting.insert(key.clone(), (want.clone(), self.now));
                        self.now
                    }
                };
                let left = since + DEBOUNCE - self.now;
                if left > 0.0 {
                    next = Some(next.map_or(left, |n| n.min(left)));
                    continue;
                }
            }
            self.dsync.waiting.remove(&key);
            self.dsync.busy.insert(key.clone());
            let root = key.strip_prefix("t:").unwrap_or("").to_string();
            let draft = (!want.text.is_empty()).then_some(want);
            self.cmd(Cmd::DraftSave { key, channel, root, draft });
        }
        if let Some(wait) = next {
            self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
    }

    /// After the saved drafts were updated: note which of them the server holds as they are (so that after a restart an old copy here is
    /// not mistaken for a new one). Returns whether a note changed.
    pub(crate) fn mark_synced(&mut self) -> bool {
        let mut changed = false;
        for i in 0..self.draft_store.items.len() {
            let d = &self.draft_store.items[i];
            // only what a box holds: the saved text of a message that failed to send must never count as the server's
            let synced = self.dsync.base.get(&d.key).is_some_and(|b| b.text == d.text) && self.box_text(&d.key) == d.text;
            let d = &mut self.draft_store.items[i];
            let channel = d.key.strip_prefix("t:").and_then(|r| self.dsync.threads.get(r)).cloned().unwrap_or_default();
            changed |= synced != d.synced || channel != d.channel;
            (d.synced, d.channel) = (synced, channel);
        }
        changed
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
        assert_eq!(merge("abc", "ab"), "abc");
        assert_eq!(merge("ab", "abc"), "abc");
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
                app.dsync.base.insert(format!("c:{C}"), Remote { text: "offline edit".into(), ..Default::default() });
            }
            app.sync_drafts();
            assert_eq!(app.draft_store.items[0].synced, synced);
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

    #[test]
    fn the_saved_text_of_a_failed_message_never_counts_as_synced() {
        let (mut app, _rx) = app();
        app.dsync.base.insert(format!("c:{C}"), Remote { text: "hi".into(), ..Default::default() });
        app.post_message(C.into(), String::new(), "hi".into(), vec![], Default::default());
        app.give_up_pending();
        app.drafts_fp = None;
        app.sync_drafts();
        assert!(app.draft_store.items[0].text == "hi" && !app.draft_store.items[0].synced);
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
