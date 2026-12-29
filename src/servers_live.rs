// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The live connection of a server that is not on screen (spec 077): one thread per server with a saved sign-in. It holds that server's
//! client and a few small facts about me there, and tells the app, tagged with the server's address: the unread totals, a message that may
//! deserve a desktop notification, and a channel or team that was lost (its saved copy goes, spec 079). No message, name or channel is kept,
//! so nothing can reach another server's state.

use crate::api::{self, Client, WsEvent};
use crate::custom_status::{dnd_active, dnd_end_after, now_unix, silences};
use crate::notify::{self, ChannelProps, Incoming, Prefs};
use crate::proto::Evt;
use crate::settings::NotifyMode;
use crate::teams::TeamEvent;
use crate::{clean_to, priority, store, worker};
use serde_json::Value;
use std::{
    collections::HashMap,
    net::{Shutdown, TcpStream},
    sync::{Arc, Mutex, PoisonError, atomic::{AtomicBool, AtomicU8, Ordering}},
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
    if let Some(s) = socket.lock().unwrap_or_else(PoisonError::into_inner).take() {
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
            let mut slot = self.socket.lock().unwrap_or_else(PoisonError::into_inner);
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
        if level >= 2 || dnd_active(dnd, end, now_unix()) {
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
        if !show || self.dnd.is_none_or(|(on, end)| dnd_active(on, end, now_unix())) {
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
pub(crate) mod tests {
    use super::*;
    use serde_json::json;
    use std::{io::{Read, Write}, net::TcpListener, sync::mpsc};
    use tungstenite::Message;

    #[test]
    fn unread_sums_every_entry_direct_messages_included() {
        let total = |v: Value, crt| unread_total(v.as_array().unwrap(), crt);
        assert_eq!(total(json!([{"team_id": "t1", "msg_count": 4, "mention_count": 1}, {"team_id": "", "msg_count": 2, "mention_count": 2}, {"team_id": "t2", "msg_count": -3}]), false), (true, 3));
        assert_eq!(total(json!([{"msg_count": 0, "mention_count": 0}, null]), false), (false, 0));
        // collapsed threads: replies count only through the threads I follow
        let v = json!([{"msg_count": 5, "msg_count_root": 0, "mention_count": 2, "mention_count_root": 0, "thread_count": 0, "thread_mention_count": 0}]);
        assert_eq!((total(v.clone(), true), total(v, false)), ((false, 0), (true, 2)));
        assert_eq!(total(json!([{"msg_count_root": 0, "mention_count_root": 1, "thread_count": 3, "thread_mention_count": 2}]), true), (true, 3));
    }

    #[test]
    fn the_apps_switches_decide_last() {
        use NotifyMode::*;
        for (asked, mode, alerts, shown) in [(true, Mentions, true, true), (false, Mentions, true, false), (false, All, true, true), (true, Nothing, true, false), (true, Mentions, false, false), (true, All, false, false)] {
            assert_eq!(wanted(asked, mode, alerts), shown, "{asked} {mode:?} {alerts}");
        }
        assert_eq!([level(true, All), level(true, Mentions), level(true, Nothing), level(false, All)], [0, 1, 2, 2]);
    }

    #[test]
    fn totals_are_asked_for_at_a_bounded_rate() {
        let s = |n| Some(Duration::from_secs(n));
        assert!(recount_due(false, None));
        assert!(!recount_due(true, s(9)) && recount_due(true, s(10)));
        assert!(!recount_due(false, s(599)) && recount_due(false, s(600)));
    }

    /// A tiny Mattermost on 127.0.0.1: answers the REST calls of `Live` and hands each authenticated live connection to the test.
    /// Every token it is given goes to `tokens`. `special` may answer a path itself, with a whole response.
    pub(crate) fn fake(tokens: mpsc::Sender<String>, special: impl Fn(&str) -> Option<&'static str> + Send + Sync + 'static) -> (String, mpsc::Receiver<tungstenite::WebSocket<TcpStream>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let (tx, rx) = mpsc::channel();
        let special = Arc::new(special);
        thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let (tokens, tx, special) = (tokens.clone(), tx.clone(), special.clone());
                thread::spawn(move || {
                    let mut buf = [0u8; 4096];
                    let n = s.peek(&mut buf).unwrap_or(0);
                    if String::from_utf8_lossy(&buf[..n]).starts_with("GET /api/v4/websocket") && special("/websocket").is_none() {
                        let Ok(mut ws) = tungstenite::accept(s) else { return };
                        let hello: Value = serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
                        let _ = tokens.send(hello["data"]["token"].as_str().unwrap().into());
                        ws.send(Message::text(r#"{"event":"hello","data":{}}"#)).unwrap();
                        let _ = tx.send(ws);
                        return;
                    }
                    let mut req = String::new();
                    while let Ok(n @ 1..) = s.read(&mut buf) {
                        req.push_str(&String::from_utf8_lossy(&buf[..n]));
                        if req.contains("\r\n\r\n") {
                            break;
                        }
                    }
                    if let Some(t) = req.lines().find_map(|l| l.to_lowercase().starts_with("authorization: bearer ").then(|| l[22..].to_string())) {
                        let _ = tokens.send(t);
                    }
                    let path = req.split(' ').nth(1).unwrap_or("");
                    let path = path.trim_start_matches("/api/v4");
                    let body = match path {
                        "/users/me" => r#"{"id":"me","username":"ann","notify_props":{"desktop":"mention"}}"#,
                        p if p.starts_with("/users/me/teams/unread") => r#"[{"team_id":"t","msg_count":0,"mention_count":2}]"#,
                        "/channels/muted/members/me" => r#"{"channel_id":"muted","msg_count":0,"mention_count":0,"notify_props":{"mark_unread":"mention"}}"#,
                        p if p.starts_with("/channels/") => r#"{"channel_id":"c","msg_count":0,"mention_count":0,"notify_props":{}}"#,
                        "/users/me/status" => r#"{"user_id":"me","status":"online"}"#,
                        _ => "{}",
                    };
                    let usual = || format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                    let _ = s.write_all(special(path).map_or_else(usual, String::from).as_bytes());
                    // the body of a POST may be unread: closing now would reset the connection, and Windows then throws away the answer too
                    let _ = s.shutdown(std::net::Shutdown::Write);
                    let _ = std::io::copy(&mut s, &mut std::io::sink());
                });
            }
        });
        (base, rx)
    }

    fn post(id: &str, channel: &str, kind: &str, text: &str) -> Message {
        let post = json!({"id": id, "user_id": "bob", "channel_id": channel, "message": text}).to_string();
        Message::text(json!({"event": "posted", "data": {"post": post, "channel_type": kind, "sender_name": "@bob", "channel_display_name": "Town", "mentions": if text.contains("@ann") { "[\"me\"]" } else { "[]" }}}).to_string())
    }

    #[test]
    fn two_servers_stay_apart_and_dropping_one_ends_it_at_once() {
        let (tx, rx) = mpsc::sync_channel(64);
        let out = worker::Out(tx, eframe::egui::Context::default(), None);
        let (ta, tokens_a) = mpsc::channel();
        let (tb, tokens_b) = mpsc::channel();
        let ((a, conn_a), (b, conn_b)) = (fake(ta, |_| None), fake(tb, |_| None));
        let link_a = connect_with(&a, || Ok("token-a".into()), &out, &Default::default());
        let _link_b = connect_with(&b, || Ok("token-b".into()), &out, &Default::default());
        let wait = Duration::from_secs(20);
        let (mut ws_a, mut ws_b) = (conn_a.recv_timeout(wait).unwrap(), conn_b.recv_timeout(wait).unwrap());
        // both say what waits there
        let mut seen = HashMap::new();
        while seen.len() < 2 {
            if let Evt::ServerUnread(s, u) = rx.recv_timeout(wait).unwrap() {
                seen.insert(s, u);
            }
        }
        assert_eq!((seen[&a], seen[&b]), ((true, 2), (true, 2)));
        // a muted channel says nothing; a direct message counts at once and is announced, tagged with its server
        ws_a.send(post("p0", "muted", "O", "hello")).unwrap();
        ws_a.send(post("p1", "dm", "D", "psst")).unwrap();
        assert!(matches!(rx.recv_timeout(wait).unwrap(), Evt::ServerUnread(s, (true, 3)) if s == a));
        let Evt::ServerPost(n) = rx.recv_timeout(wait).unwrap() else { panic!("a notification") };
        assert_eq!((n.server.as_str(), n.post.as_str(), n.title.as_str(), n.body.as_str(), n.asked), (a.as_str(), "p1", "bob", "psst", true));
        // chatter is only for "all messages", a mention is asked for
        for (id, text, asked) in [("p2", "chatter", false), ("p3", "hey @ann", true)] {
            ws_b.send(post(id, "town", "O", text)).unwrap();
            let n = loop {
                if let Evt::ServerPost(n) = rx.recv_timeout(wait).unwrap() {
                    break n;
                }
            };
            assert_eq!((n.server.as_str(), n.post.as_str(), n.title.as_str(), n.asked), (b.as_str(), id, "bob in # Town", asked));
        }
        // each token went to its own server only
        for (seen, own) in [(tokens_a, "token-a"), (tokens_b, "token-b")] {
            let seen: Vec<String> = seen.try_iter().collect();
            assert!(seen.len() > 1 && seen.iter().all(|t| t == own), "{own}: {seen:?}");
        }
        // removed or signed out: the socket closes now, not at the next tick
        ws_a.get_ref().set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let t = Instant::now();
        drop(link_a);
        while ws_a.read().is_ok() {}
        assert!(t.elapsed() < Duration::from_millis(900), "{:?}", t.elapsed());
        assert!(conn_a.recv_timeout(Duration::from_secs(4)).is_err(), "no reconnect");
    }

    #[test]
    fn a_rejected_connection_is_tried_once_more_and_then_reported() {
        let (tx, rx) = mpsc::sync_channel(64);
        let out = worker::Out(tx, eframe::egui::Context::default(), None);
        // the totals work once: a good answer after the first 401 would make the next one a first one again
        let counted = AtomicBool::new(false);
        let (base, conns) = fake(mpsc::channel().0, move |p| (p.starts_with("/users/me/teams/unread") && counted.swap(true, Ordering::Relaxed)).then_some(BROKEN));
        let _link = connect_with(&base, || Ok("t".into()), &out, &Default::default());
        let wait = Duration::from_secs(20);
        for last in [false, true] {
            let mut ws = conns.recv_timeout(wait).unwrap();
            if !last {
                assert!(matches!(rx.recv_timeout(wait).unwrap(), Evt::ServerUnread(_, (true, 2))));
            }
            let t = Instant::now();
            ws.send(Message::text(r#"{"status":"FAIL","error":{"status_code":401}}"#)).unwrap();
            ws.get_ref().set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let end = loop {
                if let Err(e) = ws.read() {
                    break e; // (after the activity report it had sent)
                }
            };
            assert!(!matches!(&end, tungstenite::Error::Io(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)), "still open: {end}");
            assert!(t.elapsed() < Duration::from_secs(4));
        }
        while !matches!(rx.recv_timeout(wait).unwrap(), Evt::ServerEnded(s, SIGNED_OUT) if s == base) {}
        assert!(conns.recv_timeout(DENIED_WAIT + Duration::from_secs(2)).is_err(), "no third time");
    }

    const EXPIRED: &str = "HTTP/1.1 401 Unauthorized\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
    const BUSY: &str = "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 60\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
    const DND: &str = "HTTP/1.1 200 OK\r\nContent-Length: 16\r\nConnection: close\r\n\r\n{\"status\":\"dnd\"}";
    const PORTAL: &str = "HTTP/1.1 200 OK\r\nContent-Length: 14\r\nConnection: close\r\n\r\n<html>Hi</html";

    /// A `Live` that is signed in as "me" (ann), with its events; nothing runs until the test says so.
    fn signed_in(base: &str) -> (Live, mpsc::Receiver<Evt>) {
        let (tx, rx) = mpsc::sync_channel(4096);
        let out = worker::Out(tx, eframe::egui::Context::default(), None).gated(&Default::default());
        let mut l = Live::new(base.into(), Client::from_token(base, "t").unwrap(), out, Default::default(), Default::default());
        (l.up, l.me, l.me_stale, l.dirty, l.counted) = (true, Some("me".into()), false, false, Some(Instant::now()));
        l.dnd = Some((false, None));
        l.prefs = Prefs::of(&serde_json::from_value(json!({"id": "me", "username": "ann", "notify_props": {"desktop": "mention"}})).unwrap());
        (l, rx)
    }

    fn message(user: &str, channel: &str, root: &str, text: &str) -> api::Post {
        serde_json::from_value(json!({"id": "p1", "user_id": user, "channel_id": channel, "root_id": root, "message": text})).unwrap()
    }

    #[test]
    fn a_lost_channel_or_team_is_told() {
        let (base, _) = fake(mpsc::channel().0, |_| None);
        let (mut l, rx) = signed_in(&base);
        let (c, u) = (|| Some("c1".to_string()), || Some("u1".to_string()));
        for e in [
            WsEvent::ChannelMember(None, None, c(), true),
            WsEvent::ChannelMember(u(), None, c(), false), // added
            WsEvent::ChannelMember(u(), None, None, true),
            WsEvent::Team(TeamEvent::Left { team: "t1".into(), user: "u1".into() }),
            WsEvent::Team(TeamEvent::Deleted("t2".into())),
        ] {
            l.on(e);
        }
        let told: Vec<_> = rx.try_iter().filter_map(|e| if let Evt::ServerLost(s, user, gone) = e { Some((s == base, user, gone)) } else { None }).collect();
        assert_eq!(told, [(true, None, Gone::Channel("c1".into())), (true, u(), Gone::Team("t1".into())), (true, None, Gone::Team("t2".into()))]);
    }

    #[test]
    fn what_a_message_does() {
        let me = |k: &str| json!({k: "[\"u1\",\"me\"]"});
        let none = json!({});
        struct Case(&'static str, api::Post, &'static str, Value, fn(&mut Live), (bool, i64), Option<bool>);
        let plain: fn(&mut Live) = |_| {};
        let crt: fn(&mut Live) = |l| l.crt = true;
        let dnd: fn(&mut Live) = |l| l.dnd = Some((true, None));
        let asked_only: fn(&mut Live) = |l| l.level.store(1, Ordering::Relaxed);
        // name, message, channel kind, event data, state, the totals after it, the notification (asked for or not)
        for Case(name, p, kind, data, set, total, note) in [
            Case("chatter", message("bob", "c", "", "hi"), "O", none.clone(), plain, (true, 0), Some(false)),
            Case("chatter, not wanted", message("bob", "c", "", "hi"), "O", none.clone(), asked_only, (true, 0), None),
            Case("nothing wanted", message("bob", "c", "", "@ann"), "O", me("mentions"), |l| l.level.store(2, Ordering::Relaxed), (true, 1), None),
            Case("my name", message("bob", "c", "", "hey @ann"), "O", me("mentions"), asked_only, (true, 1), Some(true)),
            Case("my name, but the server does not say so (in code)", message("bob", "c", "", "`@ann` @channel"), "O", none.clone(), asked_only, (true, 0), None),
            Case("a group message", message("bob", "c", "", "hi"), "G", me("mentions"), asked_only, (true, 1), Some(true)),
            Case("a group message at \"mention\"", message("bob", "quiet", "", "hi"), "G", me("mentions"), plain, (true, 1), None),
            Case("a group message at \"mention\" that names me", message("bob", "quiet", "", "@ann"), "G", me("mentions"), plain, (true, 1), Some(true)),
            Case("named in a muted channel with its own level", message("bob", "loud", "", "@ann"), "O", me("mentions"), plain, (true, 1), None),
            Case("a group or a keyword only the server knows", message("bob", "c", "", "@devs"), "O", me("mentions"), asked_only, (true, 1), Some(true)),
            Case("others named", message("bob", "c", "", "@devs"), "O", json!({"mentions": "[\"u1\"]"}), asked_only, (true, 0), None),
            Case("a list that is none", message("bob", "c", "", "x"), "O", json!({"mentions": 7, "followers": "junk"}), asked_only, (true, 0), None),
            Case("named in a muted channel", message("bob", "muted", "", "@devs"), "O", me("mentions"), plain, (true, 1), None),
            Case("a direct message", message("bob", "c", "", "hi"), "D", me("mentions"), asked_only, (true, 1), Some(true)),
            Case("a muted direct message", message("bob", "muted", "", "hi"), "D", me("mentions"), plain, (true, 1), None),
            Case("my own", message("me", "c", "", "@ann"), "D", me("mentions"), plain, (false, 0), None),
            Case("do not disturb", message("bob", "c", "", "@ann"), "O", me("mentions"), dnd, (true, 1), None),
            Case("out of office", message("bob", "c", "", "@ann"), "O", me("mentions"), |l| l.on(WsEvent::Status("me".into(), "ooo".into(), None)), (true, 1), None),
            Case("do not disturb that has ended", message("bob", "c", "", "@ann"), "O", me("mentions"), |l| l.dnd = Some((true, Some(1))), (true, 1), Some(true)),
            Case("my status is not known", message("bob", "c", "", "@ann"), "O", me("mentions"), |l| l.dnd = None, (true, 1), None),
            Case("a reply", message("bob", "c", "r", "hi"), "O", none.clone(), plain, (true, 0), Some(false)),
            Case("a reply I do not follow, collapsed threads", message("bob", "c", "r", "hi"), "O", none.clone(), crt, (false, 0), None),
            Case("a reply I follow, collapsed threads", message("bob", "c", "r", "hi"), "O", me("followers"), |l| (l.crt, _) = (true, l.level.store(1, Ordering::Relaxed)), (true, 0), Some(true)),
            Case("a reply I follow, muted", message("bob", "muted", "r", "hi"), "O", me("followers"), crt, (false, 0), None),
            Case("followers mean nothing without collapsed threads", message("bob", "c", "r", "hi"), "O", me("followers"), asked_only, (true, 0), None),
            Case("before I am known", message("bob", "c", "", "@ann"), "O", none.clone(), |l| l.me = None, (false, 0), None),
        ] {
            let (mut l, rx) = signed_in("http://localhost:1");
            l.props = HashMap::from([("c".into(), ChannelProps::default()), ("muted".into(), ChannelProps { mark_mentions_only: true, ..Default::default() }), ("loud".into(), ChannelProps { mark_mentions_only: true, desktop: notify::Level::All, ..Default::default() }), ("quiet".into(), ChannelProps { desktop: notify::Level::Mention, ..Default::default() })]);
            set(&mut l);
            l.on(WsEvent::Post(Box::new(p), kind.into(), data));
            let mut got = None;
            for e in rx.try_iter() {
                if let Evt::ServerPost(n) = e {
                    got = Some(n.asked);
                }
            }
            assert_eq!((l.total, got), (total, note), "{name}");
            assert_eq!(l.dirty, total != (false, 0), "{name}: a raised count is confirmed");
        }
    }

    /// `Live` against a server that answers `on` with `answer`, and how often it was asked that.
    fn refused_at(on: &'static str, answer: &'static str) -> (Live, mpsc::Receiver<Evt>, mpsc::Receiver<()>) {
        let (asked, count) = mpsc::channel();
        let (base, _) = fake(mpsc::channel().0, move |p| p.starts_with(on).then(|| {
            let _ = asked.send(());
            answer
        }));
        let (l, rx) = signed_in(&base);
        (l, rx, count)
    }

    #[test]
    fn a_second_401_to_any_request_ends_it() {
        for at in ["/users/me", "/users/me/teams/unread", "/users/me/status", "/channels/c/"] {
            let (mut l, rx, count) = refused_at(at, EXPIRED);
            let ask = |l: &mut Live| {
                (l.counted, l.status_after, l.props_after) = (None, None, None);
                match at {
                    "/users/me" => l.me_stale = true,
                    "/users/me/status" => (l.dnd, l.counted) = (None, Some(Instant::now())),
                    _ => {}
                }
                if at.starts_with("/channels") {
                    l.on(WsEvent::Post(Box::new(message("bob", "c", "", "@ann")), "O".into(), json!({})));
                } else {
                    l.on(WsEvent::Tick);
                }
            };
            let ended = |rx: &mpsc::Receiver<Evt>| rx.try_iter().any(|e| matches!(e, Evt::ServerEnded(..)));
            ask(&mut l);
            assert!(!ended(&rx) && l.denied.is_some() && count.try_iter().count() == 1, "{at}: the first may be a gateway's");
            let held = [l.counted, l.status_after, l.props_after].into_iter().flatten().max().unwrap();
            assert_eq!(held, l.denied.unwrap() + DENIED_WAIT, "{at}: left alone until then");
            l.denied = Instant::now().checked_sub(DENIED_WAIT);
            ask(&mut l);
            assert!(ended(&rx) && l.out.closed(), "{at}: the connection's loop ends");
            count.try_iter().count();
            ask(&mut l);
            assert!(!ended(&rx) && count.try_iter().count() == 0, "{at}: not asked again");
        }
        // an answer in between makes the next 401 a first one again
        let (mut l, _rx, _count) = refused_at("/nothing", BUSY);
        (l.denied, l.counted) = (Some(Instant::now()), None);
        l.on(WsEvent::Tick);
        assert_eq!(l.denied, None);
    }

    #[test]
    fn one_channel_that_always_fails_does_not_silence_the_others() {
        let (mut l, rx, count) = refused_at("/channels/x/", PORTAL);
        let mention = |channel: &str| WsEvent::Post(Box::new(message("bob", channel, "", "@ann")), "O".into(), json!({"mentions": "[\"me\"]"}));
        for round in 0..30 {
            l.on(mention("x"));
            l.on(mention(&format!("good{round}")));
            l.props_after = None; // the shared wait is over
        }
        assert_eq!(count.try_iter().count(), 1, "x is asked about once in ten minutes");
        let told: Vec<String> = rx.try_iter().filter_map(|e| if let Evt::ServerPost(n) = e { Some(n.channel) } else { None }).collect();
        assert_eq!(told.len(), 29, "only the one right after x's failure waits: {told:?}");
        l.unreadable.insert("x".into(), Instant::now());
        l.on(mention("x"));
        assert_eq!(count.try_iter().count(), 1, "and then again");
    }

    #[test]
    fn a_busy_server_is_left_alone_and_a_channel_it_hides_stays_silent() {
        for answer in [BUSY, PORTAL] {
            let (mut l, rx, count) = refused_at("/channels/", answer);
            for i in 0..200 {
                l.on(WsEvent::Post(Box::new(message("bob", &format!("c{i}"), "", "@ann")), "O".into(), json!({})));
            }
            assert_eq!(count.try_iter().count(), 1);
            assert!(rx.try_recv().is_err() && l.dirty, "it may be muted: only the recount says");
            let left = l.props_after.unwrap() - Instant::now();
            assert!(left > Duration::from_secs(50) && left <= Duration::from_secs(60), "{left:?}");
        }
        let (mut l, _rx, count) = refused_at("/users/me/teams/unread", BUSY);
        l.counted = None;
        for _ in 0..5 {
            l.on(WsEvent::Tick);
        }
        assert_eq!(count.try_iter().count(), 1);
        assert!(l.counted.unwrap() > Instant::now() + Duration::from_secs(50));
    }

    #[test]
    fn only_a_changed_total_wakes_the_app() {
        let (mut l, rx, _count) = refused_at("/nothing", BUSY);
        let mut told_after = |change: fn(&mut Live)| {
            change(&mut l);
            (l.dirty, l.counted) = (true, Instant::now().checked_sub(RECOUNT_GAP));
            l.on(WsEvent::Tick);
            assert!(!l.dirty, "it was counted");
            rx.try_iter().filter(|e| matches!(e, Evt::ServerUnread(_, (true, 2)))).count()
        };
        assert_eq!(told_after(|_| {}), 1, "the first");
        assert_eq!(told_after(|_| {}), 0, "the same again");
        assert_eq!(told_after(|l| l.total = (true, 5)), 1, "another one");
        assert_eq!(told_after(|l| l.on(WsEvent::Connected)), 1, "once after a reconnect");
    }

    #[test]
    fn what_arrived_while_unreachable_is_summed_up_once() {
        // 5 mentions wait: 2 in a channel, 1 direct, 2 in a muted channel
        const MEMBERS: &str = r#"[{"channel_id":"c","msg_count":0,"mention_count":2,"notify_props":{}},{"channel_id":"d","msg_count":0,"mention_count":1},{"channel_id":"muted","msg_count":0,"mention_count":2,"notify_props":{"mark_unread":"mention","desktop":"all"}}]"#;
        let answer = |body: &str| -> &'static str { Box::leak(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_boxed_str()) };
        let (total, members) = (answer(r#"[{"msg_count":9,"mention_count":5}]"#), answer(MEMBERS));
        let channels = answer(r#"[{"id":"c","team_id":"t","type":"O","name":"c","display_name":"C","total_msg_count":3},{"id":"muted","team_id":"t","type":"O","name":"m","display_name":"M","total_msg_count":9}]"#);
        // name, the totals before, app level, do not disturb, the members' answer, the notification
        type Case = (&'static str, (bool, i64), u8, bool, &'static str, Option<(&'static str, bool)>);
        let cases: [Case; 9] = [
            ("three may be told", (false, 0), 1, false, members, Some(("3 new mentions and direct messages", true))),
            ("only a muted channel has new ones", (true, 3), 0, false, members, None),
            ("one is new", (true, 2), 1, false, members, Some(("1 new mention or direct message", true))),
            ("nothing is new", (true, 5), 0, false, members, None),
            ("read elsewhere", (true, 9), 0, false, members, None),
            ("do not disturb", (false, 0), 0, true, members, None),
            ("alerts off", (false, 0), 2, false, members, None),
            ("mutes unknown", (false, 0), 0, false, BUSY, None),
            ("only chatter", (false, 5), 0, false, members, Some(("New messages", false))),
        ];
        for (name, before, level, dnd, members, told) in cases {
            let (base, _) = fake(mpsc::channel().0, move |p| match p {
                p if p.starts_with("/users/me/teams/unread") => Some(total),
                p if p.starts_with("/users/me/channel_members") => Some(members),
                "/users/me/channels" => Some(channels),
                "/users/me/status" if dnd => Some(DND),
                _ => None,
            });
            let (mut l, rx) = signed_in(&base);
            (l.total, l.told) = (before, true);
            l.level.store(level, Ordering::Relaxed);
            l.on(WsEvent::Retry(1));
            l.on(WsEvent::Retry(2)); // (counts over HTTP meanwhile change nothing)
            l.total = (true, 5);
            l.on(WsEvent::Connected);
            l.counted = None;
            l.on(WsEvent::Tick);
            let notes = |rx: &mpsc::Receiver<Evt>| rx.try_iter().filter_map(|e| if let Evt::ServerPost(n) = e { Some((n.body, n.asked, n.post)) } else { None }).collect::<Vec<_>>();
            let want: Vec<_> = told.iter().map(|(b, asked)| (b.to_string(), *asked, String::new())).collect();
            assert_eq!(notes(&rx), want, "{name}");
            l.on(WsEvent::Tick);
            assert!(notes(&rx).is_empty(), "{name}: once");
        }
        // collapsed threads: the server does not say which channel a thread's mention is in, so with a muted one those do not count
        for (list, n) in [(members, 3), (answer(r#"[{"channel_id":"c","msg_count":0,"mention_count":2}]"#), 7)] {
            let (base, _) = fake(mpsc::channel().0, move |p| p.starts_with("/users/me/channel_members").then_some(list));
            let (mut l, _rx) = signed_in(&base);
            (l.crt, l.total) = (true, (true, 7));
            assert_eq!(l.audible(), Some(n));
        }
        // ordinary messages in a muted channel only are no news
        let quiet = answer(r#"[{"id":"c","team_id":"t","type":"O","name":"c","display_name":"C"},{"id":"muted","team_id":"t","type":"O","name":"m","display_name":"M","total_msg_count":9}]"#);
        let (base, _) = fake(mpsc::channel().0, move |p| if p == "/users/me/channels" { Some(quiet) } else { p.starts_with("/users/me/channel_members").then_some(members) });
        assert!(!signed_in(&base).0.chatter());
        // the first connection has nothing to compare with
        let (mut l, rx) = signed_in("http://localhost:1");
        l.up = false;
        l.on(WsEvent::Retry(1));
        assert!(l.before.is_none() && rx.try_iter().all(|e| !matches!(e, Evt::ServerPost(_))));
    }

    #[test]
    fn a_window_that_does_not_listen_holds_up_no_other_server_and_gets_the_count_later() {
        let (mut l, _, _count) = refused_at("/nothing", BUSY);
        let (tx, rx) = mpsc::sync_channel(1);
        l.out.0 = tx;
        l.out.0.try_send(Evt::Retry(0)).unwrap(); // full
        l.tell((true, 2));
        assert!(l.dirty && !l.told, "it is not taken for told");
        l.props.insert("c1".into(), ChannelProps::default());
        let p: api::Post = serde_json::from_value(json!({"id": "p1", "channel_id": "c1", "user_id": "bob", "message": "hi", "create_at": 1})).unwrap();
        (l.total, l.told) = ((true, 3), true);
        l.on(WsEvent::Post(Box::new(p), "D".into(), json!({"sender_name": "@bob"})));
        assert!(l.dirty && !l.told);
        assert_eq!(rx.try_iter().count(), 1);
        l.counted = Instant::now().checked_sub(RECOUNT_GAP);
        l.on(WsEvent::Tick);
        assert!(l.told && matches!(rx.try_recv(), Ok(Evt::ServerUnread(_, (true, 2)))));
    }

    #[test]
    fn an_unreadable_answer_keeps_the_count() {
        let (mut l, rx, _count) = refused_at("/users/me/teams/unread", PORTAL);
        (l.total, l.counted) = ((true, 3), None);
        l.on(WsEvent::Tick);
        assert!(l.dirty && l.total == (true, 3) && rx.try_recv().is_err());
    }

    const BAD_REQUEST: &str = "HTTP/1.1 400 Bad Request\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
    const NOT_FOUND: &str = "HTTP/1.1 404 Not Found\r\nX-Version-Id: 12\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
    const BROKEN: &str = "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
    const THREADS_ON: &str = "HTTP/1.1 200 OK\r\nContent-Length: 33\r\nConnection: close\r\n\r\n{\"CollapsedThreads\":\"default_on\"}";

    const OTHER_PREFS: &str = "HTTP/1.1 200 OK\r\nContent-Length: 38\r\nConnection: close\r\n\r\n[{\"name\":\"use_military\",\"value\":\"on\"}]";
    const THREADS_OFF: &str = "HTTP/1.1 200 OK\r\nContent-Length: 50\r\nConnection: close\r\n\r\n[{\"name\":\"collapsed_reply_threads\",\"value\":\"off\"}]";

    /// What a fresh connection learns in its first tick.
    fn first_tick(l: &mut Live) {
        l.on(WsEvent::Connected);
        assert!(l.me.is_none() && l.dnd.is_none());
        l.on(WsEvent::Tick);
    }

    #[test]
    fn the_counts_go_on_whatever_becomes_of_my_status() {
        // statuses switched off: known, and not Do Not Disturb; any other failure: not known, so no notification
        for (answer, dnd) in [(NOT_FOUND, Some((false, None))), (BROKEN, None), (BUSY, None), (PORTAL, None)] {
            let (mut l, rx, count) = refused_at("/users/me/status", answer);
            first_tick(&mut l);
            assert_eq!((l.dnd, l.total), (dnd, (true, 2)));
            assert!(matches!(rx.try_recv(), Ok(Evt::ServerUnread(_, (true, 2)))));
            (l.total, l.counted, l.dirty) = ((false, 0), Instant::now().checked_sub(RECOUNT_GAP), true);
            l.on(WsEvent::Tick);
            assert_eq!((l.total, count.try_iter().count()), ((true, 2), 1), "counted again, and the status is not asked for at every tick");
            // the server says it by itself: known from then on
            l.on(WsEvent::Status("me".into(), "dnd".into(), None));
            assert_eq!(l.dnd, Some((true, None)));
        }
    }

    #[test]
    fn a_thread_setting_i_never_changed_is_the_servers() {
        // (a 400 is a failing database: the whole category is asked for, and with nothing in it that is a 404)
        for (pref, crt) in [(NOT_FOUND, Some(true)), (OTHER_PREFS, Some(true)), (THREADS_OFF, Some(false)), (BAD_REQUEST, None), (BUSY, None), (BROKEN, None)] {
            let (base, _) = fake(mpsc::channel().0, move |p| if p.starts_with("/config/client") { Some(THREADS_ON) } else { (p == "/users/me/preferences/display_settings").then_some(pref) });
            let (mut l, _rx) = signed_in(&base);
            assert_eq!(l.client.my_crt().ok(), crt);
            first_tick(&mut l);
            assert_eq!(l.me.is_some(), crt.is_some(), "not known: neither judged nor counted, asked again");
            assert!(crt.is_some() || (l.me_stale && l.dirty));
        }
    }

    #[test]
    fn a_reconnect_asks_everything_again_at_once() {
        let (mut l, rx, _count) = refused_at("/nothing", BUSY);
        l.props.insert("c".into(), ChannelProps::default());
        l.unreadable.insert("x".into(), Instant::now() + CHANNEL_WAIT);
        first_tick(&mut l); // (`signed_in` counted a moment ago)
        assert!(l.props.is_empty() && l.unreadable.is_empty());
        assert!(l.me.is_some() && l.dnd.is_some() && matches!(rx.try_recv(), Ok(Evt::ServerUnread(..))));
        // a wait after a failure ends too
        (l.status_after, l.props_after) = (Some(Instant::now() + WAIT), Some(Instant::now() + WAIT));
        first_tick(&mut l);
        assert!(l.dnd.is_some() && l.props_after.is_none());
        rx.try_iter().count();
        // but a server that wants to be left alone is
        l.counted = Some(Instant::now() + WAIT);
        first_tick(&mut l);
        assert!(l.me.is_none() && l.status_after == l.counted && rx.try_recv().is_err());
    }

    #[test]
    fn a_401_for_my_status_brings_a_count_soon() {
        let (mut l, _rx, _count) = refused_at("/users/me/status", EXPIRED);
        l.dnd = None;
        l.on(WsEvent::Tick);
        assert!(l.denied.is_some() && l.dirty);
        l.counted = Instant::now().checked_sub(RECOUNT_GAP);
        l.on(WsEvent::Tick);
        assert!(l.denied.is_none(), "the count was answered: not a sign-out");
    }

    #[test]
    fn a_channel_whose_settings_changed_is_asked_about_again() {
        let (mut l, rx, _count) = refused_at("/nothing", BUSY);
        let mention = || WsEvent::Post(Box::new(message("bob", "x", "", "@ann")), "O".into(), json!({"mentions": "[\"me\"]"}));
        let notes = |rx: &mpsc::Receiver<Evt>| rx.try_iter().filter(|e| matches!(e, Evt::ServerPost(_))).count();
        l.unreadable.insert("x".into(), Instant::now() + CHANNEL_WAIT);
        l.on(mention());
        assert_eq!(notes(&rx), 0);
        l.on(WsEvent::MemberMuted("x".into(), "me".into(), ChannelProps::default()));
        l.on(mention());
        assert_eq!(notes(&rx), 1);
    }

    #[test]
    fn without_a_live_connection_the_totals_are_still_asked_for_now_and_then() {
        let (mut l, rx, _count) = refused_at("/nothing", BUSY);
        l.on(WsEvent::Retry(1));
        assert!(rx.try_recv().is_err(), "asked a moment ago");
        l.counted = Instant::now().checked_sub(OFFLINE_GAP);
        l.on(WsEvent::Retry(2));
        assert!(matches!(rx.try_recv(), Ok(Evt::ServerUnread(_, (true, 2)))));
        l.counted = Instant::now().checked_sub(RECOUNT_EVERY);
        l.on(WsEvent::Tick);
        assert!(rx.try_recv().is_err(), "a tick before the connection answered asks nothing");
    }

    #[test]
    fn without_a_live_connection_the_second_401_is_not_put_off() {
        let (mut l, rx, count) = refused_at("/users/me/teams/unread", EXPIRED);
        l.counted = Instant::now().checked_sub(RECOUNT_GAP);
        l.on(WsEvent::Retry(1));
        assert_eq!(count.try_iter().count(), 0, "nothing was refused yet");
        l.denied = Instant::now().checked_sub(DENIED_WAIT + RECOUNT_GAP);
        l.on(WsEvent::Retry(2));
        assert!(count.try_iter().count() == 1 && rx.try_iter().any(|e| matches!(e, Evt::ServerEnded(..))));
    }

    #[test]
    fn an_unusable_saved_sign_in_is_reported() {
        let (tx, rx) = mpsc::sync_channel(4);
        let out = worker::Out(tx, eframe::egui::Context::default(), None);
        let _link = connect_with("https://b.test", || Err(UNREADABLE), &out, &Default::default());
        assert!(matches!(rx.recv_timeout(Duration::from_secs(20)), Ok(Evt::ServerEnded(s, UNREADABLE)) if s == "https://b.test"));
    }

    /// What idle background servers cost this process (spec 077). Run alone, in release:
    /// `cargo test --release idle_cost -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn idle_cost() {
        let usage = || {
            let o = std::process::Command::new("ps").args(["-o", "rss=,cputime=", "-p", &std::process::id().to_string()]).output().unwrap();
            let threads = std::process::Command::new("ps").args(["-M", "-p", &std::process::id().to_string()]).output().unwrap();
            (String::from_utf8_lossy(&o.stdout).trim().to_string(), String::from_utf8_lossy(&threads.stdout).lines().count() - 1)
        };
        let (tx, rx) = mpsc::sync_channel(4096);
        let out = worker::Out(tx, eframe::egui::Context::default(), None);
        let (t, _tokens) = mpsc::channel();
        let (base, conns) = fake(t, |_| None);
        for n in [0, 1, 20] {
            let links: Vec<Link> = (0..n).map(|_| connect_with(&base, || Ok("t".into()), &out, &Default::default())).collect();
            for _ in &links {
                let mut ws = conns.recv().unwrap();
                thread::spawn(move || while ws.read().is_ok() {}); // answers pings, and is one of the threads counted
            }
            thread::sleep(Duration::from_secs(8)); // the first questions are done
            let (before, events) = (usage(), rx.try_iter().count());
            thread::sleep(Duration::from_secs(120));
            println!("{n} servers: rss KiB, cpu, threads: {before:?} -> {:?}; events {events} then {}", usage(), rx.try_iter().count());
            drop(links);
            thread::sleep(Duration::from_secs(1));
        }
    }
}
