// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Notification preferences (spec 044): my per-channel settings, my global ones, the "Notification preferences" dialog, and applying the
//! rules in `notify::decide` to a live post. This module is a child of the crate root, so it can reach `App`'s private fields.

use super::*;
use notify::{ChannelProps, Ignore, Incoming, Level, Prefs, Thread, Verdict};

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
    /// What arrived while offline, for one summary, and when that is shown at the latest.
    found: Vec<Missed>,
    tell_by: Option<f64>,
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
    seen: i64,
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

/// One text for all of it, and what a click opens: the channel with the most messages, or without any the thread with the most replies.
fn missed_text(mut found: Vec<Missed>) -> Option<(String, Missed)> {
    found.sort_by_key(|m| (!m.root.is_empty(), std::cmp::Reverse(m.n)));
    let part = |replies: bool, one: &str, many: &str| {
        let (mut total, mut places) = (0i64, Vec::new());
        for m in found.iter().filter(|m| m.root.is_empty() != replies) {
            total = total.saturating_add(m.n);
            if !places.contains(&m.place.as_str()) {
                places.push(&m.place);
            }
        }
        let more = places.len().saturating_sub(3);
        places.truncate(3);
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

/// My part in the thread of a reply (`root`, empty for a post that is not a reply), as far as the loaded posts show it.
fn thread_of(posts: &[Post], root: &str, me: &str) -> Thread {
    if root.is_empty() {
        Thread::None
    } else if posts.iter().any(|x| x.id == root && x.user_id == me) {
        Thread::Mine
    } else if posts.iter().any(|x| (x.root_id == root && x.user_id == me) || (x.id == root && x.participants.iter().any(|u| u == me))) {
        Thread::Joined
    } else {
        Thread::None
    }
}

impl App {
    /// My settings for a channel. The mute state is the sidebar's (`fav.muted`), the one source for `mark_unread`.
    fn props_of(&self, id: &str) -> ChannelProps {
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
            if let Some(a) = self.notif.away.get_mut(&c.id) {
                (a.total, a.mentions) = (c.total_msg_count, self.unread.get(&c.id).map_or(0, |u| u.1));
            }
        }
    }

    /// Ask for my channels of all teams, when there is more than the open one.
    pub(crate) fn ask_away(&mut self) {
        if self.teams.len() > 1 {
            self.notif.away_asked = Some(self.now);
            self.cmd(Cmd::Away);
        }
    }

    pub(crate) fn on_away(&mut self, r: Option<HashMap<String, Away>>) {
        match r {
            Some(all) => {
                self.notif.away = all;
                self.notify_missed_away();
            }
            None => self.notif.away_before = None, // no summary, not a late one
        }
    }

    /// A live message in a channel that is not in the open team's list: it notifies when it is a direct one (`direct`) or the channel is known.
    pub(crate) fn posted_away(&mut self, p: &Post, direct: bool) {
        if p.is_system() {
            return;
        }
        if direct || self.notif.away.contains_key(&p.channel_id) {
            let v = self.verdict(p, direct);
            self.maybe_notify(p, None, direct, v);
            // so a reconnect counts only what arrives after this (as for the open team in `on_posted`)
            if let Some(a) = self.notif.away.get_mut(&p.channel_id) {
                a.total += i64::from(!(self.caps.crt && !p.root_id.is_empty()));
                a.mentions += i64::from(v.mention);
            }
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

    /// My account changed (here or on another device): the names and settings that decide what mentions me.
    pub(crate) fn on_my_props(&mut self, new: Option<Box<Me>>) {
        let Some((new, me)) = new.zip(self.me.as_mut()).filter(|(n, m)| n.id == m.id) else { return };
        (me.username, me.first_name, me.notify_props) = (new.username, new.first_name, new.notify_props);
        self.notif.prefs = Prefs::of(me);
    }

    /// My settings for a channel changed (live). A change of mine still in flight wins: its answer settles it.
    pub(crate) fn on_member_props(&mut self, id: &str, user: &str, p: ChannelProps) {
        if user != self.my_id() || self.fav.is_busy(&format!("mute:{id}")) {
            return;
        }
        if let Some(a) = self.notif.away.get_mut(id) {
            a.props = p;
        }
        if self.notif.known.contains(id) {
            self.notif.member.insert(id.to_string(), p);
            self.set_muted_here(id, p.muted());
        }
    }

    /// What a live post does for me, by my channel and global settings.
    pub fn verdict(&self, p: &Post, direct: bool) -> Verdict {
        let me = self.my_id();
        let mut thread = thread_of(&self.posts, &p.root_id, me);
        // collapsed reply threads: the channel list holds no replies, so a thread I follow counts as one I took part in
        // follow states are known for the newest listed and the opened threads; the event's `followers` cover the rest
        if thread == Thread::None && self.caps.crt && self.threads.follow_label(&p.root_id) == Some(true) {
            thread = Thread::Joined;
        }
        if thread == Thread::None && self.caps.crt && !p.followers.is_empty() {
            thread = Thread::Joined; // (only me is left in it)
        }
        let (incoming, props) = (Incoming { message: &p.message, mine: p.user_id == me, direct, thread, named: !p.names.is_empty() }, self.props_of(&p.channel_id));
        notify::apply_mode(notify::decide(&incoming, &props, &self.notif.prefs), self.settings.notify, &incoming, &props)
    }

    /// A reconnect: remember what is known of the teams that are not open, to compare the next list with, and start one summary.
    pub(crate) fn missed_starts(&mut self) {
        self.notif.tell_by = Some(self.now + MISSED_WAIT);
        if self.notif.away_before.is_none() && !self.notif.away.is_empty() {
            let counts = self.notif.away.iter().map(|(id, a)| (id.clone(), (a.total, a.mentions))).collect();
            self.notif.away_before = Some((self.now, counts));
        }
    }

    /// The first member list after a reconnect: what arrived meanwhile in the open team's channels and direct messages.
    /// With collapsed reply threads these counts are root posts only: replies are summed up by `notify_missed_threads`.
    pub(crate) fn notify_missed(&mut self, ms: &[Member]) {
        let Some((since, before)) = self.missed.take() else { return };
        let found = ms
            .iter()
            .filter(|m| !(self.window_focused && !self.chat_hidden() && self.current.as_deref() == Some(&m.channel_id)))
            .filter_map(|m| {
                let c = self.channels.iter().find(|c| c.id == m.channel_id)?;
                let n = self.missed_in(&m.channel_id, (c.total_msg_count, m.msg_count, m.mention_count), since, &before);
                (n > 0).then(|| Missed { n, channel: m.channel_id.clone(), root: String::new(), place: clean_name(&self.label(c)) })
            })
            .collect();
        self.missed_found(found);
    }

    /// The same for the teams that are not open, when the list of all my channels has just been read.
    fn notify_missed_away(&mut self) {
        let Some((since, before)) = self.notif.away_before.take() else { return };
        let found = self
            .notif
            .away
            .iter()
            .filter(|(id, a)| Some(a.team.as_str()) != self.team_id() && !self.channels.iter().any(|c| c.id == **id))
            .filter_map(|(id, a)| {
                let n = self.missed_in(id, (a.total, a.seen, a.mentions), since, &before);
                (n > 0).then(|| self.away_title(id)).flatten().map(|place| Missed { n, channel: id.clone(), root: String::new(), place })
            })
            .collect();
        self.missed_found(found);
    }

    /// How many messages of a channel are worth telling (see `notify::missed`). `since`: when the connection came back.
    fn missed_in(&self, id: &str, now: (i64, i64, i64), since: f64, before: &UnreadCounts) -> i64 {
        if self.last_notified.get(id).is_some_and(|t| *t >= since) {
            return 0; // told live already
        }
        let (total, mentions) = before.get(id).copied().unwrap_or_default();
        // all of the old ones were read (perhaps on another device): every mention waiting now is new
        let mentions = if now.1 >= total { 0 } else { mentions };
        notify::missed(now, (total, mentions), &self.props_of(id), &self.notif.prefs, self.settings.notify)
    }

    /// And for the threads I follow, from the first list after the reconnect.
    /// shortcut: the open team only, and only its first page of threads is compared.
    pub(crate) fn notify_missed_threads(&mut self, then: &crate::threads::Snapshot, rows: &[crate::threads::Row]) {
        let found = rows
            .iter()
            .filter(|r| !(self.window_focused && !self.chat_hidden() && self.thread.as_ref().is_some_and(|t| t.root == r.id)))
            .filter_map(|r| {
                let c = self.channels.iter().find(|c| c.id == r.channel)?; // an archived one can be neither named nor opened
                let n = notify::missed((r.unread, 0, r.mentions), then.before(r)?, &self.props_of(&r.channel), &self.notif.prefs, self.settings.notify);
                (n > 0).then(|| Missed { n, channel: r.channel.clone(), root: r.id.clone(), place: clean_name(&self.label(c)) })
            })
            .collect();
        self.missed_found(found);
    }

    fn missed_found(&mut self, found: Vec<Missed>) {
        if found.is_empty() || !self.alerts || self.dnd_now() {
            return;
        }
        for m in found.iter().filter(|m| m.root.is_empty()) {
            self.last_notified.insert(m.channel.clone(), self.now);
        }
        self.notif.found.extend(found);
        self.notif.tell_by.get_or_insert(self.now); // an answer after the summary gets its own
    }

    /// Show the summary once every answer it waits for is in, or `MISSED_WAIT` is over. Called with every batch of events.
    pub(crate) fn tell_missed(&mut self) {
        let Some(by) = self.notif.tell_by else { return };
        let waiting = self.missed.is_some() || self.notif.away_before.is_some() || self.threads.missed.is_some();
        if waiting && self.now < by {
            self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(by - self.now));
            return;
        }
        self.notif.tell_by = None;
        let found = std::mem::take(&mut self.notif.found);
        let Some((body, first)) = missed_text(found) else { return };
        let (out, user) = (self.events.clone(), self.my_id().to_string());
        let Missed { channel, root, .. } = first;
        notify::show("While you were offline".into(), notify::preview(&body, 160), self.settings.sound, move || out.send(Evt::OpenChannel { user, channel, root }));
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
        if let Some(e) = error {
            self.notif.member.insert(id.clone(), prev);
            self.set_muted_here(&id, prev.mark_mentions_only);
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
                    ui.radio_value(&mut d.draft.desktop, l, text);
                }
                crate::kit::section_header(ui, "Mark the channel unread for");
                crate::kit::segmented(ui, &mut d.draft.mark_mentions_only, &[(false, "All new messages"), (true, "Only mentions (muted)")]);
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
    use serde_json::json;

    fn post(id: &str, root: &str, user: &str) -> Post {
        serde_json::from_value(serde_json::json!({"id": id, "root_id": root, "user_id": user, "channel_id": "c", "message": "", "create_at": 1})).unwrap()
    }

    #[test]
    fn thread_detection_tells_my_threads_from_ones_i_joined() {
        let posts = [post("r1", "", "me"), post("a", "r1", "bob"), post("r2", "", "bob"), post("b", "r2", "me"), post("c", "r2", "bob"), post("r3", "", "bob"), post("d", "r3", "bob")];
        assert_eq!(thread_of(&posts, "", "me"), Thread::None);
        assert_eq!(thread_of(&posts, "r1", "me"), Thread::Mine);
        assert_eq!(thread_of(&posts, "r2", "me"), Thread::Joined);
        assert_eq!(thread_of(&posts, "r3", "me"), Thread::None);
        assert_eq!(thread_of(&posts, "unloaded", "me"), Thread::None);
    }

    /// Signed in to two teams, the first open; "ops-1" is a channel of the other one.
    fn two_teams() -> App {
        let mut app = App::new(egui::Context::default(), Default::default(), Some(demo::Run::for_scene("main")));
        (app.teams, app.team, app.me) = (demo::teams(), 0, Some(demo::me()));
        *app.channels = demo::channels();
        app.notif = NotifState::default();
        app.on_away(Some(ops(json!({}))));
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

    #[test]
    fn a_mention_in_another_team_notifies_by_that_channels_settings() {
        let mut app = two_teams();
        assert_eq!(app.notif.away.len(), 1, "{:?}", app.notif.away);
        assert_eq!(app.away_title("ops1").as_deref(), Some("Alarms (Operations)"));
        assert!(!told(&mut app, said("ops1", "chatter", json!({}))));
        assert!(told(&mut app, said("ops1", "look @tj", json!({}))));
        // the server's word counts too (a group mention, a reply to a thread that is not loaded), but only about me
        let me = app.my_id().to_string();
        assert!(told(&mut app, said("ops1", "chatter", json!({"mentions": json!([me]).to_string()}))));
        assert!(!told(&mut app, said("ops1", "chatter", json!({"mentions": r#"["someone"]"#}))));
        assert!(!told(&mut app, said("ops1", "chatter", json!({"mentions": "junk"}))));
        // changed on another device
        app.on_member_props("ops1", &me, ChannelProps { mark_mentions_only: true, ..Default::default() });
        assert!(!told(&mut app, said("ops1", "look @tj", json!({}))), "muted");
        app.on_member_props("ops1", "someone", ChannelProps::default());
        assert!(!told(&mut app, said("ops1", "look @tj", json!({}))), "not my settings");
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
        let asked = || rx.try_iter().filter(|c| matches!(c, Cmd::Away)).count();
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
        assert!(told(&mut app, said("ops1", "@tj", json!({}))));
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
        app.on_away(later(16, 10, 3)); // five more, two of them mentions
        assert_eq!(app.notif.found.iter().map(|m| (m.n, m.place.as_str())).collect::<Vec<_>>(), [(2, "Alarms (Operations)")]);
        app.tell_missed();
        assert!(app.notif.tell_by.is_some(), "the open team's list is still to come");
        let c = app.channels.iter().find(|c| c.kind == "D").unwrap().clone();
        app.channels.iter_mut().find(|x| x.id == c.id).unwrap().total_msg_count += 1;
        app.on_members(vec![serde_json::from_value(json!({"channel_id": c.id, "msg_count": c.total_msg_count, "mention_count": 1})).unwrap()]);
        assert_eq!(app.notif.found.len(), 2);
        app.tell_missed();
        assert!(app.notif.tell_by.is_none() && app.notif.found.is_empty(), "told once, together");

        // read on another device meanwhile: the one mention waiting now is new
        app.now = 300.0;
        app.missed_starts();
        app.on_away(later(18, 17, 1));
        assert_eq!(app.notif.found.iter().map(|m| m.n).collect::<Vec<_>>(), [1]);
        app.now += MISSED_WAIT;
        app.missed = Some((0.0, HashMap::new())); // that answer never came
        app.tell_missed();
        assert!(app.notif.tell_by.is_none());

        // a failed list, or alerts off: nothing, also not later
        app.now = 400.0;
        app.missed_starts();
        app.on_away(None);
        app.on_away(later(30, 17, 9));
        app.missed_starts();
        app.alerts = false;
        app.on_away(later(40, 17, 19));
        assert!(app.notif.found.is_empty());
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
