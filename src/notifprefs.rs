// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Notification preferences (spec 044): my per-channel settings, my global ones, the "Notification preferences" dialog, and applying the
//! rules in `notify::decide` to a live post. This module is a child of the crate root, so it can reach `App`'s private fields.

use super::*;
use std::collections::VecDeque;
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
    /// When the connection came back, and the counts of `away` from before: until the list has been read again.
    away_before: Option<(f64, UnreadCounts)>,
    /// The counts of the open team's channels and of `away` when the connection dropped, with what was told since.
    pub(crate) at_drop: Option<(UnreadCounts, UnreadCounts)>,
    /// What arrived while offline, for one summary, and when that is shown at the latest.
    found: Vec<Missed>,
    tell_by: Option<f64>,
    /// My status was heard since the connection came back: Do Not Disturb may have been switched on meanwhile.
    pub(crate) status_known: bool,
    /// The list of all my channels could not be read: when to ask again.
    away_retry: Option<f64>,
    /// ... and I was told so (once is enough).
    away_told: bool,
    /// The number of the last list asked for, and of the last one taken.
    away_seq: u64,
    away_taken: u64,
    /// The last reconnect: lists read before it, and lists of all my channels with a lower number, may not have what came just before it.
    back_at: Option<std::time::Instant>,
    away_from: u64,
    /// Settings heard live while a list was on its way (channel: the list's number then): that list may be older.
    heard: HashMap<String, (u64, ChannelProps)>,
    /// What the server said of a channel while a change of mine there was in flight.
    echoes: HashMap<String, ChannelProps>,
    /// Messages that wait for my status after a reconnect, and when it was last asked for.
    held: VecDeque<(Post, String)>,
    status_asked: f64,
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

/// Messages that arrived in a channel, or replies in a thread (`root`), while I was offline.
struct Missed {
    n: i64,
    channel: String,
    root: String,
    place: String,
}

/// The summary waits this long (seconds) for all its answers; a slower one gets a summary of its own.
const MISSED_WAIT: f64 = 5.0;
/// While something waits for my status, it is asked for this often (seconds).
const STATUS_AGAIN: f64 = 10.0;
/// Messages held back meanwhile; the oldest go first.
const HELD_MAX: usize = 50;

/// One text for all of it, and what a click opens: the channel with the most messages, or without any the thread with the most replies.
fn missed_text(mut found: Vec<Missed>) -> Option<(String, Missed)> {
    found.sort_by_key(|m| (!m.root.is_empty(), std::cmp::Reverse(m.n)));
    let part = |replies: bool, one: &str, many: &str| {
        let (mut total, mut places, mut seen) = (0i64, Vec::new(), HashSet::new());
        for m in found.iter().filter(|m| m.root.is_empty() != replies) {
            total = total.saturating_add(m.n);
            if seen.insert(m.place.as_str()) && places.len() < 3 {
                places.push(m.place.as_str());
            }
        }
        let more = seen.len() - places.len();
        let more = if more > 0 { format!(", {more} more") } else { String::new() };
        (total > 0).then(|| format!("{total} new {} {}{more}", if total == 1 { one } else { many }, places.join(", ")))
    };
    let parts: Vec<String> = [part(false, "message in", "messages in"), part(true, "reply to threads you follow in", "replies to threads you follow in")].into_iter().flatten().collect();
    let body = parts.join("; ");
    (!found.is_empty()).then(|| (body, found.swap_remove(0)))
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
                self.notify_missed_away(seq < self.notif.away_from);
            }
            None => {
                if seq >= self.notif.away_from && self.notif.at_drop.is_none() {
                    self.notif.away_before = None; // no summary, not a late one (with another reconnect to come, that one's list tells it)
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
        if self.notif.at_drop.is_none() && !self.channels.is_empty() {
            let here = self.channels.iter().map(|c| (c.id.clone(), (c.total_msg_count, self.unread.get(&c.id).map_or(0, |u| u.1)))).collect();
            let away = self.notif.away.iter().map(|(id, a)| (id.clone(), (a.total, a.mentions))).collect();
            self.notif.at_drop = Some((here, away));
        }
        self.threads.note_drop(self.caps.crt);
    }

    /// A reconnect: the next lists are compared with what was known, for one summary.
    pub(crate) fn missed_starts(&mut self) {
        (self.notif.tell_by, self.notif.status_known) = (Some(self.now + MISSED_WAIT), false);
        (self.notif.back_at, self.notif.away_from) = (Some(std::time::Instant::now()), self.notif.away_seq + 1);
        self.note_drop(); // (events were lost without a drop, or another team was opened since)
        let Some((here, away)) = self.notif.at_drop.take() else { return };
        // (counts of an earlier drop that no list was compared with yet are the ones to go by)
        self.missed = Some((self.now, self.missed.take().map_or(here, |m| m.1)));
        let away = self.notif.away_before.take().map_or(away, |b| b.1);
        self.notif.away_before = (!away.is_empty()).then_some((self.now, away));
    }

    /// A live message was counted here, so it is not one that was missed: the counts from before take it too.
    pub(crate) fn counted_live(&mut self, channel: &str, total: i64, mentions: i64) {
        let n = &mut self.notif;
        let dropped = n.at_drop.iter_mut().flat_map(|(here, away)| [here, away]);
        let waiting = self.missed.iter_mut().chain(&mut n.away_before).map(|m| &mut m.1);
        for c in dropped.chain(waiting).filter_map(|m| m.get_mut(channel)) {
            *c = (c.0 + total, c.1 + mentions);
        }
    }

    /// The first member list after a reconnect: what arrived meanwhile in the open team's channels and direct messages.
    /// With collapsed reply threads these counts are root posts only: replies are summed up by `notify_missed_threads`.
    /// `read`: when the list was asked for. One from before the last reconnect may lack what came after it: the next one is compared too.
    pub(crate) fn notify_missed(&mut self, ms: &[Member], read: std::time::Instant) {
        let Some((since, mut before)) = self.missed.take() else { return };
        let channels: HashMap<&str, &Channel> = self.channels.iter().map(|c| (c.id.as_str(), c)).collect();
        let found = ms
            .iter()
            .filter(|m| !(self.window_focused && self.on_screen(&m.channel_id)))
            .filter_map(|m| {
                let c = channels.get(m.channel_id.as_str())?;
                let n = self.missed_in(&m.channel_id, &c.kind, (c.total_msg_count, m.msg_count, m.mention_count), since, &before);
                (n > 0).then(|| Missed { n, channel: m.channel_id.clone(), root: String::new(), place: clean_name(&self.label(c)) })
            })
            .collect();
        // dropped again meanwhile: the next summary goes on from this list
        let told = ms.iter().filter(|m| !self.told_since(&m.channel_id, since));
        let known: UnreadCounts = told.filter_map(|m| Some((m.channel_id.clone(), (channels.get(m.channel_id.as_str())?.total_msg_count, m.mention_count)))).collect();
        if self.notif.back_at.is_some_and(|t| read < t) {
            before.extend(known.clone());
            self.missed = Some((self.now.next_up(), before));
        }
        if let Some((here, _)) = &mut self.notif.at_drop {
            here.extend(known);
        }
        self.missed_found(found);
    }

    /// The same for the teams that are not open, when the list of all my channels has just been read.
    fn notify_missed_away(&mut self, old: bool) {
        let Some((since, mut before)) = self.notif.away_before.take() else { return };
        let here: HashSet<&str> = self.channels.iter().map(|c| c.id.as_str()).collect();
        let found = self
            .notif
            .away
            .iter()
            .filter(|(id, a)| Some(a.team.as_str()) != self.team_id() && !here.contains(id.as_str()))
            .filter_map(|(id, a)| {
                let n = self.missed_in(id, "", (a.total, a.seen, a.mentions), since, &before);
                (n > 0).then(|| self.away_title(id)).flatten().map(|place| Missed { n, channel: id.clone(), root: String::new(), place })
            })
            .collect();
        // (as in `notify_missed`)
        let known: UnreadCounts = self.notif.away.iter().filter(|(id, _)| !self.told_since(id, since)).map(|(id, a)| (id.clone(), (a.total, a.mentions))).collect();
        if old {
            before.extend(known.clone());
            self.notif.away_before = Some((self.now.next_up(), before));
        }
        if let Some((_, away)) = &mut self.notif.at_drop {
            away.extend(known);
        }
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
                (n > 0).then(|| Missed { n, channel: r.channel.clone(), root: r.id.clone(), place: clean_name(&self.label(c)) })
            })
            .collect();
        self.missed_found(found);
    }

    #[cfg(test)]
    pub(crate) fn missed_replies(&self, root: &str) -> i64 {
        self.notif.found.iter().filter(|m| m.root == root).map(|m| m.n).sum()
    }

    fn missed_found(&mut self, found: Vec<Missed>) {
        if found.is_empty() {
            return;
        }
        for m in found.iter().filter(|m| m.root.is_empty()) {
            self.last_notified.insert(m.channel.clone(), self.now);
        }
        self.notif.found.extend(found);
        self.notif.tell_by.get_or_insert(self.now); // an answer after the summary gets its own
    }

    /// Show the summary once every answer it waits for is in, or `MISSED_WAIT` is over, but never before my status is known.
    /// Called with every batch of events.
    pub(crate) fn tell_missed(&mut self) {
        if self.notif.away_retry.is_some_and(|t| self.now >= t) {
            self.ask_away();
        }
        self.status_wait();
        let Some((body, Missed { channel, root, .. })) = self.missed_due() else { return };
        let (out, user) = (self.events.clone(), self.my_id().to_string());
        notify::show("While you were offline".into(), notify::preview(&body, 160), self.settings.sound, move || out.send(Evt::OpenChannel { user, channel, root }));
    }

    pub(crate) fn ask_status(&mut self) {
        self.notif.status_asked = self.now;
        self.cmd(Cmd::Statuses(vec![self.my_id().to_string()]));
    }

    /// Notifications wait for my status after a reconnect: ask again while it does not come, then decide about the messages held back.
    fn status_wait(&mut self) {
        if self.notif.status_known {
            for (p, kind) in self.released() {
                self.show_post(&p, &kind);
            }
        } else if self.notif.tell_by.is_some() || !self.notif.held.is_empty() {
            if self.now - self.notif.status_asked >= STATUS_AGAIN {
                self.ask_status();
            }
            self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(STATUS_AGAIN));
        }
    }

    /// The messages held back that still notify, by my status and settings as they are now.
    fn released(&mut self) -> Vec<(Post, String)> {
        let held = std::mem::take(&mut self.notif.held);
        held.into_iter().filter(|(p, kind)| self.alerts && !self.dnd_now() && self.verdict(p, kind).desktop).collect()
    }

    /// Keep a message that notifies until my status is known.
    pub(crate) fn hold_post(&mut self, p: &Post, kind: &str) {
        if self.notif.held.len() >= HELD_MAX {
            self.notif.held.pop_front();
        }
        self.notif.held.push_back((p.clone(), kind.to_string()));
    }

    /// The summary's text and what a click opens, once.
    fn missed_due(&mut self) -> Option<(String, Missed)> {
        let by = self.notif.tell_by?;
        let waiting = self.missed.is_some() || self.notif.away_before.is_some() || self.threads.missed.is_some();
        if waiting && self.now < by {
            self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(by - self.now));
            return None;
        }
        if !self.notif.status_known {
            return None; // its answer is an event, which calls this again
        }
        self.notif.tell_by = None;
        let found = std::mem::take(&mut self.notif.found);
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
mod tests {
    use super::*;

    /// The summary after a long time offline, with messages in every channel (`tell_missed`).
    #[test]
    #[ignore = "measurement, run by hand (see docs/audits/README.md)"]
    fn perf_missed_text() {
        for n in [500usize, 3500, 8500] {
            let found = || (0..n).map(|k| Missed { n: 3, channel: format!("c{k}"), root: String::new(), place: format!("Channel number {k}") }).collect::<Vec<_>>();
            let ms = (0..9).map(|_| { let f = found(); let t0 = std::time::Instant::now(); std::hint::black_box(missed_text(f)); t0.elapsed().as_secs_f64() * 1e3 }).collect();
            println!("missed summary of {n} channels: {:.2} ms", crate::perfbench::median(ms));
        }
    }
    use serde_json::json;
    use std::time::Instant;

    /// Signed in to two teams, the first open; "ops-1" is a channel of the other one.
    fn two_teams() -> App {
        let mut app = demo::app(&egui::Context::default(), "main");
        app.drain(); // what the demo itself says first
        (app.teams, app.team, app.me) = (demo::teams(), 0, Some(demo::me()));
        *app.channels = demo::channels();
        let me = serde_json::from_value(json!({"id": "me", "username": "tj", "notify_props": {"desktop": "mention"}})).unwrap();
        app.notif = NotifState { status_known: true, prefs: Prefs::of(&me), ..Default::default() };
        answer(&mut app, Some(ops(json!({}))));
        app
    }

    fn ops(props: serde_json::Value) -> HashMap<String, Away> {
        let channel = |id: &str, team: &str, gone: i64| serde_json::from_value(json!({"id": id, "team_id": team, "type": "O", "name": "alarms", "display_name": "Al\u{202E}arms", "total_msg_count": 10, "delete_at": gone})).unwrap();
        let member = |id: &str| serde_json::from_value(json!({"channel_id": id, "msg_count": 10, "mention_count": 0, "notify_props": props})).unwrap();
        Away::join(vec![channel("ops1", "t-ops", 0), channel("dm", "", 0), channel("gone", "t-ops", 5), channel("nomember", "t-ops", 0), channel("../x", "t-ops", 0)], ["ops1", "dm", "gone", "../x"].map(member).into())
    }

    fn said(channel: &str, text: &str, data: serde_json::Value) -> Evt {
        let p: Post = serde_json::from_value(json!({"id": "p1", "user_id": "u-ann", "channel_id": channel, "message": text})).unwrap();
        Evt::PostedLive(p.told_by(&data), "O".into())
    }

    fn told(app: &mut App, e: Evt) -> bool {
        app.last_notified.clear();
        app.events.send(e);
        app.drain();
        !app.last_notified.is_empty()
    }

    /// The list of all my channels, as the answer to a request made just now.
    fn answer(app: &mut App, r: Option<HashMap<String, Away>>) {
        app.notif.away_seq += 1;
        app.on_away(app.notif.away_seq, r);
    }

    /// What the `posted` event says when it names me.
    fn named(app: &App) -> serde_json::Value {
        json!({"mentions": json!([app.my_id()]).to_string()})
    }

    #[test]
    fn a_mention_in_another_team_notifies_by_that_channels_settings() {
        let mut app = two_teams();
        assert_eq!(app.notif.away.len(), 1, "{:?}", app.notif.away);
        assert_eq!(app.away_title("ops1").as_deref(), Some("Alarms (Operations)"));
        assert!(!told(&mut app, said("ops1", "chatter", json!({}))));
        // the server's word counts, not the text, and only about me
        let (me, for_me) = (app.my_id().to_string(), named(&app));
        assert!(told(&mut app, said("ops1", "chatter", for_me.clone())));
        assert!(!told(&mut app, said("ops1", "`@tj` @channel", json!({}))));
        assert!(!told(&mut app, said("ops1", "chatter", json!({"mentions": r#"["someone"]"#}))));
        assert!(!told(&mut app, said("ops1", "chatter", json!({"mentions": "junk"}))));
        // changed on another device
        app.on_member_props("ops1", &me, ChannelProps { mark_mentions_only: true, ..Default::default() });
        assert!(!told(&mut app, said("ops1", "look @tj", for_me.clone())), "muted");
        app.on_member_props("ops1", "someone", ChannelProps::default());
        assert!(!told(&mut app, said("ops1", "look @tj", for_me.clone())), "not my settings");
        // a click goes to the other team
        assert!(matches!(app.away_link("ops1"), Some(permalink::Link::Channel { team, name }) if team == "ops" && name == "alarms"));
        app.logged_in = true;
        app.on_open_channel(me, "ops1".into(), String::new());
        assert_eq!(app.team, 1);
    }

    #[test]
    fn an_unknown_channel_asks_for_the_list_again_now_and_then() {
        let mut app = two_teams();
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        let asked = || rx.try_iter().filter(|c| matches!(c, Cmd::Away(_))).count();
        assert!(!told(&mut app, said("new", "@tj", json!({}))) && !told(&mut app, said("new", "@tj", json!({}))));
        assert_eq!(asked(), 1);
        app.now += AWAY_EVERY;
        told(&mut app, said("new", "@tj", json!({})));
        assert_eq!(asked(), 1);
        app.teams.truncate(1);
        app.ask_away();
        assert_eq!(asked(), 0, "one team: every channel is in the list");
    }

    #[test]
    fn what_arrived_offline_in_any_team_is_one_summary() {
        let mut app = two_teams();
        let (tx, _rx) = std::sync::mpsc::channel();
        app.tx = tx;
        (app.now, app.window_focused) = (100.0, false);
        app.threads.missed = None;
        // told live before the connection dropped: not told again
        let for_me = named(&app);
        assert!(told(&mut app, said("ops1", "@tj", for_me)));
        assert_eq!((app.notif.away["ops1"].total, app.notif.away["ops1"].mentions), (11, 1));
        app.now = 200.0;
        app.on_resync();
        app.threads.missed = None;
        let later = |total: i64, seen: i64, mentions: i64| {
            let mut all = ops(json!({}));
            let a = all.get_mut("ops1").unwrap();
            (a.total, a.seen, a.mentions) = (total, seen, mentions);
            Some(all)
        };
        answer(&mut app, later(16, 10, 3)); // five more, two of them mentions
        assert_eq!(app.notif.found.iter().map(|m| (m.n, m.place.as_str())).collect::<Vec<_>>(), [(2, "Alarms (Operations)")]);
        app.on_statuses(vec![(app.my_id().to_string(), "online".into(), None)]);
        assert!(app.missed_due().is_none() && app.notif.tell_by.is_some(), "the open team's list is still to come");
        let c = app.channels.iter().find(|c| c.kind == "D").unwrap().clone();
        app.channels.iter_mut().find(|x| x.id == c.id).unwrap().total_msg_count += 1;
        app.on_members(vec![serde_json::from_value(json!({"channel_id": c.id, "msg_count": c.total_msg_count, "mention_count": 1})).unwrap()], Instant::now());
        assert_eq!(app.notif.found.len(), 2);
        assert!(app.missed_due().unwrap().0.starts_with("3 new messages in ") && app.missed_due().is_none(), "told once, together");

        // read on another device meanwhile: the one mention waiting now is new
        app.now = 300.0;
        app.missed_starts();
        answer(&mut app, later(18, 17, 1));
        assert_eq!(app.notif.found.iter().map(|m| m.n).collect::<Vec<_>>(), [1]);
        app.now += MISSED_WAIT;
        app.missed = Some((0.0, HashMap::new())); // that answer never came
        assert!(app.missed_due().is_none(), "Do Not Disturb may have been switched on meanwhile");
        app.on_statuses(vec![(app.my_id().to_string(), "online".into(), None)]);
        assert!(app.missed_due().is_some());

        // a failed list, or alerts off: nothing, also not later
        app.now = 400.0;
        app.missed_starts();
        answer(&mut app, None);
        answer(&mut app, later(30, 17, 9));
        assert!(app.notif.found.is_empty());
        for (status, alerts) in [("dnd", true), ("ooo", true), ("online", false)] {
            app.now += 100.0;
            app.missed_starts();
            app.missed = None; // (this is about the other teams)
            app.alerts = alerts;
            answer(&mut app, later(40, 17, 19));
            assert!(app.missed_due().is_none() && app.notif.tell_by.is_some());
            app.on_statuses(vec![(app.my_id().to_string(), status.into(), None)]);
            assert!(app.missed_due().is_none() && app.notif.tell_by.is_none(), "{status}: not later either");
            answer(&mut app, later(30, 17, 9));
        }
    }

    /// After a connection that held only for a moment the app reads everything again 10 s after the next one: a list that comes before that
    /// must not make what was missed look known.
    #[test]
    fn a_list_read_before_the_resync_does_not_hide_what_was_missed() {
        let mut app = two_teams();
        (app.missed, app.alerts, app.now) = (None, true, 100.0);
        let c = app.channels.iter().find(|c| c.kind == "D").unwrap().clone();
        let list = |app: &mut App, new: i64| {
            app.channels.iter_mut().find(|x| x.id == c.id).unwrap().total_msg_count = c.total_msg_count + new;
            app.on_members(vec![serde_json::from_value(json!({"channel_id": c.id, "msg_count": c.total_msg_count, "mention_count": new})).unwrap()], Instant::now());
        };
        list(&mut app, 0);
        app.on_retry(1);
        app.on_retry(2); // still what was known at the drop
        app.on_retry(0);
        list(&mut app, 2);
        answer(&mut app, Some(ops(json!({}))));
        app.now = 110.0;
        app.on_resync();
        (app.threads.missed, app.notif.away_before) = (None, None);
        list(&mut app, 2);
        assert_eq!(app.notif.found.iter().map(|m| (m.n, m.channel.as_str())).collect::<Vec<_>>(), [(2, c.id.as_str())]);
        // the next drop starts from what is known then, and a team opened meanwhile has no counts from before
        app.on_retry(1);
        app.on_resync();
        list(&mut app, 2);
        assert_eq!(app.notif.found.len(), 1);
        app.on_retry(1);
        app.select_team(1);
        assert!(app.notif.at_drop.is_none());
    }

    /// Drops in quick succession: what was told live, or by a summary, is not told again, and hides nothing else.
    #[test]
    fn what_was_told_between_two_drops_hides_nothing_else() {
        let start = || {
            let mut app = two_teams();
            (app.missed, app.alerts, app.now) = (None, true, 100.0);
            app
        };
        let c = start().channels.iter().find(|c| c.kind == "D").unwrap().clone();
        // the answers to a resync: `n` more messages in the direct messages, `n` more mentions in the other team's channel
        let lists = |app: &mut App, n: i64| {
            app.channels.iter_mut().find(|x| x.id == c.id).unwrap().total_msg_count = c.total_msg_count + n;
            app.on_members(vec![serde_json::from_value(json!({"channel_id": c.id, "msg_count": c.total_msg_count, "mention_count": n})).unwrap()], Instant::now());
            let mut all = ops(json!({}));
            let a = all.get_mut("ops1").unwrap();
            (a.total, a.mentions) = (a.total + n, n);
            answer(app, Some(all));
        };
        let found = |app: &App| {
            let sum = |id: &str| app.notif.found.iter().filter(|m| m.channel == id).map(|m| m.n).sum::<i64>();
            (sum(&c.id), sum("ops1"))
        };
        let resync = |app: &mut App| {
            app.now += 10.0;
            app.on_resync();
            app.threads.missed = None;
        };

        for live in [false, true] {
            let mut app = start();
            lists(&mut app, 0);
            app.on_retry(1);
            app.on_retry(0);
            app.now += 3.0;
            if live {
                let for_me = named(&app);
                assert!(told(&mut app, said("ops1", "@tj", for_me)));
                let dm = serde_json::from_value(json!({"id": "p2", "user_id": "u-ann", "channel_id": c.id, "message": "hi"})).unwrap();
                app.events.send(Evt::PostedLive(dm, "D".into()));
                app.drain();
                assert!(app.last_notified.contains_key(&c.id));
            }
            app.on_retry(1);
            app.on_retry(0);
            resync(&mut app);
            lists(&mut app, 8);
            let n = 8 - i64::from(live);
            assert_eq!(found(&app), (n, n), "told live: {live}");
        }

        // dropped again before the lists were here
        let mut app = start();
        lists(&mut app, 0);
        app.on_retry(1);
        resync(&mut app);
        app.on_retry(1);
        lists(&mut app, 2);
        assert_eq!(found(&app), (2, 2));
        resync(&mut app);
        lists(&mut app, 7);
        assert_eq!(found(&app), (7, 7), "2, then the 5 since");

        // ... and those lists never came: a message told live after the first resync hides nothing at the second
        let mut app = start();
        lists(&mut app, 0);
        app.on_retry(1);
        resync(&mut app);
        let for_me = named(&app);
        assert!(told(&mut app, said("ops1", "@tj", for_me)));
        app.on_retry(1);
        resync(&mut app);
        lists(&mut app, 4);
        assert_eq!(found(&app), (4, 3));
    }

    /// The list of the first resync comes only after the second one: what it adds is told, and the second list tells the rest, each once.
    #[test]
    fn a_list_from_before_the_last_reconnect_is_not_the_last_word() {
        for live in [false, true] {
            let mut app = two_teams();
            (app.missed, app.alerts, app.now) = (None, true, 100.0);
            let c = app.channels.iter().find(|c| c.kind == "D").unwrap().clone();
            let here = |app: &mut App, n: i64, read: Instant| {
                app.channels.iter_mut().find(|x| x.id == c.id).unwrap().total_msg_count = c.total_msg_count + n;
                app.on_members(vec![serde_json::from_value(json!({"channel_id": c.id, "msg_count": c.total_msg_count, "mention_count": n})).unwrap()], read);
            };
            let there = |app: &mut App, n: i64, seq: u64| {
                let mut all = ops(json!({}));
                let a = all.get_mut("ops1").unwrap();
                (a.total, a.mentions) = (a.total + n, n);
                app.on_away(seq, Some(all));
            };
            let found = |app: &App| ["ops1", &c.id].map(|id| app.notif.found.iter().filter(|m| m.channel == id).map(|m| m.n).sum::<i64>());
            here(&mut app, 0, Instant::now());
            app.on_retry(1);
            app.on_resync();
            let (first, seq) = (Instant::now(), app.notif.away_seq);
            app.on_retry(1);
            app.now += 10.0;
            app.on_resync();
            if live {
                // told live, and not in the lists that were read before it
                let for_me = named(&app);
                assert!(told(&mut app, said("ops1", "@tj", for_me)));
                let dm = serde_json::from_value(json!({"id": "p2", "user_id": "u-ann", "channel_id": c.id, "message": "hi"})).unwrap();
                app.events.send(Evt::PostedLive(dm, "D".into()));
                app.drain();
            }
            here(&mut app, 2, first);
            there(&mut app, 2, seq);
            assert_eq!(found(&app), if live { [0, 0] } else { [2, 2] });
            let n = 7 + i64::from(live);
            here(&mut app, n, Instant::now());
            let seq = app.notif.away_seq;
            there(&mut app, n, seq);
            assert_eq!(found(&app), [7, 7], "told live: {live}");
            // settled: a later list is no news
            here(&mut app, n + 3, Instant::now());
            assert_eq!((found(&app), app.missed.is_none(), app.notif.away_before.is_none()), ([7, 7], true, true));
        }
    }

    #[test]
    fn a_mute_made_here_holds_after_a_team_switch() {
        for echo in [true, false] {
            let mut app = two_teams();
            let (me, for_me) = (app.my_id().to_string(), named(&app));
            let c = app.channels.iter().find(|c| c.kind == "O").unwrap().clone();
            app.notif.away.insert(c.id.clone(), Away { team: "t-america".into(), ..app.notif.away["ops1"].clone() });
            app.notif.known.insert(c.id.clone());
            app.fav.begin(format!("mute:{}", c.id));
            app.set_muted_here(&c.id, true);
            if echo {
                app.on_member_props(&c.id, &me, ChannelProps { mark_mentions_only: true, ..Default::default() }); // before the answer to the click
            }
            app.select_team(1);
            app.notif_apply_members(&[]); // the other team's list
            assert!(app.props_of(&c.id).muted() && !told(&mut app, said(&c.id, "@tj", for_me.clone())), "echo: {echo}");
            let (tx, rx) = std::sync::mpsc::channel();
            (app.tx, app.chan.refresh) = (tx, false);
            app.status.clear();
            // refused, or the answer got lost after the server had taken it: then the echo says so
            app.on_mute_result(c.id.clone(), true, Some("timed out".into()));
            assert_eq!(app.props_of(&c.id).muted(), echo);
            assert_eq!(told(&mut app, said(&c.id, "@tj", for_me)), !echo);
            assert_eq!((app.status.is_empty(), app.chan.refresh, rx.try_iter().any(|c| matches!(c, Cmd::Away(_)))), (echo, !echo, !echo), "the server settles it");
        }
    }

    #[test]
    fn a_change_whose_answer_got_lost_stays_when_the_server_took_it() {
        let mut app = two_teams();
        let me = app.my_id().to_string();
        let id = app.channels.iter().find(|c| c.kind == "O").unwrap().id.clone();
        app.notif.known.insert(id.clone());
        app.toggle_mute(id.clone());
        app.on_member_props(&id, &me, ChannelProps { mark_mentions_only: true, ..Default::default() });
        app.on_mute_result(id.clone(), true, Some("timed out".into()));
        assert!(app.props_of(&id).muted() && app.status.is_empty());
        // the settings dialog, the same way; and a word of the server about something else is no yes, but still the newest known
        let (before, quiet) = (app.props_of(&id), ChannelProps { desktop: Level::Nothing, ..Default::default() });
        for (echo, after, said_so) in [(Some(quiet), quiet, false), (Some(ChannelProps::default()), ChannelProps::default(), true), (None, before, true)] {
            app.status.clear();
            app.fav.begin(format!("mute:{id}"));
            app.notif.member.insert(id.clone(), quiet);
            app.set_muted_here(&id, false);
            if let Some(p) = echo {
                app.on_member_props(&id, &me, p);
            }
            app.on_notify_result(id.clone(), before, Some("timed out".into()));
            assert_eq!((app.props_of(&id), !app.status.is_empty()), (after, said_so));
        }
        assert!(app.notif.echoes.is_empty());
    }

    #[test]
    fn an_older_list_does_not_undo_what_was_heard_since() {
        let mut app = two_teams();
        let me = app.my_id().to_string();
        let muted = ChannelProps { mark_mentions_only: true, ..Default::default() };
        app.ask_away(); // read by the server before the mute, delivered after its echo
        let old = app.notif.away_seq;
        app.on_member_props("ops1", &me, muted);
        app.ask_away();
        app.on_away(old, Some(ops(json!({}))));
        assert!(app.props_of("ops1").muted());
        // the list asked for after it is the newer word, and nothing older counts after that
        app.on_away(old + 1, Some(ops(json!({"desktop": "all"}))));
        assert_eq!(app.props_of("ops1"), ChannelProps { desktop: Level::All, ..Default::default() });
        app.on_away(old, Some(ops(json!({}))));
        assert_eq!(app.props_of("ops1").desktop, Level::All);
        assert!(app.notif.heard.is_empty());
        // a click of mine that is on its way
        app.fav.begin("mute:ops1".into());
        app.set_muted_here("ops1", true);
        answer(&mut app, Some(ops(json!({}))));
        assert!(app.props_of("ops1").muted());
    }

    #[test]
    fn live_messages_wait_for_my_status_after_a_reconnect() {
        for (status, shown) in [("online", 1), ("dnd", 0), ("ooo", 0)] {
            let mut app = two_teams();
            let (tx, rx) = std::sync::mpsc::channel();
            app.tx = tx;
            let (me, for_me) = (app.my_id().to_string(), named(&app));
            app.now = 100.0;
            app.on_resync();
            let asked = || rx.try_iter().filter(|c| matches!(c, Cmd::Statuses(_))).count();
            assert_eq!(asked(), 1);
            told(&mut app, said("ops1", "hi", for_me.clone()));
            assert_eq!((app.notif.held.len(), asked()), (1, 0));
            app.now += STATUS_AGAIN;
            app.drain();
            assert_eq!(asked(), 1, "no answer: asked again");
            app.on_statuses(vec![(me, status.into(), None)]);
            assert_eq!(app.released().len(), shown, "{status}");
            assert_eq!(told(&mut app, said("ops1", "hi", for_me)), shown == 1, "{status}: from now on at once");
            assert!(app.notif.held.is_empty());
        }
        let mut app = two_teams();
        let p: Post = serde_json::from_value(json!({"id": "p", "user_id": "u", "channel_id": "ops1", "message": "x"})).unwrap();
        (0..HELD_MAX + 5).for_each(|_| app.hold_post(&p, "O"));
        assert_eq!(app.notif.held.len(), HELD_MAX);
    }

    #[test]
    fn the_summary_of_threads_follows_desktop_threads() {
        let mut app = two_teams();
        let channel = app.channels.iter().find(|c| c.kind == "O").unwrap().id.clone();
        let row = |unread: i64, mentions: i64| crate::threads::Row { id: "root".into(), channel: channel.clone(), unread, mentions, last_reply_at: unread, author: String::new(), text: String::new(), replies: 0 };
        let then = crate::threads::Snapshot::of(1, &[row(1, 0)]);
        for (props, n) in [(json!({"desktop": "mention", "desktop_threads": "all"}), 5), (json!({"desktop": "mention", "desktop_threads": "mention"}), 2), (json!({"desktop": "mention"}), 2), (json!({"desktop": "all", "desktop_threads": "mention"}), 5)] {
            app.notif.prefs = Prefs::of(&serde_json::from_value(json!({"id": "me", "username": "tj", "notify_props": props})).unwrap());
            app.notif.found.clear();
            app.notify_missed_threads(&then, &[row(6, 2)]);
            assert_eq!(app.notif.found.iter().map(|m| m.n).collect::<Vec<_>>(), [n], "{props}");
        }
    }

    #[test]
    fn a_list_that_cannot_be_read_is_said_once_and_asked_for_again() {
        let mut app = two_teams();
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        app.notif.away.clear();
        answer(&mut app, None);
        assert!(app.status.contains("other teams"));
        app.status.clear();
        app.tell_missed();
        assert_eq!(rx.try_iter().filter(|c| matches!(c, Cmd::Away(_))).count(), 0);
        app.now += AWAY_EVERY;
        app.tell_missed();
        app.tell_missed();
        assert_eq!(rx.try_iter().filter(|c| matches!(c, Cmd::Away(_))).count(), 1);
        answer(&mut app, None);
        assert!(app.status.is_empty(), "once");
    }

    #[test]
    fn a_reconnect_reads_my_settings_and_status_before_the_lists() {
        let mut app = two_teams();
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        app.on_resync();
        let sent: Vec<Cmd> = rx.try_iter().collect();
        let at = |f: fn(&Cmd) -> bool| sent.iter().position(f).unwrap();
        assert!(at(|c| matches!(c, Cmd::MyProps)) < at(|c| matches!(c, Cmd::Channels(_))) && sent.iter().any(|c| matches!(c, Cmd::Statuses(l) if l.len() == 1)));
    }

    #[test]
    fn a_clicked_reply_in_another_team_opens_its_thread() {
        let mut app = two_teams();
        (app.caps.crt, app.logged_in) = (true, true);
        app.on_open_channel(app.my_id().to_string(), "ops1".into(), "root1".into());
        assert!(app.team == 1 && app.thread.is_none());
        app.on_channels(vec![serde_json::from_value(json!({"id": "ops1", "team_id": "t-ops", "type": "O", "name": "alarms", "display_name": "Alarms"})).unwrap()]);
        assert_eq!((app.current.as_deref(), app.thread.as_ref().map(|t| t.root.as_str())), (Some("ops1"), Some("root1")));
    }

    #[test]
    fn a_group_message_at_mention_is_left_out_of_the_summary() {
        let mut app = two_teams();
        let c = app.channels.iter().find(|c| c.kind == "G").unwrap().clone();
        let n = |app: &App| app.missed_in(&c.id, &c.kind, (9, 0, 9), 1.0, &HashMap::new());
        assert_eq!(n(&app), 9);
        app.notif.member.insert(c.id.clone(), ChannelProps { desktop: Level::Mention, ..Default::default() });
        assert_eq!(n(&app), 0);
    }

    #[test]
    fn the_summary_leaves_out_the_open_channel_only_while_its_latest_messages_show() {
        let mut app = two_teams();
        let id = app.channels.iter().find(|c| c.kind == "O").unwrap().id.clone();
        let m: Member = serde_json::from_value(json!({"channel_id": id, "msg_count": 0, "mention_count": 3})).unwrap();
        (app.current, app.window_focused) = (Some(id), true);
        for (window, n) in [(None, 0), (Some(Default::default()), 1)] {
            (app.list.window, app.missed) = (window, Some((app.now, HashMap::new())));
            app.last_notified.clear();
            app.notif.found.clear();
            app.notify_missed(std::slice::from_ref(&m), Instant::now());
            assert_eq!(app.notif.found.len(), n);
        }
    }

    #[test]
    fn a_team_that_is_left_is_compared_with_what_was_known_here() {
        let mut app = two_teams();
        let id = app.channels.iter().find(|c| c.kind == "O").unwrap().id.clone();
        app.notif.away.insert(id.clone(), Away { team: "t-america".into(), ..app.notif.away["ops1"].clone() });
        app.unread.insert(id.clone(), (4, 2));
        let total = app.channels.iter().find(|c| c.id == id).unwrap().total_msg_count;
        app.select_team(1);
        assert_eq!((app.notif.away[&id].total, app.notif.away[&id].mentions), (total, 2));
    }

    #[test]
    fn the_summary_names_three_places_and_how_many_more() {
        let m = |n: i64, place: &str, root: &str| Missed { n, channel: place.into(), root: root.into(), place: place.into() };
        assert!(missed_text(vec![]).is_none());
        let (text, first) = missed_text(vec![m(9, "T", "r"), m(1, "A", ""), m(3, "B", "")]).unwrap();
        assert_eq!((text.as_str(), first.channel.as_str()), ("4 new messages in B, A; 9 new replies to threads you follow in T", "B"));
        let (text, first) = missed_text(vec![m(1, "T", "r")]).unwrap();
        assert_eq!((text.as_str(), first.root.as_str()), ("1 new reply to threads you follow in T", "r"));
        assert_eq!(missed_text((0..5).map(|i| m(5 - i, &format!("c{i}"), "")).collect()).unwrap().0, "15 new messages in c0, c1, c2, 2 more");
        // two channels of the same name are one place
        assert_eq!(missed_text(["a", "a", "b", "c", "d", "d"].map(|p| m(1, p, "")).into()).unwrap().0, "6 new messages in a, b, c, 1 more");
    }

    #[test]
    fn my_settings_changed_elsewhere_apply_at_once() {
        let mut app = two_teams();
        let me = |id: &str, props: serde_json::Value| Some(Box::new(serde_json::from_value::<Me>(json!({"id": id, "username": "tj2", "notify_props": props})).unwrap()));
        app.on_my_props(me("someone", json!({"desktop": "none"})));
        app.on_my_props(None);
        assert_eq!(app.notif.prefs.desktop(), Level::Mention);
        let id = app.my_id().to_string();
        app.on_my_props(me(&id, json!({"desktop": "all", "mention_keys": "deploy"})));
        assert_eq!((app.notif.prefs.desktop(), app.me.as_ref().unwrap().username.as_str()), (Level::All, "tj2"));
        assert_eq!(app.me.as_ref().unwrap().email, "tj@example.com", "the rest of me stays");
        assert_eq!(serverprefs::notify_get(app.me.as_ref(), "mention_keys", [], ""), "deploy", "what Settings shows, and sends back whole");
        // a channel of the open team, while a change of mine is on its way and after
        let quiet = ChannelProps { desktop: Level::Nothing, ..Default::default() };
        app.notif.known.insert("c-design".into());
        app.fav.begin("mute:c-design".into());
        app.on_member_props("c-design", &id, quiet);
        assert_eq!(app.props_of("c-design").desktop, Level::Default);
        app.fav.end("mute:c-design");
        app.on_member_props("c-design", &id, quiet);
        assert_eq!(app.props_of("c-design").desktop, Level::Nothing);
    }

    #[test]
    fn a_save_in_flight_blocks_a_second_one_until_it_ends() {
        let mut f = FavState::default();
        assert!(!f.is_busy("mute:c"));
        f.begin("mute:c".into());
        assert!(f.is_busy("mute:c") && !f.is_busy("mute:d"));
        assert!(f.end("mute:c"));
        assert!(!f.end("mute:c")); // a late answer from an ended session finds nothing to end
    }
}
