// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

use super::*;
use crate::api::tests::{reply, scripted};
use crate::complete;
use crate::scheduled::Op;
use crate::servers_live::tests::fake;
use std::sync::mpsc::channel;

const OVER: &str = "HTTP/1.1 401 Unauthorized\r\nX-Version-Id: 12.2.1\r\nContent-Length: 46\r\nConnection: close\r\n\r\n{\"id\":\"api.context.session_expired.app_error\"}";

/// A command `handle` sends to a family that has no arm for it would end the worker (`unreachable!`): read off the two sources, as the
/// compiler cannot see it.
#[test]
fn every_command_has_its_arm_in_the_family_it_is_sent_to() {
    let names = |s: &str| s.split("Cmd::").skip(1).map(|s| s.chars().take_while(char::is_ascii_alphanumeric).collect::<String>()).collect::<Vec<_>>();
    let run = include_str!("run.rs");
    let handle = include_str!("../worker.rs").split_once("let out = &gated;").unwrap().1.split_once("=> unreachable!()").unwrap().0;
    let (mut listed, mut families) = (Vec::new(), 0);
    for line in handle.lines() {
        if line.trim_start().starts_with("Cmd::") || line.trim_start().starts_with("| Cmd::") {
            listed.extend(names(line));
        }
        if let Some((_, call)) = line.split_once("=> run::") {
            let family = call.split_once('(').unwrap().0;
            let body = run.split_once(&format!("fn {family}(")).unwrap().1.split_once("\n}").unwrap().0;
            let arms = names(body);
            for cmd in listed.drain(..) {
                assert!(arms.contains(&cmd), "Cmd::{cmd} is sent to run::{family}, which has no arm for it");
            }
            families += 1;
        } else if line.ends_with("=> {") {
            listed.clear(); // (handled in `handle` itself)
        }
    }
    assert_eq!(families, run.matches("\npub(super) fn ").count(), "a family was not read");
}
const GATEWAY: &str = "HTTP/1.1 401 Unauthorized\r\nContent-Length: 2\r\nConnection: close\r\n\r\nno";
const MFA: &str = "HTTP/1.1 401 Unauthorized\r\nX-Version-Id: 12.2.1\r\nContent-Length: 43\r\nConnection: close\r\n\r\n{\"id\":\"api.context.mfa_required.app_error\"}";

fn task(f: impl FnOnce() + Send + 'static) -> Task {
    Box::new(f)
}

/// A sign-in attempt that the other tests, which start their own, never make stale.
const ATTEMPT: u64 = u64::MAX;

/// What a Mattermost with nothing in it answers.
fn account(what: &str) -> Option<String> {
    let body = match what.trim_start_matches("GET /api/v4") {
        "POST /api/v4/users/login" => return Some(reply("200 OK", 0, "{}").replacen("\r\n", "\r\nToken: sess\r\n", 1)),
        "/users/me" => r#"{"id":"me","username":"ann"}"#,
        "/users/me/teams" => "[]",
        _ => "{}",
    };
    Some(reply("200 OK", 0, body))
}

#[test]
fn a_sign_in_without_the_multi_factor_a_server_requires_says_so() {
    for (status, id, said, times) in [("403 Forbidden", "api.context.mfa_required.app_error", true, 2), ("403 Forbidden", "api.context.permissions.app_error", false, 2), ("500 Internal Server Error", "x", false, 1)] {
        let (tx, asked) = channel();
        let base = scripted(move |what, _| {
            let _ = tx.send(what.to_string());
            if what == "GET /api/v4/users/me/teams" { Some(reply(status, 0, &format!(r#"{{"id":"{id}"}}"#))) } else { account(what) }
        });
        let Err(e) = sign_in(login(&base, ATTEMPT)) else { panic!("signed in") };
        assert!(matches!(*e, Evt::Err(e) if (e == NEEDS_MFA) == said), "{id}");
        let asked: Vec<_> = asked.try_iter().collect();
        assert!(asked.iter().any(|a| a == LOGOUT), "no session is left behind");
        assert_eq!(asked.iter().filter(|a| *a == "GET /api/v4/users/me/teams").count(), times, "{status}");
    }
}

/// A server that answers like `account`, `/users/me` only once the sender is used or gone, and tells of every request.
fn slow() -> (String, Sender<()>, Receiver<String>) {
    let ((go, wait), (tx, asked)) = (channel::<()>(), channel());
    let wait = Mutex::new(wait);
    let base = scripted(move |what, _| {
        let _ = tx.send(what.to_string());
        if what == "GET /api/v4/users/me" {
            let _ = wait.lock().unwrap().recv();
        }
        account(what)
    });
    (base, go, asked)
}

fn start() -> (Sender<Cmd>, Receiver<Evt>) {
    let ((tx, cmds), (evts, rx)) = (channel(), sync_channel(EVT_QUEUE));
    thread::spawn(move || worker(cmds, Out(evts, egui::Context::default(), None)));
    (tx, rx)
}

fn login(url: &str, attempt: u64) -> Cmd {
    Cmd::Login { url: url.into(), user: "ann".into(), pass: "x".into(), mfa: String::new(), attempt }
}

fn until<T>(rx: &Receiver<T>, what: &str, mut is: impl FnMut(&T) -> bool) -> Vec<T> {
    let mut got = Vec::new();
    while !got.last().is_some_and(&mut is) {
        got.push(rx.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|_| panic!("no {what}")));
    }
    got
}

const LOGOUT: &str = "POST /api/v4/users/logout";

#[test]
fn a_hung_sign_in_holds_up_neither_the_next_one_nor_its_events() {
    let (hung, go, asked) = slow();
    let (cmds, rx) = start();
    cmds.send(login(&hung, ATTEMPT - 1)).unwrap();
    until(&asked, "first sign-in", |a| a.ends_with("/users/me"));
    cmds.send(login(&scripted(|what, _| account(what)), ATTEMPT)).unwrap();
    let got = until(&rx, "session", |e| matches!(e, Evt::Session { .. }));
    let shown: Vec<_> = got.iter().filter(|e| matches!(e, Evt::Attempt(_) | Evt::Me(_) | Evt::Teams(_) | Evt::Err(_))).collect();
    assert!(matches!(shown[..], [Evt::Attempt(a), Evt::Attempt(ATTEMPT), Evt::Me(_), Evt::Teams(_)] if *a == ATTEMPT - 1));
    // the first one goes on: its session, which nobody will use, is ended, and the window hears nothing of it
    drop(go);
    until(&asked, "sign-out of the unused session", |a| a == LOGOUT);
    assert!(!rx.try_iter().any(|e| matches!(e, Evt::Attempt(_) | Evt::Me(_) | Evt::Teams(_) | Evt::Err(_))));
}

#[test]
fn a_sign_in_that_is_given_up_or_signed_out_of_leaves_no_session() {
    for (end, resumed) in [(Cmd::Abandon, false), (Cmd::Logout, false), (Cmd::Abandon, true), (Cmd::Logout, true)] {
        let revoked = !resumed || matches!(end, Cmd::Logout); // (a resumed session stays valid for the next start)
        let (base, go, asked) = slow();
        let (cmds, rx) = start();
        cmds.send(if resumed { Cmd::Resume { url: base, token: "t".into(), pat: false, attempt: ATTEMPT, offline: false } } else { login(&base, ATTEMPT) }).unwrap();
        until(&asked, "sign-in", |a| a.ends_with("/users/me"));
        cmds.send(end).unwrap();
        cmds.send(Cmd::Favs).unwrap(); // needs a session
        drop(go);
        until(&rx, "refusal", |e| matches!(e, Evt::Err(e) if e == "not logged in"));
        let mut seen = Vec::new();
        while let Ok(a) = asked.recv_timeout(Duration::from_millis(500)) {
            seen.push(a);
        }
        assert_eq!(seen.iter().filter(|a| *a == LOGOUT).count(), usize::from(revoked), "resumed: {resumed}, {seen:?}");
    }
}

/// A worker signed in to `base`.
fn on(base: &str) -> (Sender<Cmd>, Receiver<Evt>) {
    let (cmds, rx) = start();
    cmds.send(Cmd::Resume { url: base.into(), token: "t".into(), pat: false, attempt: ATTEMPT, offline: false }).unwrap();
    until(&rx, "session", |e| matches!(e, Evt::Session { .. }));
    (cmds, rx)
}

/// Spec 079. Without a copy to show the sign-in fails as always; with one the session starts, and the account comes when it is asked for.
#[test]
fn an_unreachable_server_starts_a_session_only_when_there_is_a_copy_to_read() {
    let up = Arc::new(AtomicBool::new(false));
    let there = up.clone();
    let base = crate::testhttp::serve(usize::MAX, move |r| {
        let list = r.line.contains("/teams") || r.line.contains("/preferences");
        crate::testhttp::answer(if there.load(Ordering::Relaxed) { 200 } else { 503 }, if r.line.ends_with("/users/me") { r#"{"id":"u1","username":"tj"}"# } else if list { "[]" } else { "{}" })
    });
    for offline in [false, true] {
        let (cmds, rx) = start();
        cmds.send(Cmd::Resume { url: base.clone(), token: "t".into(), pat: false, attempt: ATTEMPT, offline }).unwrap();
        until(&rx, "answer", |e| if offline { matches!(e, Evt::Offline { url, .. } if *url == base) } else { matches!(e, Evt::ResumeFailed { unreachable: true, .. }) });
        if offline {
            up.store(true, Ordering::Relaxed);
            cmds.send(Cmd::Account).unwrap();
            until(&rx, "me", |e| matches!(e, Evt::Me(m) if m.id == "u1"));
            until(&rx, "teams", |e| matches!(e, Evt::Teams(_)));
        }
    }
}

fn say(n: u64) -> Cmd {
    let pending_id = format!("me:{}:{n}", jiff::Timestamp::now().as_millisecond());
    Cmd::Send { channel: "c1".into(), root: String::new(), msg: n.to_string(), files: vec![], opts: Default::default(), pending_id, send_id: n }
}

/// `account`, and posts come back as they were sent.
fn echo(what: &str, body: &str) -> Option<String> {
    if what != "POST /api/v4/posts" {
        return account(what);
    }
    let mut post: serde_json::Value = serde_json::from_str(body).unwrap();
    (post["id"], post["user_id"]) = (post["message"].clone(), "me".into());
    Some(reply("201 Created", 0, &post.to_string()))
}

#[test]
fn nothing_is_sent_once_the_user_signed_out() {
    for end in [Cmd::Logout, Cmd::Abandon] {
        let (tx, asked) = channel();
        let base = scripted(move |what, _| {
            let _ = tx.send(what.to_string());
            if what == "POST /api/v4/posts" { None } else { account(what) } // the answer to a message is lost
        });
        let (cmds, rx) = on(&base);
        cmds.send(say(1)).unwrap();
        until(&asked, "first try", |a| a == "POST /api/v4/posts");
        cmds.send(say(2)).unwrap();
        cmds.send(end).unwrap();
        cmds.send(Cmd::Favs).unwrap(); // (what was read ahead is still done, in order)
        let got = until(&rx, "refusal", |e| matches!(e, Evt::Err(e) if e == "not logged in"));
        let failed: Vec<u64> = got.iter().filter_map(|e| if let Evt::SendFailed { send_id, .. } = e { Some(*send_id) } else { None }).collect();
        assert_eq!(failed, [1, 2]);
        assert!(!asked.try_iter().any(|a| a == "POST /api/v4/posts"));
    }
}

#[test]
fn signing_out_during_a_sign_in_that_was_already_given_up_ends_its_session_once() {
    let (base, go, asked) = slow();
    let (cmds, rx) = start();
    cmds.send(login(&base, 0)).unwrap();
    until(&asked, "sign-in", |a| a.ends_with("/users/me"));
    set_gen(1); // (the other tests' attempts are never stale)
    cmds.send(Cmd::Logout).unwrap();
    cmds.send(Cmd::Favs).unwrap();
    drop(go);
    until(&rx, "refusal", |e| matches!(e, Evt::Err(e) if e == "not logged in"));
    let mut seen = Vec::new();
    while let Ok(a) = asked.recv_timeout(Duration::from_millis(500)) {
        seen.push(a);
    }
    assert_eq!(seen, [LOGOUT], "and it asks for nothing more");
}

#[test]
fn the_threads_of_a_session_end_with_it() {
    let ((out, _rx), mut sess) = (out(), None);
    let client = Client::from_token(&scripted(|what, _| account(what)), "t").unwrap();
    let me = client.me().unwrap();
    install(SignedIn { client, pat: false, fresh: false, account: Ok(Account { me, teams: vec![], order: None, caps: Default::default() }) }, &mut sess, &out);
    let pool = Arc::downgrade(&sess.as_ref().unwrap().pool.shared); // (each thread holds one)
    assert!(pool.strong_count() > POOL_THREADS);
    stop_session(&mut sess, false);
    let started = Instant::now();
    while pool.strong_count() > 0 {
        assert!(started.elapsed() < Duration::from_secs(10), "{} threads are left", pool.strong_count());
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_hung_page_of_messages_names_or_scheduled_list_holds_up_no_message() {
    let ((go, wait), (tx, asked)) = (channel::<()>(), channel());
    let wait = Mutex::new(wait);
    let base = scripted(move |what, body| {
        if what.contains("before=") || what.contains("after=") || what.ends_with("/users/ids") || what.contains("/posts/scheduled") {
            tx.send(()).unwrap();
            let _ = wait.lock().unwrap().recv();
        }
        echo(what, body)
    });
    let (cmds, rx) = on(&base);
    let hung = |n| (0..n).for_each(|_| asked.recv_timeout(Duration::from_secs(10)).expect("a request"));
    // first, and alone: names take only a shared thread, and the four others may hold all of those (until they give up, after `SILENCE`)
    cmds.send(Cmd::Users(vec!["u1".into()])).unwrap();
    hung(1);
    cmds.send(Cmd::Older { channel: "c1".into(), before: "p1".into() }).unwrap();
    cmds.send(Cmd::Around { channel: "c1".into(), post: "p1".into() }).unwrap();
    cmds.send(Cmd::Newer { channel: "c1".into(), after: "p1".into() }).unwrap();
    cmds.send(Cmd::Sched(Op::List { team: "t1".into() })).unwrap();
    hung(4);
    (1..=3).for_each(|n| cmds.send(say(n)).unwrap());
    let answer = |e: &Evt| matches!(e, Evt::Sched(_) | Evt::Older(..) | Evt::OlderFailed(..) | Evt::Around { .. } | Evt::Newer { .. } | Evt::Names(_) | Evt::NamesFailed(_));
    let got = until(&rx, "messages", |e| matches!(e, Evt::Posted(_, 3)));
    assert!(!got.iter().any(answer), "a message waited until a hung request gave up");
    let sent: Vec<u64> = got.iter().filter_map(|e| if let Evt::Posted(_, n) = e { Some(*n) } else { None }).collect();
    assert_eq!(sent, [1, 2, 3], "and they stay in order");
    drop(go);
    let mut left = 5;
    until(&rx, "pages, names and list", |e| { left -= usize::from(answer(e)); left == 0 });
}

#[test]
fn a_hung_server_delays_nothing_of_the_next_one() {
    let calls = || {
        let two = vec!["u1".into(), "u2".into()];
        let complete = |seq| Cmd::Complete { seq, kind: complete::Kind::Mention, team: "t1".into(), channel: "c1".into(), prefix: "a".into() };
        [Cmd::Typing("c1".into(), String::new()), Cmd::Statuses(two), Cmd::SaveRecent("me".into(), "[]".into()), complete(1), complete(2), Cmd::Favs, Cmd::Flags]
    };
    // a server that tells of each such request; `wait`: and never answers it
    let server = |wait: Option<Receiver<()>>| {
        let (tx, asked) = channel();
        let wait = wait.map(Mutex::new);
        let base = scripted(move |what, body| {
            if ["typing", "status/ids", "autocomplete", "preferences"].iter().any(|w| what.contains(w)) && !what.contains("teams_order") {
                let _ = tx.send(what.to_string());
                let _ = wait.as_ref().map(|w| w.lock().unwrap().recv());
            }
            echo(what, body)
        });
        (base, asked)
    };
    let (_go, wait) = channel();
    let ((hung, stuck), (fine, asked)) = (server(Some(wait)), server(None));
    let (cmds, rx) = on(&hung);
    calls().into_iter().for_each(|c| cmds.send(c).unwrap());
    (POOL_KEPT..POOL_THREADS).for_each(|_| drop(stuck.recv_timeout(Duration::from_secs(10)).expect("a request on every shared thread"))); // (the kept ones may be free)
    cmds.send(Cmd::Abandon).unwrap();
    cmds.send(Cmd::Resume { url: fine, token: "t".into(), pat: false, attempt: ATTEMPT, offline: false }).unwrap();
    until(&rx, "session", |e| matches!(e, Evt::Session { .. }));
    calls().into_iter().for_each(|c| cmds.send(c).unwrap());
    let got: Vec<String> = calls().iter().map(|_| asked.recv_timeout(Duration::from_secs(5)).expect("a request that waited for the old server")).collect();
    assert_eq!(got.iter().filter(|w| w.contains("autocomplete")).count(), 2, "{got:?}");
}

/// Burn-on-read switched on while signed in: known before the list whose gaps it explains.
#[test]
fn a_draft_list_comes_after_the_burn_on_read_setting() {
    let base = scripted(|what, body| if what.contains("/config/client") { Some(reply("200 OK", 0, r#"{"EnableBurnOnRead":"true","FeatureFlagBurnOnRead":"true","BurnOnReadDurationSeconds":"600"}"#)) } else { echo(what, body) });
    let (cmds, rx) = on(&base);
    cmds.send(Cmd::DraftsFetch("t1".into())).unwrap();
    let got = until(&rx, "drafts", |e| matches!(e, Evt::DraftsFetched { .. }));
    // somewhere before the list: an event of another request may come between them
    assert!(got.iter().any(|e| matches!(e, Evt::BurnOffered(true, 600))));
    // a setting that cannot be read gives no list
    let base = scripted(|what, body| if what.contains("/config/client") { Some(reply("500 Internal Server Error", 0, "{}")) } else { echo(what, body) });
    let (cmds, rx) = on(&base);
    cmds.send(Cmd::DraftsFetch("t1".into())).unwrap();
    let got = until(&rx, "drafts", |e| matches!(e, Evt::DraftsFetched { .. }));
    assert!(got.iter().any(|e| matches!(e, Evt::DraftsFetched { result: Err(_), .. })));
}

#[test]
fn only_a_session_mattermost_calls_over_is_forgotten() {
    for (answer, over) in [(OVER, true), (MFA, false), (GATEWAY, false)] {
        for pat in [false, true] {
            let (base, _conns) = fake(channel().0, move |p| p.starts_with("/users/me").then_some(answer));
            let ((tx, cmds), (evts, rx)) = (channel(), sync_channel(64));
            tx.send(Cmd::Resume { url: base, token: "t".into(), pat, attempt: 0, offline: false }).unwrap();
            drop(tx);
            worker(cmds, Out(evts, egui::Context::default(), None));
            let failed = rx.try_iter().find_map(|e| if let Evt::ResumeFailed { expired, error, .. } = e { Some((expired, error)) } else { None });
            let (expired, error) = failed.expect("an answer");
            assert_eq!((expired, error.contains("without saying")), (over, !over), "{answer} {pat}");
        }
    }
}

#[test]
fn a_refused_background_job_is_a_hint_for_the_one_session_check() {
    for (answer, hint) in [(OVER, true), (GATEWAY, false)] {
        let (base, _conns) = fake(channel().0, move |p| p.contains("/preferences/").then_some(answer));
        let ((out, _rx), mut sess, client) = (out(), None, Client::from_token(&base, "t").unwrap());
        let me = client.me().unwrap();
        install(SignedIn { client, pat: false, fresh: false, account: Ok(Account { me, teams: vec![], order: None, caps: Default::default() }) }, &mut sess, &out);
        let s = sess.as_ref().unwrap();
        for run in [bg, bg_rest] {
            s.refused.store(false, Ordering::Relaxed);
            let (tx, rx) = channel();
            run(s, &out, Fail::Silent, Box::new(move |c: &Client, _: &Out| tx.send(c.favorite_ids().is_err()).unwrap()));
            assert!(rx.recv_timeout(Duration::from_secs(10)).unwrap());
            assert_eq!(s.refused.load(Ordering::Relaxed), hint);
        }
        s.stop.store(true, Ordering::Relaxed);
    }
}

#[test]
fn a_session_ends_only_when_mattermost_says_so_twice() {
    assert!(SESSION_CHECK[2] >= Duration::from_secs(30), "Mattermost says so too while its database fails");
    let [now, soon, gap, never] = [Duration::ZERO, Duration::from_millis(50), Duration::from_secs(1), Duration::from_secs(1000)];
    type Answers = [Option<&'static str>; 3]; // to the live connection, then the first question and the later ones (None: as usual)
    // `ask`: some request of the app is refused
    thread::scope(|all| for (name, [socket, first, later], ask, times, over) in [
        ("a request was refused", [None, Some(OVER), Some(OVER)], true, [now, never, gap], true),
        ("nobody does anything", [None, Some(OVER), Some(OVER)], false, [never, soon, gap], true),
        ("the connection is refused too", [Some(OVER), Some(OVER), Some(OVER)], false, [now, never, gap], true),
        ("said once", [None, Some(OVER), None], true, [now, never, gap], false),
        ("refused for another reason", [None, Some(MFA), Some(MFA)], true, [now, never, gap], false),
        ("a gateway refuses everything", [Some(GATEWAY); 3], true, [now, soon, gap], false),
        ("a gateway refuses the connection", [Some(GATEWAY), None, None], false, [now, soon, gap], false),
    ] as [(&'static str, Answers, bool, [Duration; 3], bool); 7] {
        all.spawn(move || {
            let asked = Arc::new(Mutex::new(Vec::new()));
            let seen = asked.clone();
            let (base, _conns) = fake(channel().0, move |p| match p {
                "/websocket" => socket,
                "/users/me/status" => {
                    let mut seen = seen.lock().unwrap();
                    seen.push(Instant::now());
                    if seen.len() == 1 { first } else { later }
                }
                "/users/status/ids" => Some(first.unwrap_or(OVER)),
                _ => None,
            });
            let (tx, rx) = sync_channel(4096);
            let (c, stop) = (Client::from_token(&base, "t").unwrap(), Arc::new(AtomicBool::new(false)));
            let live = thread::spawn({ let (c, stop) = (c.clone(), stop.clone()); move || live_events(c, &Out(tx, egui::Context::default(), None), stop, times) });
            // connected, or refused
            assert!(matches!(rx.recv_timeout(Duration::from_secs(20)), Ok(Evt::Retry(n)) if n == u32::from(socket.is_some())), "{name}");
            if ask {
                assert!(c.statuses(&["me".into()]).is_empty());
            }
            // (looked at every 2 s; refused, it tries again after 3 to 4.5 s)
            let mut ended = false;
            while !ended && let Ok(e) = rx.recv_timeout(Duration::from_secs(if over { 20 } else { 6 })) {
                ended = matches!(e, Evt::SessionEnded);
            }
            assert_eq!(ended, over, "{name}");
            let asked = asked.lock().unwrap().clone();
            if over {
                assert!(asked.len() == 2 && asked[0].elapsed() >= gap, "{name}: not twice, or too soon");
            } else {
                // its own answer is no reason to ask again
                assert!(times[1] != never || asked.len() == if later.is_some() { 1 } else { 2 }, "{name}: asked {} times", asked.len());
                assert!(!live.is_finished(), "{name}: it goes on");
                stop.store(true, Ordering::Relaxed);
            }
            live.join().unwrap();
        });
    });
}

#[test]
fn one_thread_runs_jobs_in_order() {
    let pool = Pool::new(1, 0, 16);
    let (tx, rx) = channel();
    for n in 0..10 {
        let tx = tx.clone();
        assert!(pool.submit(Lane::Asked, task(move || tx.send(n).unwrap()), task(|| {})));
    }
    let got: Vec<i32> = (0..10).map(|_| rx.recv_timeout(Duration::from_secs(5)).unwrap()).collect();
    assert_eq!(got, (0..10).collect::<Vec<_>>());
}

#[test]
fn what_someone_waits_for_goes_first_and_never_finds_every_thread_taken() {
    let ((go, hold), (tx, rx)) = (channel::<()>(), channel());
    let hold = Arc::new(Mutex::new(hold));
    let pool = Pool::new(3, 1, 8);
    let hung = |lane| {
        let (tx, hold) = (tx.clone(), hold.clone());
        assert!(pool.submit(lane, task(move || { tx.send(0).unwrap(); let _ = lock(&hold).recv(); }), task(|| {})));
    };
    let say = |lane, n| { let tx = tx.clone(); assert!(pool.submit(lane, task(move || tx.send(n).unwrap()), task(|| {}))); };
    let next = || rx.recv_timeout(Duration::from_secs(5)).expect("a free thread");
    (0..4).for_each(|_| hung(Lane::Rest)); // two run, two wait
    assert_eq!([next(), next()], [0, 0]);
    say(Lane::Asked, 1);
    assert_eq!(next(), 1, "one thread is kept");
    hung(Lane::Asked);
    assert_eq!(next(), 0);
    say(Lane::Rest, 3);
    say(Lane::Asked, 2);
    go.send(()).unwrap(); // whichever thread is free first
    assert_eq!(next(), 2, "before what waited longer");
}

/// Run by hand (bead mtl-kom4): how long a click waits behind 250 look-ups of 50 ms, in one queue as before and in its own lane.
#[test]
#[ignore = "a measurement"]
fn perf_pool_wait() {
    for (name, kept, lane) in [("one queue", 0, Lane::Rest), ("own lane", POOL_KEPT, Lane::Asked)] {
        let mut waits: Vec<Duration> = (0..5).map(|_| {
            let pool = Pool::new(POOL_THREADS, kept, POOL_QUEUE);
            (0..250).for_each(|_| assert!(pool.submit(Lane::Rest, task(|| thread::sleep(Duration::from_millis(50))), task(|| {}))));
            let ((tx, rx), asked) = (channel(), Instant::now());
            assert!(pool.submit(lane, task(move || tx.send(asked.elapsed()).unwrap()), task(|| {})));
            rx.recv().unwrap()
        }).collect();
        waits.sort();
        eprintln!("{name}: median {:?}, worst {:?}", waits[2], waits[4]);
    }
}

#[test]
fn never_more_jobs_at_once_than_threads() {
    let pool = Pool::new(3, 0, 64);
    let (now, peak, done) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    for _ in 0..20 {
        let (now, peak, done) = (now.clone(), peak.clone(), done.clone());
        assert!(pool.submit(
            Lane::Asked,
            task(move || {
                peak.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(5));
                now.fetch_sub(1, Ordering::SeqCst);
                done.fetch_add(1, Ordering::SeqCst);
            }),
            task(|| {}),
        ));
    }
    while done.load(Ordering::SeqCst) < 20 {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(peak.load(Ordering::SeqCst) <= 3);
}

#[test]
fn a_panic_is_reported_and_the_pool_lives_on() {
    let pool = Pool::new(1, 0, 4);
    let (tx, rx) = channel();
    let t2 = tx.clone();
    assert!(pool.submit(Lane::Asked, task(|| panic!("boom")), task(move || t2.send("panicked").unwrap())));
    assert!(pool.submit(Lane::Asked, task(move || tx.send("next job ran").unwrap()), task(|| {})));
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), "panicked");
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), "next job ran");
}

fn out() -> (Out, Receiver<Evt>) {
    let (tx, rx) = sync_channel(EVT_QUEUE);
    (Out(tx, egui::Context::default(), None), rx)
}

/// A panic in a decoder or a job is caught (`catch_unwind`): with `panic = "abort"` it would end the app instead.
#[test]
fn the_release_profile_keeps_unwinding() {
    let release = include_str!("../../Cargo.toml").split("[profile.release]").nth(1).unwrap();
    assert!(release.split("\n[").next().unwrap().lines().any(|l| l.starts_with("panic = \"unwind\"")));
}

#[test]
fn an_update_check_while_one_runs_is_answered() {
    let (o, rx) = out();
    UPDATE_CHECK.store(true, Ordering::SeqCst); // one started before a server switch
    check_for_updates(&o, true, String::new());
    UPDATE_CHECK.store(false, Ordering::SeqCst);
    assert!(matches!(rx.try_recv(), Ok(Evt::Update { manual: true, result: Err(_) })));
}

#[test]
fn a_full_event_queue_drops_typing_but_never_blocks_on_it() {
    let (tx, rx) = sync_channel(1);
    let o = Out(tx, egui::Context::default(), None);
    o.send(Evt::Err("real".into()));
    o.send(Evt::Typing("c".into(), "u".into(), std::time::Instant::now())); // would block forever if it waited
    o.send(Evt::Statuses(vec![("u".into(), "away".into(), None)]));
    assert!(matches!(rx.try_recv(), Ok(Evt::Err(_))));
    assert!(rx.try_recv().is_err(), "the low-value events were dropped");
    assert!(low_value(&Evt::Typing(String::new(), String::new(), std::time::Instant::now())));
    assert!(!low_value(&Evt::Statuses(vec![])) && !low_value(&Evt::Err(String::new())));
}

#[test]
fn a_full_event_queue_holds_an_answer_back_until_there_is_room_or_the_session_ends() {
    let (tx, rx) = sync_channel(1);
    let stop = Arc::new(AtomicBool::new(false));
    let o = Out(tx, egui::Context::default(), None).gated(&stop);
    let send = |text: &'static str| { let o = o.clone(); thread::spawn(move || o.send(Evt::Err(text.into()))) };
    send("one").join().unwrap();
    let two = send("two");
    thread::sleep(FULL_LOOK * 3);
    assert!(!two.is_finished(), "nothing is lost");
    assert!(matches!(rx.recv(), Ok(Evt::Err(e)) if e == "one"));
    assert!(matches!(rx.recv_timeout(Duration::from_secs(5)), Ok(Evt::Err(e)) if e == "two"));
    two.join().unwrap();
    send("three").join().unwrap();
    let four = send("four");
    stop.store(true, Ordering::Relaxed);
    let started = Instant::now();
    while !four.is_finished() {
        assert!(started.elapsed() < Duration::from_secs(5), "it waits for ever");
        thread::sleep(FULL_LOOK);
    }
}

#[test]
fn a_window_that_does_not_listen_loses_live_events_and_is_told_to_read_everything_again() {
    let (base, conns) = fake(channel().0, |_| None);
    let (tx, rx) = sync_channel(3);
    let (c, stop) = (Client::from_token(&base, "t").unwrap(), Arc::new(AtomicBool::new(false)));
    let live = thread::spawn({ let stop = stop.clone(); move || live_events(c, &Out(tx, egui::Context::default(), None), stop, SESSION_CHECK) });
    let mut ws = conns.recv_timeout(Duration::from_secs(10)).unwrap();
    let mut deleted = |n: usize| {
        let post = serde_json::json!({"id": format!("p{n}"), "user_id": "u", "channel_id": "c", "message": ""}).to_string();
        ws.send(tungstenite::Message::text(serde_json::json!({"event": "post_deleted", "data": {"post": post}}).to_string())).unwrap();
    };
    (0..20).for_each(&mut deleted);
    thread::sleep(LIVE_WAIT + Duration::from_secs(1)); // (it waits once, not for each)
    let before = until(&rx, "end of the gap", |e| matches!(e, Evt::Resync));
    assert!(matches!(&before[..4], [Evt::Retry(0), Evt::PostDeleted(a, _), Evt::PostDeleted(b, _), Evt::Retry(1)] if a == "p0" && b == "p1"));
    // the gap is told before anything newer; it counts as a drop, so that the deleted posts are asked for until they are known
    assert!(!before[4..].iter().any(|e| matches!(e, Evt::PostDeleted(..))));
    deleted(20);
    let after = until(&rx, "newer event", |e| matches!(e, Evt::PostDeleted(..)));
    assert!(matches!(after.last(), Some(Evt::PostDeleted(p, _)) if p == "p20"));
    assert!(matches!(after[after.len() - 2], Evt::Retry(0)), "the banner goes");
    stop.store(true, Ordering::Relaxed);
    live.join().unwrap();
}

#[test]
fn a_send_without_a_session_is_answered_and_gives_its_text_back() {
    let (o, rx) = out();
    let (tx, crx) = std::sync::mpsc::channel();
    tx.send(Cmd::Send { channel: "c".into(), root: String::new(), msg: "text".into(), files: vec![], opts: Default::default(), pending_id: String::new(), send_id: 7 }).unwrap();
    drop(tx);
    worker(crx, o);
    assert!(matches!(rx.try_recv(), Ok(Evt::SendFailed { send_id: 7, msg, .. }) if msg == "text"));
}

fn pin_fail(id: &str) -> Fail {
    let id = id.to_string();
    fail!(id; |e| Evt::PinResult { id, pin: true, error: Some(e) })
}

#[test]
fn a_panicking_job_gives_its_failure_event_and_a_silent_one_nothing() {
    let pool = Pool::new(1, 0, 4);
    let (out, rx) = out();
    submit(&pool, Lane::Asked, &out, pin_fail("p1"), Box::new(|| panic!("boom")));
    submit(&pool, Lane::Asked, &out, Fail::Silent, Box::new(|| panic!("boom")));
    let (done_tx, done_rx) = channel();
    assert!(pool.submit(Lane::Asked, Box::new(move || done_tx.send(()).unwrap()), task(|| {}))); // runs after both
    done_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(matches!(rx.try_recv(), Ok(Evt::PinResult { id, error: Some(e), .. }) if id == "p1" && e == PANICKED));
    assert!(rx.try_recv().is_err());
}

#[test]
fn a_full_queue_gives_the_same_failure_event() {
    let pool = Pool::new(1, 0, 1);
    let (out, rx) = out();
    let (hold_tx, hold_rx) = channel::<()>();
    let (started_tx, started_rx) = channel();
    submit(&pool, Lane::Asked, &out, Fail::Silent, Box::new(move || { started_tx.send(()).unwrap(); let _ = hold_rx.recv(); }));
    started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    submit(&pool, Lane::Asked, &out, Fail::Silent, Box::new(|| {})); // takes the one place in the queue
    submit(&pool, Lane::Asked, &out, pin_fail("p2"), Box::new(|| {}));
    submit(&pool, Lane::Asked, &out, Fail::Silent, Box::new(|| {})); // refused, but silent
    assert!(matches!(rx.try_recv(), Ok(Evt::PinResult { id, error: Some(e), .. }) if id == "p2" && e == QUEUE_FULL));
    assert!(rx.try_recv().is_err());
    drop(hold_tx);
}

#[test]
fn a_kind_is_free_again_after_a_panic_a_refusal_and_a_normal_end() {
    static K: AtomicBool = AtomicBool::new(false);
    let pool = Pool::new(1, 0, 2);
    let (out, _rx) = out();
    let (go_tx, go_rx) = channel::<()>();
    let (done_tx, done_rx) = channel();
    let t = once(&K, task(|| panic!("boom"))).unwrap();
    assert!(once(&K, task(|| {})).is_none()); // one is waiting: the second is dropped
    submit(&pool, Lane::Asked, &out, Fail::Silent, t);
    assert!(pool.submit(Lane::Asked, task(move || done_tx.send(()).unwrap()), task(|| {})));
    done_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(!K.load(Ordering::SeqCst)); // freed by the panic
    // refused: the one thread is held, the queue (2) is full
    let (started_tx, started_rx) = channel();
    submit(&pool, Lane::Asked, &out, Fail::Silent, task(move || { started_tx.send(()).unwrap(); let _ = go_rx.recv(); }));
    started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    submit(&pool, Lane::Asked, &out, Fail::Silent, task(|| {}));
    submit(&pool, Lane::Asked, &out, Fail::Silent, task(|| {}));
    submit(&pool, Lane::Asked, &out, Fail::Silent, once(&K, task(|| {})).unwrap());
    assert!(!K.load(Ordering::SeqCst)); // freed by the refusal
    drop(go_tx);
}

#[test]
fn a_full_queue_refuses_instead_of_growing() {
    let pool = Pool::new(1, 0, 2);
    let (hold_tx, hold_rx) = channel::<()>();
    let (started_tx, started_rx) = channel();
    assert!(pool.submit(Lane::Asked, task(move || { started_tx.send(()).unwrap(); let _ = hold_rx.recv(); }), task(|| {})));
    started_rx.recv_timeout(Duration::from_secs(5)).unwrap(); // the one thread is busy; nothing leaves the queue now
    assert!(pool.submit(Lane::Asked, task(|| {}), task(|| {})));
    assert!(pool.submit(Lane::Asked, task(|| {}), task(|| {})));
    assert!(!pool.submit(Lane::Asked, task(|| {}), task(|| {})));
    drop(hold_tx);
}
