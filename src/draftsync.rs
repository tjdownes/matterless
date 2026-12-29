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
/// Most files of one draft (the server's limit).
const MAX_FILES: usize = 10;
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
        let names: HashMap<String, (String, u64)> = v["metadata"]["files"].as_array().into_iter().flatten().take(MAX_FILES).filter_map(|f| {
            let size = f["size"].as_u64().unwrap_or(0).min(MAX_UPLOAD);
            Some((safe_id(f["id"].as_str()?).ok()?.to_string(), (clean_name(f["name"].as_str().unwrap_or("file")), size)))
        }).collect();
        // the server describes the files that can still be sent; without any description it failed to look
        let there = |id: &str| names.contains_key(id) || !v["metadata"].is_object();
        let listed: Vec<String> = v["file_ids"].as_array().into_iter().flatten().filter_map(|f| safe_id(f.as_str()?).ok().map(String::from)).take(MAX_FILES).collect();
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
            if list.len() >= MAX_FILES {
                self.status = format!("At most {MAX_FILES} files go with one message: a file from your other device was left out.");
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
            let burning: HashSet<String> = self.send.burn_channels().map(String::from).collect();
            if self.dsync.burning.difference(&burning).next().is_some() {
                self.drafts_stale(); // another device may have written meanwhile
            }
            self.dsync.check.extend(self.dsync.burning.symmetric_difference(&burning).cloned().map(BoxKey::Channel));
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
            self.dsync.later.clear();
            self.cmd(Cmd::DraftsFetch(team));
            return;
        }
        if self.dsync.later_at.is_some_and(|t| self.now >= t) {
            (self.dsync.later_at, self.dsync.dirty) = (None, true);
        }
        let due = self.dsync.refused.values().any(|(_, at)| self.now >= *at);
        if !std::mem::take(&mut self.dsync.dirty) && self.dsync.waiting.is_empty() && !due {
            return;
        }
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
        if let Some(th) = &self.thread {
            self.dsync.threads.insert(th.root.clone(), th.channel.clone());
        }
        // only what can have changed is looked at: comparing every draft on every frame cost too much
        let now = self.now;
        let open = self.open_boxes();
        let mut keys = std::mem::take(&mut self.dsync.check);
        keys.extend(std::mem::replace(&mut self.dsync.open, open.clone()));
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
        keys.extend(self.dsync.refused.iter().filter(|(_, (_, at))| now >= *at).map(|(k, _)| k.clone()));
        let room = MAX_WRITES.saturating_sub(self.dsync.busy.len());
        keys.extend(self.dsync.waiting.iter().filter(|(_, (_, since))| since + DEBOUNCE - now <= 0.0).take(room).map(|(k, _)| k.clone()));
        for key in keys {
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
                now,
            };
            let (want, channel) = match (decide(look), channel) {
                (Step::Send(want), Some(channel)) => (want, channel),
                (Step::Wait(new), _) => {
                    if let Some(new) = new {
                        self.dsync.waiting.insert(key, new);
                    }
                    continue;
                }
                (step, _) => {
                    self.dsync.waiting.remove(&key);
                    if !matches!(step, Step::Hold) {
                        self.dsync.refused.remove(&key);
                    }
                    continue;
                }
            };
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
        // wake when the next pause ends; with no room left, an answer wakes us
        let room = self.dsync.busy.len() < MAX_WRITES;
        if let Some(wait) = next_wake(self.dsync.waiting.values().map(|(_, since)| *since), now, room) {
            self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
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
mod tests {
    use super::*;

    const C: &str = "c-engineering";

    fn chan(id: &str) -> BoxKey {
        BoxKey::Channel(id.into())
    }

    fn reply() -> BoxKey {
        BoxKey::Thread("root1".into())
    }

    #[test]
    fn a_key_is_saved_as_before_and_an_odd_one_is_not_read() {
        for key in [chan("abc"), BoxKey::Thread("abc".into())] {
            assert_eq!(BoxKey::parse(&key.to_string()), Some(key));
        }
        assert_eq!((chan("abc").to_string(), reply().to_string()), ("c:abc".into(), "t:root1".into()));
        for odd in ["", "c:", "abc", "x:abc", "c:../a", "c:a:b", "t: a"] {
            assert_eq!(BoxKey::parse(odd), None, "{odd}");
        }
    }

    /// What is written to the server, held back or deleted there: one line for each part of the rule.
    #[test]
    fn what_is_sent_waits_or_stays_here() {
        const NOW: f64 = 100.0;
        let copy = |text: &str| Remote { text: text.into(), ..Default::default() };
        let (old, new, gone) = (Base::from(&copy("old")), copy("new"), copy(""));
        let with_file = Base::from(&Remote { files: vec!["f1".into(), "f2".into()], ..copy("new") });
        // typed two seconds ago, just now; the same for an emptied box
        let (rested, fresh) = ((new.clone(), NOW - DEBOUNCE), (new.clone(), NOW - 1.0));
        let (delete, other) = ((gone.clone(), f64::NEG_INFINITY), (copy("ne"), 0.0));
        // refused: this text for good, another text, a delete until later, a delete that is due again
        let (never, before) = ((Some(new.clone()), f64::INFINITY), (Some(copy("ne")), f64::INFINITY));
        let (later, due) = ((None, NOW + 1.0), (None, NOW));
        let look = |text: &'static str| Look { text, prio: Prio::default(), files: vec![], burn: false, base: Some(&old), foreign: None, held: false, team_read: true, team_open: true, busy: false, room: true, refused: None, waiting: None, now: NOW };
        let changed = |text: &str| Step::Wait(Some((copy(text), if text.is_empty() { f64::NEG_INFINITY } else { NOW })));
        let send = |text: &str| Step::Send(copy(text));
        let urgent = Prio { level: priority::Level::Urgent, ..Default::default() };
        let files = |l: &[&str]| l.iter().map(|f| f.to_string()).collect::<Vec<_>>();
        let table = [
            ("in step", look("old"), Step::Rest),
            ("nothing here or there", Look { base: None, ..look("") }, Step::Rest),
            ("the same files in another order", Look { base: Some(&with_file), files: files(&["f2", "f1"]), ..look("new") }, Step::Rest),
            ("a file fewer", Look { base: Some(&with_file), files: files(&["f1"]), ..look("new") }, Step::Wait(Some((Remote { files: files(&["f1"]), ..copy("new") }, NOW)))),
            ("another priority", Look { prio: urgent, ..look("old") }, Step::Wait(Some((Remote { prio: urgent, ..copy("old") }, NOW)))),
            // the pause
            ("a new text starts the pause", look("new"), changed("new")),
            ("typed on: it starts again", Look { waiting: Some(&other), ..look("new") }, changed("new")),
            ("during the pause", Look { waiting: Some(&fresh), ..look("new") }, Step::Wait(None)),
            ("after it", Look { waiting: Some(&rested), ..look("new") }, send("new")),
            ("after it, too many writes out", Look { waiting: Some(&rested), room: false, ..look("new") }, Step::Wait(None)),
            // deletes
            ("emptied: at once", look(""), send("")),
            ("emptied, its files and priority go too", Look { prio: urgent, files: files(&["f1"]), ..look("") }, send("")),
            ("emptied, too many writes out", Look { room: false, ..look("") }, changed("")),
            ("the same, and it waited already", Look { room: false, waiting: Some(&delete), ..look("") }, Step::Wait(None)),
            // burn-on-read: no text of it goes out, and the server's copy goes whatever else holds
            ("burns, nothing on the server", Look { burn: true, base: None, ..look("secret") }, Step::Rest),
            ("burns, a copy on the server", Look { burn: true, ..look("secret") }, send("")),
            ("the same, not read, held, no room", Look { burn: true, team_read: false, held: true, room: false, ..look("secret") }, send("")),
            ("burns, a plain copy held back here", Look { burn: true, base: None, foreign: Some(Some(1)), ..look("secret") }, send("")),
            ("burns here and on the other device", Look { burn: true, foreign: Some(None), ..look("secret") }, Step::Hold),
            // what must not be written over, or not yet
            ("a plain copy held back here", Look { foreign: Some(Some(1)), waiting: Some(&rested), ..look("new") }, Step::Hold),
            ("a burn-on-read one elsewhere", Look { foreign: Some(None), waiting: Some(&rested), ..look("new") }, Step::Hold),
            ("deleted elsewhere while I typed on", Look { held: true, base: None, waiting: Some(&rested), ..look("new") }, Step::Hold),
            ("the drafts are not read", Look { team_read: false, waiting: Some(&rested), ..look("new") }, Step::Hold),
            ("emptied, the drafts are not read", Look { team_read: false, ..look("") }, Step::Hold),
            ("a write is out", Look { busy: true, waiting: Some(&rested), ..look("new") }, Step::Hold),
            ("a write is out, and it burns", Look { busy: true, burn: true, ..look("secret") }, Step::Hold),
            ("another team's", Look { team_open: false, waiting: Some(&rested), ..look("new") }, Step::Rest),
            ("another team's, and held", Look { team_open: false, held: true, ..look("new") }, Step::Hold),
            // what the server refused
            ("this very text", Look { refused: Some(&never), waiting: Some(&rested), ..look("new") }, Step::Hold),
            ("another text", Look { refused: Some(&before), waiting: Some(&rested), ..look("new") }, send("new")),
            ("a delete, not due yet", Look { refused: Some(&later), ..look("") }, Step::Hold),
            ("a delete, due again", Look { refused: Some(&due), ..look("") }, send("")),
            ("a delete, and typed since", Look { refused: Some(&later), ..look("new") }, changed("new")),
        ];
        for (what, look, step) in table {
            assert!(decide(look) == step, "{what}");
        }
    }

    /// An app with sync on and the team's (empty) list already read; returns the commands it sends.
    fn app() -> (App, std::sync::mpsc::Receiver<Cmd>) {
        let mut app = demo::app(&egui::Context::default(), "main");
        app.me = Some(demo::me());
        (*app.channels, app.teams, app.team) = (demo::channels(), demo::teams(), 0);
        (app.logged_in, app.login.stay, app.server) = (true, true, "https://x.test".into());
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
    fn writes(rx: &std::sync::mpsc::Receiver<Cmd>) -> Vec<(BoxKey, Option<String>)> {
        rx.try_iter().filter_map(|c| match c { Cmd::DraftSave { key, draft, .. } => Some((key, draft.map(|d| d.text))), _ => None }).collect()
    }

    fn saved(app: &mut App, text: Option<&str>) {
        app.on_draft_saved(chan(C), text.map(|t| Remote { text: t.into(), ..Default::default() }), None);
    }

    fn theirs(text: &str) -> ServerDraft {
        ServerDraft { channel: C.into(), root: String::new(), copy: Remote { text: text.into(), ..Default::default() }, ..Default::default() }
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
        assert_eq!(writes(&rx), [(chan(C), Some("hello".into()))]);
        app.draft.clear();
        step(&mut app, 0.0);
        assert!(writes(&rx).is_empty(), "one write per draft at a time");
        saved(&mut app, Some("hello"));
        step(&mut app, 0.0);
        assert_eq!(writes(&rx), [(chan(C), None)]);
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
        // too long together: mine is kept and nothing is written over theirs
        app.draft = "m".repeat(MAX_BYTES);
        app.on_draft_live(false, theirs("other"));
        assert_eq!(app.draft.len(), MAX_BYTES);
        assert!(app.dsync.foreign.contains_key(&theirs("other").key()));
        // shortened: theirs is merged in after all
        app.draft = "short".into();
        app.dsync.dirty = true;
        app.draft_sync_tick();
        assert_eq!(app.draft, "other\nshort");
        assert!(!app.dsync.foreign.contains_key(&theirs("other").key()));
    }

    fn at(text: &str, at: i64) -> ServerDraft {
        ServerDraft { at, ..theirs(text) }
    }

    /// My write is answered: the server stored `text` at `at`.
    fn stored(app: &mut App, text: &str, at: i64) {
        app.dsync.busy.insert(chan(C), Some(hash(text)));
        app.dsync.stamps.insert(chan(C), at);
        app.dsync.own.insert(chan(C), text.into());
        saved(app, Some(text));
    }

    #[test]
    fn both_type_on_from_one_draft_and_nothing_comes_twice() {
        let (mut app, rx) = app();
        app.on_draft_live(false, at("hello world", 1_000));
        app.draft = "hello world, and more".into();
        app.on_draft_live(false, at("hello there\nhello world", 9_000));
        assert_eq!(app.draft, "hello there\nhello world, and more");
        app.on_draft_live(false, at("hello there\nhello world", 9_000));
        assert_eq!(app.draft, "hello there\nhello world, and more", "delivered again");
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert_eq!(writes(&rx), [(chan(C), Some("hello there\nhello world, and more".into()))]);
    }

    #[test]
    fn versions_are_ordered_by_the_servers_time() {
        for order in [[2, 3], [3, 2]] {
            let (mut app, _rx) = app();
            app.on_draft_live(false, at("one", 1_000));
            app.draft = "one\nmine".into();
            for n in order {
                app.on_draft_live(false, at(if n == 2 { "one two" } else { "one two three" }, n * 1_000));
            }
            assert_eq!(app.draft, "one two three\nmine", "{order:?}");
        }
        // a delete of an older version does not take the newer one, and a late copy does not bring back a deleted one
        let (mut app, _rx) = app();
        app.on_draft_live(false, at("new", 5_000));
        app.on_draft_live(true, at("old", 4_000));
        assert_eq!(app.draft, "new");
        app.on_draft_live(true, at("new", 5_000));
        app.on_draft_live(false, at("new", 5_000));
        assert!(app.draft.is_empty());
    }

    #[test]
    fn two_writes_that_crossed_lose_nothing() {
        // theirs, stored just after mine, was written without knowing mine
        let (mut app, _rx) = app();
        app.on_draft_live(false, at("hello", 1_000));
        app.draft = "hello world".into();
        stored(&mut app, "hello world", 9_000);
        app.on_draft_live(false, at("hello there", 9_400));
        assert_eq!(app.draft, "hello there\nhello world");
        // the other way round: mine replaced a version that I hear of later. It counts once.
        let (mut app, rx) = self::app();
        app.on_draft_live(false, at("hello", 1_000));
        app.draft = "hello world".into();
        stored(&mut app, "hello world", 9_400);
        for _ in 0..2 {
            app.on_draft_live(false, at("hello there", 9_000));
            assert_eq!(app.draft, "hello there\nhello world");
        }
        app.draft.push('!');
        app.on_draft_live(false, at("hello there", 9_000));
        assert_eq!(app.draft, "hello there\nhello world!");
        app.on_draft_live(false, at("hello", 1_000));
        assert_eq!(app.draft, "hello there\nhello world!", "what I started from is old");
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert_eq!(writes(&rx), [(chan(C), Some("hello there\nhello world!".into()))]);
        // two of mine in a row, and theirs knows neither
        let (mut two, _rx) = self::app();
        two.on_draft_live(false, at("start", 1_000));
        for (n, text) in [(5_000, "start one"), (8_000, "start one two")] {
            two.draft = text.into();
            stored(&mut two, text, n);
        }
        two.on_draft_live(false, at("top\nstart", 8_500));
        assert_eq!(two.draft, "top\nstart one two");
        // my own version read back (a reconnect) is still mine
        two.on_draft_live(false, at("top\nstart one two", 9_000));
        two.draft = "top\nstart one two three".into();
        stored(&mut two, "top\nstart one two three", 12_000);
        two.on_draft_live(false, at("top\nstart one two three", 12_000));
        two.on_draft_live(false, at("top\nstart one two\nend", 12_500));
        assert_eq!(two.draft, "top\nstart one two three\nend");
        // what someone takes out on the other device is gone here too, unless that is so soon that it may be a crossing: a doubt keeps it
        stored(&mut two, "top\nstart one two three\nend", 16_000);
        two.on_draft_live(false, at("top\nstart one three\nend", 16_500));
        assert_eq!(two.draft, "top\nstart one two three\nend");
        two.on_draft_live(false, at("top\nstart one two three\nend", 17_000));
        two.on_draft_live(false, at("top\nstart one three\nend", 77_500));
        assert_eq!(two.draft, "top\nstart one three\nend");
        // much later it is an edit of my text, not a race
        stored(&mut app, "hello there\nhello world!", 20_000);
        app.on_draft_live(false, at("hello", 81_000));
        assert_eq!(app.draft, "hello");
        // deleted elsewhere in the moment my words arrived: they stay
        app.draft = "hello, typed just now".into();
        stored(&mut app, "hello, typed just now", 90_000);
        app.on_draft_live(true, at("hello, typed just now", 90_000));
        assert_eq!(app.draft, "hello, typed just now");
        // sent there in that moment, all of it: gone here too
        let post = Post { create_at: 91_000, ..my_post(&app, "hello, typed just now", "") };
        stored(&mut app, "hello, typed just now", 90_500);
        app.note_sent(&post);
        app.on_draft_live(true, at("hello, typed just now", 90_500));
        assert!(app.draft.is_empty());
        // ... but not with a file that was attached here in that moment and is not in what was sent
        for (t, sent, left) in [(92_000, vec!["other"], 1), (93_000, vec!["other", "mine"], 0)] {
            app.draft = "hello, typed just now".into();
            stored(&mut app, "hello, typed just now", t);
            app.attach.open = vec![attach::on_server("mine", "m.txt", 5, C)];
            app.dsync.base.get_mut(&chan(C)).unwrap().files = vec!["mine".into()];
            let mut post = Post { create_at: t + 500, ..post.clone() };
            post.metadata.files = sent.iter().map(|id| crate::api::FileInfo { id: id.to_string(), ..Default::default() }).collect();
            app.note_sent(&post);
            app.on_draft_live(true, at("hello, typed just now", t));
            assert_eq!((app.attach.open.len(), app.draft.is_empty()), (left, left == 0), "{sent:?}");
        }
        app.draft = "hello, typed just now".into();
        // seen there and sent a few seconds later: gone here too
        stored(&mut app, "hello, typed just now", 95_000);
        app.now += 3.0;
        app.on_draft_live(true, at("hello, typed just now", 95_000));
        assert!(app.draft.is_empty());
    }

    #[test]
    fn a_newer_version_from_elsewhere_stands_when_my_write_is_answered_late() {
        let (mut app, rx) = app();
        app.on_draft_live(false, at("a", 1_000));
        app.draft = "a\nmine".into();
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert_eq!(writes(&rx).len(), 1);
        app.on_draft_live(false, at("a\ntheirs", 5_100)); // the server had mine at 5,000
        app.dsync.stamps.insert(chan(C), 5_000);
        saved(&mut app, Some("a\nmine"));
        assert_eq!(app.draft, "a\nmine\ntheirs");
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert_eq!(writes(&rx), [(chan(C), Some("a\nmine\ntheirs".into()))]);
    }

    #[test]
    fn nothing_enters_a_box_while_someone_types_in_it() {
        let ctx = egui::Context::default();
        let (mut app, rx) = app();
        (app.ctx, app.boxes.ids[0]) = (ctx.clone(), Some(egui::Id::NULL.with("box")));
        step(&mut app, 0.0);
        app.on_draft_live(false, at("end", 1_000));
        app.sync_drafts();
        for typed in ["m end", "my end"] {
            app.draft = typed.into();
            step(&mut app, 1.0);
            app.on_draft_live(false, at("top\nend", 2_000));
            assert_eq!(app.draft, typed);
        }
        composer::set_selection(&ctx, app.boxes.ids[0].unwrap(), (2, 2));
        step(&mut app, 1.0);
        assert_eq!(app.draft, "my end", "still typing");
        step(&mut app, 1.5);
        assert_eq!(app.draft, "top\nmy end", "after the pause, without another event");
        assert_eq!(composer::selection(&ctx, app.boxes.ids[0].unwrap(), &app.draft), (6, 6), "the cursor is still after my word");
        assert!(writes(&rx).is_empty(), "nothing was written over theirs");
        step(&mut app, 3.0);
        assert_eq!(writes(&rx), [(chan(C), Some("top\nmy end".into()))]);
    }

    /// Two devices and a server, typing, sending events and answers in any order: both end with the same text, and each word is in it at
    /// least as often as either device typed it.
    #[test]
    fn two_devices_end_with_the_same_text_and_every_word() {
        let mut seed = 11u64;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % n
        };
        const COMMON: [&str; 15] = ["the", "the", "the", "a", "and", "report", "cafe", ".", ",", "?", "(", "-", "👨\u{200d}👩\u{200d}👧", "\u{1112}\u{1161}\u{11ab}", "🇨🇦"];
        const GAPS: [&str; 10] = [" ", " ", " ", " ", " ", "\n", "\n  ", "\n \n", "", "\t"];
        let rounds = std::env::var("DRAFT_ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(60);
        let signs = |s: &str| {
            let mut n = HashMap::<String, usize>::new();
            let spaced: String = unicode_segmentation::UnicodeSegmentation::graphemes(s, true).flat_map(|g| if g.starts_with(char::is_alphanumeric) { ["", g, ""] } else { [" ", g, " "] }).collect();
            spaced.split_whitespace().for_each(|w| *n.entry(w.to_string()).or_default() += 1);
            n
        };
        let mut lost = Vec::new();
        // of the first kind of round, where each types new words at its own end of the text: those with a word in it twice
        let (mut apart_rounds, mut twice, mut restorable) = (0, 0, 0);
        for round in 0..rounds {
            let mut devices = [app(), app()];
            // the server: its clock and text; per device the events, and the answer, still on their way
            let (mut clock, mut held) = (1_000, String::new());
            let mut events: [std::collections::VecDeque<ServerDraft>; 2] = Default::default();
            let mut answers: [Option<(Remote, i64)>; 2] = Default::default();
            let mut typed = [const { String::new() }; 2];
            let apart = round % 2 == 0;
            // half of the rounds: one device hears nothing for over a minute and then writes over what it never saw
            let cut = round % 4 >= 2;
            if apart {
                for (app, _) in &mut devices {
                    app.on_draft_live(false, at("middle", 1));
                }
            }
            let mut last_write = 0;
            for turn in 0..240 {
                let d = next(2);
                clock += if turn < 150 { 1 + next(700) as i64 } else { 2_500 };
                if cut && turn == 75 {
                    clock += 70_000;
                }
                let deaf = cut && d == 0 && (50..110).contains(&turn);
                let (app, rx) = &mut devices[d];
                if turn < 150 && next(5) == 0 {
                    let word = if apart || next(3) == 0 { format!("w{turn}") } else { COMMON[next(COMMON.len())].to_string() };
                    typed[d] += &format!(" {word}");
                    let gap = if apart { " " } else { GAPS[next(GAPS.len())] };
                    // (a word never grows together with its neighbour, that would be another word)
                    let glued = |x: Option<char>, y: Option<char>| gap.is_empty() && x.is_some_and(char::is_alphanumeric) && y.is_some_and(char::is_alphanumeric);
                    if if apart { d == 0 } else { next(3) == 0 } {
                        let gap = if glued(word.chars().last(), app.draft.chars().next()) { " " } else { gap };
                        app.draft = format!("{word}{gap}{}", app.draft);
                    } else {
                        let gap = if glued(app.draft.chars().last(), word.chars().next()) { " " } else { gap };
                        app.draft += &format!("{gap}{word}");
                    }
                }
                app.now = clock as f64 / 1000.0;
                step(app, 0.0);
                for cmd in rx.try_iter() {
                    if let Cmd::DraftSave { draft, .. } = cmd {
                        let r = draft.expect("nobody emptied a box");
                        held = r.text.clone();
                        last_write = turn;
                        events[1 - d].push_back(at(&r.text, clock));
                        answers[d] = Some((r, clock));
                    }
                }
                if (next(2) == 0 || turn >= 150) && let Some((r, t)) = answers[d].take() {
                    app.dsync.stamps.insert(chan(C), t);
                    app.on_draft_saved(chan(C), Some(r), None);
                }
                if !deaf && (next(2) == 0 || turn >= 150) {
                    for e in events[d].drain(..) {
                        app.on_draft_live(false, e);
                    }
                }
            }
            let kept = [0, 1].map(|d| devices[d].0.dsync.kept.values().map(|k| signs(&k.draft.text)).next().unwrap_or_default());
            restorable += usize::from(kept.iter().any(|k| !k.is_empty()));
            let [a, b] = devices.map(|(app, _)| app.draft.clone());
            assert!(a == b && a == held, "round {round}: {a:?} {b:?} {held:?}");
            assert!(last_write < 230, "round {round}: they never stop writing: {a:?}");
            let there = signs(&a);
            // (a sign typed twice may be once in the box and once in the kept text; the numbered words are typed only once)
            for (t, kept) in typed.iter().zip(&kept) {
                lost.extend(signs(t).into_iter().filter(|(w, n)| [&there, kept].iter().filter_map(|m| m.get(w)).sum::<usize>() < *n).map(|(w, _)| format!("round {round}: {w} in {a:?}")));
            }
            apart_rounds += usize::from(apart && !cut);
            twice += usize::from(apart && !cut && there.values().any(|n| *n > 1));
        }
        println!("{rounds} rounds, {} words lost, text twice in {twice} of the {apart_rounds} rounds typed at two ends, text to restore in {restorable}", lost.len());
        assert!(rounds < 60 || restorable > 0, "no late overwrite was tried");
        assert!(lost.is_empty(), "{lost:#?}");
        // (the server does not say which version a device started from, so that is a guess, and a doubt keeps both)
        assert!(twice * 5 <= apart_rounds, "text came twice in {twice} of {apart_rounds} rounds");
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
        assert_eq!(writes(&rx), [(chan(C), None)], "the server copy goes away at once");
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
        assert_eq!(app.box_prio(&chan(C)).level, priority::Level::Urgent);
    }

    #[test]
    fn after_a_restart_an_old_saved_copy_is_replaced_and_an_unsent_one_is_kept() {
        for (synced, gone_shows) in [(true, ""), (false, "offline edit")] {
            let (mut app, rx) = app();
            app.draft = "offline edit".into();
            if synced {
                app.dsync.base.insert(chan(C), Base::from(&Remote { text: "offline edit".into(), ..Default::default() }));
            }
            app.sync_drafts();
            assert_eq!(!app.drafts.store.server.is_empty(), synced);
            let stored = app.drafts.store.clone();
            (app.dsync, app.drafts.store) = (Default::default(), stored);
            app.draft.clear();
            app.restore_drafts();
            (app.draft, app.dsync.prefs_known) = (app.drafts.others.remove(C).unwrap(), true);
            step(&mut app, 0.0);
            assert!(writes(&rx).is_empty(), "nothing is written before the list is read");
            let team = app.team_id().unwrap().to_string();
            app.on_drafts_fetched(team, Ok(vec![]));
            assert_eq!(app.draft, gone_shows, "synced {synced}");
        }
    }

    /// Quit and start again with what is on disk.
    fn restart(app: &mut App) {
        let file = serde_json::to_string(&app.config("https://x.test")).unwrap();
        start_with(app, &file);
    }

    /// Start with this settings file.
    fn start_with(app: &mut App, file: &str) {
        let stored = serde_json::from_str::<store::Config>(file).unwrap().drafts;
        (app.dsync, app.drafts.store, app.drafts.fp) = (Default::default(), stored, None);
        (app.draft, app.current, app.send) = (String::new(), None, Default::default());
        app.drafts.others.clear();
        app.restore_drafts();
        app.open_channel(C.into());
        app.dsync.prefs_known = true;
    }

    /// config.json as 0.5.0 wrote it (all fields of its `store::Config`), with a draft in the channel and one in a thread.
    fn file_of_0_5_0(app: &App) -> serde_json::Value {
        let draft = |key: &str, text: &str| serde_json::json!({"key": key, "text": text, "at": store::unix_now() - 60});
        serde_json::json!({
            "server": "https://x.test", "username": "tj", "stay_signed_in": true, "notifications": true, "token_login": false, "last_team": "", "last_channels": {},
            "drafts": {"owner": format!("https://x.test\n{}", app.my_id()), "items": [draft("c:c-engineering", "a secret"), draft("t:root1", "a secret reply")]},
            "recent_searches": [], "recent_owner": "", "settings": {"theme": "Dark", "server_categories": false, "forget_drafts": false}, "last_check": 0, "skipped_version": "",
        })
    }

    #[test]
    fn a_draft_of_an_old_version_stays_here_until_it_is_changed() {
        for burn_offered in [true, false] {
            let (mut app, rx) = app();
            app.caps.burn = burn_offered;
            let file = file_of_0_5_0(&app).to_string();
            start_with(&mut app, &file);
            let mut other = theirs("lunch?");
            other.root = "root1".into();
            // twice: the first run writes the file in the new form. The server has a draft of its own for both boxes.
            for run in 0..2 {
                app.dsync.threads.insert("root1".into(), C.into()); // (known once the thread was opened)
                fetched(&mut app, vec![theirs("lunch?"), other.clone()]);
                for _ in 0..4 {
                    step(&mut app, 3.0);
                }
                assert!(writes(&rx).is_empty(), "run {run}, burn {burn_offered}");
                for (text, mine) in [(app.draft.as_str(), "a secret"), (app.panel.drafts["root1"].as_str(), "a secret reply")] {
                    assert!(text.contains(mine) && text.matches("lunch?").count() == 1, "{text}");
                }
                restart(&mut app);
            }
            // a message that could not be sent is saved ahead of it, in one text
            app.post_message(C.into(), String::new(), "failed".into(), vec![], Default::default());
            app.give_up_pending();
            app.sync_drafts();
            restart(&mut app);
            app.dsync.threads.insert("root1".into(), C.into());
            fetched(&mut app, vec![theirs("lunch?"), other]);
            step(&mut app, 3.0);
            step(&mut app, 3.0);
            assert!(app.draft.starts_with("failed\n") && writes(&rx).is_empty());
            // changed: an ordinary draft from then on, also after a restart; the other one is not
            app.draft.push('!');
            step(&mut app, 0.0);
            step(&mut app, 3.0);
            assert_eq!(writes(&rx), [(chan(C), Some(app.draft.clone()))]);
            app.sync_drafts();
            assert_eq!(app.drafts.store.items.iter().map(|d| (d.key.as_str(), d.plain)).collect::<HashMap<_, _>>(), [("c:c-engineering", true), ("t:root1", false)].into());
            restart(&mut app);
            assert_eq!(app.dsync.held.keys().collect::<Vec<_>>(), [&reply()]);
            // emptied: nothing is left to hold, and what is typed next is an ordinary draft
            fetched(&mut app, vec![]);
            app.panel.drafts.remove("root1");
            step(&mut app, 0.0);
            assert!(app.dsync.held.is_empty());
        }
    }

    /// The app started with the file of 0.5.0, its team's (empty) list read.
    fn left_by_0_5_0(text: &str) -> (App, std::sync::mpsc::Receiver<Cmd>) {
        let (mut app, rx) = app();
        let mut file = file_of_0_5_0(&app);
        file["drafts"]["items"][0]["text"] = text.into();
        start_with(&mut app, &file.to_string());
        fetched(&mut app, vec![]);
        (app, rx)
    }

    fn rest(app: &mut App) {
        for _ in 0..3 {
            step(app, 3.0);
        }
    }

    #[test]
    fn the_same_words_in_another_order_on_the_server_do_not_release_a_held_text() {
        for (mine, there, all_there) in [("pay bob not alice", "alice not pay bob", false), ("ok", "is that ok?", true)] {
            for old in [true, false] {
                let (mut app, rx) = left_by_0_5_0(mine);
                app.caps.burn = true;
                if !old {
                    app.dsync.held.insert(chan(C), Hold::Deleted(hash(mine))); // typed on in a draft deleted elsewhere
                }
                app.on_draft_live(false, theirs(there));
                rest(&mut app);
                assert!(writes(&rx).is_empty(), "{mine}, old {old}");
                assert!(app.draft.contains(there) && app.dsync.held.contains_key(&chan(C)) != all_there, "{mine}, old {old}");
            }
        }
    }

    #[test]
    fn deleting_a_part_of_an_old_text_uploads_nothing_and_adding_to_it_or_the_link_does() {
        let sends = |app: &mut App, rx: &std::sync::mpsc::Receiver<Cmd>| {
            rest(app);
            writes(rx)
        };
        for (after, link) in [("a secre!", false), ("a secre", true)] {
            let (mut app, rx) = left_by_0_5_0("a secret");
            step(&mut app, 0.0); // (from here on a key touches the open box's draft only)
            step(&mut app, 0.0);
            app.draft.pop();
            assert!(sends(&mut app, &rx).is_empty(), "Backspace and a pause");
            restart(&mut app);
            fetched(&mut app, vec![]);
            assert!(app.draft == "a secre" && sends(&mut app, &rx).is_empty(), "after a restart");
            app.draft = "a sec".into();
            assert!(sends(&mut app, &rx).is_empty());
            app.draft = "a secre".into();
            assert!(sends(&mut app, &rx).is_empty(), "undone");
            if link {
                app.note_act(&chan(C), NoteAct::Share);
            } else {
                app.draft.push('!');
            }
            assert_eq!(sends(&mut app, &rx), [(chan(C), Some(after.to_string()))]);
        }
        let (mut app, rx) = left_by_0_5_0("a secret");
        app.draft.clear();
        assert!(sends(&mut app, &rx).is_empty() && !app.dsync.held.contains_key(&chan(C)));
        app.draft = "a".into();
        assert_eq!(sends(&mut app, &rx), [(chan(C), Some("a".to_string()))], "a new text");
    }

    #[test]
    fn the_link_above_an_old_text_is_pressed() {
        let (mut app, rx) = left_by_0_5_0("a secret");
        (0..3).for_each(|_| demo::frame(&mut app, vec![])); // (the demo's own sign-in)
        (app.caps.sync_drafts, app.dsync.prefs_known) = (true, true);
        let mut at = None;
        let mut frame = |app: &mut App, events| {
            let input = egui::RawInput { events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))), ..Default::default() };
            let mut out = app.ctx.clone().run_ui(input, |ui| app.main_ui(ui));
            out.textures_delta.clear();
            at = out.shapes.iter().find_map(|s| if let egui::Shape::Text(t) = &s.shape { (t.galley.text() == "Keep as a draft").then(|| t.visual_bounding_rect().center()) } else { None });
            at
        };
        for _ in 0..3 {
            frame(&mut app, vec![]);
        }
        let pos = frame(&mut app, vec![]).expect("the link");
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for events in [vec![egui::Event::PointerMoved(pos)], vec![button(true)], vec![button(false)], vec![]] {
            frame(&mut app, events);
        }
        assert!(!app.dsync.held.contains_key(&chan(C)));
        app.dsync.prefs_known = true;
        fetched(&mut app, vec![]);
        rest(&mut app);
        assert_eq!(writes(&rx), [(chan(C), Some("a secret".to_string()))]);
    }

    #[test]
    fn a_word_of_a_held_text_is_not_looked_up_until_something_is_typed() {
        for thread in [false, true] {
            let (mut app, rx) = left_by_0_5_0("tell @bobsecret");
            (0..3).for_each(|_| demo::frame(&mut app, vec![])); // (the demo's own sign-in)
            if thread {
                app.thread = Some(Thread { root: "root1".into(), channel: C.into(), draft: "tell @bobsecret".into(), posts: vec![], attachments: vec![], error: String::new(), cap: 200, cut: false, newest_missing: false, filling: None });
                app.dsync.held.insert(reply(), Hold::Old("tell @bobsecret".into()));
            }
            let asked = |app: &mut App, event: egui::Event| {
                demo::frame(app, vec![]);
                let id = app.boxes.ids[usize::from(thread)].unwrap();
                app.ctx.memory_mut(|m| m.request_focus(id));
                demo::frame(app, vec![]);
                demo::frame(app, vec![event]);
                (0..40).for_each(|_| demo::frame(app, vec![]));
                rx.try_iter().find_map(|c| if let Cmd::Complete { prefix, .. } = c { Some(prefix) } else { None })
            };
            let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
            assert_eq!(asked(&mut app, key(egui::Key::End)), None, "thread {thread}");
            assert_eq!(asked(&mut app, key(egui::Key::Backspace)), None, "thread {thread}");
            assert_eq!(asked(&mut app, egui::Event::Text("x".into())).as_deref(), Some("bobsecrex"), "thread {thread}");
        }
    }

    #[test]
    fn a_text_held_after_a_deletion_stays_held_when_a_failed_message_is_saved_ahead_of_it() {
        let (mut app, rx) = synced_secret();
        app.draft.push_str(" and more");
        app.on_draft_live(true, at("my secret plan", 9_000));
        app.post_message(C.into(), String::new(), "failed".into(), vec![], Default::default());
        app.give_up_pending();
        app.sync_drafts();
        writes(&rx);
        restart(&mut app);
        app.caps.burn = true;
        fetched(&mut app, vec![]);
        rest(&mut app);
        assert!(app.draft == "failed\nmy secret plan and more" && writes(&rx).is_empty());
        app.draft.push('!');
        rest(&mut app);
        assert_eq!(writes(&rx).len(), 1);
    }

    #[test]
    fn only_the_mark_of_a_new_version_makes_a_saved_draft_an_ordinary_one() {
        for (mark, shared) in [("true", true), ("false", false), ("null", false), ("1", false), (r#""true""#, false), ("[true]", false), ("{}", false)] {
            let (mut app, rx) = app();
            let mut file = file_of_0_5_0(&app);
            file["drafts"]["items"][0]["plain"] = serde_json::from_str(mark).unwrap();
            start_with(&mut app, &file.to_string());
            fetched(&mut app, vec![]);
            step(&mut app, 0.0);
            step(&mut app, 3.0);
            assert_eq!(writes(&rx), if shared { vec![(chan(C), Some("a secret".to_string()))] } else { vec![] }, "{mark}");
        }
    }

    #[test]
    fn a_draft_of_an_old_version_is_explained_above_its_box() {
        let (mut app, _rx) = app();
        let file = file_of_0_5_0(&app).to_string();
        start_with(&mut app, &file);
        let said = |app: &App, syncs| {
            let mut out = egui::Context::default().run_ui(Default::default(), |ui| note_ui(ui, &app.dsync, &chan(C), syncs, &mut None));
            out.textures_delta.clear();
            out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains("Left from an earlier version")))
        };
        assert!(said(&app, true) && !said(&app, false));
        fetched(&mut app, vec![]);
        app.draft.push('!');
        step(&mut app, 0.0);
        assert!(!said(&app, true));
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
        let fail = |app: &mut App| app.on_draft_saved(chan(C), None, Some("offline".into()));
        app.draft.clear();
        step(&mut app, 0.0);
        assert_eq!(writes(&rx).len(), 1);
        fail(&mut app);
        step(&mut app, 1.0);
        assert!(writes(&rx).is_empty());
        app.now += RETRY_DELETE;
        app.draft_sync_tick();
        assert_eq!(writes(&rx), [(chan(C), None)], "tried again without anything changing");
        fail(&mut app);
        app.draft = "next".into();
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        saved(&mut app, Some("next"));
        app.draft.clear();
        step(&mut app, 0.0);
        assert_eq!(writes(&rx).last(), Some(&(chan(C), None)), "the earlier failed delete does not hold this one back");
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
        assert_eq!(writes(&rx), [(chan(C), Some("help".into()))]);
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
            assert!(app.drafts.store.server[0].deleted && app.drafts.store.items.is_empty(), "no text kept (burn {burn})");
            restart(&mut app);
            step(&mut app, 0.0);
            writes(&rx);
            app.dsync.fetching = false;
            fetched(&mut app, vec![theirs("hello")]);
            step(&mut app, 0.0);
            assert_eq!((app.draft.as_str(), writes(&rx)), ("", vec![(chan(C), None)]), "burn {burn} forget {forget}");
        }
        // signing out on purpose deletes nothing on the account
        let (mut app, _rx) = synced_hello();
        app.wipe_drafts();
        app.sync_drafts();
        assert!(app.drafts.store.server.is_empty());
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
        assert!(app.draft.is_empty() && !app.box_prio(&chan(C)).is_set());
    }

    #[test]
    fn a_reply_typed_offline_is_sent_after_a_restart_without_opening_its_thread() {
        let (mut app, rx) = app();
        app.panel.drafts.insert("root1".into(), "reply".into());
        app.dsync.threads.insert("root1".into(), C.into());
        app.sync_drafts();
        assert_eq!(app.drafts.store.items[0].channel, C);
        app.panel.drafts.clear();
        restart(&mut app);
        step(&mut app, 0.0);
        app.dsync.fetching = false;
        fetched(&mut app, vec![]);
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert_eq!(writes(&rx), [(reply(), Some("reply".into()))]);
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
        assert_eq!(writes(&rx), [(chan(C), Some("mine".into()))]);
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
        assert!(app.missed.here.waiting.take().is_some());
        app.channels.clear();
        app.on_resync();
        assert!(app.missed.here.waiting.is_none(), "the start: the waiting backlog is not announced");
    }

    #[test]
    fn many_unsent_drafts_go_a_few_at_a_time_and_all_of_them() {
        let (mut app, rx) = app();
        app.draft_sync_tick();
        let ids: Vec<String> = app.channels.iter().map(|c| c.id.clone()).filter(|c| c != C).collect();
        assert!(ids.len() > MAX_WRITES);
        for id in &ids {
            app.drafts.others.insert(id.clone(), "offline".into());
        }
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        let mut sent = writes(&rx);
        assert_eq!(sent.len(), MAX_WRITES);
        app.draft = "typing".into();
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert_eq!(writes(&rx), [(chan(C), Some("typing".into()))], "the open box does not queue behind them");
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
        app.drafts.others.remove(&ids[0]);
        step(&mut app, 0.0);
        assert_eq!(writes(&rx), [(chan(&ids[0]), None)]);
    }

    #[test]
    fn server_drafts_past_the_total_cap_stay_on_the_server() {
        let (mut app, rx) = app();
        app.drafts.others.insert("other".into(), "x".repeat(MAX_TOTAL));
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
                app.drafts.others.insert("other".into(), "x".repeat(MAX_TOTAL));
            } else {
                app.draft = "m".repeat(MAX_BYTES);
            }
            app.on_draft_live(false, theirs("from my phone"));
            app.send.opts.burn = true;
            step(&mut app, 0.0);
            assert_eq!(writes(&rx).into_iter().filter(|(k, _)| *k == theirs("x").key()).collect::<Vec<_>>(), [(chan(C), None)], "over total {over_total}");
            saved(&mut app, None);
            step(&mut app, 0.0);
            assert!(app.dsync.foreign.is_empty() && app.dsync.later.is_empty() && writes(&rx).iter().all(|(k, _)| *k != theirs("x").key()));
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
        app.drafts.others.insert("other".into(), "x".repeat(MAX_TOTAL));
        app.on_draft_live(false, theirs("hello")); // my own words coming back
        app.draft = "hello, more".into();
        app.on_draft_live(false, theirs("hello"));
        app.draft.clear();
        step(&mut app, 0.0);
        assert!(writes(&rx).contains(&(chan(C), None)), "sent: the server draft goes");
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
        assert_eq!(writes(&rx), [(chan(C), Some("unsent".into()))]);
    }

    #[test]
    fn a_queued_delete_does_not_stop_the_wake_up() {
        let at = |s: &[f64], room| next_wake(s.iter().copied(), 10.0, room);
        assert_eq!(at(&[f64::NEG_INFINITY, 9.0], true), Some(0.0));
        assert_eq!(at(&[f64::NEG_INFINITY, 9.0], false), Some(DEBOUNCE - 1.0));
        assert_eq!((at(&[f64::NEG_INFINITY], false), at(&[], true)), (None, None));
    }

    #[test]
    fn a_crossing_with_shared_words_or_signs_keeps_both_texts() {
        for (start, mine, theirs) in [("hello", "hello world.", "hello there."), ("x", "x the cat", "x the dog"), ("", "I'll bring the report.", "Lunch at the cafe?"), ("hello", "hello world the the", "hello the there")] {
            let (mut app, _rx) = app();
            if !start.is_empty() {
                app.on_draft_live(false, at(start, 1_000));
            }
            app.draft = mine.into();
            stored(&mut app, mine, 9_000);
            app.on_draft_live(false, at(theirs, 9_400));
            for text in [mine, theirs] {
                assert!(app.draft.lines().any(|l| l == text), "{text:?} in {:?}", app.draft);
            }
        }
        // my last write was a merge: it has no word that is new next to all earlier versions
        let (mut app, _rx) = app();
        app.on_draft_live(false, at("hello", 1_000));
        app.draft = "hello world".into();
        stored(&mut app, "hello world", 9_000);
        app.on_draft_live(false, at("hello there", 9_400));
        let both = app.draft.clone();
        stored(&mut app, &both, 11_500);
        app.on_draft_live(false, at("hello there friend", 11_900));
        assert!(app.draft.contains("hello world") && app.draft.contains("hello there friend"), "{:?}", app.draft);
    }

    #[test]
    fn no_merge_empties_a_box_or_deletes_the_draft() {
        let (mut app, rx) = app();
        app.on_draft_live(false, at("Plan:\n- call Ann\n- book room", 1_000));
        app.draft = "Plan:\n- call Ann today\n  - book room".into();
        app.on_draft_live(false, at("Plan:\n- call Ann at noon\n- book room", 20_000));
        assert_eq!(app.draft, "Plan:\n- call Ann at noon\n- call Ann today\n  - book room");
        // each took away what the other kept
        app.on_draft_live(false, at("a b", 40_000));
        let (mut app, rx2) = self::app();
        app.on_draft_live(false, at("a b", 1_000));
        app.draft = "a".into();
        app.on_draft_live(false, at("b", 20_000));
        assert_eq!(app.draft, "a\nb");
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert!(writes(&rx).iter().chain(&writes(&rx2)).all(|(_, text)| text.is_some()));
    }

    #[test]
    fn a_plain_draft_made_burn_on_read_elsewhere_is_not_left_here_as_plain_text() {
        let key = chan(C);
        let burned = |text: &str, t: i64| ServerDraft { burn: true, ..at(text, t) };
        // nothing typed here since: the copy goes, also from the disk
        for seen_from_there in [true, false] {
            let (mut app, rx) = app();
            if seen_from_there { app.on_draft_live(false, at("my secret", 1_000)) } else { app.draft = "my secret".into(); stored(&mut app, "my secret", 1_000) }
            app.sync_drafts();
            assert_eq!(app.drafts.store.items.len(), 1);
            app.on_draft_live(false, burned("my secret and more", 20_000));
            app.sync_drafts();
            assert!(app.draft.is_empty() && app.drafts.store.items.is_empty() && app.dsync.burns_elsewhere(&chan(C)) && !app.burns(&key));
            step(&mut app, 3.0);
            assert!(writes(&rx).is_empty(), "theirs stays on the server");
        }
        // typed on here, or stored in the same moment: the text stays, as burn-on-read
        for raced in [false, true] {
            let (mut app, rx) = app();
            app.on_draft_live(false, at("my secret", 1_000));
            app.draft = "my secret, typed on".into();
            if raced {
                stored(&mut app, "my secret, typed on", 19_800);
            }
            app.sync_drafts();
            app.on_draft_live(false, burned("my secret", 20_000));
            app.sync_drafts();
            assert_eq!(app.draft, "my secret, typed on");
            assert!(app.send.opts.burn && app.burns(&key) && app.drafts.store.items.is_empty() && app.drafts.store.server.iter().all(|s| s.deleted));
            step(&mut app, 3.0);
            step(&mut app, 3.0);
            assert!(writes(&rx).is_empty(), "neither shared nor written over theirs");
            // the user may switch it off, and that stays
            app.send.opts.burn = false;
            step(&mut app, 0.0);
            app.dsync.fetching = false;
            fetched(&mut app, vec![burned("my secret", 20_000)]);
            assert!(!app.send.opts.burn && app.draft == "my secret, typed on");
        }
        // the same in a channel that is not open
        let (mut app, _rx) = app();
        let other = app.channels.iter().find(|c| c.id != C).unwrap().id.clone();
        app.on_draft_live(false, ServerDraft { channel: other.clone(), ..at("my secret", 1_000) });
        app.drafts.others.insert(other.clone(), "my secret, typed on".into());
        app.on_draft_live(false, ServerDraft { channel: other.clone(), ..burned("my secret", 20_000) });
        assert!(app.burns(&chan(&other)) && app.drafts.others[&other] == "my secret, typed on");
    }

    /// "call Ann today" typed and stored here, then written over by a device that never saw it, more than a minute later.
    fn overwritten() -> (App, std::sync::mpsc::Receiver<Cmd>) {
        let (mut app, rx) = app();
        app.on_draft_live(false, at("plan", 1_000));
        app.draft = "plan call Ann today".into();
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert_eq!(writes(&rx).len(), 1);
        stored(&mut app, "plan call Ann today", 9_000);
        step(&mut app, 100.0);
        app.on_draft_live(false, at("plan B", 109_000));
        step(&mut app, 0.0);
        assert_eq!(app.draft, "plan B");
        (app, rx)
    }

    fn kept(app: &App) -> Option<&str> {
        app.dsync.kept.get(&chan(C)).map(|k| k.draft.text.as_str())
    }

    #[test]
    fn words_typed_here_and_written_over_later_can_be_restored() {
        let key = chan(C);
        let (mut app, rx) = overwritten();
        assert_eq!(kept(&app), Some("plan call Ann today"));
        step(&mut app, 3.0);
        assert!(writes(&rx).is_empty(), "it is not a draft: the server never gets it");
        // it is on the disk like the draft, and back after a restart
        assert!(app.drafts.store.kept.iter().any(|d| d.text == "plan call Ann today"));
        assert!(!format!("{:?}", app.drafts.store).contains("Ann"));
        restart(&mut app);
        assert_eq!((app.draft.as_str(), kept(&app)), ("plan B", Some("plan call Ann today")));
        // changed since the restart, as far as is known: both stay
        app.restore_mine(&key);
        assert!(app.draft.contains("plan B") && app.draft.contains("call Ann today") && kept(&app).is_none(), "{:?}", app.draft);
        app.sync_drafts();
        assert!(app.drafts.store.kept.is_empty());
        // the box is as it was then: their words stay too, and the result is written like typed text
        let (mut app, rx) = overwritten();
        app.restore_mine(&key);
        assert_eq!((app.draft.as_str(), kept(&app)), ("plan B\nplan call Ann today", None));
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert_eq!(writes(&rx), [(key.clone(), Some(app.draft.clone()))]);
        // typed on since: both
        let (mut app, _rx) = overwritten();
        app.draft = "plan B with Bob".into();
        app.restore_mine(&key);
        assert!(app.draft.contains("plan B with Bob") && app.draft.contains("call Ann today"), "{:?}", app.draft);
    }

    #[test]
    fn a_second_overwrite_keeps_the_words_of_the_first() {
        let (mut app, _rx) = overwritten();
        app.draft = "plan B for Zoe".into();
        stored(&mut app, "plan B for Zoe", 120_000);
        app.on_draft_live(false, at("nothing", 300_000));
        let text = kept(&app).unwrap();
        assert!(text.contains("Ann") && text.contains("Zoe"), "{text:?}");
    }

    #[test]
    fn a_change_that_takes_none_of_my_words_offers_nothing() {
        let (mut app, _rx) = app();
        app.on_draft_live(false, at("their long text", 1_000));
        app.on_draft_live(false, at("their text", 100_000));
        assert_eq!((app.draft.as_str(), kept(&app)), ("their text", None), "never typed here");
        app.draft = "their text mine".into();
        stored(&mut app, "their text mine", 110_000);
        app.on_draft_live(false, at("their text mine and more", 300_000));
        assert_eq!(kept(&app), None);
    }

    #[test]
    fn what_was_kept_goes_when_it_is_dismissed_sent_deleted_or_signed_out() {
        let key = chan(C);
        let ends: [fn(&mut App); 4] = [
            |app| app.dismiss_mine(&chan(C)),
            |app| app.draft_sent(C, "", "today: plan, call Ann"),
            |app| app.apply_entries(&mut FrameActs { delete_draft: Some(C.into()), ..Default::default() }),
            |app| drop(app.wipe_drafts()),
        ];
        for (i, end) in ends.iter().enumerate() {
            let (mut app, _rx) = overwritten();
            end(&mut app);
            app.sync_drafts();
            assert!(!app.dsync.kept.contains_key(&key) && app.drafts.store.kept.is_empty(), "way {i}");
        }
        // a message without its words leaves it
        let (mut app, _rx) = overwritten();
        app.draft_sent(C, "", "ok");
        assert!(kept(&app).is_some());
        // with drafts not kept on this computer it stays in memory
        let (mut app, _rx) = overwritten();
        app.settings.forget_drafts = true;
        app.sync_drafts();
        assert!(kept(&app).is_some() && app.drafts.store.kept.is_empty());
    }

    #[test]
    fn burn_on_read_text_is_never_what_is_kept() {
        let key = chan(C);
        // a box that burns takes nothing from elsewhere, so nothing is kept
        let (mut app, _rx) = app();
        app.on_draft_live(false, at("plan", 1_000));
        app.draft = "secret".into();
        (app.send.opts.channel, app.send.opts.burn) = (C.into(), true);
        app.on_draft_live(false, at("other", 100_000));
        app.on_draft_live(true, at("other", 200_000));
        app.sync_drafts();
        assert!(app.draft == "secret" && kept(&app).is_none() && app.drafts.store.kept.is_empty());
        // burn-on-read switched on over a kept text: that leaves the disk
        let (mut app, _rx) = overwritten();
        (app.send.opts.channel, app.send.opts.burn) = (C.into(), true);
        app.sync_drafts();
        assert!(app.burns(&key) && app.drafts.store.kept.is_empty());
        // the kept text is part of a draft that was made burn-on-read elsewhere
        let (mut app, _rx) = overwritten();
        app.on_draft_live(false, ServerDraft { burn: true, ..at("plan B plan call Ann today", 400_000) });
        app.sync_drafts();
        assert!(kept(&app).is_none() && app.drafts.store.kept.is_empty() && app.draft.is_empty());
    }

    #[test]
    fn a_draft_deleted_elsewhere_can_be_restored_unless_it_was_sent() {
        let key = chan(C);
        for sent in ["before", "after", "never"] {
            let (mut app, _rx) = app();
            app.draft = "call Ann".into();
            stored(&mut app, "call Ann", 9_000);
            step(&mut app, 100.0);
            let post: Post = serde_json::from_value(serde_json::json!({ "id": "p1", "channel_id": C, "user_id": app.my_id(), "message": "call Ann", "create_at": 10_000 })).unwrap();
            if sent == "before" {
                app.note_sent(&post);
            }
            app.on_draft_live(true, at("call Ann", 9_000));
            assert!(app.draft.is_empty());
            if sent == "after" {
                app.note_sent(&post);
            }
            assert_eq!(app.dsync.kept.contains_key(&key), sent == "never", "{sent}");
        }
    }

    #[test]
    fn a_reply_made_burn_on_read_elsewhere_stays_here_and_is_not_shared() {
        let (mut app, rx) = app();
        let reply = |text: &str, t: i64| ServerDraft { root: "root1".into(), ..at(text, t) };
        app.on_draft_live(false, reply("my reply", 1_000));
        app.panel.drafts.insert("root1".into(), "my reply typed on".into());
        app.on_draft_live(false, ServerDraft { burn: true, ..reply("my reply", 20_000) });
        app.sync_drafts();
        assert!(app.drafts.store.items.is_empty(), "in the box and in memory only");
        app.panel.drafts.insert("root1".into(), "my reply typed on and on".into());
        app.on_draft_live(false, reply("plain again", 30_000));
        app.on_draft_live(true, reply("plain again", 30_000));
        step(&mut app, 3.0);
        step(&mut app, 3.0);
        assert!(writes(&rx).is_empty() && app.panel.drafts["root1"] == "my reply typed on and on" && app.drafts.store.items.is_empty());
        // the same while its thread is open (one box typed in is saved another way than all of them)
        let mut post = demo::posts().remove(0);
        (post.id, post.channel_id) = ("root1".into(), C.into());
        app.thread = Some(Thread { root: "root1".into(), channel: C.into(), posts: vec![post], draft: "my reply".into(), attachments: vec![], error: String::new(), cap: 200, cut: false, newest_missing: false, filling: None });
        app.sync_drafts();
        app.thread.as_mut().unwrap().draft.push_str(" typed on");
        app.sync_drafts();
        assert!(app.drafts.store.items.is_empty());
        // sent or emptied: the next reply is a new draft, written once the list was read again
        app.thread.as_mut().unwrap().draft.clear();
        app.panel.drafts.clear();
        step(&mut app, 0.0);
        assert!(app.dsync.unshared.is_empty() && app.dsync.team.is_none());
        step(&mut app, 0.0);
        fetched(&mut app, vec![]);
        app.thread.as_mut().unwrap().draft = "next".into();
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert_eq!(writes(&rx), [(BoxKey::Thread("root1".into()), Some("next".to_string()))]);
    }

    /// The list is read again, as after a reconnect.
    fn read_again(app: &mut App, list: Vec<ServerDraft>) {
        app.drafts_stale();
        step(app, 0.0);
        fetched(app, list);
        app.sync_drafts();
    }

    #[test]
    fn what_was_kept_of_a_draft_that_burns_never_reaches_the_disk_or_the_server_again() {
        let key = chan(C);
        let burned = || ServerDraft { burn: true, ..at("plan B", 400_000) };
        let switch = |app: &mut App, on: bool| {
            (app.send.opts.channel, app.send.opts.burn) = (C.into(), on);
            app.sync_drafts();
        };
        // (each way to get there, then every way it could come back)
        let ways: [&dyn Fn(&mut App); 4] = [
            &|app| { app.on_draft_live(false, burned()); app.sync_drafts(); app.on_draft_live(true, burned()) },
            &|app| { app.on_draft_live(false, burned()); read_again(app, vec![burned()]); read_again(app, vec![]) },
            &|app| { switch(app, true); switch(app, false) },
            &|app| { switch(app, true); read_again(app, vec![]); switch(app, false); read_again(app, vec![]) },
        ];
        for (i, way) in ways.iter().enumerate() {
            let (mut app, rx) = overwritten();
            app.sync_drafts();
            assert_eq!(app.drafts.store.kept.len(), 1);
            way(&mut app);
            app.sync_drafts();
            assert!(kept(&app).is_some() && app.drafts.store.kept.is_empty(), "way {i}");
            // more is kept with it: still not
            app.draft = "for Zoe".into();
            app.dsync.base.remove(&key);
            stored(&mut app, "for Zoe", 500_000);
            step(&mut app, 100.0);
            app.on_draft_live(false, at("else", 700_000));
            app.sync_drafts();
            assert!(kept(&app).unwrap().contains("Zoe") && app.drafts.store.kept.is_empty(), "way {i}");
            read_again(&mut app, vec![at("else", 700_000)]);
            writes(&rx);
            app.restore_mine(&key);
            assert!(app.burns(&key) && app.draft.contains("Ann"), "way {i}");
            for _ in 0..3 {
                step(&mut app, 3.0);
            }
            assert!(writes(&rx).iter().all(|(_, text)| text.is_none()) && app.drafts.store.items.is_empty() && app.drafts.store.kept.is_empty(), "way {i}");
        }
        // a reply: its text comes back, not to the disk or the server
        let (mut app, rx) = app();
        app.dsync.kept.insert(reply(), Kept { draft: store::Draft { key: "t:root1".into(), text: "my reply".into(), at: 0, channel: C.into(), plain: true }, burns: false });
        app.on_draft_live(false, ServerDraft { root: "root1".into(), burn: true, ..at("other", 20_000) });
        app.restore_mine(&reply());
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert!(app.panel.drafts["root1"] == "my reply" && app.drafts.store.items.is_empty() && writes(&rx).is_empty());
    }

    #[test]
    fn an_older_message_does_not_stand_for_a_draft_deleted_later() {
        let (mut app, _rx) = app();
        app.on_draft_live(false, at("hello", 1_000));
        let post: Post = serde_json::from_value(serde_json::json!({ "id": "p1", "channel_id": C, "user_id": app.my_id(), "message": "call Ann tomorrow about the hello", "create_at": 5_000 })).unwrap();
        app.note_sent(&post);
        app.draft = "call Ann about the hello".into();
        stored(&mut app, "call Ann about the hello", 9_000);
        app.note_sent(&post); // (its event may also come late)
        step(&mut app, 100.0);
        app.on_draft_live(true, at("call Ann about the hello", 9_000));
        assert_eq!((app.draft.as_str(), kept(&app)), ("", Some("call Ann about the hello")));
    }

    fn my_post(app: &App, text: &str, kind: &str) -> Post {
        serde_json::from_value(serde_json::json!({ "id": "p1", "channel_id": C, "user_id": app.my_id(), "message": text, "create_at": 200_000, "type": kind })).unwrap()
    }

    fn on_disk(app: &App, text: &str) -> bool {
        serde_json::to_string(&app.config("https://x.test").drafts).unwrap().contains(text)
    }

    /// "my secret plan" typed and stored, on a server that offers burn-on-read.
    fn synced_secret() -> (App, std::sync::mpsc::Receiver<Cmd>) {
        let (mut app, rx) = app();
        app.caps.burn = true;
        app.draft = "my secret plan".into();
        stored(&mut app, "my secret plan", 9_000);
        step(&mut app, 100.0);
        (app, rx)
    }

    #[test]
    fn a_draft_deleted_elsewhere_never_comes_back_as_plain_text_where_burn_on_read_is_offered() {
        let key = chan(C);
        // whatever message of mine is seen before or after the deletion, also none
        for (text, kind) in [("my secret plan", "burn_on_read"), ("secret plan two", "burn_on_read"), ("ok", ""), ("x updated the header", "system_header_change"), ("", "")] {
            for post_first in [true, false] {
                let ctx = format!("{text:?} {kind:?}, post first {post_first}");
                let (mut app, rx) = synced_secret();
                let p = my_post(&app, text, kind);
                if post_first && !text.is_empty() {
                    app.on_posted(p.clone(), Some("O".into()));
                }
                app.on_draft_live(true, at("my secret plan", 9_000));
                app.sync_drafts();
                assert!(app.draft.is_empty() && !on_disk(&app, "secret"), "{ctx}");
                if !post_first && !text.is_empty() {
                    app.on_posted(p, Some("O".into()));
                }
                assert_eq!(kept(&app).is_none(), text == "my secret plan", "{ctx}");
                app.restore_mine(&key);
                for _ in 0..3 {
                    step(&mut app, 3.0);
                }
                assert!(app.draft.is_empty() || app.burns(&key), "{ctx}");
                assert!(writes(&rx).iter().all(|(_, text)| text.is_none()) && !on_disk(&app, "secret"), "{ctx}");
            }
        }
        // the same for a text that was kept before the deletion
        let (mut app, _rx) = overwritten();
        app.caps.burn = true;
        app.sync_drafts();
        assert!(on_disk(&app, "Ann"));
        app.on_draft_live(true, at("plan B", 109_000));
        app.sync_drafts();
        assert!(app.dsync.kept[&key].burns && !on_disk(&app, "Ann"));
    }

    #[test]
    fn what_was_typed_on_in_a_draft_deleted_elsewhere_is_not_shared_until_it_is_changed() {
        let key = chan(C);
        let (mut app, rx) = synced_secret();
        app.draft.push_str(" and more");
        app.on_draft_live(true, at("my secret plan", 9_000));
        app.on_posted(my_post(&app, "secret plan two", "burn_on_read"), Some("O".into()));
        for _ in 0..3 {
            step(&mut app, 3.0);
        }
        assert!(writes(&rx).is_empty() && app.draft == "my secret plan and more" && !app.burns(&key));
        // nor after a restart, or with a new draft from elsewhere merged into it
        restart(&mut app);
        app.caps.burn = true;
        fetched(&mut app, vec![]);
        app.on_draft_live(false, at("lunch?", 300_000));
        for _ in 0..3 {
            step(&mut app, 3.0);
        }
        assert!(app.draft.contains("and more") && app.draft.contains("lunch?") && writes(&rx).is_empty());
        app.draft.push('!');
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert_eq!(writes(&rx), [(key.clone(), Some(app.draft.clone()))]);
        assert!(app.dsync.held.is_empty());
        app.sync_drafts();
        assert!(app.drafts.store.held.is_empty());
        // stored the moment it was deleted: held as well
        let (mut app, rx) = synced_secret();
        app.draft = "my secret plan, now".into();
        stored(&mut app, "my secret plan, now", 100_000);
        app.on_draft_live(true, at("my secret plan, now", 100_000));
        step(&mut app, 3.0);
        step(&mut app, 3.0);
        assert!(app.draft == "my secret plan, now" && writes(&rx).is_empty());
        // where burn-on-read is not offered, a deletion is only that
        let (mut app, rx) = synced_secret();
        app.caps.burn = false;
        app.draft.push_str(" and more");
        app.on_draft_live(true, at("my secret plan", 9_000));
        step(&mut app, 3.0);
        step(&mut app, 3.0);
        assert_eq!(writes(&rx).len(), 1);
    }

    #[test]
    fn a_burn_on_read_message_changes_only_the_draft_it_was() {
        let key = chan(C);
        let burn = |app: &App, text: &str| my_post(app, text, "burn_on_read");
        // typed on in it
        let (mut app, rx) = synced_secret();
        app.draft.push_str(" and more");
        app.on_posted(burn(&app, "my secret plan!"), Some("O".into()));
        app.sync_drafts();
        assert!(app.burns(&key) && app.draft == "my secret plan and more" && !on_disk(&app, "secret"));
        step(&mut app, 3.0);
        assert!(writes(&rx).iter().all(|(_, text)| text.is_none()));
        // another text, an older message, one not typed on, no known draft: nothing changes
        for (message, older, typed, known) in [("ok", false, " ok", true), ("my secret plan", true, " more", true), ("my secret plan", false, "", true), ("my secret plan", false, " more", false)] {
            let (mut app, _rx) = synced_secret();
            app.draft.push_str(typed);
            app.sync_drafts();
            let before = app.draft.clone();
            if !known {
                app.dsync.base.clear();
            }
            let mut p = burn(&app, message);
            if older {
                p.create_at = 8_000;
            }
            app.on_posted(p, Some("O".into()));
            app.sync_drafts();
            assert!(app.draft == before && !app.burns(&key) && on_disk(&app, "secret"), "{message:?} {older} {typed:?} {known}");
        }
        // sent from here: its echo, twice, says nothing about the next text (which has all its words)
        let (mut app, _rx) = synced_secret();
        app.post_message(C.into(), String::new(), "my secret plan".into(), vec![], SendOpts { channel: C.into(), burn: true, ..Default::default() });
        let mut echo = burn(&app, "my secret plan");
        echo.pending_post_id = app.send.unsent.last().unwrap().pending_id.clone();
        app.draft = "my secret plan went out, lunch?".into();
        for _ in 0..2 {
            app.on_posted(echo.clone(), Some("O".into()));
        }
        assert!(!app.burns(&key) && app.draft == "my secret plan went out, lunch?" && app.status.is_empty(), "{}", app.status);
    }

    #[test]
    fn plain_kept_text_outlives_the_channel_and_burning_text_does_not() {
        for (burns, saves) in [(false, true), (true, true), (false, false)] {
            let (mut app, _rx) = overwritten();
            app.dsync.kept.get_mut(&chan(C)).unwrap().burns = burns;
            app.settings.forget_drafts = !saves;
            app.channels.retain(|c| c.id != C);
            app.leave_current();
            app.forget_channel(C);
            app.sync_drafts();
            assert_eq!((kept(&app).is_some(), on_disk(&app, "Ann")), (!burns && saves, !burns && saves));
            assert_eq!(app.switch_blocker(), None);
        }
    }

    #[test]
    fn kept_text_of_a_left_channel_goes_when_drafts_are_not_saved_any_more() {
        for back in [false, true] {
            let (mut app, _rx) = overwritten();
            let all: Vec<Channel> = app.channels.clone();
            app.channels.retain(|c| c.id != C);
            app.leave_current();
            app.forget_channel(C);
            app.sync_drafts();
            assert!(kept(&app).is_some());
            if back {
                app.on_channels(all);
            }
            app.settings.forget_drafts = true;
            app.sync_drafts();
            assert_eq!(kept(&app).is_some(), back);
            assert_eq!(app.switch_blocker().is_some(), back); // (I can open that box and choose)
        }
    }

    #[test]
    fn a_hold_ends_with_its_reason() {
        let key = BoxKey::Channel(C.into());
        let held = || {
            let (mut app, rx) = synced_secret();
            app.draft.push_str(" and more");
            app.on_draft_live(true, at("my secret plan", 9_000));
            step(&mut app, 3.0);
            step(&mut app, 3.0);
            assert!(app.dsync.held.contains_key(&key) && writes(&rx).is_empty());
            (app, rx)
        };
        // the server stops offering burn-on-read: known at once, and the list is read again first
        let (mut app, rx) = held();
        app.on_burn_offered(false, 600);
        step(&mut app, 3.0);
        assert!(app.dsync.held.contains_key(&key) && writes(&rx).is_empty());
        fetched(&mut app, vec![]);
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert!(app.dsync.held.is_empty() && writes(&rx) == [(key.clone(), Some("my secret plan and more".to_string()))]);
        // a plain draft from elsewhere with only a part of it, then with all of it
        for (text, ends) in [("my secret plan", false), ("my secret plan and more, lunch?", true)] {
            let (mut app, _rx) = held();
            app.on_draft_live(false, at(text, 300_000));
            assert_eq!(app.dsync.held.is_empty(), ends, "{text}");
        }
    }

    #[test]
    fn sync_switched_on_on_another_device_reads_first_and_leaves_what_is_held() {
        let (mut app, rx) = synced_secret();
        app.draft.push_str(" and more");
        app.on_draft_live(true, at("my secret plan", 9_000));
        step(&mut app, 3.0);
        let switch = |app: &mut App, on: &str| app.on_prefs_live(vec![serde_json::json!({"category": "advanced_settings", "name": "sync_drafts", "value": on})], false);
        switch(&mut app, "false");
        app.drafts.others.insert("c-design".into(), "typed meanwhile".into());
        step(&mut app, 3.0);
        assert!(app.settings.local_drafts_only && rx.try_iter().count() == 0);
        switch(&mut app, "true");
        step(&mut app, 3.0);
        assert!(matches!(rx.try_iter().collect::<Vec<_>>()[..], [Cmd::DraftsFetch(_)]), "the server's drafts are read before any is written");
        fetched(&mut app, vec![]);
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert_eq!(writes(&rx), [(chan("c-design"), Some("typed meanwhile".to_string()))]);
    }

    #[test]
    fn my_scheduled_burn_on_read_message_leaves_the_next_draft_plain() {
        let key = BoxKey::Channel(C.into());
        for scheduled in [false, true] {
            let (mut app, _rx) = synced_secret();
            app.draft.push_str(" and more");
            if scheduled {
                app.sched.list_for_test(serde_json::json!({"id": "s1", "channel_id": C, "message": "my secret plan", "type": "burn_on_read"}));
            }
            app.on_posted(my_post(&app, "my secret plan", "burn_on_read"), Some("O".into()));
            assert_eq!(app.burns(&key), !scheduled);
        }
    }

    #[test]
    fn a_message_seen_before_the_answer_to_the_first_write_ends_the_draft() {
        let (mut app, _rx) = app();
        app.draft = "call Ann".into();
        let post: Post = serde_json::from_value(serde_json::json!({ "id": "p1", "channel_id": C, "user_id": app.my_id(), "message": "call Ann", "create_at": 9_500 })).unwrap();
        app.note_sent(&post);
        stored(&mut app, "call Ann", 9_000);
        step(&mut app, 100.0);
        app.on_draft_live(true, at("call Ann", 9_000));
        assert_eq!((app.draft.as_str(), kept(&app)), ("", None));
    }

    #[test]
    fn burn_on_read_text_that_blocks_a_switch_is_named_and_can_always_be_ended() {
        let key = chan(C);
        // text kept of a channel's draft, and of a reply; and a reply still in its box
        type Do<'a> = Box<dyn Fn(&mut App) + 'a>;
        let states: [(&str, Do); 3] = [
            ("c:", Box::new(|app| app.dsync.kept.get_mut(&chan(C)).unwrap().burns = true)),
            ("t:", Box::new(|app| {
                app.dsync.kept.clear();
                app.dsync.threads.insert("root1".into(), C.into());
                app.keep(&reply(), "secret".into(), true);
            })),
            ("t:", Box::new(|app| {
                app.dsync.kept.clear();
                app.dsync.threads.insert("root1".into(), C.into());
                app.panel.drafts.insert("root1".into(), "secret".into());
                app.dsync.unshared.insert(reply());
            })),
        ];
        for (n, (kind, state)) in states.iter().enumerate() {
            let at_key = if *kind == "c:" { key.clone() } else { reply() };
            let blocked = || {
                let (mut app, _rx) = overwritten();
                state(&mut app);
                let name = app.label(app.channels.iter().find(|c| c.id == C).unwrap());
                let why = app.switch_blocker().unwrap();
                assert!(why.contains(&name) && why.contains("thread") == (*kind == "t:") && why.contains("Dismiss"), "{why}");
                app
            };
            let mut ways: Vec<(&str, Do)> = vec![
                ("dismissed", Box::new(|app| {
                    app.dismiss_mine(&at_key);
                    app.set_box(&at_key, String::new());
                    step(app, 0.0);
                })),
                ("restored, then cleared", Box::new(|app| {
                    app.restore_mine(&at_key);
                    assert!(app.switch_blocker().is_some());
                    app.set_box(&at_key, String::new());
                    step(app, 0.0);
                })),
                ("left the channel", Box::new(|app| {
                    app.channels.retain(|c| c.id != C);
                    app.leave_current();
                    app.forget_channel(C);
                })),
                ("signed out", Box::new(|app| drop(app.wipe_drafts()))),
            ];
            if *kind == "t:" {
                ways.push(("the thread was deleted", Box::new(|app| app.drop_post("root1".into(), String::new()))));
            }
            for (way, end) in ways {
                let mut app = blocked();
                end(&mut app);
                app.sync_drafts();
                assert_eq!(app.switch_blocker(), None, "state {n}, {way}");
                assert!(!serde_json::to_string(&app.config("https://x.test").drafts).unwrap().contains("secret"), "state {n}, {way}");
            }
        }
    }

    #[test]
    fn two_long_versions_come_back_whole_after_a_restart() {
        let long = |w: &str| (0..1_400).map(|i| format!("{w}{i} ")).collect::<String>() + "END" + w;
        let (mut app, _rx) = app();
        app.on_draft_live(false, at("start", 1_000));
        app.draft = long("mine");
        app.on_draft_live(false, at(&long("theirs"), 20_000));
        let both = app.draft.clone();
        assert!(both.len() > 20_000 && both.contains("ENDmine") && both.contains("ENDtheirs"));
        app.sync_drafts();
        restart(&mut app);
        assert!(app.draft == both);
        // the same for a kept text
        stored(&mut app, &both, 30_000);
        step(&mut app, 100.0);
        app.on_draft_live(false, at("x", 200_000));
        assert_eq!(kept(&app), Some(both.as_str()));
        app.sync_drafts();
        restart(&mut app);
        assert_eq!(kept(&app), Some(both.as_str()));
    }

    #[test]
    fn my_plain_text_stored_over_a_burn_on_read_draft_is_deleted_there() {
        let key = chan(C);
        for mine_last in [true, false] {
            let (mut app, rx) = app();
            app.on_draft_live(false, at("secret", 1_000));
            app.draft = "secret, typed on".into();
            step(&mut app, 0.0);
            step(&mut app, 3.0);
            assert_eq!(writes(&rx).len(), 1);
            app.on_draft_live(false, ServerDraft { burn: true, ..at("secret", 9_000) });
            assert!(app.burns(&key));
            app.dsync.stamps.insert(key.clone(), if mine_last { 9_100 } else { 8_900 });
            saved(&mut app, Some("secret, typed on"));
            step(&mut app, 0.0);
            step(&mut app, 3.0);
            assert_eq!(writes(&rx), if mine_last { vec![(key.clone(), None)] } else { vec![] }, "theirs is not touched");
            assert_eq!(app.draft, "secret, typed on");
        }
    }

    #[test]
    fn a_word_or_sentence_typed_on_elsewhere_comes_once() {
        for (mine, theirs) in [("hel", "hello"), ("今天开会", "今天开会吧")] {
            let (mut app, _rx) = app();
            app.draft = mine.into();
            stored(&mut app, mine, 9_000);
            app.on_draft_live(false, at(theirs, 12_000));
            assert_eq!(app.draft, theirs);
        }
        // if it was another word, mine can still be restored
        let (mut app, _rx) = app();
        app.draft = "a".into();
        stored(&mut app, "a", 9_000);
        app.on_draft_live(false, at("and", 12_000));
        assert_eq!((app.draft.as_str(), kept(&app)), ("and", Some("a")));
    }

    /// The longest time between two frames that a version from another device can cost: the longest texts taken, with all kept versions.
    #[test]
    #[ignore = "measurement, run by hand in a release build (see docs/audits/README.md)"]
    fn perf_merge() {
        for size in [8 << 10, MAX_BYTES] {
            let fill = |f: &dyn Fn(usize) -> String| {
                let mut s = String::new();
                for i in 0.. {
                    let next = f(i);
                    if s.len() + next.len() > size - 20 { return s }
                    s += &next;
                }
                s
            };
            let kinds: [(&str, String, String, String); 6] = [
                ("signs", fill(&|_| ".".into()), fill(&|i| if i % 2 == 0 { ".".into() } else { ",".into() }), fill(&|i| if i % 3 == 0 { ".".into() } else { ",".into() })),
                ("words", fill(&|i| format!("w{i} ")), fill(&|i| format!("w{} ", i * 2)), fill(&|i| format!("w{} ", i * 3))),
                ("two-letter words", fill(&|i| format!("{} ", ["a", "b", "c"][i % 3])), fill(&|i| format!("{} ", ["a", "b", "c"][i * i % 3])), fill(&|i| format!("{} ", ["a", "b", "c"][i / 3 % 3]))),
                ("Chinese", fill(&|i| char::from_u32(0x4e00 + i as u32 % 20_000).unwrap().into()), fill(&|i| char::from_u32(0x4e00 + i as u32 * 7 % 20_000).unwrap().into()), fill(&|i| char::from_u32(0x4e00 + i as u32 * 3 % 20_000).unwrap().into())),
                ("lines", fill(&|i| format!("\n{}", i % 9)), fill(&|i| format!("\n{}", i % 7)), fill(&|i| format!("\n{}", i % 5))),
                ("prose", fill(&|i| format!("some words of a line number {i}\n")), fill(&|i| format!("some other words of line {i}\n")), fill(&|i| format!("some words of a changed line {i}\n"))),
            ];
            for (name, base, mine, theirs) in &kinds {
                let mut times: Vec<f64> = (0..7).map(|_| {
                    let (mut app, _rx) = app();
                    app.on_draft_live(false, at(base, 1_000));
                    // the most versions that are looked at, each one of mine
                    for n in 0..MAX_PAST as i64 {
                        stored(&mut app, &format!("{base}{n}"), 10_000 + n * 1_000);
                    }
                    app.draft = mine.clone();
                    let start = std::time::Instant::now();
                    app.on_draft_live(false, at(theirs, 20_000));
                    start.elapsed().as_secs_f64() * 1e3
                }).collect();
                times.sort_by(f64::total_cmp);
                println!("{size} bytes, {name}: {:.1} ms (slowest of 7: {:.1})", times[3], times[6]);
            }
        }
    }

    #[test]
    fn a_file_added_while_the_other_device_wrote_stays() {
        let (mut app, rx) = app();
        app.on_draft_live(false, at("text", 1_000));
        app.attach.open.push(attach::on_server("mine", "m.txt", 5, C));
        app.dsync.busy.insert(chan(C), None);
        app.dsync.stamps.insert(chan(C), 9_000);
        app.on_draft_saved(chan(C), Some(Remote { text: "text".into(), files: vec!["mine".into()], ..Default::default() }), None);
        app.on_draft_live(false, with_files("text more", &["theirs"], 9_400));
        assert_eq!((app.draft.as_str(), attach::ids(&app.attach.open)), ("text more", vec!["mine".to_string(), "theirs".to_string()]));
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert_eq!(sent_files(&rx), [["mine", "theirs"]], "and the other device gets it");
        // also when the server could not describe the file yet
        app.on_draft_live(false, ServerDraft { listed: vec!["mine".into(), "theirs".into()], ..with_files("text more", &["theirs"], 30_000) });
        assert_eq!(app.attach.open.len(), 2);
        app.on_draft_live(false, with_files("text more", &["mine", "theirs"], 80_000));
        app.on_draft_live(false, with_files("text more", &["theirs"], 85_000));
        assert_eq!(attach::ids(&app.attach.open), ["theirs"], "taken out there");
    }

    /// What typing leaves on the disk is the same as when everything is looked at again.
    #[test]
    fn a_key_updates_the_saved_copy_of_its_draft_only() {
        let (mut app, rx) = app();
        app.drafts.others.insert("other".into(), "elsewhere".into());
        for (n, text) in ["h", "he", "he ", "", "x", "x y"].into_iter().enumerate() {
            app.draft = text.into();
            step(&mut app, if n == 2 { 3.0 } else { 0.1 });
            let quick = app.drafts.store.clone();
            app.drafts.fp = None;
            app.sync_drafts();
            assert!(quick == app.drafts.store, "{text:?}: {quick:?} {:?}", app.drafts.store);
        }
        writes(&rx);
        // a write that is out is on record although the typing goes on
        app.draft = "x y z".into();
        step(&mut app, 0.1);
        step(&mut app, 3.0);
        assert_eq!(writes(&rx).len(), 1);
        app.draft.push('!');
        app.sync_drafts();
        assert!(app.drafts.store.server.iter().any(|s| s.hash == hash("x y z")));
    }

    fn with_files(text: &str, files: &[&str], t: i64) -> ServerDraft {
        let mut d = at(text, t);
        d.copy.files = files.iter().map(|f| f.to_string()).collect();
        d.names = files.iter().map(|f| (f.to_string(), (format!("{f}.txt"), 5))).collect();
        d
    }

    /// The files of a write asked for.
    fn sent_files(rx: &std::sync::mpsc::Receiver<Cmd>) -> Vec<Vec<String>> {
        rx.try_iter().filter_map(|c| match c { Cmd::DraftSave { draft, .. } => draft.map(|d| d.files), _ => None }).collect()
    }

    #[test]
    fn files_go_with_the_draft_once_they_are_uploaded() {
        let (mut app, rx) = app();
        app.draft = "see this".into();
        let mut up = attach::on_server("mine", "a.txt", 5, C);
        up.up = attach::Up::Uploading;
        app.attach.open.push(up);
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert_eq!(sent_files(&rx), [Vec::<String>::new()], "text does not wait for the upload");
        saved(&mut app, Some("see this"));
        assert!(!app.kept_on_server(&app.attach.open[0]), "a server switch would lose it");
        app.attach.open[0].up = attach::Up::Done("mine".into());
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert_eq!(sent_files(&rx), [["mine"]]);
        let sent = Remote { text: "see this".into(), files: vec!["mine".into()], ..Default::default() };
        app.on_draft_saved(chan(C), Some(sent), None);
        assert!(app.kept_on_server(&app.attach.open[0]));
        let text = std::mem::take(&mut app.draft);
        assert!(!app.kept_on_server(&app.attach.open[0]), "the draft is about to be deleted there");
        app.draft = text;
        // the same files in another order are no change
        app.on_draft_live(false, with_files("see this", &["theirs", "mine"], 9_000));
        step(&mut app, 3.0);
        step(&mut app, 3.0);
        assert!(app.attach.open.len() == 2 && writes(&rx).is_empty());
        // without text the server cannot hold them: the draft goes, my files stay
        app.draft.clear();
        step(&mut app, 0.0);
        assert_eq!((writes(&rx), app.attach.open.len()), (vec![(chan(C), None)], 2));
    }

    #[test]
    fn files_of_another_device_show_here_and_go_when_they_are_gone_there() {
        let (mut app, rx) = app();
        app.attach.open.push(attach::on_server("mine", "m.txt", 5, C));
        app.on_draft_live(false, with_files("text", &["f1", "f2"], 1_000));
        assert_eq!(attach::ids(&app.attach.open), ["mine", "f1", "f2"]);
        assert_eq!((app.attach.open[1].name.as_str(), attach::gate(&app.attach.open)), ("f1.txt", attach::Gate::Ready), "it can be sent");
        app.on_draft_live(false, with_files("text", &["f1", "f2"], 1_000));
        app.on_draft_live(false, with_files("text", &["f2"], 2_000));
        assert_eq!(attach::ids(&app.attach.open), ["mine", "f2"], "removed there");
        app.attach.open.retain(|a| a.name != "f2.txt");
        app.on_draft_live(false, with_files("text more", &["f2"], 3_000));
        assert_eq!(attach::ids(&app.attach.open), ["mine"], "removed here, and it stays removed");
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert_eq!(sent_files(&rx), [["mine"]]);
        // sent there: the files it took along are gone here, also when I typed on
        app.dsync.busy.clear();
        app.on_draft_live(false, with_files("text", &["mine", "f3"], 20_000));
        app.draft.push_str(" and mine");
        app.on_draft_live(true, with_files("text", &["mine", "f3"], 20_000));
        assert_eq!((app.draft.as_str(), app.attach.open.len()), ("text and mine", 0));
        // a box that is not open, and a thread
        app.on_draft_live(false, ServerDraft { root: "root1".into(), ..with_files("reply", &["f4"], 1_000) });
        assert_eq!((app.panel.drafts.get("root1").map(String::as_str), attach::ids(&app.attach.threads["root1"])), (Some("reply"), vec!["f4".to_string()]));
    }

    #[test]
    fn a_burn_draft_from_elsewhere_is_mentioned_but_never_shown() {
        let (mut app, rx) = app();
        assert!(!app.dsync.burns_elsewhere(&chan(C)));
        app.on_draft_live(false, ServerDraft { burn: true, ..with_files("their secret", &["f1"], 1_000) });
        assert!(app.dsync.burns_elsewhere(&chan(C)) && app.draft.is_empty() && app.attach.open.is_empty());
        app.draft = "mine".into();
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert!(writes(&rx).is_empty(), "nothing is written over it");
        app.on_draft_live(true, ServerDraft { burn: true, ..at("their secret", 1_000) });
        assert!(!app.dsync.burns_elsewhere(&chan(C)) && app.draft == "mine");
        // a plain one that waits for a pause is not called burn-on-read
        app.dsync.typed = Some(app.now);
        app.on_draft_live(false, at("plain", 2_000));
        assert!(!app.dsync.burns_elsewhere(&chan(C)));
    }

    #[test]
    fn a_write_that_was_still_out_at_the_quit_is_taken_back_when_its_box_burns() {
        for burn in [true, false] {
            let (mut app, rx) = synced_hello();
            app.draft = "hello secret".into();
            step(&mut app, 0.0);
            step(&mut app, 3.0);
            assert_eq!(writes(&rx).len(), 1); // no answer: the connection is gone
            if burn { app.send.opts.burn = true } else { app.draft.clear() }
            app.sync_drafts();
            assert!(app.drafts.store.items.is_empty() && app.drafts.store.server.iter().all(|s| s.deleted), "{:?}", app.drafts.store.server.len());
            restart(&mut app);
            step(&mut app, 0.0);
            writes(&rx);
            app.dsync.fetching = false;
            fetched(&mut app, vec![at("hello secret", 9_000)]);
            step(&mut app, 0.0);
            assert_eq!((app.draft.as_str(), writes(&rx)), ("", vec![(chan(C), None)]), "burn {burn}");
            // the same words written later are a new draft
            saved(&mut app, None);
            app.on_draft_live(false, at("hello secret", 20_000));
            assert_eq!(app.draft, "hello secret");
        }
        // and one that was merely typed on does not double
        let (mut app, rx) = synced_hello();
        app.draft = "hello big world".into();
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        writes(&rx);
        app.draft = "hello small world".into();
        app.sync_drafts();
        restart(&mut app);
        fetched(&mut app, vec![at("hello big world", 9_000)]);
        assert_eq!(app.draft, "hello small world");
    }

    #[test]
    fn where_burn_is_offered_one_word_holds_the_drafts_back() {
        let (mut app, rx) = app();
        app.caps.burn = true;
        app.draft = "typed before the switch".into();
        step(&mut app, 0.0);
        step(&mut app, 3.0);
        assert_eq!(writes(&rx).is_empty(), HOLD_BACK_WHERE_BURN_IS_OFFERED);
    }

    #[test]
    fn server_data_is_checked() {
        let ok = serde_json::json!({"channel_id": "abc", "root_id": "", "message": "hi", "file_ids": ["f1", "../x"], "priority": {"priority": "urgent"}, "type": ""});
        let d = ServerDraft::parse(&ok).unwrap();
        assert_eq!((d.key(), d.copy.files.len(), d.copy.prio.level, d.burn), (chan("abc"), 1, priority::Level::Urgent, false));
        for (k, v) in [("channel_id", "../a"), ("root_id", "a/b"), ("message", "  ")] {
            let mut bad = ok.clone();
            bad[k] = v.into();
            assert!(ServerDraft::parse(&bad).is_none(), "{k}");
        }
        let mut files = ok.clone();
        files["metadata"] = serde_json::json!({"files": [{"id": "f1", "name": "a\u{202e}b.txt", "size": u64::MAX}, {"id": "../x", "name": 3}, "odd"]});
        files["file_ids"] = serde_json::json!(["f1", "sent-already"]);
        let d = ServerDraft::parse(&files).unwrap();
        assert_eq!((d.copy.files, d.names["f1"].1), (vec!["f1".to_string()], MAX_UPLOAD), "only what can still be sent");
        assert!(!d.names["f1"].0.contains('\u{202e}'));
        let mut long = ok.clone();
        long["message"] = "x".repeat(MAX_BYTES + 1).into();
        assert!(ServerDraft::parse(&long).is_none());
    }
}
