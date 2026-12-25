// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The live connection of a server that is not on screen (spec 077): one thread per server with a saved sign-in. It holds that server's
//! client and a few small facts about me there, and tells the app two things, both tagged with the server's address: the unread totals,
//! and a message that may deserve a desktop notification. No message, name or channel is kept, so nothing can reach another server's state.

use crate::api::{self, Client, WsEvent};
use crate::custom_status::{dnd_active, dnd_end_after, now_unix};
use crate::notify::{self, ChannelProps, Incoming, Prefs, Thread};
use crate::proto::Evt;
use crate::settings::NotifyMode;
use crate::{clean_to, priority, store, worker};
use serde_json::Value;
use std::{
    collections::HashMap,
    net::{Shutdown, TcpStream},
    sync::{Arc, Mutex, PoisonError, atomic::{AtomicBool, Ordering}},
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
/// Longest sender or channel name in a notification's title.
const TITLE_NAME_MAX: usize = 64;

/// A running connection. Dropping it silences the thread and closes the socket at once.
#[derive(Default)]
pub struct Link {
    stop: Arc<AtomicBool>,
    socket: Arc<Mutex<Option<TcpStream>>>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        hang_up(&self.socket); // the thread is waiting in a read: it ends now
    }
}

/// Close the connection. Also needed when it ended by itself: the copy of the socket kept here would hold it open.
fn hang_up(socket: &Mutex<Option<TcpStream>>) {
    if let Some(s) = socket.lock().unwrap_or_else(PoisonError::into_inner).take() {
        let _ = s.shutdown(Shutdown::Both);
    }
}

/// Connect to `server` with its own saved sign-in; without one the thread ends at once.
pub fn connect(server: &str, out: &worker::Out) -> Link {
    let key = server.to_string();
    // the keychain can take a moment: read on the new thread
    connect_with(server, move || store::token_get(&key).ok().flatten().map(|(token, _)| token), out)
}

fn connect_with(server: &str, token: impl FnOnce() -> Option<String> + Send + 'static, out: &worker::Out) -> Link {
    let link = Link::default();
    let (server, stop, socket, out) = (server.to_string(), link.stop.clone(), link.socket.clone(), out.gated(&link.stop));
    thread::spawn(move || {
        let Some(c) = token().and_then(|t| Client::from_token(&server, &t).ok()) else { return };
        let mut live = Live { server, client: c.clone(), out, socket, up: false, me: None, me_stale: true, prefs: Prefs::default(), dnd: (false, None), crt: false, props: HashMap::new(), total: (false, 0), dirty: true, counted: None };
        api::ws_loop(c, stop, |e| live.on(e));
    });
    link
}

/// A message on another server that may deserve a notification; the app's own switches decide (`wanted`).
pub struct Note {
    pub server: String,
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

/// Whether to ask for the totals now. `since`: how long ago they were last asked for.
fn recount_due(dirty: bool, since: Option<Duration>) -> bool {
    since.is_none_or(|s| s >= RECOUNT_EVERY || (dirty && s >= RECOUNT_GAP))
}

/// (something unread, mentions) from `GET /users/me/teams/unread`. With collapsed reply threads (`crt`) the channel numbers are those
/// without replies, and the threads I follow are counted beside them.
pub fn unread_total(v: &Value, crt: bool) -> (bool, i64) {
    v.as_array().into_iter().flatten().take(1000).fold((false, 0), |(unread, mentions), e| {
        let n = |k: &str| e[k].as_i64().map(|n| n.max(0));
        let count = |all: &str, root: &str, threads: &str| if crt { n(root).or(n(all)).unwrap_or(0).saturating_add(n(threads).unwrap_or(0)) } else { n(all).unwrap_or(0) };
        let (msgs, m) = (count("msg_count", "msg_count_root", "thread_count"), count("mention_count", "mention_count_root", "thread_mention_count"));
        (unread || m > 0 || msgs > 0, mentions.saturating_add(m))
    })
}

/// My part in the thread of a reply, as the server says it: the event names me among those it mentions, or among the thread's followers.
fn thread_of(data: &Value, me: &str) -> Thread {
    let names_me = |k: &str| data[k].as_str().and_then(|s| serde_json::from_str::<Vec<String>>(s).ok()).is_some_and(|l| l.iter().any(|u| u == me));
    if names_me("mentions") {
        Thread::Mine
    } else if names_me("followers") {
        Thread::Joined
    } else {
        Thread::None
    }
}

struct Live {
    server: String,
    client: Client,
    out: worker::Out,
    socket: Arc<Mutex<Option<TcpStream>>>,
    /// The live connection works (until then only `Retry` asks for the totals).
    up: bool,
    /// My user id there; until it is known no message can be judged.
    me: Option<String>,
    /// Who I am, my settings and my status must be read (again).
    me_stale: bool,
    prefs: Prefs,
    /// Do not disturb there, and when it ends.
    dnd: (bool, Option<i64>),
    crt: bool,
    props: HashMap<String, ChannelProps>,
    total: (bool, i64),
    /// Something happened that the totals may not show yet.
    dirty: bool,
    counted: Option<Instant>,
}

impl Live {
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
                (self.up, self.me_stale, self.dirty) = (true, true, true);
                self.props.clear(); // changes made meanwhile were missed
            }
            WsEvent::Retry(_) => {
                self.up = false;
                hang_up(&self.socket);
                if self.counted.is_none_or(|t| t.elapsed() >= OFFLINE_GAP) {
                    self.dirty = true;
                    self.recount();
                }
            }
            WsEvent::AuthFailed => {
                hang_up(&self.socket);
                self.tell((false, 0)); // signed out there: `ws_loop` ends
            }
            WsEvent::Tick if self.up => self.recount(),
            WsEvent::Unread(..) | WsEvent::Viewed | WsEvent::Threads => self.dirty = true,
            WsEvent::Status(u, s, end) if mine(&u) => self.dnd = (s == "dnd", dnd_end_after(&s, end)),
            WsEvent::UserProps(u, _) if mine(&u) => (self.me_stale, self.dirty) = (true, true),
            WsEvent::MemberMuted(c, u, _) if mine(&u) => {
                self.props.remove(&c);
                self.dirty = true;
            }
            WsEvent::Post(p, kind, data) => self.posted(*p, &kind, &data),
            _ => {}
        }
    }

    fn recount(&mut self) {
        if !recount_due(self.dirty, self.counted.map(|t| t.elapsed())) {
            return;
        }
        self.counted = Some(Instant::now());
        let r = if self.me_stale { self.load_me() } else { Ok(()) };
        match r.and_then(|()| self.client.server_unread(self.crt)) {
            Ok(v) => {
                self.dirty = false;
                self.tell(unread_total(&v, self.crt));
            }
            Err(e) => {
                // the last answer stays, and the question is asked again (a busy server says when)
                self.dirty = true;
                self.counted = Some(Instant::now() + e.downcast_ref::<api::RateLimited>().map_or(Duration::ZERO, |l| l.0));
            }
        }
    }

    fn load_me(&mut self) -> api::R<()> {
        let me = self.client.me()?;
        self.prefs = Prefs::of(&me);
        self.dnd = self.client.statuses(std::slice::from_ref(&me.id)).into_iter().find(|s| s.0 == me.id).map_or((false, None), |(_, s, end)| (s == "dnd", dnd_end_after(&s, end)));
        self.crt = self.client.caps().crt;
        self.me = Some(me.id);
        self.me_stale = false;
        Ok(())
    }

    fn tell(&mut self, total: (bool, i64)) {
        self.total = total;
        self.out.send(Evt::ServerUnread(self.server.clone(), total));
    }

    /// My settings for a channel, asked for once. Not readable: the defaults, so a mention is not lost.
    fn props_of(&mut self, channel: &str) -> ChannelProps {
        if let Some(p) = self.props.get(channel) {
            return *p;
        }
        let Ok(p) = self.client.my_notify_props(channel) else { return ChannelProps::default() };
        if self.props.len() >= PROPS_MAX {
            self.props.clear();
        }
        self.props.insert(channel.to_string(), p);
        p
    }

    /// A new message, by the same rules as on the server on screen (`notify::decide`).
    fn posted(&mut self, mut p: api::Post, kind: &str, data: &Value) {
        let Some(me) = self.me.clone() else { return };
        if p.is_system() || p.user_id == me || api::safe_id(&p.id).is_err() || api::safe_id(&p.channel_id).is_err() {
            return;
        }
        priority::seal_if_burn(&mut p, &me, &HashMap::new());
        let (direct, props) = (matches!(kind, "D" | "G"), self.props_of(&p.channel_id));
        let thread = if p.root_id.is_empty() { Thread::None } else { thread_of(data, &me) };
        let incoming = Incoming { message: &p.message, mine: false, direct, thread };
        let v = notify::decide(&incoming, &props, &self.prefs);
        // with collapsed reply threads a reply marks nothing unread unless I follow its thread
        let unread = v.unread && (!self.crt || p.root_id.is_empty() || thread != Thread::None);
        let total = (self.total.0 || unread || v.mention, self.total.1.saturating_add(i64::from(v.mention)));
        if total != self.total {
            self.dirty = true; // shown at once, then confirmed: the last count may have included this one already
            self.tell(total);
        }
        if dnd_active(self.dnd.0, self.dnd.1, now_unix()) || !notify::apply_mode(v, NotifyMode::All, &incoming, &props).desktop {
            return;
        }
        let name = |k: &str| clean_to(data[k].as_str().unwrap_or("").trim_start_matches('@'), TITLE_NAME_MAX);
        let who = Some(name("sender_name")).filter(|n| !n.is_empty()).unwrap_or_else(|| "Someone".into());
        let title = if direct { who } else { format!("{who} in # {}", name("channel_display_name")) };
        let body = priority::alert_text(&p).map_or_else(|| notify::preview(p.preview_text(), 120), String::from);
        self.out.send(Evt::ServerPost(Box::new(Note { server: self.server.clone(), channel: p.channel_id, post: p.id, title, body, asked: v.desktop })));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{io::{Read, Write}, net::TcpListener, sync::mpsc};
    use tungstenite::Message;

    #[test]
    fn unread_sums_every_entry_direct_messages_included() {
        let v = json!([{"team_id": "t1", "msg_count": 4, "mention_count": 1}, {"team_id": "", "msg_count": 2, "mention_count": 2}, {"team_id": "t2", "msg_count": -3}]);
        assert_eq!(unread_total(&v, false), (true, 3));
        assert_eq!(unread_total(&json!([{"msg_count": 0, "mention_count": 0}]), false), (false, 0));
        assert_eq!(unread_total(&json!({"message": "no"}), false), (false, 0));
        // collapsed threads: replies count only through the threads I follow
        let v = json!([{"msg_count": 5, "msg_count_root": 0, "mention_count": 2, "mention_count_root": 0, "thread_count": 0, "thread_mention_count": 0}]);
        assert_eq!((unread_total(&v, true), unread_total(&v, false)), ((false, 0), (true, 2)));
        let v = json!([{"msg_count_root": 0, "mention_count_root": 1, "thread_count": 3, "thread_mention_count": 2}]);
        assert_eq!(unread_total(&v, true), (true, 3));
    }

    #[test]
    fn the_apps_switches_decide_last() {
        use NotifyMode::*;
        for (asked, mode, alerts, shown) in [(true, Mentions, true, true), (false, Mentions, true, false), (false, All, true, true), (true, Nothing, true, false), (true, Mentions, false, false), (true, All, false, false)] {
            assert_eq!(wanted(asked, mode, alerts), shown, "{asked} {mode:?} {alerts}");
        }
    }

    #[test]
    fn totals_are_asked_for_at_a_bounded_rate() {
        let s = |n| Some(Duration::from_secs(n));
        assert!(recount_due(false, None));
        assert!(!recount_due(true, s(9)) && recount_due(true, s(10)));
        assert!(!recount_due(false, s(599)) && recount_due(false, s(600)));
    }

    #[test]
    fn the_server_says_what_a_reply_is_to_me() {
        assert_eq!(thread_of(&json!({"mentions": "[\"u1\",\"me\"]"}), "me"), Thread::Mine);
        assert_eq!(thread_of(&json!({"followers": "[\"me\"]", "mentions": "[\"u1\"]"}), "me"), Thread::Joined);
        assert_eq!(thread_of(&json!({"mentions": "junk", "followers": 7}), "me"), Thread::None);
    }

    /// A tiny Mattermost on 127.0.0.1: answers the REST calls of `Live` and hands each authenticated live connection to the test.
    /// Every token it is given goes to `tokens`.
    fn fake(tokens: mpsc::Sender<String>) -> (String, mpsc::Receiver<tungstenite::WebSocket<TcpStream>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let (tokens, tx) = (tokens.clone(), tx.clone());
                thread::spawn(move || {
                    let mut buf = [0u8; 4096];
                    let n = s.peek(&mut buf).unwrap_or(0);
                    if String::from_utf8_lossy(&buf[..n]).starts_with("GET /api/v4/websocket") {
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
                    let body = match path.trim_start_matches("/api/v4") {
                        "/users/me" => r#"{"id":"me","username":"ann","notify_props":{"desktop":"mention"}}"#,
                        p if p.starts_with("/users/me/teams/unread") => r#"[{"team_id":"t","msg_count":0,"mention_count":2}]"#,
                        "/channels/muted/members/me" => r#"{"channel_id":"muted","msg_count":0,"mention_count":0,"notify_props":{"mark_unread":"mention"}}"#,
                        p if p.starts_with("/channels/") => r#"{"channel_id":"c","msg_count":0,"mention_count":0,"notify_props":{}}"#,
                        "/users/status/ids" => r#"[{"user_id":"me","status":"online"}]"#,
                        _ => "{}",
                    };
                    let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                });
            }
        });
        (base, rx)
    }

    fn post(id: &str, channel: &str, kind: &str, text: &str) -> Message {
        let post = json!({"id": id, "user_id": "bob", "channel_id": channel, "message": text}).to_string();
        Message::text(json!({"event": "posted", "data": {"post": post, "channel_type": kind, "sender_name": "@bob", "channel_display_name": "Town"}}).to_string())
    }

    #[test]
    fn two_servers_stay_apart_and_dropping_one_ends_it_at_once() {
        let (tx, rx) = mpsc::sync_channel(64);
        let out = worker::Out(tx, eframe::egui::Context::default(), None);
        let (ta, tokens_a) = mpsc::channel();
        let (tb, tokens_b) = mpsc::channel();
        let ((a, conn_a), (b, conn_b)) = (fake(ta), fake(tb));
        let link_a = connect_with(&a, || Some("token-a".into()), &out);
        let _link_b = connect_with(&b, || Some("token-b".into()), &out);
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
    fn a_rejected_session_clears_the_count_and_closes_the_connection() {
        let (tx, rx) = mpsc::sync_channel(64);
        let out = worker::Out(tx, eframe::egui::Context::default(), None);
        let (t, _tokens) = mpsc::channel();
        let (base, conns) = fake(t);
        let _link = connect_with(&base, || Some("t".into()), &out);
        let wait = Duration::from_secs(20);
        let mut ws = conns.recv_timeout(wait).unwrap();
        assert!(matches!(rx.recv_timeout(wait).unwrap(), Evt::ServerUnread(_, (true, 2))));
        ws.send(Message::text(r#"{"status":"FAIL","error":{"status_code":401}}"#)).unwrap();
        assert!(matches!(rx.recv_timeout(wait).unwrap(), Evt::ServerUnread(_, (false, 0))));
        ws.get_ref().set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let end = loop {
            if let Err(e) = ws.read() {
                break e; // (after the activity report it had sent)
            }
        };
        assert!(!matches!(&end, tungstenite::Error::Io(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)), "still open: {end}");
        assert!(conns.recv_timeout(Duration::from_secs(5)).is_err(), "no reconnect");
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
        let (base, conns) = fake(t);
        for n in [0, 1, 20] {
            let links: Vec<Link> = (0..n).map(|_| connect_with(&base, || Some("t".into()), &out)).collect();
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
