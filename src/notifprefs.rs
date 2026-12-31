// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Notification preferences (spec 044): my per-channel settings, my global ones, the "Notification preferences" dialog, and applying the
//! rules in `notify::decide` to a live post. This module is a child of the crate root, so it can reach `App`'s private fields.

use super::*;
use missed::{Found, HELD_MAX, STATUS_AGAIN, missed_text};
use notify::{ChannelProps, Ignore, Incoming, Level, Prefs, Verdict};

/// The open dialog: the channel and the settings as edited so far.
struct Dialog {
    id: String,
    name: String,
    /// The settings when the dialog opened: only what differs is sent.
    orig: ChannelProps,
    draft: ChannelProps,
    /// The channel's settings are not known yet (asked from the server): nothing to edit or save until they arrive.
    loading: bool,
    error: Option<String>,
}

/// Everything about notification settings that lives for one session.
#[derive(Default)]
pub struct NotifState {
    /// My global settings, compiled when my user arrives (or changes).
    pub prefs: Prefs,
    /// My settings for the channels of the current team that differ from the defaults (rebuilt at every refresh).
    member: HashMap<String, ChannelProps>,
    /// Channels whose settings are known (every channel of the last member list, or one asked for), so "not in `member`" can tell defaults from unknown.
    known: HashSet<String>,
    /// My channels of all teams, for those not open (see `Away`). Empty with one team, and until the server has answered.
    away: HashMap<String, Away>,
    /// When they were last asked for.
    away_asked: Option<f64>,
    /// The list of all my channels could not be read: when to ask again.
    away_retry: Option<f64>,
    /// ... and I was told so (once is enough).
    away_told: bool,
    /// The number of the last list asked for, and of the last one taken.
    away_seq: u64,
    away_taken: u64,
    /// Settings heard live while a list was on its way (channel: the list's number then): that list may be older.
    heard: HashMap<String, (u64, ChannelProps)>,
    /// What the server said of a channel while a change of mine there was in flight.
    echoes: HashMap<String, ChannelProps>,
    /// A clicked reply of another team (channel, thread), until that team's channel is open.
    pub(crate) then_thread: Option<(String, String)>,
    dialog: Option<Dialog>,
}

/// A channel of a team that may not be open: what a notification about it needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Away {
    pub team: String,
    /// Its name in links, and the one shown.
    pub name: String,
    pub title: String,
    pub props: ChannelProps,
    /// Messages in total, those I have seen, and the mentions waiting.
    pub total: i64,
    pub seen: i64,
    pub mentions: i64,
}

impl Away {
    pub fn join(channels: Vec<Channel>, members: Vec<Member>) -> HashMap<String, Away> {
        let mut mine: HashMap<String, Member> = members.into_iter().map(|m| (m.channel_id.clone(), m)).collect();
        channels
            .into_iter()
            .filter(|c| !c.team_id.is_empty() && c.delete_at == 0 && safe_id(&c.id).is_ok())
            .filter_map(|c| Some((mine.remove(&c.id)?, c)))
            .take(FLAGS_MAX)
            .map(|(m, c)| (c.id, Away { team: c.team_id, name: c.name, title: c.display_name, props: ChannelProps::from_map(m.notify_props.as_ref()), total: c.total_msg_count, seen: m.msg_count, mentions: m.mention_count }))
            .collect()
    }
}

/// An unknown channel makes the list of all teams stale; it is asked for again at most this often (seconds).
const AWAY_EVERY: f64 = 600.0;

fn level_name(l: Level) -> &'static str {
    match l {
        Level::Default => "Default",
        Level::All => "All new messages",
        Level::Mention => "Mentions only",
        Level::Nothing => "Nothing",
    }
}

impl App {
    /// My settings for a channel. The mute state is the sidebar's (`fav.muted`), the one source for `mark_unread`.
    pub(crate) fn props_of(&self, id: &str) -> ChannelProps {
        if !self.notif.known.contains(id) && let Some(a) = self.notif.away.get(id) {
            return a.props;
        }
        ChannelProps { mark_mentions_only: self.fav.muted.contains(id), ..self.notif.member.get(id).copied().unwrap_or_default() }
    }

    /// Take the settings from a fresh list of my memberships; a channel whose save is in flight keeps what I set.
    pub fn notif_apply_members(&mut self, ms: &[Member]) {
        let keep: HashMap<String, ChannelProps> = self.notif.member.iter().filter(|(id, _)| self.fav.holds_mute(id)).map(|(k, v)| (k.clone(), *v)).collect();
        let fresh = ms.iter().filter(|m| !self.fav.holds_mute(&m.channel_id)).map(|m| (m.channel_id.clone(), ChannelProps::from_map(m.notify_props.as_ref())));
        self.notif.known = ms.iter().map(|m| m.channel_id.clone()).take(FLAGS_MAX).collect();
        self.notif.member = fresh.filter(|(_, p)| *p != ChannelProps { mark_mentions_only: p.mark_mentions_only, ..Default::default() }).take(FLAGS_MAX).chain(keep).collect();
    }

    /// The open team is being left: its channels are among the others from now on, with what is known of them here.
    pub(crate) fn away_leaves(&mut self) {
        for c in self.channels.iter() {
            let props = self.props_of(&c.id); // with a mute of mine that the server has not confirmed yet
            if let Some(a) = self.notif.away.get_mut(&c.id) {
                a.props = props;
                (a.total, a.mentions) = (c.total_msg_count, self.unread.get(&c.id).map_or(0, |u| u.1));
            }
        }
    }

    /// Ask for my channels of all teams, when there is more than the open one.
    pub(crate) fn ask_away(&mut self) {
        if self.teams.len() > 1 {
            (self.notif.away_asked, self.notif.away_retry) = (Some(self.now), None);
            self.notif.away_seq += 1;
            self.cmd(Cmd::Away(self.notif.away_seq));
        }
    }

    pub(crate) fn on_away(&mut self, seq: u64, r: Option<HashMap<String, Away>>) {
        if seq <= self.notif.away_taken {
            return; // an older list than the one shown
        }
        self.notif.away_taken = seq;
        self.notif.heard.retain(|_, h| h.0 >= seq);
        match r {
            Some(mut all) => {
                for (id, a) in &mut all {
                    if let Some((_, p)) = self.notif.heard.get(id) {
                        a.props = *p;
                    }
                    if self.fav.holds_mute(id) {
                        a.props = ChannelProps { mark_mentions_only: self.fav.muted.contains(id), ..self.notif.member.get(id).copied().unwrap_or(a.props) };
                    }
                }
                self.keep_known_copies(&all);
                self.notif.away = all;
                self.notify_missed_away(seq < self.missed.away_from);
            }
            None => {
                if seq >= self.missed.away_from && self.missed.away.at_drop.is_none() {
                    self.missed.away.waiting = None; // no summary, not a late one (with another reconnect to come, that one's list tells it)
                }
                self.notif.away_retry = Some(self.now + AWAY_EVERY);
                if self.notif.away.is_empty() && !self.notif.away_told {
                    self.notif.away_told = true;
                    self.status = "The channels of your other teams could not be read: until that works, only the open team and direct messages notify you.".into();
                }
            }
        }
    }

    /// A live message in a channel that is not in the open team's list: it notifies when it is a direct one (`direct`) or the channel is known.
    pub(crate) fn posted_away(&mut self, p: &Post, kind: &str) {
        let direct = matches!(kind, "D" | "G");
        if p.is_system() {
            return;
        }
        if direct || self.notif.away.contains_key(&p.channel_id) {
            let v = self.verdict(p, kind);
            self.maybe_notify(p, kind, v);
            // so a reconnect counts only what arrives after this (as for the open team in `on_posted`)
            let (total, mentions) = (i64::from(!(self.caps.crt && !p.root_id.is_empty())), i64::from(v.mention));
            if let Some(a) = self.notif.away.get_mut(&p.channel_id) {
                a.total += total;
                a.mentions += mentions;
            }
            self.counted_live(&p.channel_id, total, mentions);
        } else if self.notif.away_asked.is_none_or(|t| self.now - t >= AWAY_EVERY) {
            self.ask_away(); // perhaps I joined it since: the next message there can notify
        }
    }

    /// "channel (team)" of a channel of another team, for a notification.
    pub(crate) fn away_title(&self, channel: &str) -> Option<String> {
        let a = self.notif.away.get(channel)?;
        let team = self.teams.iter().find(|t| t.id == a.team)?;
        Some(format!("{} ({})", clean_to(&a.title, 64), clean_to(&team.display_name, 64)))
    }

    /// The link to a channel of another team, for a click on its notification.
    pub(crate) fn away_link(&self, channel: &str) -> Option<permalink::Link> {
        let a = self.notif.away.get(channel)?;
        let team = self.teams.iter().find(|t| t.id == a.team)?;
        Some(permalink::Link::Channel { team: team.name.clone(), name: a.name.clone() })
    }

    /// A change of mine for a channel ended. True: it failed. An error may also be an answer that got lost after the server took the
    /// change, so what the server said meanwhile counts; without a word from it the old settings are back, and it is asked.
    pub(crate) fn change_failed(&mut self, id: &str, prev: ChannelProps, error: bool, took: impl Fn(&ChannelProps) -> bool) -> bool {
        let echo = self.notif.echoes.remove(id);
        if !error {
            return false;
        }
        let p = echo.unwrap_or(prev);
        if let Some(a) = self.notif.away.get_mut(id) {
            a.props = p;
        }
        self.notif.member.insert(id.to_string(), p);
        self.set_muted_here(id, p.muted());
        if echo.is_some_and(|p| took(&p)) {
            return false;
        }
        self.ask_away();
        self.chan.refresh = true;
        true
    }

    /// My account changed (here or on another device): the names and settings that decide what mentions me, and the time zone.
    pub(crate) fn on_my_props(&mut self, new: Option<Box<Me>>) {
        let Some((new, me)) = new.zip(self.me.as_mut()).filter(|(n, m)| n.id == m.id) else { return };
        (me.username, me.first_name, me.notify_props, me.timezone) = (new.username, new.first_name, new.notify_props, new.timezone);
        self.notif.prefs = Prefs::of(me);
    }

    /// My settings for a channel changed (live). A change of mine still in flight wins: its answer settles it.
    pub(crate) fn on_member_props(&mut self, id: &str, user: &str, p: ChannelProps) {
        self.team_state.muted.clear(); // the event does not name the team: read again when it matters
        if user != self.my_id() {
            return;
        }
        self.details_role(id);
        if let Some(a) = self.notif.away.get_mut(id) {
            a.props = p; // also while busy: this may be the echo of my own change, and no other word of it reaches this list
        }
        if self.notif.away_taken < self.notif.away_seq && (self.notif.heard.len() < FLAGS_MAX || self.notif.heard.contains_key(id)) {
            self.notif.heard.insert(id.to_string(), (self.notif.away_seq, p));
        }
        if self.fav.is_busy(&format!("mute:{id}")) {
            self.notif.echoes.insert(id.to_string(), p); // (`change_failed`)
            return;
        }
        if self.notif.known.contains(id) {
            self.notif.member.insert(id.to_string(), p);
            self.set_muted_here(id, p.muted());
        }
    }

    /// What a live post does for me, by my channel and global settings and by whom the server says it names (`kind`: the channel's type).
    pub fn verdict(&self, p: &Post, kind: &str) -> Verdict {
        let incoming = Incoming::of(p, self.my_id(), kind, self.caps.crt, !p.names.is_empty(), !p.followers.is_empty()); // (only me is left in them)
        let props = self.props_of(&p.channel_id);
        notify::apply_mode(notify::decide(&incoming, &props, &self.notif.prefs), self.settings.notify, &incoming, &props)
    }

    /// The connection dropped: remember what is known, to compare the first lists after the reconnect with. (Not when it is back: it may be a
    /// while until everything is read again, and a list read before that knows what was missed already.)
    pub(crate) fn note_drop(&mut self) {
        // without a channel list there is nothing to compare with: what waited before the start is not "missed"
        if self.missed.here.at_drop.is_none() && !self.channels.is_empty() {
            let here = self.channels.iter().map(|c| (c.id.clone(), (c.total_msg_count, self.unread.get(&c.id).map_or(0, |u| u.1)))).collect();
            let away = self.notif.away.iter().map(|(id, a)| (id.clone(), (a.total, a.mentions))).collect();
            (self.missed.here.at_drop, self.missed.away.at_drop) = (Some(here), Some(away));
        }
        self.threads.note_drop(self.caps.crt);
    }

    /// A reconnect: the next lists are compared with what was known, for one summary.
    pub(crate) fn missed_starts(&mut self) {
        self.note_drop(); // (events were lost without a drop, or another team was opened since)
        self.missed.back(self.now, self.notif.away_seq + 1);
    }

    /// A live message was counted here, so it is not one that was missed: the counts from before take it too.
    pub(crate) fn counted_live(&mut self, channel: &str, total: i64, mentions: i64) {
        self.missed.here.counted_live(channel, total, mentions);
        self.missed.away.counted_live(channel, total, mentions);
    }

    /// The first member list after a reconnect: what arrived meanwhile in the open team's channels and direct messages.
    /// With collapsed reply threads these counts are root posts only: replies are summed up by `notify_missed_threads`.
    /// `read`: when the list was asked for. One from before the last reconnect may lack what came after it: the next one is compared too.
    pub(crate) fn notify_missed(&mut self, ms: &[Member], read: std::time::Instant) {
        let Some((since, before)) = self.missed.here.waiting.take() else { return };
        let channels: HashMap<&str, &Channel> = self.channels.iter().map(|c| (c.id.as_str(), c)).collect();
        let found = ms
            .iter()
            .filter(|m| !self.on_screen(&m.channel_id))
            .filter_map(|m| {
                let c = channels.get(m.channel_id.as_str())?;
                let n = self.missed_in(&m.channel_id, &c.kind, (c.total_msg_count, m.msg_count, m.mention_count), since, &before);
                (n > 0).then(|| Found { n, channel: m.channel_id.clone(), root: String::new(), place: clean_name(&self.label(c)) })
            })
            .collect();
        // dropped again meanwhile: the next summary goes on from this list
        let told = ms.iter().filter(|m| !self.told_since(&m.channel_id, since));
        let known: UnreadCounts = told.filter_map(|m| Some((m.channel_id.clone(), (channels.get(m.channel_id.as_str())?.total_msg_count, m.mention_count)))).collect();
        let old = self.missed.back_at.is_some_and(|t| read < t);
        self.missed.here.compared(self.now, before, known, old);
        self.missed_found(found);
    }

    /// The same for the teams that are not open, when the list of all my channels has just been read.
    fn notify_missed_away(&mut self, old: bool) {
        let Some((since, before)) = self.missed.away.waiting.take() else { return };
        let here: HashSet<&str> = self.channels.iter().map(|c| c.id.as_str()).collect();
        let found = self
            .notif
            .away
            .iter()
            .filter(|(id, a)| Some(a.team.as_str()) != self.team_id() && !here.contains(id.as_str()))
            .filter_map(|(id, a)| {
                let n = self.missed_in(id, "", (a.total, a.seen, a.mentions), since, &before);
                (n > 0).then(|| self.away_title(id)).flatten().map(|place| Found { n, channel: id.clone(), root: String::new(), place })
            })
            .collect();
        // (as in `notify_missed`)
        let known: UnreadCounts = self.notif.away.iter().filter(|(id, _)| !self.told_since(id, since)).map(|(id, a)| (id.clone(), (a.total, a.mentions))).collect();
        self.missed.away.compared(self.now, before, known, old);
        self.missed_found(found);
    }

    /// A message there was told live since then: the summary leaves the channel out, and its counts from before stay (`counted_live` raised them).
    fn told_since(&self, id: &str, since: f64) -> bool {
        self.last_notified.get(id).is_some_and(|t| *t >= since)
    }

    /// How many messages of a channel are worth telling (see `notify::missed`). `since`: when the connection came back.
    /// `kind`: the channel's type, empty for one of another team.
    fn missed_in(&self, id: &str, kind: &str, now: (i64, i64, i64), since: f64, before: &UnreadCounts) -> i64 {
        let props = self.props_of(id);
        // of a group message at "mention" the counts do not say whether I am named (the server counts every one)
        let unsure = props.desktop == Level::Mention && kind == "G";
        if unsure || self.told_since(id, since) {
            return 0;
        }
        let (total, mentions) = before.get(id).copied().unwrap_or_default();
        // all of the old ones were read (perhaps on another device): every mention waiting now is new
        let mentions = if now.1 >= total { 0 } else { mentions };
        notify::missed(now, (total, mentions), &props, &self.notif.prefs, self.settings.notify)
    }

    /// And for the threads I follow, from the first list after the reconnect.
    /// shortcut: the open team only, and only its first page of threads is compared.
    pub(crate) fn notify_missed_threads(&mut self, then: &crate::threads::Snapshot, rows: &[crate::threads::Row]) {
        let found = rows
            .iter()
            .filter(|r| !(self.window_focused && !self.chat_hidden() && self.thread.as_ref().is_some_and(|t| t.root == r.id)))
            .filter_map(|r| {
                let c = self.channels.iter().find(|c| c.id == r.channel)?; // an archived one can be neither named nor opened
                let (before, props) = (then.before(r)?, self.props_of(&r.channel));
                let (now, before) = if notify::every_reply(&props, &self.notif.prefs) { (r.unread, (before.0, before.0)) } else { (r.mentions, before) };
                let n = notify::missed((r.unread, 0, now), before, &props, &self.notif.prefs, self.settings.notify);
                (n > 0).then(|| Found { n, channel: r.channel.clone(), root: r.id.clone(), place: clean_name(&self.label(c)) })
            })
            .collect();
        self.missed_found(found);
    }

    #[cfg(test)]
    pub(crate) fn missed_replies(&self, root: &str) -> i64 {
        self.missed.found.iter().filter(|m| m.root == root).map(|m| m.n).sum()
    }

    fn missed_found(&mut self, found: Vec<Found>) {
        if found.is_empty() {
            return;
        }
        for m in found.iter().filter(|m| m.root.is_empty()) {
            self.last_notified.insert(m.channel.clone(), self.now);
        }
        self.missed.found.extend(found);
        self.missed.tell_by.get_or_insert(self.now); // an answer after the summary gets its own
    }

    /// Show the summary once every answer it waits for is in, or `missed::MISSED_WAIT` is over, but never before my status is known.
    /// Called with every batch of events.
    pub(crate) fn tell_missed(&mut self) {
        if self.notif.away_retry.is_some_and(|t| self.now >= t) {
            self.ask_away();
        }
        self.status_wait();
        let Some((body, Found { channel, root, .. })) = self.missed_due() else { return };
        let (out, user) = (self.events.clone(), self.my_id().to_string());
        notify::show("While you were offline".into(), notify::preview(&body, 160), self.settings.sound, move || out.send(Evt::OpenChannel { user, channel, root }));
    }

    pub(crate) fn ask_status(&mut self) {
        self.missed.status_asked = self.now;
        self.cmd(Cmd::Statuses(vec![self.my_id().to_string()]));
    }

    /// Notifications wait for my status after a reconnect: ask again while it does not come, then decide about the messages held back.
    fn status_wait(&mut self) {
        if self.missed.status_known {
            for (p, kind) in self.released() {
                self.show_post(&p, &kind);
            }
        } else if self.missed.tell_by.is_some() || !self.missed.held.is_empty() {
            if self.now - self.missed.status_asked >= STATUS_AGAIN {
                self.ask_status();
            }
            self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(STATUS_AGAIN));
        }
    }

    /// The messages held back that still notify, by my status and settings as they are now.
    fn released(&mut self) -> Vec<(Post, String)> {
        let held = std::mem::take(&mut self.missed.held);
        held.into_iter().filter(|(p, kind)| self.alerts && !self.dnd_now() && self.verdict(p, kind).desktop).collect()
    }

    /// Keep a message that notifies until my status is known.
    pub(crate) fn hold_post(&mut self, p: &Post, kind: &str) {
        if self.missed.held.len() >= HELD_MAX {
            self.missed.held.pop_front();
        }
        self.missed.held.push_back((p.clone(), kind.to_string()));
    }

    /// The summary's text and what a click opens, once.
    fn missed_due(&mut self) -> Option<(String, Found)> {
        let by = self.missed.tell_by?;
        let waiting = self.missed.here.waiting.is_some() || self.missed.away.waiting.is_some() || self.threads.missed.is_some();
        if waiting && self.now < by {
            self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(by - self.now));
            return None;
        }
        if !self.missed.status_known {
            return None; // its answer is an event, which calls this again
        }
        self.missed.tell_by = None;
        let found = std::mem::take(&mut self.missed.found);
        if self.alerts && !self.dnd_now() { missed_text(found) } else { None }
    }

    pub fn settings_modal(&self) -> bool {
        self.settings_open.is_some()
    }

    pub fn notif_modal(&self) -> bool {
        self.notif.dialog.is_some()
    }

    /// Close the dialog (for `Some(id)`: only if it is about that channel).
    pub fn close_notif_dialog_for(&mut self, id: Option<&str>) {
        if self.notif.dialog.as_ref().is_some_and(|d| id.is_none_or(|i| d.id == i)) {
            self.notif.dialog = None;
        }
    }

    /// Open the dialog (not over another window). A channel whose settings are not known (another team's, or not in the last list) is asked for first.
    pub fn open_notif_dialog(&mut self, id: String) {
        if safe_id(&id).is_err() || self.other_windows() || self.notif_modal() {
            return;
        }
        let name = self.channels.iter().find(|c| c.id == id).map(|c| clean_name(&self.label(c))).unwrap_or_default();
        let loading = !self.notif.known.contains(&id);
        if loading {
            self.cmd(Cmd::NotifyLoad(id.clone()));
        }
        let orig = self.props_of(&id);
        self.notif.dialog = Some(Dialog { draft: orig, orig, id, name, loading, error: None });
    }

    /// The answer to `Cmd::NotifyLoad`: fills the dialog that waits for it.
    pub fn on_notify_loaded(&mut self, id: String, result: Result<ChannelProps, String>) {
        let Some(d) = self.notif.dialog.as_mut().filter(|d| d.id == id && d.loading) else { return };
        match result {
            Ok(p) => {
                d.loading = false;
                d.orig = p;
                d.draft = p;
                if !self.fav.is_busy(&format!("mute:{id}")) {
                    self.notif.member.insert(id.clone(), p);
                    self.notif.known.insert(id.clone());
                    self.set_muted_here(&id, p.mark_mentions_only);
                }
            }
            Err(e) => d.error = Some(format!("Could not load the settings: {}", clean_to(&e, 200))),
        }
    }

    /// Whether a save for this channel can start now (nothing else about it is in flight).
    fn can_save(&self, id: &str) -> bool {
        !self.fav.is_busy(&format!("mute:{id}"))
    }

    fn save_notif(&mut self, id: String, orig: ChannelProps, draft: ChannelProps) {
        let Some(body) = draft.diff(&orig) else { return };
        let prev = self.props_of(&id);
        self.fav.begin(format!("mute:{id}"));
        self.notif.member.insert(id.clone(), draft);
        self.set_muted_here(&id, draft.mark_mentions_only);
        self.cmd(Cmd::NotifyProps { id, body, prev });
    }

    pub fn on_notify_result(&mut self, id: String, prev: ChannelProps, error: Option<String>) {
        if !self.fav.end(&format!("mute:{id}")) {
            return; // not ours (a session that ended)
        }
        let mine = ChannelProps { mark_mentions_only: self.fav.muted.contains(&id), ..self.notif.member.get(&id).copied().unwrap_or_default() };
        if self.change_failed(&id, prev, error.is_some(), |p| *p == mine) && let Some(e) = error {
            self.status = format!("Could not save the notification settings: {}", clean_to(&e, 200));
        }
    }

    pub fn show_notif_dialog(&mut self, ui: &mut egui::Ui) {
        let Some(mut d) = self.notif.dialog.take() else { return };
        let busy = !self.can_save(&d.id);
        let global = level_name(self.notif.prefs.desktop());
        let mut decision = None;
        let ignore_now = |p: &ChannelProps| match p.ignore {
            Ignore::On => true,
            Ignore::Off => false,
            Ignore::Default => p.mark_mentions_only,
        };
        let out = crate::dialog::Dialog::new("notif_dialog", "Notification preferences").subtitle(&d.name).keep_on_backdrop().actions().show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| {
                if d.loading {
                    match &d.error {
                        Some(e) => crate::kit::banner(ui, crate::kit::Tone::Error, e),
                        None => drop(ui.label(crate::kit::muted("Loading…"))),
                    };
                    return;
                }
                if busy {
                    crate::kit::banner(ui, crate::kit::Tone::Info, "Another change to this channel is still being saved.");
                }
                crate::kit::section_header(ui, "Desktop notifications");
                for l in [Level::Default, Level::All, Level::Mention, Level::Nothing] {
                    let text = if l == Level::Default { format!("Default ({global})") } else { level_name(l).to_string() };
                    crate::kit::outlined(ui, |ui| ui.radio_value(&mut d.draft.desktop, l, text));
                }
                crate::kit::section_header(ui, "Mark the channel unread for");
                crate::kit::in_row(ui, "Mark the channel unread for", |ui| {
                    crate::kit::segmented(ui, &mut d.draft.mark_mentions_only, &[(false, "All new messages"), (true, "Only mentions (muted)")]);
                });
                let mut ignore = ignore_now(&d.draft);
                if crate::kit::switch_row(ui, "Ignore @channel, @here and @all", "", &mut ignore).changed() {
                    d.draft.ignore = if ignore { Ignore::On } else { Ignore::Off };
                }
            });
            dlg.footer(ui, |ui| {
                if !d.loading && crate::kit::primary(ui, "Save", !busy) {
                    decision = Some(true);
                }
                if crate::kit::secondary(ui, "Cancel", true) {
                    decision = Some(false);
                }
            });
        });
        if out.close {
            decision = Some(false);
        }
        match decision {
            Some(true) if !self.can_save(&d.id) => self.notif.dialog = Some(d), // keep the edits
            Some(true) => self.save_notif(d.id, d.orig, d.draft),
            Some(false) => {}
            // a click outside does not close it (unsaved edits would be lost); Esc, Cancel and the close button do
            None => self.notif.dialog = Some(d),
        }
    }
}

#[cfg(test)]
mod tests;
