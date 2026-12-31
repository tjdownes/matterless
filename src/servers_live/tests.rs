// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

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
