// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The live connection of a server that is not on screen (spec 077): one thread per server with a saved sign-in. It holds that server's
//! client and a few small facts about me there, and tells the app, tagged with the server's address: the unread totals, a message that may
//! deserve a desktop notification, and a channel or team that was lost (its saved copy goes, spec 079). No message, name or channel is kept,
//! so nothing can reach another server's state.

use crate::sync::lock;
use crate::api::{self, Client, WsEvent};
use crate::custom_status::{dnd_active, dnd_end_after, silences};
use crate::notify::{self, ChannelProps, Incoming, Prefs};
use crate::proto::Evt;
use crate::settings::NotifyMode;
use crate::teams::TeamEvent;
use crate::{clean_to, priority, store, worker};
use serde_json::Value;
use std::{
    collections::HashMap,
    net::{Shutdown, TcpStream},
    sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU8, Ordering}},
    thread,
    time::{Duration, Instant},
};

/// Channels whose notification settings are remembered; past this they are forgotten and asked for again.
const PROPS_MAX: usize = 500;
/// The totals are asked for again after something changed, at most this often.
const RECOUNT_GAP: Duration = Duration::from_secs(10);
/// While the live connection cannot be made (a proxy that blocks it), the totals are still asked for this often.
const OFFLINE_GAP: Duration = Duration::from_secs(60);
/// And in any case this often: no event tells about everything (a deleted message, a server with "viewed" events off).
const RECOUNT_EVERY: Duration = Duration::from_secs(600);
/// After a channel's notification settings, or my status, could not be read, none are asked for this long (a busy server says itself how long).
const WAIT: Duration = Duration::from_secs(60);
/// And that channel's not for this long, so that one that always fails does not hold up the others for ever.
const CHANNEL_WAIT: Duration = Duration::from_secs(600);
/// A 401 may be a gateway's or a restarting server's: asked once more after this long, and the second one ends the connection.
const DENIED_WAIT: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 300 });
/// Why a connection ended, for the list.
pub const SIGNED_OUT: &str = "signed out";
const UNREADABLE: &str = "saved sign-in could not be read";
/// Longest sender or channel name in a notification's title.
const TITLE_NAME_MAX: usize = 64;

/// A running connection. Dropping it silences the thread and closes the socket at once.
#[derive(Default)]
pub struct Link {
    stop: Arc<AtomicBool>,
    socket: Arc<Mutex<Option<Arc<TcpStream>>>>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        hang_up(&self.socket); // the thread is waiting in a read: it ends now
    }
}

/// Close the connection. Also needed when it ended by itself: the socket kept here would stay open.
fn hang_up(socket: &Mutex<Option<Arc<TcpStream>>>) {
    if let Some(s) = lock(socket).take() {
        let _ = s.shutdown(Shutdown::Both);
    }
}

/// Connect to `server` with its own saved sign-in; without one the thread ends at once. `level`: see `level`.
pub fn connect(server: &str, out: &worker::Out, level: &Arc<AtomicU8>) -> Link {
    let key = server.to_string();
    // the keychain can take a moment: read on the new thread
    let token = move || store::token_get(&key).map_err(|_| UNREADABLE)?.map(|(token, _)| token).ok_or(SIGNED_OUT);
    connect_with(server, token, out, level)
}

pub(crate) fn connect_with(server: &str, token: impl FnOnce() -> Result<String, &'static str> + Send + 'static, out: &worker::Out, level: &Arc<AtomicU8>) -> Link {
    let link = Link::default();
    let (server, stop, socket, out, level) = (server.to_string(), link.stop.clone(), link.socket.clone(), out.gated(&link.stop), level.clone());
    thread::spawn(move || {
        match token().and_then(|t| Client::from_token(&server, &t).map_err(|_| SIGNED_OUT)) {
            Ok(c) => {
                let mut live = Live::new(server, c.clone(), out, socket, level);
                api::ws_loop(c, stop.clone(), |e| {
                    let refused = matches!(e, WsEvent::AuthFailed);
                    live.on(e);
                    if refused {
                        api::pause(live.denied_left(), || stop.load(Ordering::Relaxed)); // then once more
                    }
                });
            }
            Err(why) => out.send(Evt::ServerEnded(server, why)),
        }
    });
    link
}

/// What was lost on a server that is not on screen.
#[derive(Debug, PartialEq)]
pub enum Gone {
    Channel(String),
    Team(String),
}

/// A message on another server that may deserve a notification; the app's own switches decide (`wanted`).
pub struct Note {
    pub server: String,
    /// Both empty: a summary of what arrived while the server could not be reached.
    pub channel: String,
    pub post: String,
    pub title: String,
    pub body: String,
    /// My settings on that server ask for it; otherwise it is only for the app-wide "all messages".
    pub asked: bool,
}

/// Whether the app shows the notification: its Alerts switch and its level, as for the server on screen (`notify::apply_mode`).
pub fn wanted(asked: bool, mode: NotifyMode, alerts: bool) -> bool {
    alerts && (mode == NotifyMode::All || (mode == NotifyMode::Mentions && asked))
}

/// Which messages the app would show at all, as one number for the threads: 0 all of them (also until the app has said), 1 those my
/// settings there ask for, 2 none.
pub fn level(alerts: bool, mode: NotifyMode) -> u8 {
    if wanted(false, mode, alerts) { 0 } else if wanted(true, mode, alerts) { 1 } else { 2 }
}

/// Whether to ask for the totals now. `since`: how long ago they were last asked for.
fn recount_due(dirty: bool, since: Option<Duration>) -> bool {
    since.is_none_or(|s| s >= RECOUNT_EVERY || (dirty && s >= RECOUNT_GAP))
}

/// (something unread, mentions) from `GET /users/me/teams/unread`. With collapsed reply threads (`crt`) the channel numbers are those
/// without replies, and the threads I follow are counted beside them.
pub(crate) fn unread_total(v: &[Value], crt: bool) -> (bool, i64) {
    v.iter().take(1000).fold((false, 0), |(unread, mentions), e| {
        let n = |k: &str| e[k].as_i64().map(|n| n.max(0));
        let count = |all: &str, root: &str, threads: &str| if crt { n(root).or(n(all)).unwrap_or(0).saturating_add(n(threads).unwrap_or(0)) } else { n(all).unwrap_or(0) };
        let (msgs, m) = (count("msg_count", "msg_count_root", "thread_count"), count("mention_count", "mention_count_root", "thread_mention_count"));
        (unread || m > 0 || msgs > 0, mentions.saturating_add(m))
    })
}

/// Whether a list of the event (`mentions`: whom it names; `followers`: whom it is worth telling as followers of its thread) has me in it.
pub fn lists_me(data: &Value, key: &str, me: &str) -> bool {
    data[key].as_str().and_then(|s| serde_json::from_str::<Vec<String>>(s).ok()).is_some_and(|l| l.iter().any(|u| u == me))
}

struct Live {
    server: String,
    client: Client,
    out: worker::Out,
    socket: Arc<Mutex<Option<Arc<TcpStream>>>>,
    /// The live connection works (until then only `Retry` asks for the totals).
    up: bool,
    /// My user id there; until it is known no message can be judged.
    me: Option<String>,
    /// Who I am and my settings must be read (again).
    me_stale: bool,
    prefs: Prefs,
    /// Do not disturb there, and when it ends; `None` while that is not known: then no notification is sent, but the counts go on.
    dnd: Option<(bool, Option<i64>)>,
    /// My status is not asked for before this.
    status_after: Option<Instant>,
    crt: bool,
    props: HashMap<String, ChannelProps>,
    total: (bool, i64),
    /// The app was told the totals since the connection came up; from then on only changes are worth waking it for.
    told: bool,
    /// The totals from before the connection was lost, until what arrived meanwhile has been summed up.
    before: Option<(bool, i64)>,
    /// Something happened that the totals may not show yet.
    dirty: bool,
    counted: Option<Instant>,
    /// No channel settings are asked for before this.
    props_after: Option<Instant>,
    /// Channels whose settings could not be read, and when to try again (at most `PROPS_MAX`).
    unreadable: HashMap<String, Instant>,
    /// When the server first answered 401 (see `DENIED_WAIT`); forgotten once it answers again.
    denied: Option<Instant>,
    level: Arc<AtomicU8>,
}

impl Live {
    fn new(server: String, client: Client, out: worker::Out, socket: Arc<Mutex<Option<Arc<TcpStream>>>>, level: Arc<AtomicU8>) -> Live {
        Live { server, client, out, socket, up: false, me: None, me_stale: true, prefs: Prefs::default(), dnd: None, status_after: None, crt: false, props: HashMap::new(), total: (false, 0), told: false, before: None, dirty: true, counted: None, props_after: None, unreadable: HashMap::new(), denied: None, level }
    }

    fn on(&mut self, e: WsEvent) {
        if let WsEvent::Socket(s) = e {
            // kept even when the link was just dropped: whoever comes second of this and `Link::drop` closes it
            let mut slot = lock(&self.socket);
            if self.out.closed() {
                let _ = s.shutdown(Shutdown::Both);
            } else {
                *slot = Some(s);
            }
            return;
        }
        if self.out.closed() {
            return;
        }
        let mine = |u: &str| self.me.as_deref() == Some(u);
        match e {
            WsEvent::Connected => {
                // changes made meanwhile were missed: nothing is judged by the old settings or status
                (self.up, self.me, self.me_stale, self.dnd, self.dirty, self.told) = (true, None, true, None, true, false);
                self.props.clear();
                self.unreadable.clear();
                // asked for at once, unless the server wants to be left alone
                self.counted = self.counted.filter(|t| *t > Instant::now());
                (self.status_after, self.props_after) = (self.counted, self.counted);
            }
            WsEvent::Retry(_) => {
                if self.up && self.told && self.before.is_none() {
                    self.before = Some(self.total);
                }
                self.up = false;
                hang_up(&self.socket);
                // after a 401 `counted` is when the second try may be made: no need to wait another minute
                let gap = if self.denied.is_some() { RECOUNT_GAP } else { OFFLINE_GAP };
                if self.counted.is_none_or(|t| t.elapsed() >= gap) {
                    self.dirty = true;
                    self.recount();
                }
            }
            WsEvent::AuthFailed => {
                self.up = false;
                hang_up(&self.socket);
                self.denied(); // `connect_with` waits before the next try
            }
            WsEvent::Tick if self.up => {
                self.recount();
                self.read_status();
                self.sum_up();
            }
            WsEvent::Unread(..) | WsEvent::Viewed(..) | WsEvent::Threads => self.dirty = true,
            WsEvent::Status(u, s, end) if mine(&u) => self.dnd = Some((silences(&s), dnd_end_after(&s, end))),
            WsEvent::UserProps(u, ..) if mine(&u) => (self.me_stale, self.dirty) = (true, true),
            WsEvent::MemberMuted(c, u, _) if mine(&u) => {
                self.props.remove(&c);
                self.unreadable.remove(&c);
                self.dirty = true;
            }
            WsEvent::Post(p, kind, data) => self.posted(*p, &kind, &data),
            // (whose copy it is, the app knows: an event sent only to me names nobody)
            WsEvent::ChannelMember(user, _, Some(channel), true) => self.lost(user, Gone::Channel(channel)),
            WsEvent::Team(TeamEvent::Left { team, user }) => self.lost(Some(user), Gone::Team(team)),
            WsEvent::Team(TeamEvent::Deleted(team)) => self.lost(None, Gone::Team(team)),
            _ => {}
        }
    }

    fn lost(&self, user: Option<String>, gone: Gone) {
        self.out.send(Evt::ServerLost(self.server.clone(), user, gone));
    }

    fn recount(&mut self) {
        if !recount_due(self.dirty, self.counted.map(|t| t.elapsed())) {
            return;
        }
        self.counted = Some(Instant::now());
        let r = if self.me_stale { self.load_me() } else { Ok(()) };
        match r.and_then(|()| self.client.server_unread(self.crt)) {
            Ok(v) => {
                (self.dirty, self.denied) = (false, None);
                let total = unread_total(&v, self.crt);
                if total != self.total || !self.told {
                    self.tell(total);
                }
            }
            Err(e) => {
                self.dirty = true; // the last answer stays, and the question is asked again
                self.counted = Some(self.ask_again(e.as_ref(), Duration::ZERO));
            }
        }
    }

    /// A request failed: when that kind of request may be made again. After `wait`, unless a busy server says when, or it was a 401.
    fn ask_again(&mut self, e: &(dyn std::error::Error + 'static), wait: Duration) -> Instant {
        if api::is_unauthorized(e) {
            return self.denied();
        }
        Instant::now() + e.downcast_ref::<api::RateLimited>().map_or(wait, |l| l.0)
    }

    /// A 401: when to try again. Those within `DENIED_WAIT` of the first belong to it; a later one is the end.
    fn denied(&mut self) -> Instant {
        self.dirty = true; // a count soon: if it is answered, this 401 was not a sign-out
        let again = *self.denied.get_or_insert_with(Instant::now) + DENIED_WAIT;
        if Instant::now() >= again {
            self.end();
        }
        again
    }

    /// How long until a 401 may be tried again.
    fn denied_left(&self) -> Duration {
        self.denied.map_or(Duration::ZERO, |t| (t + DENIED_WAIT).saturating_duration_since(Instant::now()))
    }

    /// Signed out there: say so, and stop (`ws_loop` sees the flag).
    fn end(&mut self) {
        self.out.send(Evt::ServerEnded(self.server.clone(), SIGNED_OUT));
        if let Some(stop) = &self.out.2 {
            stop.store(true, Ordering::SeqCst);
        }
        hang_up(&self.socket);
    }

    /// Who I am and my settings there; needed for the counts and to judge a message.
    fn load_me(&mut self) -> api::R<()> {
        let me = self.client.me()?;
        self.crt = self.client.my_crt()?;
        self.prefs = Prefs::of(&me);
        (self.me, self.me_stale) = (Some(me.id), false);
        Ok(())
    }

    /// Ask for my status until it is known; from then on events tell. Apart from the counts, which must not depend on it.
    fn read_status(&mut self) {
        let Some(me) = self.me.clone().filter(|_| self.dnd.is_none() && self.status_after.is_none_or(|t| Instant::now() >= t)) else { return };
        match self.client.my_status(&me) {
            Ok((s, end)) => self.dnd = Some((silences(&s), dnd_end_after(&s, end))),
            Err(e) => self.status_after = Some(self.ask_again(e.as_ref(), WAIT)),
        }
    }

    /// After a reconnect, once the new totals and my status are known: one notification for what arrived meanwhile, or none.
    /// shortcut: judged by the totals, so what I read elsewhere at the same time hides as many new ones.
    fn sum_up(&mut self) {
        let (Some(before), true, Some((dnd, end))) = (self.before, self.told, self.dnd) else { return };
        self.before = None;
        let level = self.level.load(Ordering::Relaxed);
        if level >= 2 || dnd_active(dnd, end, store::unix_now()) {
            return;
        }
        // (without an answer nothing is told: the messages may be in a muted channel)
        let n = if self.total.1 > before.1 { self.audible().map(|n| n.saturating_sub(before.1)) } else { Some(0) };
        let body = match n {
            None => return,
            Some(1) => "1 new mention or direct message".into(),
            Some(n @ 2..) => format!("{n} new mentions and direct messages"),
            _ if level == 0 && self.total.0 && !before.0 && self.chatter() => "New messages".into(),
            _ => return,
        };
        let asked = n > Some(0);
        let note = Evt::ServerPost(Box::new(Note { server: self.server.clone(), channel: String::new(), post: String::new(), title: "While you were offline".into(), body, asked }));
        self.out.offer(note, worker::LIVE_WAIT); // no room: it is lost; the count tells of the messages
    }

    /// The mentions waiting in channels that may notify; `None` when that cannot be read.
    /// shortcut: the server does not say in which channel a mention in a thread is, so with collapsed reply threads those count only
    /// when no channel is muted; and a group message at the level "mention" counts though it may not name me.
    fn audible(&mut self) -> Option<i64> {
        self.client.crt.store(self.crt, Ordering::Relaxed); // the same kind of counts as the totals
        let ms = self.client.memberships().map_err(|e| self.counted = Some(self.ask_again(e.as_ref(), Duration::ZERO))).ok()?; // a busy server is left alone, a 401 is noticed
        let may = |m: &api::Member| notify::missed((1, 0, 1), (0, 0), &ChannelProps::from_map(m.notify_props.as_ref()), &self.prefs, NotifyMode::Mentions) > 0;
        if ms.iter().all(may) {
            return Some(self.total.1);
        }
        Some(ms.iter().filter(|m| may(m)).fold(0i64, |n, m| n.saturating_add(m.mention_count.max(0))).min(self.total.1))
    }

    /// Whether ordinary messages wait in a channel that may notify under "All messages" (the totals do not know a channel's own level).
    fn chatter(&mut self) -> bool {
        self.client.crt.store(self.crt, Ordering::Relaxed);
        match self.client.away() {
            Ok(all) => all.values().any(|a| notify::missed((a.total, a.seen, 0), (0, 0), &a.props, &self.prefs, NotifyMode::All) > 0),
            Err(e) => {
                self.counted = Some(self.ask_again(e.as_ref(), Duration::ZERO));
                false
            }
        }
    }

    fn tell(&mut self, total: (bool, i64)) {
        self.total = total;
        self.told = self.out.offer(Evt::ServerUnread(self.server.clone(), total), worker::LIVE_WAIT);
        self.dirty |= !self.told; // no room: with the next count
    }

    /// My settings for a channel, asked for once; `None` while they cannot be read.
    fn props_of(&mut self, channel: &str) -> Option<ChannelProps> {
        if let Some(p) = self.props.get(channel) {
            return Some(*p);
        }
        let now = Instant::now();
        if self.props_after.is_some_and(|t| now < t) || self.unreadable.get(channel).is_some_and(|t| now < *t) {
            return None;
        }
        match self.client.my_notify_props(channel) {
            Ok(p) => {
                if self.props.len() >= PROPS_MAX {
                    self.props.clear();
                }
                self.props.insert(channel.to_string(), p);
                Some(p)
            }
            Err(e) => {
                self.props_after = Some(self.ask_again(e.as_ref(), WAIT));
                if self.unreadable.len() >= PROPS_MAX {
                    self.unreadable.clear();
                }
                // (a busy server or a 401 is not about the channel)
                if !e.is::<api::RateLimited>() && !api::is_unauthorized(e.as_ref()) {
                    self.unreadable.insert(channel.to_string(), Instant::now() + CHANNEL_WAIT);
                }
                None
            }
        }
    }

    /// A new message, by the same rules as on the server on screen (`notify::decide`), and by whom the server says it names.
    fn posted(&mut self, mut p: api::Post, kind: &str, data: &Value) {
        let Some(me) = self.me.clone() else { return };
        if p.is_system() || p.user_id == me || api::safe_id(&p.id).is_err() || api::safe_id(&p.channel_id).is_err() {
            return;
        }
        priority::seal_if_burn(&mut p, &me, &HashMap::new());
        let Some(props) = self.props_of(&p.channel_id) else {
            self.dirty = true; // the channel may be muted: no notification, and the server's count decides
            return;
        };
        let named = lists_me(data, "mentions", &me);
        let follows = self.crt && !p.root_id.is_empty() && lists_me(data, "followers", &me);
        let incoming = Incoming::of(&p, &me, kind, self.crt, named, follows);
        let v = notify::decide(&incoming, &props, &self.prefs);
        // with collapsed reply threads a reply marks nothing unread unless I follow its thread
        let unread = v.unread && (!self.crt || p.root_id.is_empty() || follows);
        let total = (self.total.0 || unread || v.mention, self.total.1.saturating_add(i64::from(v.mention)));
        if total != self.total {
            self.dirty = true; // shown at once, then confirmed: the last count may have included this one already
            self.tell(total);
        }
        let show = match self.level.load(Ordering::Relaxed) {
            0 => notify::apply_mode(v, NotifyMode::All, &incoming, &props).desktop,
            1 => v.desktop,
            _ => false,
        };
        if !show || self.dnd.is_none_or(|(on, end)| dnd_active(on, end, store::unix_now())) {
            return;
        }
        if let Some(b) = self.before.as_mut() {
            *b = (true, b.1.saturating_add(i64::from(v.mention))); // told now, not again in the summary
        }
        let name = |k: &str| clean_to(data[k].as_str().unwrap_or("").trim_start_matches('@'), TITLE_NAME_MAX);
        let who = Some(name("sender_name")).filter(|n| !n.is_empty()).unwrap_or_else(|| "Someone".into());
        let title = if incoming.direct { who } else { format!("{who} in # {}", name("channel_display_name")) };
        let body = priority::alert_text(&p).map_or_else(|| notify::preview(p.preview_text(), 120), String::from);
        // no room: this notification is lost; the count tells of the message
        let note = Evt::ServerPost(Box::new(Note { server: self.server.clone(), channel: p.channel_id, post: p.id, title, body, asked: v.desktop }));
        self.out.offer(note, worker::LIVE_WAIT);
    }
}

#[cfg(test)]
pub(crate) mod tests;
