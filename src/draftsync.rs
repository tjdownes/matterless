// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Drafts shared with the server (and so with my other devices). The text stays where it always was (see `drafts`); this module remembers
//! what the server holds for each box (`BoxKey`) and brings the two together. A difference on one side only travels to
//! the other. When both changed, the two are merged (`merge3`): in doubt both texts stay. Versions are ordered by the server's `update_at`,
//! never by this computer's clock, and nothing from elsewhere enters a box while its text is being typed.
//! Burn-on-read text is never sent, and a server copy made before the switch was turned on is deleted.
//! Files go along by their ids, as soon as they are uploaded, but only next to some text: the server deletes a draft without text.
//! (This module is a child of the crate root, so it can reach `App`'s private fields.)

use super::*;
use priority::{Prio, SendOpts};
use serde_json::Value;

/// The message box a draft belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BoxKey {
    /// A channel's own box.
    Channel(String),
    /// A thread's reply box, by the id of its root.
    Thread(String),
}

impl BoxKey {
    /// `root` is empty for the channel's own box.
    pub fn of(channel: &str, root: &str) -> BoxKey {
        if root.is_empty() { BoxKey::Channel(channel.into()) } else { BoxKey::Thread(root.into()) }
    }

    /// The form of the settings file (`Display` writes it); a damaged or edited file never puts odd ids into the app.
    pub fn parse(s: &str) -> Option<BoxKey> {
        let (kind, id) = s.split_once(':').filter(|(_, id)| safe_id(id).is_ok())?;
        match kind {
            "c" => Some(BoxKey::Channel(id.into())),
            "t" => Some(BoxKey::Thread(id.into())),
            _ => None,
        }
    }

    pub fn channel(&self) -> Option<&str> {
        if let BoxKey::Channel(id) = self { Some(id) } else { None }
    }

    pub fn root(&self) -> Option<&str> {
        if let BoxKey::Thread(id) = self { Some(id) } else { None }
    }
}

impl std::fmt::Display for BoxKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BoxKey::Channel(id) => write!(f, "c:{id}"),
            BoxKey::Thread(id) => write!(f, "t:{id}"),
        }
    }
}

/// One draft as written to or read from the server.
#[derive(Clone, Default, PartialEq)]
pub struct Remote {
    pub text: String,
    pub prio: Prio,
    /// The ids of the attached files that are on the server.
    pub files: Vec<String>,
}

/// The server's copy of one draft, as last known.
#[derive(Clone, Default, PartialEq)]
pub struct Base {
    /// `hash` of its text (only this survives a restart).
    pub text: u64,
    /// The text itself, the start of a merge (`None` after a restart).
    full: Option<String>,
    /// The server's time of this version (0: not known).
    at: i64,
    /// I wrote it: when the answer came (`App::now`).
    mine: Option<f64>,
    /// The versions before it (of the last seconds, at least one), newest first: another device may not have known the last ones.
    past: Vec<Base>,
    pub prio: Prio,
    pub files: Vec<String>,
}

impl From<&Remote> for Base {
    fn from(r: &Remote) -> Base {
        Base::hashed(hash(&r.text), r)
    }
}

impl Base {
    /// `from` with the hash of its text already worked out: a long text is not read again.
    fn hashed(text: u64, r: &Remote) -> Base {
        Base { text, full: Some(r.text.clone()), prio: r.prio, files: r.files.clone(), ..Default::default() }
    }

    /// This version, stored after `old`.
    /// With too many the second oldest goes, never the oldest: that is the start all may have in common.
    fn after(self, mut old: Base) -> Base {
        let mut past = std::mem::take(&mut old.past);
        past.insert(0, old);
        past.truncate(1 + past.iter().take_while(|b| self.at - b.at < RACE).count());
        if past.len() > MAX_PAST {
            past.remove(past.len() - 2);
        }
        Base { past, ..self }
    }
}

/// Two texts as one, nothing of either left out.
fn joined(a: &str, b: &str) -> String {
    match merge3::merge(None, a, b) {
        merge3::Merged::Mine => a.to_string(),
        merge3::Merged::Theirs => b.to_string(),
        merge3::Merged::Both(text) => text,
    }
}

/// FNV-1a: it is written to disk, so it must not change between builds (`DefaultHasher` may).
fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

/// One draft as the server sends it.
#[derive(Clone, Default)]
pub struct ServerDraft {
    pub channel: String,
    /// Empty for the channel's own box.
    pub root: String,
    pub copy: Remote,
    /// All file ids the server named, also those it did not describe (it may not have found a new one yet): none of these was removed.
    pub listed: Vec<String>,
    /// Name and size of its files, by id.
    pub names: HashMap<String, (String, u64)>,
    /// Written as burn-on-read elsewhere: it must never turn into a plain message here.
    pub burn: bool,
    /// When the server stored this version (its clock, milliseconds).
    pub at: i64,
}

/// The owner's open question (bead mtl-c0gk): `true` keeps channel drafts on this computer wherever the server offers burn-on-read, so that text
/// typed before the switch is turned on never left it. Changing this word is all it takes.
const HOLD_BACK_WHERE_BURN_IS_OFFERED: bool = false;
/// Longest server draft taken (bytes); a longer one is left alone rather than cut. The server's own limit is 16,383 characters, at most four
/// bytes each. It also bounds the time of a merge, which runs between two frames (`perf_merge`).
const MAX_BYTES: usize = store::MAX_DRAFT_BYTES;
/// Most drafts read from one answer.
pub const MAX_LIST: usize = 500;
/// A changed draft is sent after this long without another change (seconds); an emptied one at once.
const DEBOUNCE: f64 = 2.0;
/// The wait after a failed list request.
const RETRY: f64 = 60.0;
/// A delete that failed is tried again after this long (other writes wait for the next change or reconnect).
const RETRY_DELETE: f64 = 30.0;
/// A version written elsewhere this soon after one of mine (server time, milliseconds) that lacks a word, sign or file of it counts as
/// written without knowing mine; later than that, someone took it out.
/// (A minute: a device whose connection just died goes on for a while without my words.)
const RACE: i64 = 60_000;
/// Most versions kept per draft.
const MAX_PAST: usize = 8;
/// Most server copies noted on disk.
const MAX_NOTES: usize = 200;
/// Writes out at once (the open boxes and burn-on-read deletes go whatever this says); the rest wait for an answer.
const MAX_WRITES: usize = 4;
/// Most draft text held for the boxes (bytes): a server draft that would grow it past this is left on the server.
/// shortcut: a fixed total, drafts past it are not shown here; page them in if anyone has that much unsent.
const MAX_TOTAL: usize = 4 << 20;

impl ServerDraft {
    pub fn key(&self) -> BoxKey {
        BoxKey::of(&self.channel, &self.root)
    }

    /// Server data is hostile: odd ids, no text or an oversized text give nothing.
    pub fn parse(v: &Value) -> Option<ServerDraft> {
        let channel = safe_id(v["channel_id"].as_str()?).ok()?.to_string();
        let root = v["root_id"].as_str().unwrap_or("");
        if !root.is_empty() && safe_id(root).is_err() {
            return None;
        }
        let text = v["message"].as_str().filter(|t| !t.trim().is_empty() && t.len() <= MAX_BYTES)?.to_string();
        let names: HashMap<String, (String, u64)> = v["metadata"]["files"].as_array().into_iter().flatten().take(MAX_ATTACH).filter_map(|f| {
            let size = f["size"].as_u64().unwrap_or(0).min(MAX_UPLOAD);
            Some((safe_id(f["id"].as_str()?).ok()?.to_string(), (clean_name(f["name"].as_str().unwrap_or("file")), size)))
        }).collect();
        // the server describes the files that can still be sent; without any description it failed to look
        let there = |id: &str| names.contains_key(id) || !v["metadata"].is_object();
        let listed: Vec<String> = v["file_ids"].as_array().into_iter().flatten().filter_map(|f| safe_id(f.as_str()?).ok().map(String::from)).take(MAX_ATTACH).collect();
        let files = listed.iter().filter(|id| there(id)).cloned().collect();
        let prio = Prio::from_json(&v["priority"]).unwrap_or_default();
        Some(ServerDraft { channel, root: root.to_string(), copy: Remote { text, prio, files }, listed, names, burn: v["type"] == "burn_on_read", at: priority::clamp_ms(v["update_at"].as_i64().unwrap_or(0)) })
    }
}

/// My text from before a version from elsewhere took words of mine out of the box.
pub struct Kept {
    pub draft: store::Draft,
    /// It belongs to a draft that is, or was, burn-on-read: never saved, and burn-on-read again when it is restored.
    pub burns: bool,
}

/// Why the text of a box is not written to the server.
pub enum Hold {
    /// A version that did not record burn-on-read left this text (`store::Draft::plain`). Until something is added to it, or the user says so:
    /// a pause while deleting a secret must not send the rest of it.
    Old(String),
    /// It was typed on in a draft that was deleted elsewhere, maybe to make it burn-on-read. Until its text (`hash`) is changed.
    Deleted(u64),
}

/// What was clicked in the lines above a box.
pub enum NoteAct {
    Restore,
    Dismiss,
    /// The held text is an ordinary draft.
    Share,
}

/// Is `text` what is left of `was` after deleting something (or nothing)?
fn only_removed(was: &str, text: &str) -> bool {
    let mut rest = was.chars();
    text.chars().all(|c| rest.any(|w| w == c))
}

/// What is known about the server's drafts. Reset with the session.
#[derive(Default)]
pub struct SyncState {
    /// What the server holds, as far as known.
    pub base: HashMap<BoxKey, Base>,
    /// The newest version heard of, by server time: an older one that arrives late changes nothing.
    seen: HashMap<BoxKey, i64>,
    /// The server's times of my writes, noted just before `on_draft_saved`.
    pub stamps: HashMap<BoxKey, i64>,
    /// When the text of a box last changed here (set by `sync_drafts`).
    pub typed: Option<f64>,
    /// The channel of each thread draft, by root id (a root id alone does not say).
    pub threads: HashMap<String, String>,
    /// Changed and waiting for the pause: what to send and since when.
    waiting: HashMap<BoxKey, (Remote, f64)>,
    /// A write is out (one per key, so two can never overtake each other), with the hash of its text (`None` for a delete).
    busy: HashMap<BoxKey, Option<u64>>,
    /// Writes that failed (`None` for a delete) and when to try again (never, for a text).
    refused: HashMap<BoxKey, (Option<Remote>, f64)>,
    /// Hashes of what the server may still hold from my last run: such a text is an old one of mine, not news.
    wrote: HashMap<BoxKey, Vec<u64>>,
    /// The connection came back while the list was being read: read it again.
    again: bool,
    /// The channels that had burn-on-read on: when one loses it, the list is read again before anything is written there.
    burning: HashSet<String>,
    pub prefs_retry_at: Option<f64>,
    /// Keys nothing is written over. A hash: theirs is a plain draft (with that text) held back here, which turning burn-on-read on still
    /// deletes; `None`: it is burn-on-read, written elsewhere.
    foreign: HashMap<BoxKey, Option<u64>>,
    /// The ones of `foreign` that go into their box later: when nobody types in it, and there is room for theirs and mine.
    later: HashMap<BoxKey, ServerDraft>,
    /// When to look at `later` again (the typing may have ended).
    later_at: Option<f64>,
    /// The box text when I last typed in it, by key ("": all of it came from elsewhere). Not there: not known, so the box counts as mine.
    own: HashMap<BoxKey, String>,
    /// Never written to the server. One per draft, until it is sent, restored or dismissed.
    pub kept: HashMap<BoxKey, Kept>,
    /// Channels I left since the start whose plain kept text waits for my return. It goes when drafts are not saved any more.
    /// shortcut: not known after a restart; note it in `store::Drafts` if such a text ever stops a switch then.
    pub left: HashSet<String>,
    /// My last message in each place (the server's time, the text, the ids of its files), by key: sent from another device, it ends the draft there and here. (Also where no draft is known: the
    /// answer to its first write may still be on its way.)
    posted: HashMap<BoxKey, (i64, String, Vec<String>)>,
    /// The `pending_post_id` of what this device sent burn-on-read: its echo says nothing about the text typed since.
    pub burned_here: HashSet<String>,
    pub held: HashMap<BoxKey, Hold>,
    /// Replies whose draft was made burn-on-read elsewhere while I had typed on: neither saved nor shared until they are sent or emptied.
    pub unshared: HashSet<BoxKey>,
    /// Keys written or changed by an event while the list was being read: the list's word on them is old.
    touched: HashSet<BoxKey>,
    /// The team whose drafts were read; nothing is written before (my old copy could overwrite a newer one).
    team: Option<String>,
    fetching: bool,
    retry_at: f64,
    /// Whether I turned sync off on the account is only known once my preferences are in.
    pub prefs_known: bool,
    /// Something changed: look at the drafts again.
    pub dirty: bool,
    /// Which drafts to look at: these keys, the open boxes (now and at the last look), or `all` of them.
    check: HashSet<BoxKey>,
    pub open: Vec<BoxKey>,
    all: bool,
}

impl SyncState {
    /// Does a burn-on-read draft of another device wait for this box?
    pub(crate) fn burns_elsewhere(&self, key: &BoxKey) -> bool {
        self.foreign.get(key) == Some(&None)
    }

    /// Is `text`, now in this box, held back here?
    pub(crate) fn holds(&self, key: &BoxKey, text: &str) -> bool {
        self.held.get(key).filter(|_| !text.trim().is_empty()).is_some_and(|h| match h {
            Hold::Old(was) => only_removed(was, text),
            Hold::Deleted(was) => *was == hash(text),
        })
    }

    /// The recoverable and held texts of the last run.
    pub(crate) fn restore(&mut self, saved: &store::Drafts) {
        let oldest = store::unix_now() - store::MAX_DRAFT_AGE_DAYS * 86_400;
        for (key, d) in saved.kept.iter().filter(|d| d.at >= oldest).filter_map(|d| Some((BoxKey::parse(&d.key)?, d))).take(store::MAX_DRAFTS) {
            self.kept.entry(key).or_insert_with(|| Kept { draft: d.clone(), burns: false });
        }
        self.held.extend(saved.held.iter().filter_map(|(k, h)| Some((BoxKey::parse(k)?, Hold::Deleted(*h)))).take(store::MAX_DRAFTS));
    }
}

/// The lines above a box about its draft on other devices; `act` gets what was clicked.
/// `syncs`: drafts go to the server at all (else there is nothing to hold back).
pub(crate) fn note_ui(ui: &mut egui::Ui, state: &SyncState, key: &BoxKey, syncs: bool, act: &mut Option<(BoxKey, NoteAct)>) {
    let unshared = state.unshared.contains(key);
    if unshared || state.burns_elsewhere(key) {
        let what = if unshared { "This reply was made burn-on-read on another device. It is not saved or shared with your other devices, and is lost when you quit." } else if key.root().is_some() { "This reply was made burn-on-read on another device. What you type here is not shared with your other devices." } else { "A burn-on-read draft for this channel waits on another of your devices. What you type here is not shared with that device." };
        ui.label(kit::muted(what).size(12.0));
    }
    if let Some(h) = state.held.get(key).filter(|_| syncs) {
        if let Hold::Old(_) = h {
            ui.horizontal_wrapped(|ui| {
                ui.label(kit::muted("Left from an earlier version of this app: kept on this computer. Add to it or choose Keep as a draft to sync it; if it was meant to burn, delete it.").size(12.0));
                if ui.link(RichText::new("Keep as a draft").size(12.0).color(pal().accent)).clicked() {
                    *act = Some((key.clone(), NoteAct::Share));
                }
            });
        } else {
            ui.label(kit::muted("This draft was deleted on another device, maybe to make it burn-on-read. Your text is not shared with your other devices until you change it, a draft from another device has all of it, or the server stops offering burn-on-read. If it was meant to burn, clear it.").size(12.0));
        }
    }
    if state.kept.contains_key(key) {
        ui.horizontal_wrapped(|ui| {
            ui.label(kit::muted("This draft was changed on another device."));
            if kit::secondary_tip(ui, "Restore", true, "Adds your earlier text to the box. Nothing in the box goes.") {
                *act = Some((key.clone(), NoteAct::Restore));
            }
            if kit::secondary_tip(ui, "Dismiss", true, "Forgets your earlier text") {
                *act = Some((key.clone(), NoteAct::Dismiss));
            }
        });
    }
}

/// Seconds until a waiting draft can be written: one whose pause is over counts only while there is room for it.
fn next_wake(since: impl Iterator<Item = f64>, now: f64, room: bool) -> Option<f64> {
    since.map(|s| (s + DEBOUNCE - now).max(0.0)).filter(|left| *left > 0.0 || room).reduce(f64::min)
}

/// What is known of one draft when it is looked at: the box, and what was heard from and sent to the server.
struct Look<'a> {
    text: &'a str,
    prio: Prio,
    files: Vec<String>,
    /// The box is burn-on-read: for the server it is empty, whatever is in it.
    burn: bool,
    base: Option<&'a Base>,
    /// See `SyncState::foreign`.
    foreign: Option<Option<u64>>,
    /// Not written until it is edited (`SyncState::held`).
    held: bool,
    /// The team's drafts were read, and its channel is one of that team's.
    team_read: bool,
    team_open: bool,
    /// A write of it is out.
    busy: bool,
    /// Fewer writes are out than may be, or its box is open.
    room: bool,
    refused: Option<&'a (Option<Remote>, f64)>,
    waiting: Option<&'a (Remote, f64)>,
    now: f64,
}

#[derive(PartialEq)] // (no `Debug`: it would print what someone wrote)
enum Step {
    /// The server has it, or it is another team's (written when that is open).
    Rest,
    /// It must not, or cannot, be written now: an answer, an edit or a retry brings it back here.
    Hold,
    /// For the pause in typing, or for room. `Some`: it changed, and since when that counts.
    Wait(Option<(Remote, f64)>),
    /// Write this now; an empty text deletes the server's copy.
    Send(Remote),
}

/// The rule for what is written to the server, or deleted there.
fn decide(l: Look) -> Step {
    let text = if l.burn { "" } else { l.text };
    let (prio, files) = if text.is_empty() { Default::default() } else { (l.prio, l.files) };
    // held back here, but on the server: burn-on-read takes it away like any other
    let kept_back = l.burn && matches!(l.foreign, Some(Some(_)));
    let same_files = |b: &Base| b.files.len() == files.len() && files.iter().all(|f| b.files.contains(f)); // (in any order)
    if !kept_back && l.base.map_or(text.is_empty(), |b| b.text == hash(text) && b.prio == prio && (text.is_empty() || same_files(b))) {
        return Step::Rest;
    }
    // turning burn-on-read on takes the server's copy away even before the list is read
    let held = !l.burn && (l.held || !l.team_read);
    let refused = l.refused.is_some_and(|(r, at)| l.now < *at && r.as_ref().map_or(text.is_empty(), |r| r.text == text && r.prio == prio && r.files == files));
    if held || refused || l.busy || (l.foreign.is_some() && !kept_back) {
        return Step::Hold;
    }
    if !l.team_open {
        return Step::Rest;
    }
    // the pause counts from the last change: only a new text starts it again, and is copied; a delete does not wait for it
    let waited = l.waiting.filter(|(w, _)| w.text == text && w.prio == prio && w.files == files).map(|w| w.1);
    let since = waited.unwrap_or(if text.is_empty() { f64::NEG_INFINITY } else { l.now });
    let want = || Remote { text: text.to_string(), prio, files: files.clone() };
    if (l.room || l.burn) && since + DEBOUNCE - l.now <= 0.0 {
        return Step::Send(want());
    }
    Step::Wait(waited.is_none().then(|| (want(), since)))
}

/// The version that `theirs` and my text both started from, as a place in `known` (mine, newest first, looked at from `place`): whoever
/// wrote it may not have known my last ones.
fn common_start(known: &[&Base], place: usize, theirs: &ServerDraft) -> usize {
    let c = &theirs.copy;
    let mut from = place;
    while from + 1 < known.len()
        && let b = known[from]
        && b.mine.is_some()
        && b.at != 0
        && theirs.at - b.at < RACE
        && let old = b.full.as_deref().unwrap_or("")
        // (typed on from the middle of my last word is typed on; if it was not, `to_keep` still has that word)
        && !(b.files.iter().all(|f| c.files.contains(f) || theirs.listed.contains(f)) && (c.text.starts_with(old) || merge3::holds_all(&c.text, old)))
    {
        from += 1;
    }
    from
}

impl App {
    pub(crate) fn draft_sync_on(&self) -> bool {
        self.logged_in && self.caps.sync_drafts && self.dsync.prefs_known && !self.settings.local_drafts_only && !self.my_id().is_empty()
    }

    pub(crate) fn box_text(&self, key: &BoxKey) -> &str {
        let text = match key {
            BoxKey::Channel(id) => if self.current.as_ref() == Some(id) { Some(&self.draft) } else { self.drafts.others.get(id) },
            BoxKey::Thread(id) => self.thread.as_ref().filter(|t| t.root == *id).map(|t| &t.draft).or_else(|| self.panel.drafts.get(id)),
        };
        text.map_or("", |t| if t.trim().is_empty() { "" } else { t.as_str() })
    }

    /// Is this box's text one that an old version left, or a rest of it?
    pub(crate) fn left_by_old_version(&self, key: &BoxKey) -> bool {
        matches!(self.dsync.held.get(key), Some(Hold::Old(_))) && self.dsync.holds(key, self.box_text(key))
    }

    pub(crate) fn hold_old(&mut self, key: BoxKey) {
        let text = self.box_text(&key).to_string();
        self.dsync.held.insert(key, Hold::Old(text));
    }

    /// The other held drafts, for the settings file: by the text saved there, which has a message that could not be sent ahead of the box's.
    pub(crate) fn holds_to_save(&self) -> HashMap<String, u64> {
        let hold = |(key, h): (&BoxKey, &Hold)| {
            let (Hold::Deleted(was), name) = (h, key.to_string()) else { return None };
            let saved = self.drafts.store.items.iter().find(|d| d.key == name).filter(|_| self.dsync.holds(key, self.box_text(key)));
            Some((name, saved.map_or(*was, |d| hash(&d.text))))
        };
        self.dsync.held.iter().filter_map(hold).collect()
    }

    fn set_box(&mut self, key: &BoxKey, text: String) {
        if let Some(h) = self.dsync.held.get_mut(key) {
            // only the user ends that
            match h {
                Hold::Old(was) => was.clone_from(&text),
                Hold::Deleted(was) => *was = hash(&text),
            }
        }
        let (open, n, map, id) = match key {
            BoxKey::Channel(id) => ((self.current.as_ref() == Some(id)).then_some(&mut self.draft), 0, &mut self.drafts.others, id),
            BoxKey::Thread(id) => (self.thread.as_mut().filter(|t| t.root == *id).map(|t| &mut t.draft), 1, &mut self.panel.drafts, id),
        };
        match open {
            Some(d) => {
                if let Some(id) = self.boxes.ids[n] && let Some(mut st) = egui::TextEdit::load_state(&self.ctx, id) && let Some(mut at) = st.cursor.char_range() {
                    for c in [&mut at.primary, &mut at.secondary] {
                        c.index = merge3::follow(d, &text, c.index.into()).into();
                    }
                    st.cursor.set_char_range(Some(at));
                    st.store(&self.ctx, id);
                }
                *d = text;
            }
            None => {
                if text.is_empty() {
                    map.remove(id);
                } else {
                    map.insert(id.clone(), text);
                }
            }
        }
    }

    /// Whether putting `new` in the box holding `mine` would take the draft text past `MAX_TOTAL`. Then the server's copy stays there and
    /// nothing is written over it.
    fn over_total(&mut self, mine: &str, new: &str) -> bool {
        let held = || self.drafts.others.values().chain(self.panel.drafts.values()).chain(self.thread.as_ref().map(|t| &t.draft)).chain([&self.draft]).chain(self.dsync.kept.values().map(|k| &k.draft.text)).map(String::len).sum::<usize>();
        let over = new.len() > mine.len() && held() + new.len() - mine.len() > MAX_TOTAL;
        if over {
            self.status = "Too much draft text: some drafts from your other devices are not shown here.".into();
        }
        over
    }

    pub(crate) fn key_channel(&self, key: &BoxKey) -> Option<String> {
        match key {
            BoxKey::Channel(c) => Some(c.clone()),
            BoxKey::Thread(root) => self.thread.as_ref().filter(|t| t.root == *root).map(|t| &t.channel).or_else(|| self.dsync.threads.get(root)).cloned(),
        }
    }

    /// Is the text of this box burn-on-read? Then it is neither saved nor written to the server, and nothing from elsewhere goes into it.
    pub(crate) fn burns(&self, key: &BoxKey) -> bool {
        self.dsync.unshared.contains(key) || key.channel().is_some_and(|c| self.send.burn_channels().any(|b| b == c))
    }

    /// The priority that goes with a channel's draft (thread replies have none).
    fn box_prio(&self, key: &BoxKey) -> Prio {
        let Some(c) = key.channel() else { return Prio::default() };
        if self.send.opts.channel == c { self.send.opts.prio } else { self.send.kept.get(c).map_or_else(Prio::default, |o| o.prio) }
    }

    fn set_prio(&mut self, key: &BoxKey, prio: Prio) {
        let Some(c) = key.channel() else { return };
        if self.send.opts.channel == c {
            self.send.opts.prio = prio;
        } else if prio.is_set() || self.send.kept.contains_key(c) {
            self.send.kept.entry(c.to_string()).or_insert_with(|| SendOpts { channel: c.to_string(), ..Default::default() }).prio = prio;
        }
    }

    /// The files of a box, open or not.
    fn box_atts(&self, key: &BoxKey) -> &[Att] {
        let list = match key {
            BoxKey::Channel(id) => if self.current.as_ref() == Some(id) { Some(&self.attach.open) } else { self.attach.stash.get(id) },
            BoxKey::Thread(id) => self.thread.as_ref().filter(|t| t.root == *id).map(|t| &t.attachments).or_else(|| self.attach.threads.get(id)),
        };
        list.map_or(&[], |v| v)
    }

    fn box_atts_mut(&mut self, key: &BoxKey) -> &mut Vec<Att> {
        match (key, &mut self.thread) {
            (BoxKey::Channel(id), _) if self.current.as_ref() == Some(id) => &mut self.attach.open,
            (BoxKey::Channel(id), _) => self.attach.stash.entry(id.clone()).or_default(),
            (BoxKey::Thread(id), Some(t)) if t.root == *id => &mut t.attachments,
            (BoxKey::Thread(id), _) => self.attach.threads.entry(id.clone()).or_default(),
        }
    }

    /// Bring the files of a box in line with a version from elsewhere: what was added or removed there since `start` is added or removed
    /// here. The files I attached stay.
    fn merge_files(&mut self, key: &BoxKey, start: &[String], theirs: &ServerDraft) {
        let files = &theirs.copy.files;
        if start.is_empty() && files.is_empty() {
            return;
        }
        let list = self.box_atts_mut(key);
        list.retain(|a| !matches!(&a.up, attach::Up::Done(id) if start.contains(id) && !files.contains(id) && !theirs.listed.contains(id)));
        let here = attach::ids(list);
        for id in files.iter().filter(|id| !start.contains(id) && !here.contains(id)) {
            if list.len() >= MAX_ATTACH {
                self.status = format!("At most {MAX_ATTACH} files go with one message: a file from your other device was left out.");
                return;
            }
            let (name, size) = theirs.names.get(id).map_or(("file", 0), |(n, s)| (n.as_str(), *s));
            list.push(attach::on_server(id, name, size, &theirs.channel));
        }
    }

    /// Is this file part of a draft the server holds? Then it comes back with it.
    pub(crate) fn kept_on_server(&self, a: &Att) -> bool {
        matches!(&a.up, attach::Up::Done(id) if self.dsync.base.iter().any(|(k, b)| b.files.contains(id) && !self.burns(k) && !self.box_text(k).is_empty()))
    }

    /// What of a box was typed here: all of `mine`, its text, if that is not what the server was last known to hold (`synced`).
    fn own_text(&self, key: &BoxKey, mine: &str, synced: u64) -> String {
        if mine.is_empty() {
            return String::new();
        }
        self.dsync.own.get(key).filter(|_| hash(mine) == synced).cloned().unwrap_or_else(|| mine.to_string())
    }

    /// What to keep of a box when its text `mine` becomes `after`: `None` when no word typed here (`own`) goes, or it is kept already.
    fn to_keep(&self, key: &BoxKey, own: &str, mine: &str, after: &str) -> Option<String> {
        let old = self.dsync.kept.get(key).map(|k| k.draft.text.as_str());
        if own.trim().is_empty() || merge3::holds_all(after, own) || old.is_some_and(|o| merge3::holds_all(o, own)) {
            return None;
        }
        Some(old.map_or_else(|| mine.to_string(), |o| joined(o, mine)))
    }

    fn keep(&mut self, key: &BoxKey, text: String, burns: bool) {
        let channel = key.root().and_then(|_| self.key_channel(key)).unwrap_or_default();
        let burns = burns || self.dsync.kept.get(key).is_some_and(|k| k.burns);
        self.dsync.kept.insert(key.clone(), Kept { draft: store::Draft { key: key.to_string(), text, at: store::unix_now(), channel, plain: true }, burns });
    }

    /// Add my text again that a version from elsewhere had replaced; what is in the box stays too.
    pub(crate) fn restore_mine(&mut self, key: &BoxKey) {
        let Some(k) = self.dsync.kept.get(key) else { return };
        let burns = k.burns;
        let text = joined(self.box_text(key), &k.draft.text);
        if text.len() > MAX_BYTES {
            self.status = "Both texts are too long for one box: send or shorten what is in it first.".into();
        } else if !self.over_total("", &text) {
            self.set_box(key, text);
            if burns {
                self.set_burn(key);
            }
            self.dismiss_mine(key);
        }
    }

    /// This message was sent or scheduled: what was kept of its draft goes if the message has all its words.
    pub(crate) fn draft_sent(&mut self, channel: &str, root: &str, msg: &str) {
        let key = BoxKey::of(channel, root);
        if self.dsync.kept.get(&key).is_some_and(|k| merge3::holds_all(msg, &k.draft.text)) {
            self.dismiss_mine(&key);
        }
    }

    pub(crate) fn dismiss_mine(&mut self, key: &BoxKey) {
        self.dsync.kept.remove(key);
        self.look_again(key);
    }

    fn look_again(&mut self, key: &BoxKey) {
        self.drafts.fp = None;
        self.dsync.dirty = true;
        self.dsync.check.insert(key.clone());
    }

    pub(crate) fn note_act(&mut self, key: &BoxKey, act: NoteAct) {
        match act {
            NoteAct::Restore => self.restore_mine(key),
            NoteAct::Dismiss => self.dismiss_mine(key),
            NoteAct::Share => {
                self.dsync.held.remove(key);
                self.look_again(key);
            }
        }
    }

    /// I sent this message, from this device or another one: a draft that is all in it is over.
    pub(crate) fn note_sent(&mut self, p: &Post) {
        self.draft_sent(&p.channel_id, &p.root_id, &p.message);
        let key = BoxKey::of(&p.channel_id, &p.root_id);
        // Sent burn-on-read elsewhere, with all of the draft as last synced: what was typed on here goes on from a burn-on-read text. (A text not
        // typed on is left to the deletion that follows.)
        let base = self.dsync.base.get(&key).filter(|b| priority::is_burn(p) && !self.dsync.burned_here.contains(&p.pending_post_id) && !self.sched.burns(p) && p.create_at >= b.at);
        if base.is_some_and(|b| b.text != hash(self.box_text(&key)) && b.full.as_ref().is_some_and(|t| merge3::holds_all(&p.message, t))) && !self.box_text(&key).is_empty() && !self.burns(&key) {
            self.set_burn(&key);
            self.heard(&key);
            self.status = "This draft was sent burn-on-read from another device, so what you typed on is burn-on-read too.".into();
        }
        if self.dsync.posted.len() >= MAX_NOTES {
            self.dsync.posted.clear(); // (a sent draft may then be offered once more)
        }
        self.dsync.posted.insert(key, (p.create_at, p.message.clone(), p.metadata.files.iter().map(|f| f.id.clone()).collect()));
    }

    /// The burn-on-read text that a quit or a switch would lose: the key of its box.
    pub(crate) fn waiting_burn_text(&self) -> Option<BoxKey> {
        let boxes = self.send.burn_channels().map(|c| BoxKey::Channel(c.into())).chain(self.dsync.unshared.iter().cloned());
        boxes.filter(|k| !self.box_text(k).is_empty()).chain(self.dsync.kept.iter().filter(|(_, k)| k.burns).map(|(key, _)| key.clone())).next()
    }

    /// Where a box is, for a message to the user.
    pub(crate) fn box_name(&self, key: &BoxKey) -> String {
        let channel = self.key_channel(key).and_then(|id| self.channels.iter().find(|c| c.id == id)).map_or_else(|| "a channel of another team".to_string(), |c| self.label(c));
        if key.root().is_some() { format!("a thread in {channel}") } else { channel }
    }

    /// This box cannot be opened any more: nothing in it could be restored, dismissed, sent or cleared.
    pub(crate) fn forget_kept(&mut self, key: &BoxKey) {
        if self.dsync.unshared.contains(key) {
            self.set_box(key, String::new()); // (first: without its mark the text would be saved)
            self.dsync.unshared.remove(key);
        } else if !self.dsync.kept.contains_key(key) {
            return;
        }
        self.dismiss_mine(key);
    }

    /// The same for a channel I am no longer in, and its threads.
    pub(crate) fn forget_kept_in(&mut self, channel: &str) {
        // (plain kept text stays: it is there again when I am back. Unless drafts are not saved: then it would stop every switch of servers)
        let ends = |k: &&BoxKey| self.burns(k) || !self.keeps_drafts() || self.dsync.kept.get(*k).is_some_and(|x| x.burns);
        let inside = |k: &&BoxKey| self.key_channel(k).as_deref() == Some(channel) || self.dsync.kept.get(*k).is_some_and(|x| x.draft.channel == channel);
        let keys: Vec<BoxKey> = self.dsync.kept.keys().chain(&self.dsync.unshared).filter(ends).filter(inside).cloned().collect();
        for key in keys {
            self.forget_kept(&key);
        }
        if self.dsync.kept.keys().any(|k| self.key_channel(k).as_deref() == Some(channel) || self.dsync.kept[k].draft.channel == channel) {
            self.dsync.left.insert(channel.to_string());
        }
    }

    /// The keys of the boxes on the screen.
    pub(crate) fn open_boxes(&self) -> Vec<BoxKey> {
        self.current.iter().cloned().map(BoxKey::Channel).chain(self.thread.iter().map(|t| BoxKey::Thread(t.root.clone()))).collect()
    }

    /// Someone is typing in this box: nothing from elsewhere goes into it now.
    fn typing(&self, key: &BoxKey) -> bool {
        self.dsync.typed.is_some_and(|t| self.now - t < DEBOUNCE) && self.open_boxes().iter().any(|k| k == key)
    }

    /// The server's word on this draft is news: compare it again, and note on disk what the server holds.
    fn heard(&mut self, key: &BoxKey) {
        self.dsync.later.remove(key); // newer word than the one held back
        self.dsync.foreign.remove(key);
        self.dsync.dirty = true;
        self.dsync.check.insert(key.clone());
        self.drafts.fp = None;
    }

    /// The server has no such draft any more: it was sent or deleted elsewhere. `at`: the version that went (0: not known).
    fn remote_gone(&mut self, key: &BoxKey, at: i64) {
        let seen = self.dsync.seen.get(key).copied().unwrap_or(0);
        if self.burns(key) || (at != 0 && at < seen) {
            return; // (a newer version was written since)
        }
        self.heard(key);
        if at != 0 {
            self.dsync.seen.insert(key.clone(), at + 1);
        }
        let base = self.dsync.base.remove(key);
        // (a message from before this version was stored has nothing to do with it)
        let (sent, sent_files) = self.dsync.posted.remove(key).filter(|p| base.as_ref().is_none_or(|b| p.0 >= b.at)).map(|p| (p.1, p.2)).unwrap_or_default();
        // Another device deletes the plain draft when burn-on-read is switched on, long before it is sent. So where the server offers that, no
        // text of a deleted draft is plain for sure.
        let burned = self.caps.burn;
        if let Some(k) = self.dsync.kept.get_mut(key) {
            k.burns |= burned;
        }
        let Some(base) = base else { return };
        if burned && !self.box_text(key).is_empty() && !self.left_by_old_version(key) {
            self.dsync.held.insert(key.clone(), Hold::Deleted(hash(self.box_text(key)))); // (it ends below, if the box is emptied)
        }
        let mine = self.box_text(key).to_string();
        // deleted the moment I wrote: whoever did it had not seen that text (longer would bring back what was sent from the other device),
        // unless all of it is in what they sent, the files too
        let all_sent = !mine.is_empty() && sent.contains(mine.trim()) && base.files.iter().all(|f| sent_files.contains(f));
        let raced = base.mine.is_some_and(|t| self.now - t < DEBOUNCE) && !all_sent;
        if raced {
            return;
        }
        if !mine.is_empty() && base.text == hash(&mine) {
            // my words are in the message that was sent, or stay here to be restored
            if let Some(text) = self.to_keep(key, &self.own_text(key, &mine, base.text), &mine, &sent) {
                if text.len() > MAX_BYTES {
                    return; // no room to keep it: it stays in the box
                }
                self.keep(key, text, burned);
            }
            self.dsync.own.remove(key);
            self.set_box(key, String::new());
            self.set_prio(key, Prio::default());
        }
        if !base.files.is_empty() {
            // sent with that message, most likely: they cannot go with another one
            self.box_atts_mut(key).retain(|a| !matches!(&a.up, attach::Up::Done(id) if base.files.contains(id)));
        }
    }

    /// The draft was marked burn-on-read on another device. Text here goes if all that was typed here is in it (`theirs`). Else it stays, but
    /// under burn-on-read too: neither saved, shared nor sent as plain text until the user turns that off.
    fn now_burns(&mut self, key: &BoxKey, mine: &str, own: &str, theirs: &str) {
        let had = self.dsync.base.remove(key);
        self.dsync.foreign.insert(key.clone(), None);
        if let Some(k) = self.dsync.kept.get_mut(key) {
            k.burns = true; // also when only a part of it is in there
            if merge3::holds_all(theirs, &k.draft.text) {
                self.dsync.kept.remove(key);
            }
        }
        if mine.is_empty() {
            return;
        }
        if merge3::holds_all(theirs, own) {
            self.dsync.own.remove(key);
            self.set_box(key, String::new());
            self.set_prio(key, Prio::default());
            if let Some(b) = had {
                self.box_atts_mut(key).retain(|a| !matches!(&a.up, attach::Up::Done(id) if b.files.contains(id)));
            }
        } else if had.is_some() {
            // (a text here that never was that draft stays as it is)
            self.set_burn(key);
            self.status = "This draft was made burn-on-read on another device, so it is burn-on-read here too.".into();
        }
    }

    /// The text of this box is burn-on-read from now on. (A reply cannot be sent so, but it is not saved or shared either.)
    fn set_burn(&mut self, key: &BoxKey) {
        if key.root().is_some() {
            self.dsync.unshared.insert(key.clone());
        } else if let Some(c) = key.channel() {
            if self.send.opts.channel == c {
                self.send.opts.burn = true;
            } else {
                self.send.kept.entry(c.to_string()).or_insert_with(|| SendOpts { channel: c.to_string(), ..Default::default() }).burn = true;
            }
        }
    }

    /// Take a version of a draft that another device wrote.
    fn take_remote(&mut self, key: BoxKey, theirs: ServerDraft) {
        if self.burns(&key) {
            return; // nothing from elsewhere goes into a burn-on-read box, and nothing in it is compared
        }
        let seen = self.dsync.seen.get(&key).copied().unwrap_or(0);
        let words = hash(&theirs.copy.text);
        let mut base = self.dsync.base.get(&key).cloned().unwrap_or_default();
        if base.text != words && self.dsync.wrote.get(&key).is_some_and(|w| w.contains(&words)) {
            base = Base { text: words, ..Default::default() };
        }
        let known: Vec<&Base> = std::iter::once(&base).chain(&base.past).collect();
        // an old version counts only when a write of mine replaced it unseen
        let late = theirs.at != 0 && theirs.at < seen;
        let place = if late { known.iter().position(|b| b.at <= theirs.at).unwrap_or(0) } else { 0 };
        if late && (theirs.burn || place == 0 || known[place].at == theirs.at) {
            return;
        }
        if !theirs.burn && self.typing(&key) {
            if self.dsync.later.get(&key).is_none_or(|l| l.at <= theirs.at) {
                self.dsync.seen.insert(key.clone(), seen.max(theirs.at));
                self.dsync.foreign.insert(key.clone(), Some(words));
                self.dsync.later.insert(key, theirs);
                self.dsync.later_at = Some(self.now);
            }
            return;
        }
        self.heard(&key);
        self.dsync.seen.insert(key.clone(), seen.max(theirs.at));
        let c = &theirs.copy;
        let mine = self.box_text(&key).to_string();
        let own = self.own_text(&key, &mine, base.text);
        if theirs.burn {
            self.now_burns(&key, &mine, &own, &c.text);
            return;
        }
        if !theirs.root.is_empty() {
            self.dsync.threads.insert(theirs.root.clone(), theirs.channel.clone());
        }
        let start = known[common_start(&known, place, &theirs)];
        let text = if start.full.is_some() {
            start.full.as_deref()
        } else if start.text == hash(&mine) {
            Some(mine.as_str())
        } else {
            (start.text == words).then_some(c.text.as_str())
        };
        let too_long = mine.len() > MAX_BYTES && text != Some(c.text.as_str()); // (not worth the time of a merge)
        let both = match if too_long { merge3::Merged::Both(format!("{mine}\n{}", c.text)) } else { merge3::merge(text, &mine, &c.text) } {
            merge3::Merged::Mine => mine.clone(),
            merge3::Merged::Theirs => c.text.clone(),
            merge3::Merged::Both(text) => text,
        };
        debug_assert!(mine.is_empty() || !both.trim().is_empty(), "only the user empties a box: that deletes the draft on the server");
        // what the box gets is a plain draft on the server with all of my words: there is nothing to hold back
        // (the same words in another order are not enough: then my text stays in the box as well)
        let all_there = !late && both == c.text && merge3::holds_all(&c.text, &mine);
        let keep = if too_long { None } else { self.to_keep(&key, &own, &mine, &both) };
        if both != mine {
            if both.len() > MAX_BYTES || keep.as_ref().is_some_and(|k| k.len() > MAX_BYTES) {
                // mine stays here, theirs stays there: nothing is written over it
                self.dsync.foreign.insert(key.clone(), Some(words));
                self.dsync.later.insert(key, theirs);
                self.status = "A draft was also changed on another device. Both are too long for one box: this one is not synced.".into();
                return;
            }
            if self.over_total(&mine, &both) {
                self.dsync.foreign.insert(key, Some(words));
                return;
            }
            if !mine.is_empty() && both != c.text {
                self.status = "A draft was also changed on another device: both texts are in the message box.".into();
            }
            // of what is kept, only the words still in the box have to be watched further
            self.dsync.own.insert(key.clone(), if merge3::holds_all(&both, &own) { own } else { merge3::still_in(&own, &both) });
            if let Some(text) = keep {
                self.keep(&key, text, false);
            }
            self.set_box(&key, both);
        }
        if all_there {
            self.dsync.held.remove(&key);
        }
        if !self.box_text(&key).is_empty() {
            self.merge_files(&key, &start.files, &theirs);
        }
        let new = Base { at: theirs.at, ..Base::hashed(words, c) };
        if late {
            // the server holds my version; this one has been dealt with
            if let Some(b) = self.dsync.base.get_mut(&key) {
                b.past.insert(place - 1, new);
            }
            return;
        }
        if self.box_prio(&key) == base.prio && !self.box_text(&key).is_empty() {
            self.set_prio(&key, c.prio);
        }
        // (my own version read back stays mine)
        if new.at == 0 || new.at != base.at || new.text != base.text {
            self.dsync.base.insert(key, new.after(base));
        } else if let Some(b) = self.dsync.base.get_mut(&key) {
            (b.prio, b.files) = (new.prio, new.files);
        }
    }

    pub(crate) fn on_draft_live(&mut self, deleted: bool, d: ServerDraft) {
        if !self.draft_sync_on() || !self.channels.iter().any(|c| c.id == d.channel) {
            return; // another team's: read when that team is opened
        }
        let key = d.key();
        self.dsync.touched.insert(key.clone());
        if deleted {
            self.remote_gone(&key, d.at);
        } else {
            self.take_remote(key, d);
        }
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
                self.take_remote(key, d);
            }
        }
        // what was in step with the server and is not in its list any more was sent or deleted elsewhere
        let gone: Vec<BoxKey> = self.dsync.base.keys().filter(|k| complete && !seen.contains(*k) && !self.dsync.touched.contains(*k) && self.key_channel(k).is_some_and(|c| self.channels.iter().any(|x| x.id == c))).cloned().collect();
        for key in gone {
            self.remote_gone(&key, 0);
        }
        // (what my last run left there is dealt with: the same words typed again are news)
        let old: Vec<BoxKey> = self.dsync.wrote.keys().filter(|k| self.key_channel(k).is_some_and(|c| self.channels.iter().any(|x| x.id == c))).cloned().collect();
        old.iter().for_each(|k| drop(self.dsync.wrote.remove(k)));
        self.dsync.team = Some(team);
        (self.dsync.dirty, self.dsync.all) = (true, true);
    }

    pub(crate) fn on_draft_saved(&mut self, key: BoxKey, sent: Option<Remote>, error: Option<String>) {
        if self.dsync.busy.remove(&key).is_none() {
            return; // not ours (a session that ended)
        }
        self.dsync.dirty = true;
        self.dsync.check.insert(key.clone());
        self.drafts.fp = None;
        let at = self.dsync.stamps.remove(&key).unwrap_or(0);
        match error {
            Some(_) => {
                let again = if sent.is_none() { self.now + RETRY_DELETE } else { f64::INFINITY };
                if sent.is_none() {
                    self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(RETRY_DELETE + 0.5));
                }
                self.dsync.refused.insert(key, (sent, again));
            }
            None => {
                self.dsync.refused.remove(&key);
                if sent.is_none() && self.burns(&key) {
                    // the held-back copy is gone too: nothing to merge when burn-on-read goes off
                    self.dsync.foreign.remove(&key);
                    self.dsync.later.remove(&key);
                }
                let seen = self.dsync.seen.get(&key).copied().unwrap_or(0);
                let before = self.dsync.base.remove(&key);
                match sent {
                    Some(_) if at != 0 && at < seen => {
                        // another device wrote after me: that version stands, not mine
                        if let Some(b) = before {
                            self.dsync.base.insert(key, b);
                        }
                    }
                    Some(s) => {
                        self.dsync.seen.insert(key.clone(), seen.max(at));
                        if self.dsync.burns_elsewhere(&key) {
                            self.dsync.foreign.remove(&key); // mine replaced it: a plain copy, to be deleted if the box burns now
                        }
                        self.dsync.base.insert(key, Base { at, mine: Some(self.now), ..Base::from(&s) }.after(before.unwrap_or_default()));
                    }
                    // a copy of the deleted version may still be on its way here
                    None => drop(before.map(|b| self.dsync.seen.insert(key, seen.max(b.at + 1)))),
                }
            }
        }
    }

    /// What the server says about burn-on-read. When that changed, what became of the drafts is asked again: a deletion means something else now.
    pub(crate) fn on_burn_offered(&mut self, on: bool, secs: u32) {
        let came_on = on && !self.caps.burn;
        if self.caps.burn != on {
            self.drafts_stale();
            // every app hears of it at the same moment: spread their questions over ten seconds, by user
            let wait = (hash(self.my_id()) % 10_000) as f64 / 1000.0;
            self.dsync.retry_at = self.now + wait;
            self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
        (self.caps.burn, self.caps.burn_secs, self.burn.secs) = (on, secs, secs);
        if came_on {
            self.check_listed_posts();
        }
    }

    /// The connection came back: events may have been missed.
    pub(crate) fn drafts_stale(&mut self) {
        (self.dsync.team, self.dsync.retry_at, self.dsync.again) = (None, 0.0, self.dsync.fetching);
    }

    /// Once a frame: read the team's drafts when due, and send what differs. Cheap when nothing changed.
    pub(crate) fn draft_sync_tick(&mut self) {
        if self.logged_in && self.dsync.prefs_retry_at.is_some_and(|t| self.now >= t) {
            self.dsync.prefs_retry_at = None;
            self.load_prefs();
        }
        if !self.draft_sync_on() {
            self.dsync.team = None; // switched on again: read first
            return;
        }
        if self.dsync.dirty {
            self.watch_burn_channels();
        }
        let Some(team) = self.team_id() else { return };
        let team_read = self.dsync.team.as_deref() == Some(team);
        if !team_read && !self.dsync.fetching && self.dsync.busy.is_empty() && self.now >= self.dsync.retry_at && !self.channels.is_empty() {
            let team = team.to_string();
            self.fetch_drafts(team);
            return;
        }
        if self.dsync.later_at.is_some_and(|t| self.now >= t) {
            (self.dsync.later_at, self.dsync.dirty) = (None, true);
        }
        let due = self.dsync.refused.values().any(|(_, at)| self.now >= *at);
        if !std::mem::take(&mut self.dsync.dirty) && self.dsync.waiting.is_empty() && !due {
            return;
        }
        self.take_held_back();
        if let Some(th) = &self.thread {
            self.dsync.threads.insert(th.root.clone(), th.channel.clone());
        }
        let open = self.open_boxes();
        for key in self.keys_to_check(&open) {
            self.sync_box(key, team_read, &open);
        }
        // wake when the next pause ends; with no room left, an answer wakes us
        let room = self.dsync.busy.len() < MAX_WRITES;
        if let Some(wait) = next_wake(self.dsync.waiting.values().map(|(_, since)| *since), self.now, room) {
            self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
    }

    /// A channel got or lost burn-on-read: look at its box again.
    fn watch_burn_channels(&mut self) {
        let burning: HashSet<String> = self.send.burn_channels().map(String::from).collect();
        if self.dsync.burning.difference(&burning).next().is_some() {
            self.drafts_stale(); // another device may have written meanwhile
        }
        self.dsync.check.extend(self.dsync.burning.symmetric_difference(&burning).cloned().map(BoxKey::Channel));
        self.dsync.burning = burning;
    }

    fn fetch_drafts(&mut self, team: String) {
        self.dsync.fetching = true;
        self.dsync.touched.clear();
        self.dsync.refused.clear();
        self.dsync.foreign.clear(); // the list says which are still there
        self.dsync.later.clear();
        self.cmd(Cmd::DraftsFetch(team));
    }

    /// Versions from elsewhere that were held back go into their boxes, where that can be done now.
    fn take_held_back(&mut self) {
        // nobody types there any more, or it was sent or shortened since it was held back: there may be room for theirs now
        let (busy, fits): (Vec<BoxKey>, Vec<BoxKey>) = self.dsync.later.iter().filter(|(k, d)| !self.burns(k) && self.box_text(k).len() + d.copy.text.len() + self.dsync.kept.get(*k).map_or(0, |k| k.draft.text.len()) < MAX_BYTES).map(|(k, _)| k.clone()).partition(|k| self.typing(k));
        if let (false, Some(typed)) = (busy.is_empty(), self.dsync.typed) {
            self.dsync.later_at = Some(typed + DEBOUNCE);
            self.ctx.request_repaint_after(std::time::Duration::from_secs_f64((typed + DEBOUNCE - self.now).max(0.0)));
        }
        for key in fits {
            if let Some(d) = self.dsync.later.remove(&key) {
                self.take_remote(key, d);
            }
        }
    }

    /// The boxes to compare with the server now. `open`: those on the screen.
    fn keys_to_check(&mut self, open: &[BoxKey]) -> HashSet<BoxKey> {
        // only what can have changed is looked at: comparing every draft on every frame cost too much
        let mut keys = std::mem::take(&mut self.dsync.check);
        keys.extend(std::mem::replace(&mut self.dsync.open, open.to_vec()));
        keys.extend(open.iter().cloned());
        keys.extend(self.attach.stash.iter().filter(|(_, l)| !l.is_empty()).map(|(c, _)| BoxKey::Channel(c.clone())));
        keys.extend(self.attach.threads.iter().filter(|(_, l)| !l.is_empty()).map(|(r, _)| BoxKey::Thread(r.clone())));
        keys.extend(self.drafts.others.take_changed().into_iter().map(BoxKey::Channel));
        keys.extend(self.panel.drafts.take_changed().into_iter().map(BoxKey::Thread));
        if std::mem::take(&mut self.dsync.all) {
            keys.extend(self.dsync.base.keys().cloned());
            keys.extend(self.drafts.others.keys().cloned().map(BoxKey::Channel));
            keys.extend(self.panel.drafts.keys().cloned().map(BoxKey::Thread));
        }
        keys.extend(self.dsync.refused.iter().filter(|(_, (_, at))| self.now >= *at).map(|(k, _)| k.clone()));
        let room = MAX_WRITES.saturating_sub(self.dsync.busy.len());
        keys.extend(self.dsync.waiting.iter().filter(|(_, (_, since))| since + DEBOUNCE - self.now <= 0.0).take(room).map(|(k, _)| k.clone()));
        keys
    }

    /// Compare one box with what the server holds, and write it if that is due.
    fn sync_box(&mut self, key: BoxKey, team_read: bool, open: &[BoxKey]) {
        if self.dsync.unshared.contains(&key) && self.box_text(&key).is_empty() {
            self.dsync.unshared.remove(&key);
            self.drafts_stale(); // nothing was read into that box: another device may have written meanwhile
        }
        let burn = self.burns(&key);
        // (`team_read`: only then is it known whether burn-on-read is offered)
        if self.dsync.held.get(&key).is_some_and(|h| (team_read && !self.caps.burn && matches!(h, Hold::Deleted(_))) || !self.dsync.holds(&key, self.box_text(&key))) {
            self.dsync.held.remove(&key); // changed here, empty, or no draft can be burn-on-read (an old one could, when it was typed)
            self.drafts.fp = None;
        }
        let channel = self.key_channel(&key).filter(|c| self.channels.iter().any(|x| x.id == *c));
        let look = Look {
            text: self.box_text(&key),
            prio: self.box_prio(&key),
            files: attach::ids(self.box_atts(&key)),
            burn,
            base: self.dsync.base.get(&key),
            foreign: self.dsync.foreign.get(&key).copied(),
            held: self.dsync.held.contains_key(&key) || (HOLD_BACK_WHERE_BURN_IS_OFFERED && self.caps.burn && key.channel().is_some() && !self.box_text(&key).is_empty()),
            team_read,
            team_open: channel.is_some(),
            busy: self.dsync.busy.contains_key(&key),
            room: self.dsync.busy.len() < MAX_WRITES || open.contains(&key),
            refused: self.dsync.refused.get(&key),
            waiting: self.dsync.waiting.get(&key),
            now: self.now,
        };
        let (want, channel) = match (decide(look), channel) {
            (Step::Send(want), Some(channel)) => (want, channel),
            (Step::Wait(new), _) => {
                if let Some(new) = new {
                    self.dsync.waiting.insert(key, new);
                }
                return;
            }
            (step, _) => {
                self.dsync.waiting.remove(&key);
                if !matches!(step, Step::Hold) {
                    self.dsync.refused.remove(&key);
                }
                return;
            }
        };
        self.send_draft(key, channel, want);
    }

    fn send_draft(&mut self, key: BoxKey, channel: String, want: Remote) {
        self.dsync.waiting.remove(&key);
        if self.dsync.base.get(&key).is_none_or(|b| b.text != hash(&want.text)) {
            self.dsync.own.insert(key.clone(), want.text.clone());
        }
        self.dsync.busy.insert(key.clone(), (!want.text.is_empty()).then(|| hash(&want.text)));
        self.drafts.fp = None; // the notes on disk name what is on its way
        self.dsync.refused.remove(&key);
        let root = key.root().unwrap_or("").to_string();
        let draft = (!want.text.is_empty()).then_some(want);
        self.cmd(Cmd::DraftSave { key, channel, root, draft });
    }

    /// What to note on disk about the server's copies, so that after a restart an old text here is not mistaken for a new one and a
    /// deletion that was not confirmed is still made. `deleted_only`: drafts are not being saved.
    pub(crate) fn server_copies(&self, deleted_only: bool) -> Vec<store::Synced> {
        let gone = |key: &BoxKey| self.burns(key) || self.box_text(key).is_empty();
        let known = self.dsync.base.iter().map(|(k, b)| (k, b.text));
        // a write whose answer is not in yet may have arrived, and a draft held back here goes too when its box burns
        let maybe = self.dsync.busy.iter().chain(self.dsync.foreign.iter().filter(|(k, _)| self.burns(k))).filter_map(|(k, h)| Some((k, (*h)?)));
        let left = self.dsync.wrote.iter().flat_map(|(k, w)| w.iter().map(move |h| (k, *h)));
        let mut notes: Vec<store::Synced> = known
            .chain(maybe)
            .chain(left)
            .map(|(key, hash)| {
                let channel = key.root().and_then(|r| self.dsync.threads.get(r)).cloned().unwrap_or_default();
                store::Synced { key: key.to_string(), channel, hash, deleted: gone(key) }
            })
            .filter(|n| n.deleted || !deleted_only)
            .collect();
        notes.sort_by(|a, b| (!a.deleted, &a.key, a.hash).cmp(&(!b.deleted, &b.key, b.hash)));
        notes.dedup_by(|a, b| a.key == b.key && a.hash == b.hash);
        notes.truncate(MAX_NOTES);
        notes
    }

    /// The other half, at sign-in. A copy counts again when its text is restored with it, or when it is a deletion still to be made.
    /// Text that was cut when saved, or saved for a message that failed to send, is not compared with the server's copy.
    pub(crate) fn restore_server_copies(&mut self, saved: &[store::Draft]) {
        for n in self.drafts.store.server.iter().take(MAX_NOTES) {
            let Some(key) = BoxKey::parse(&n.key) else { continue };
            let text = saved.iter().find(|d| d.key == n.key);
            let counts = if n.deleted { text.is_none() } else { text.is_some_and(|d| d.text.len() < store::MAX_DRAFT_BYTES - 3) };
            if !counts {
                continue;
            }
            if let Some(root) = key.root() {
                if safe_id(&n.channel).is_err() {
                    continue;
                }
                self.dsync.threads.insert(root.to_string(), n.channel.clone());
            }
            self.dsync.base.insert(key.clone(), Base { text: n.hash, ..Default::default() });
            self.dsync.wrote.entry(key).or_default().push(n.hash);
        }
    }
}

#[cfg(test)]
mod tests;
