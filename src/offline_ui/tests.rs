// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

use super::*;
use offline::tests::{jobs, on_disk, other_app, place_for_copies, post};
use serde_json::json;
use std::sync::mpsc::Receiver;

const A: &str = "https://a.test";

/// Signed in on A with the switch on and an empty list, and what the app asks the worker.
fn app(name: &str) -> (App, std::path::PathBuf, Receiver<Cmd>) {
    let root = place_for_copies(name);
    let mut app = demo::app(&egui::Context::default(), "main");
    app.drain();
    (app.logged_in, app.login.stay, app.server, app.login.url) = (true, true, A.into(), A.into());
    app.settings.offline_copy = true;
    app.offline.user = app.my_id().to_string();
    let (tx, rx) = channel();
    app.tx = tx;
    app.unread.clear();
    (app, root, rx)
}

fn hear(app: &mut App, events: Vec<Evt>) {
    events.into_iter().for_each(|e| app.events.send(e));
    app.now += 10.0;
    app.drain();
    offline::run();
    // (the line of jobs is the process's: while another test's wait in it, changes wait for the next frame)
    let t = std::time::Instant::now();
    while app.offline.waits() && offline_key::state() != Key::Pending {
        assert!(t.elapsed().as_secs() < 20, "the changes were never written");
        app.drain();
        offline::run();
    }
}

fn page(channel: &str, n: std::ops::Range<i64>) -> Vec<Post> {
    n.map(|n| post(channel, &format!("{channel}-{n}"), 1000 + n, json!({}))).collect()
}

fn ids(app: &App) -> Vec<&str> {
    app.posts.iter().map(|p| p.id.as_str()).collect()
}

/// The two first channels of the demo, opened and loaded in this order.
fn visit_two(app: &mut App) -> (String, String) {
    let two: Vec<String> = app.channels.iter().filter(|c| c.kind == "O").take(2).map(|c| c.id.clone()).collect();
    for c in &two {
        app.open_channel(c.clone());
        hear(app, vec![Evt::Posts(c.clone(), page(c, 0..5))]);
    }
    (two[0].clone(), two[1].clone())
}

fn asked(rx: &Receiver<Cmd>) -> Vec<Cmd> {
    rx.try_iter().collect()
}

/// The app after a restart, with the settings file as it was left, and nothing but its saved sign-in.
fn restarted(old: &App) -> (App, Receiver<Cmd>) {
    let mut app = App::with_config(egui::Context::default(), Default::default(), old.config(A), false);
    app.login.stay = true; // (a test run keeps no sign-in)
    app.demo = Some(demo::Run::for_scene("main"));
    let (tx, rx) = channel();
    app.tx = tx;
    app.boot = boot::Boot::new(true);
    app.on_stored(Ok(Some(("token".into(), false))));
    let Some(Cmd::Resume { offline, attempt, .. }) = rx.try_iter().find(|c| matches!(c, Cmd::Resume { .. })) else { panic!("no sign-in") };
    assert_eq!(offline, app.has_copies());
    app.events.send(Evt::Attempt(attempt));
    (app, rx)
}

fn no_connection() -> Evt {
    Evt::Offline { url: A.into(), error: "no route".into() }
}

#[test]
fn nothing_is_written_unless_it_was_asked_for() {
    for case in ["switch", "stay", "no keychain", "token file", "refused", "not answered", "all on"] {
        let (mut app, root, _rx) = app("asked-for");
        match case {
            "switch" => app.settings.offline_copy = false,
            "stay" => app.login.stay = false,
            "no keychain" => offline::TEST.set(Some((root.clone(), store::Storage::Off))),
            "token file" => offline::TEST.set(Some((root.clone(), store::Storage::File))),
            "refused" => offline_key::TEST.set(Key::Refused),
            "not answered" => offline_key::TEST.set(Key::Pending),
            _ => {}
        }
        let (c, _) = visit_two(&mut app);
        app.drop_post(format!("{c}-1"), String::new());
        hear(&mut app, vec![]);
        app.finish_copies();
        offline::run();
        assert_eq!(on_disk(&root).is_empty(), case != "all on", "{case}");
        offline_key::TEST.set(Key::Ready);
    }
    assert!(!Settings::default().offline_copy, "off by default");
}

#[test]
fn what_was_deleted_before_the_keychain_answered_is_not_in_the_copy() {
    let (mut app, root, _rx) = app("late-key");
    let (_, c) = visit_two(&mut app);
    let gone = format!("text of {c}-1\"");
    assert!(on_disk(&root).contains(&gone));
    offline_key::TEST.set(Key::Pending);
    hear(&mut app, vec![Evt::PostDeleted(format!("{c}-1"), String::new())]);
    assert!(on_disk(&root).contains(&gone) && app.copies().is_none());
    offline_key::TEST.set(Key::Ready);
    hear(&mut app, vec![]);
    assert!(!on_disk(&root).contains(&gone) && on_disk(&root).contains(&format!("text of {c}-2")));
}

#[test]
fn a_channel_lost_before_the_keychain_answered_has_no_copy() {
    for how in ["event", "list", "quit", "quit, nothing lost", "refused"] {
        let (mut app, root, _rx) = app("lost-early");
        let (one, two) = visit_two(&mut app);
        let team = app.team_id().unwrap().to_string();
        offline_key::TEST.set(Key::Pending);
        match how {
            "quit, nothing lost" => {}
            "list" => {
                app.channels.iter_mut().filter(|c| c.kind == "O").for_each(|c| c.team_id = team.clone());
                let left: Vec<Channel> = app.channels.iter().filter(|c| c.id != one).cloned().collect();
                app.chan.server.clear();
                app.channels.retain(|c| c.id != one);
                hear(&mut app, vec![Evt::Channels(team, left)]);
            }
            _ => hear(&mut app, vec![Evt::ChannelsStale(None, None, Some(one.clone()), true)]),
        }
        let there = |c: &str| on_disk(&root).contains(&format!("c-{c}"));
        assert!(there(&one) && there(&two), "{how}: nothing can be done yet");
        match how {
            "quit" | "quit, nothing lost" => app.finish_copies(),
            "refused" => {
                offline_key::TEST.set(Key::Refused);
                hear(&mut app, vec![]);
            }
            _ => {
                offline_key::TEST.set(Key::Ready);
                hear(&mut app, vec![]);
            }
        }
        assert_eq!((there(&one), there(&two)), match how { "quit" | "refused" => (false, false), "quit, nothing lost" => (true, true), _ => (false, true) }, "{how}");
        offline_key::TEST.set(Key::Ready);
    }
}

#[test]
fn what_waits_for_the_key_is_bounded() {
    let many = |n: usize| (0..n).map(|n| format!("gone{n}")).collect::<HashSet<_>>();
    let (mut app, root, _rx) = app("bounded");
    visit_two(&mut app);
    offline_key::TEST.set(Key::Pending);
    app.copy_gone(&many(WAITING - 1));
    app.offline_tick();
    assert!(app.offline.changes.len() == WAITING - 1 && on_disk(&root).contains("text of"));
    app.copy_gone(&many(WAITING));
    app.offline_tick();
    assert!(!app.offline.waits() && !on_disk(&root).contains("text of"), "all go instead");
    // no key will come: nothing is remembered at all
    offline::TEST.set(Some((root, store::Storage::Off)));
    app.copy_gone(&many(3));
    app.offline_tick();
    assert!(!app.offline.waits());
    offline_key::TEST.set(Key::Ready);
}

#[test]
fn a_flood_of_removals_is_one_job() {
    let (mut app, root, _rx) = app("flood");
    let (one, two) = visit_two(&mut app);
    (0..WAITING - 2).for_each(|n| app.lose_copy(format!("c{n}")));
    app.lose_copy(one.clone());
    assert_eq!(jobs(&root), 0);
    app.push_changes();
    assert!(jobs(&root) <= 1); // (a thread of the pool may have taken it)
    hear(&mut app, vec![]);
    assert!(!on_disk(&root).contains(&format!("c-{one}")) && on_disk(&root).contains(&format!("c-{two}")));
    // too many to remember: all go, and nothing is written until the server's list
    app.lose_copy("more".into());
    assert!(app.offline.flooded && app.chan.owed && app.offline.lost.is_empty() && !on_disk(&root).contains("text of"));
    app.lose_copy("still more".into());
    assert!(app.offline.lost.is_empty());
    let live = |id: &str| Evt::PostedLive(post(&two, id, 2000, json!({})), "O".into());
    hear(&mut app, vec![live("late1")]);
    assert!(!on_disk(&root).contains("text of"));
    let (team, list) = (app.team_id().unwrap().to_string(), app.channels.clone());
    hear(&mut app, vec![Evt::Channels(team, list), live("late2")]);
    assert!(!app.offline.flooded && on_disk(&root).contains("late2"));
}

#[test]
fn what_is_lost_on_a_server_that_is_not_on_screen_leaves_its_copy() {
    for how in ["channel", "somebody else", "switch off", "team", "no key"] {
        let (mut app, root, _rx) = app("away-lost");
        let (one, two) = visit_two(&mut app);
        let me = app.my_id().to_string();
        let team = app.team_id().unwrap().to_string();
        app.servers.others = vec![store::Profile { server: A.into(), stay_signed_in: true, offline_user: me.clone(), ..Default::default() }];
        (app.server, app.login.url) = ("https://b.test".into(), "https://b.test".into());
        app.login.stay = false; // (the server on screen keeps none, the other still does)
        let lost = |user: Option<&str>, gone| Evt::ServerLost(A.into(), user.map(String::from), gone);
        let event = match how {
            "somebody else" => lost(Some("u9"), Gone::Channel(one.clone())),
            "team" => lost(Some(&me), Gone::Team(team.clone())),
            _ => lost(None, Gone::Channel(one.clone())),
        };
        app.settings.offline_copy = how != "switch off";
        if how == "no key" {
            offline_key::TEST.set(Key::Pending);
        }
        hear(&mut app, vec![event]);
        offline_key::TEST.set(Key::Ready);
        let there = |c: &str| on_disk(&root).contains(&format!("c-{c}"));
        let left = match how {
            "channel" => (false, true),
            "team" | "no key" => (false, false),
            _ => (true, true),
        };
        assert_eq!((there(&one), there(&two)), left, "{how}");
        assert!(app.offline.away.is_empty(), "{how}");
    }
}

#[test]
fn writes_wait_for_each_other() {
    let (mut app, root, _rx) = app("coalesced");
    let (_, c) = visit_two(&mut app);
    let before = on_disk(&root);
    for n in 20..40 {
        app.events.send(Evt::PostedLive(post(&c, &format!("live{n}"), 1000 + n, json!({})), "O".into()));
        app.now += 0.1;
        app.drain();
        offline::run();
    }
    assert_eq!(on_disk(&root), before, "not one write for each message");
    app.now += EVERY;
    app.drain();
    offline::run();
    assert!((20..40).all(|n| on_disk(&root).contains(&format!("live{n}"))));
}

#[test]
fn a_copy_shows_without_a_connection_and_the_servers_messages_take_its_place() {
    let (mut app, root, rx) = app("shown");
    let (one, two) = visit_two(&mut app);
    app.open_channel(one.clone());
    assert!(app.posts.is_empty() && app.copy_line().is_none(), "with a connection a channel loads as always");
    app.open_channel(two.clone());
    app.on_retry(1);
    app.open_channel(one.clone());
    assert_eq!(ids(&app).len(), 5);
    assert!(app.copy_line().unwrap().starts_with("Offline: saved copy from "));
    app.unread.insert(one.clone(), (2, 1));
    asked(&rx);
    app.last_notified.clear();

    // a copy is not saved again, and does nothing on its own
    let before = on_disk(&root);
    app.offline.dirty = true;
    hear(&mut app, vec![Evt::Retry(2)]);
    app.begin_edit(format!("{one}-1"), "x".into());
    assert!(app.edit.open.borrow().is_none());
    assert_eq!(on_disk(&root), before);
    assert!(app.unread.contains_key(&one) && app.last_notified.is_empty() && !asked(&rx).iter().any(|c| matches!(c, Cmd::Read(_))));

    // one was deleted meanwhile, also the newest, and one is new
    let now: Vec<Post> = page(&one, 0..7).into_iter().filter(|p| !p.id.ends_with("-2") && !p.id.ends_with("-4")).collect();
    hear(&mut app, vec![Evt::Retry(0), Evt::Resync]);
    assert!(!asked(&rx).iter().any(|c| matches!(c, Cmd::Read(_))), "not read before the messages are here");
    hear(&mut app, vec![Evt::Posts(one.clone(), now.clone())]);
    let want: Vec<String> = [0, 1, 3, 5, 6].iter().map(|n| format!("{one}-{n}")).collect();
    assert_eq!(ids(&app), want);
    assert!(app.copy_line().is_none() && !app.unread.contains_key(&one));
    let wants = asked(&rx);
    let read = wants.iter().position(|c| matches!(c, Cmd::Read(c) if *c == one));
    assert!(read.is_some() && read < wants.iter().rposition(|c| matches!(c, Cmd::Posts(c) if *c == one)), "read now, and the page once more after it");
    assert!(!on_disk(&root).contains(&format!("{one}-2\"")) && !on_disk(&root).contains(&format!("{one}-4\"")));
    hear(&mut app, vec![Evt::Posts(one, now)]);
    assert_eq!(ids(&app), want);
}

#[test]
fn the_view_stays_where_it_is_when_the_copy_goes() {
    // a copy longer than what is scrolled, and one scrolled to its very top
    for (to, wheels) in [(100, 15), (60, 80)] {
        copy_goes(to, wheels);
    }
}

fn copy_goes(to: i64, wheels: usize) {
    let (mut app, _root, _rx) = app("anchor");
    let ctx = app.ctx.clone();
    let c = app.channels.iter().find(|c| c.kind == "O").unwrap().id.clone();
    app.open_channel(c.clone());
    hear(&mut app, vec![Evt::Posts(c.clone(), page(&c, 20..to))]);
    app.on_retry(1);
    app.open_channel(c.clone());
    assert!(app.offline.channel.is_some());
    let mut time = 0.0;
    let mut draw = |app: &mut App, events: Vec<egui::Event>| {
        time += 0.1;
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 900.0));
        let mut out = ctx.run_ui(egui::RawInput { time: Some(time), screen_rect: Some(rect), events, ..Default::default() }, |ui| app.main_ui(ui));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some((t.galley.text().to_string(), t.pos.y)) } else { None }).filter(|(t, y)| t.starts_with("text of ") && *y > 150.0 && *y < 750.0).collect::<Vec<_>>()
    };
    for _ in 0..10 {
        draw(&mut app, vec![]);
    }
    for _ in 0..wheels {
        draw(&mut app, vec![egui::Event::PointerMoved(egui::pos2(800.0, 400.0)), egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, 30.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: Default::default() }]);
    }
    for _ in 0..10 {
        draw(&mut app, vec![]);
    }
    let before = draw(&mut app, vec![]);
    assert!(!before.is_empty() && !before.iter().any(|(t, _)| t.ends_with(&format!("-{}", to - 1))), "{before:?}");
    // older ones above it too: the copy began later than the server's page.
    let mut now = page(&c, 0..103);
    now[19].message = "a line\n".repeat(8);
    app.on_posts(now);
    assert!(app.offline.channel.is_none());
    for frame in 0..6 {
        let after = draw(&mut app, vec![]);
        for (text, y) in before.iter().filter(|b| b.1 > 200.0 && b.1 < 700.0) {
            let now = after.iter().find(|a| a.0 == *text).unwrap_or_else(|| panic!("frame {frame}: {text} left the view: {after:?}"));
            assert!((now.1 - y).abs() < 40.0, "frame {frame}: {text} jumped from {y} to {}", now.1); // (the amber line is gone: 32 points)
        }
    }
}

#[test]
fn older_messages_arriving_at_the_very_top_do_not_move_the_view() {
    let (mut app, _root, _rx) = app("top");
    let ctx = app.ctx.clone();
    let c = app.channels.iter().find(|c| c.kind == "O").unwrap().id.clone();
    app.open_channel(c.clone());
    hear(&mut app, vec![Evt::Posts(c.clone(), page(&c, 60..120))]);
    let mut time = 0.0;
    let mut draw = |app: &mut App, events: Vec<egui::Event>| {
        time += 0.1;
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 900.0));
        let mut out = ctx.run_ui(egui::RawInput { time: Some(time), screen_rect: Some(rect), events, ..Default::default() }, |ui| app.main_ui(ui));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some((t.galley.text().to_string(), t.pos.y)) } else { None }).filter(|(t, y)| t.starts_with("text of ") && *y > 50.0 && *y < 850.0).collect::<Vec<_>>()
    };
    for _ in 0..10 {
        draw(&mut app, vec![]);
    }
    for _ in 0..80 {
        draw(&mut app, vec![egui::Event::PointerMoved(egui::pos2(800.0, 400.0)), egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, 100.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: Default::default() }]);
    }
    for _ in 0..10 {
        draw(&mut app, vec![]);
    }
    let before = draw(&mut app, vec![]);
    assert!(before[0].0.ends_with("-60"), "at the very top: {before:?}");
    app.on_older(page(&c, 0..60));
    for frame in 0..6 {
        let now = draw(&mut app, vec![]);
        // (the oldest one held loses its day divider and header: the ones after it stay put)
        for (text, y) in &before[1..8] {
            let at = now.iter().find(|a| a.0 == *text).unwrap_or_else(|| panic!("frame {frame}: {text} left the view: {now:?}"));
            assert!((at.1 - y).abs() < 4.0, "frame {frame}: {text} moved from {y} to {}", at.1);
        }
    }
}

#[test]
fn a_thread_has_its_copy_too() {
    let (mut app, root, _rx) = app("thread");
    let (_, c) = visit_two(&mut app);
    let first = format!("{c}-1");
    let reply = |n: i64| post(&c, &format!("reply{n}"), 2000 + n, json!({"root_id": first}));
    let fetch = |posts| crate::api::ThreadFetch { posts, cut: false, newest_missing: false };
    app.open_thread(first.clone());
    let whole = vec![app.thread.as_ref().unwrap().posts[0].clone(), reply(1), reply(2)];
    hear(&mut app, vec![Evt::ThreadPosts(first.clone(), THREAD_CAP, fetch(whole.clone()))]);
    app.close_thread();
    app.on_retry(1);
    app.open_thread(first.clone());
    let held = |app: &App| app.thread.as_ref().unwrap().posts.iter().map(|p| p.id.clone()).collect::<Vec<_>>();
    assert_eq!(held(&app), [&first, "reply1", "reply2"]);
    assert!(app.copy_line().is_some());
    hear(&mut app, vec![Evt::ThreadPosts(first.clone(), THREAD_CAP, fetch(whole[..2].to_vec()))]);
    assert_eq!(held(&app), [&first, "reply1"]);
    assert!(app.copy_line().is_none());
    app.close_thread();
    app.open_thread(first);
    app.close_thread();
    hear(&mut app, vec![Evt::PostDeleted("reply1".into(), String::new())]);
    assert!(!on_disk(&root).contains("reply1"));
}

#[test]
fn deleted_burned_and_edited_messages_leave_the_copy_with_the_event() {
    let (mut app, root, _rx) = app("events");
    let (one, _) = visit_two(&mut app); // `one` is not open any more
    let secret = post(&one, "secret", 5000, json!({"type": "burn_on_read"}));
    let edited = post(&one, &format!("{one}-3"), 1003, json!({"message": "second thoughts", "edit_at": 6000}));
    hear(&mut app, vec![Evt::PostDeleted(format!("{one}-1"), String::new()), Evt::PostedLive(secret.clone(), "O".into()), Evt::PostEdited(edited), Evt::PostEdited(post(&one, "secret", 5000, json!({"type": "burn_on_read", "edit_at": 6000})))]);
    let all = on_disk(&root);
    assert!(!all.contains(&format!("{one}-1\"")) && !all.contains(&format!("text of {one}-3")) && all.contains("second thoughts"));
    // and in the open channel, while it is opened and when it burns
    app.open_channel(one.clone());
    hear(&mut app, vec![Evt::Posts(one.clone(), page(&one, 0..5).into_iter().chain([secret]).collect())]);
    assert!(ids(&app).contains(&"secret"));
    hear(&mut app, vec![Evt::PostDeleted("secret".into(), String::new()), Evt::PostDeleted(format!("{one}-0"), String::new())]);
    let all = on_disk(&root);
    assert!(!all.contains("secret") && !all.contains(&format!("{one}-0\"")) && all.contains(&format!("{one}-4\"")));
}

#[test]
fn a_channel_or_team_i_am_not_in_any_more_loses_its_copy() {
    let (mut app, root, _rx) = app("not-in");
    let (one, two) = visit_two(&mut app);
    app.forget_channel(&one); // I left it
    hear(&mut app, vec![]);
    assert!(!on_disk(&root).contains(&one) && on_disk(&root).contains(&two));
    let (one, two) = visit_two(&mut app);
    let team = app.team_id().unwrap().to_string();
    let rest: Vec<Channel> = app.channels.iter().filter(|c| c.id != one).cloned().collect();
    app.chan.server.clear(); // the first list after a start: what is missing in it was not known to be there
    app.channels.retain(|c| c.id != one);
    hear(&mut app, vec![Evt::Channels(team.clone(), rest)]);
    assert!(!on_disk(&root).contains(&one) && on_disk(&root).contains(&two));
    // left while it is open and has changed
    app.offline.dirty = true;
    app.channels.retain(|c| c.id != two);
    app.leave_current();
    app.forget_channel(&two);
    hear(&mut app, vec![]);
    assert!(!on_disk(&root).contains(&two));
    let (_, two) = visit_two(&mut app);
    app.channels.iter_mut().filter(|c| c.kind == "O").for_each(|c| c.team_id = team.clone());
    assert!(on_disk(&root).contains(&two));
    app.offline.dirty = true;
    let others: Vec<Team> = app.teams.iter().filter(|t| t.id != team).cloned().collect();
    app.on_teams_now(others, None);
    hear(&mut app, vec![]);
    assert!(!on_disk(&root).contains(&two));
}

#[test]
fn signing_out_and_removing_a_server_delete_and_switching_keeps() {
    for how in ["sign out", "ended", "refused", "other server", "removed", "ended there", "unreadable there", "switch off", "switched"] {
        let (mut app, root, _rx) = app("sign-out");
        visit_two(&mut app);
        let elsewhere = Place::new(&root, "https://b.test", "u1").unwrap();
        elsewhere.save(Open { entry: Entry { id: "cb".into(), team: String::new(), kind: "D".into(), name: "d".into(), title: "t".into() }, at: 1, names: Default::default(), posts: vec![], whole: false, replies: true, thread: None, username: "u".into(), confirmed: store::unix_now(), teams: vec![] });
        app.servers.others = vec![store::Profile { server: "https://b.test".into(), stay_signed_in: true, offline_user: "u1".into(), ..Default::default() }];
        app.offline.dirty = true; // (a write that waits)
        match how {
            "sign out" => {
                app.login.url = "a.test".into(); // (as it was typed)
                app.sign_out();
            }
            "ended" => app.on_session_ended(),
            "refused" => app.on_resume_failed(A.into(), "401".into(), true, false, false),
            "other server" => {
                app.servers.others.clear();
                app.settle_server(Config { server: A.into(), ..Default::default() }, "https://c.test");
            }
            "removed" => app.wipe_copies("https://b.test"), // (as `finish_remove` does: see its test)
            "ended there" => app.on_server_ended("https://b.test".into(), servers_live::SIGNED_OUT),
            "unreadable there" => app.on_server_ended("https://b.test".into(), "saved sign-in could not be read"),
            "switch off" => {
                let before = app.settings.clone();
                app.settings.offline_copy = false;
                app.offline_switched(&before);
            }
            _ => app.switch_server(servers::Act::Switch("https://b.test".into())),
        }
        app.drain();
        offline::run();
        let left = (offline::of_server(&root, A).exists(), elsewhere.index().is_some());
        let want = match how {
            "removed" | "ended there" => (true, false),
            "unreadable there" | "switched" => (true, true),
            "switch off" => (false, false),
            _ => (false, true),
        };
        assert_eq!(left, want, "{how}: {}", app.status);
        // the settings name nobody whose copy is to be gone, so the next start deletes what could not be deleted now
        let cfg = app.config(A);
        let named = |s: &str| (cfg.server == s && !cfg.offline_user.is_empty()) || cfg.others.iter().any(|p| p.server == s && !p.offline_user.is_empty());
        if how != "other server" && how != "switched" {
            assert_eq!((named(A), named("https://b.test")), want, "{how}");
        }
    }
}

#[test]
fn a_start_without_a_connection_shows_what_was_open_and_then_goes_on_as_usual() {
    let (mut old, _root, _rx) = app("start");
    let (one, two) = visit_two(&mut old);
    let team = old.team_id().unwrap().to_string();
    let (mut app, rx) = restarted(&old);
    app.events.send(no_connection());
    app.drain();
    assert!(app.logged_in && app.offline.unverified && !app.boot.splash());
    assert_eq!((app.current.as_ref(), app.posts.len(), app.team_id()), (Some(&two), 5, Some(team.as_str())));
    assert!(app.copy_line().is_some() && app.channels.iter().any(|c| c.id == one) && app.status.contains("Could not reach a.test"));
    assert!(app.unread.is_empty() && app.last_notified.is_empty() && !asked(&rx).iter().any(|c| matches!(c, Cmd::Read(_) | Cmd::Account)));

    // it is back: the account is read, then everything else, and the channel stays open
    hear(&mut app, vec![Evt::Retry(0), Evt::Resync]);
    assert!(matches!(&asked(&rx)[..], [Cmd::Account]));
    hear(&mut app, vec![Evt::Me(old.me.clone().unwrap()), Evt::Teams(old.teams.clone())]);
    assert!(!app.offline.unverified && app.missed.here.waiting.is_none());
    assert_eq!((app.current.as_ref(), app.posts.len()), (Some(&two), 5), "no jump");
    let wants = asked(&rx);
    assert!(wants.iter().any(|c| matches!(c, Cmd::Channels(t) if *t == team)) && wants.iter().any(|c| matches!(c, Cmd::Posts(c) if *c == two)) && wants.iter().any(|c| matches!(c, Cmd::CommandList(_))));
    // I was removed from `one` meanwhile
    let list: Vec<Channel> = old.channels.iter().filter(|c| c.id != one).cloned().collect();
    hear(&mut app, vec![Evt::Channels(team, list), Evt::Posts(two.clone(), page(&two, 1..6))]);
    assert!(!app.channels.iter().any(|c| c.id == one) && app.copy_line().is_none());
    assert_eq!(ids(&app), (1..6).map(|n| format!("{two}-{n}")).collect::<Vec<_>>());
}

#[test]
fn another_user_sees_nothing_of_the_copy() {
    let (mut old, root, _rx) = app("another");
    visit_two(&mut old);
    let mine = old.my_id().to_string();
    // the settings say who signed in last: nobody else's copy is looked at
    old.offline.user = "somebody".into();
    let (mut app, _rx) = restarted(&old);
    app.events.send(no_connection());
    app.drain();
    assert!(!app.logged_in && app.posts.is_empty() && app.channels.is_empty() && app.status.contains("Could not reach"));
    // the settings were changed, and the sign-in is somebody else's
    old.offline.user = mine;
    let (mut app, _rx) = restarted(&old);
    app.events.send(no_connection());
    app.drain();
    assert!(!app.posts.is_empty());
    app.events.send(Evt::Me(serde_json::from_value(json!({"id": "somebody", "username": "eve"})).unwrap()));
    app.events.send(Evt::Teams(old.teams.clone()));
    app.drain();
    assert!(!app.logged_in && app.posts.is_empty() && app.channels.is_empty() && app.names.is_empty());
    assert!(!offline::of_server(&root, A).exists());
    // somebody else signs in here
    visit_two(&mut old);
    assert!(offline::of_server(&root, A).exists());
    old.me = serde_json::from_value(json!({"id": "somebody", "username": "eve"})).ok();
    old.on_session(A.into(), "t".into(), |_, _, _| Ok(()));
    assert_eq!((on_disk(&root).contains("text of"), old.config(A).offline_user.as_str()), (false, "somebody"));
}

#[test]
fn a_channel_of_a_team_that_is_not_open_loses_its_copy_too() {
    for how in ["event", "event naming me", "list", "somebody else", "only changed", "one team"] {
        let (mut app, root, _rx) = app("other-team");
        let team = app.team_id().unwrap().to_string();
        app.channels.iter_mut().filter(|c| c.kind == "O").for_each(|c| c.team_id = team.clone());
        let (one, two) = visit_two(&mut app);
        let away = |id: &str| (id.to_string(), notifprefs::Away::join(vec![app.channels.iter().find(|c| c.id == id).unwrap().clone()], vec![serde_json::from_value(json!({"channel_id": id, "msg_count": 0, "mention_count": 0})).unwrap()]).remove(id).unwrap());
        let known = HashMap::from([away(&two)]);
        if how == "one team" {
            // every copy is of this team: its list is enough
            app.teams.retain(|t| t.id == team);
            app.team = 0;
            app.chan.server.clear();
            let left: Vec<Channel> = app.channels.iter().filter(|c| c.id != one).cloned().collect();
            app.channels.retain(|c| c.id != one);
            hear(&mut app, vec![Evt::Channels(team.clone(), left)]);
        } else {
            let i = app.teams.iter().position(|t| t.id != team).unwrap();
            app.select_team(i);
            let me = app.my_id().to_string();
            hear(&mut app, vec![match how {
                "event" => Evt::ChannelsStale(None, None, Some(one.clone()), true),
                "event naming me" => Evt::ChannelsStale(Some(me), None, Some(one.clone()), true),
                "only changed" => Evt::ChannelsStale(None, None, Some(one.clone()), false),
                "list" => Evt::Away(u64::MAX, Some(known)),
                _ => Evt::ChannelsStale(Some("somebody".into()), None, Some(one.clone()), true),
            }]);
        }
        assert_eq!((on_disk(&root).contains(&format!("c-{one}")), on_disk(&root).contains(&format!("c-{two}"))), (matches!(how, "somebody else" | "only changed"), true), "{how}");
    }
}

#[test]
fn a_channel_i_am_removed_from_is_not_written_again() {
    let (mut app, root, _rx) = app("removed-open");
    let (_, c) = visit_two(&mut app);
    let there = || on_disk(&root).contains(&format!("c-{c}")) || on_disk(&root).contains(&format!("text of {c}"));
    let live = |id: &str| Evt::PostedLive(post(&c, id, 2000, json!({})), "O".into());
    // a write waits (the last was just now) when I am removed from the channel on screen
    app.offline.saved_at = Some(app.now + 10.0);
    hear(&mut app, vec![live("late1")]);
    assert!(app.offline.dirty && there());
    app.offline.saved_at = None;
    let me = app.my_id().to_string();
    hear(&mut app, vec![Evt::ChannelsStale(Some(me), None, Some(c.clone()), true)]);
    assert!(!there() && app.channels.iter().any(|x| x.id == c), "still in the list, no longer on the disk");
    hear(&mut app, vec![live("late2")]);
    app.on_retry(1);
    app.offline.dirty = true;
    app.finish_copies();
    offline::run();
    assert!(!there());
    // added again: the server's list says so
    app.on_retry(0);
    let (team, list) = (app.team_id().unwrap().to_string(), app.channels.clone());
    hear(&mut app, vec![Evt::Channels(team, list), live("late3")]);
    assert!(there() && app.offline.lost.is_empty());
}

#[test]
fn a_deleted_message_is_not_shown_from_a_file_that_still_has_it() {
    let (mut app, _root, _rx) = app("not-yet");
    let (_, c) = visit_two(&mut app);
    let (first, second) = (format!("{c}-1"), format!("{c}-2"));
    app.copy_gone(&HashSet::from([first.clone()]));
    app.copy_edited(&post(&c, &second, 1002, json!({"edit_at": 5, "metadata": {"expire_at": 99}}))); // it burns now
    app.offline.changes.clear(); // (as if the work on the files had just begun)
    app.on_retry(1);
    app.open_channel(c);
    assert!(app.posts.len() == 3 && !ids(&app).contains(&first.as_str()) && !ids(&app).contains(&second.as_str()));
}

#[test]
fn a_deletion_that_waits_at_a_switch_of_servers_is_carried_out() {
    let (mut app, root, _rx) = app("switch-waiting");
    let (_, c) = visit_two(&mut app);
    app.servers.others = vec![store::Profile { server: "https://b.test".into(), ..Default::default() }];
    let (gone, text) = (format!("{c}-1"), format!("text of {c}-1\""));
    assert!(on_disk(&root).contains(&text));
    app.copy_gone(&HashSet::from([gone.clone()]));
    app.lose_copy("left-channel".into());
    app.switch_server(servers::Act::Switch("https://b.test".into()));
    assert!(app.server != A && app.offline.gone.contains(&gone), "switched, and it is not shown even before the files are done");
    assert!(app.offline.lost("left-channel") && !app.offline.flooded);
    // no `offline::run` here: the switch has seen to it
    let t = std::time::Instant::now();
    while on_disk(&root).contains(&text) {
        assert!(t.elapsed().as_secs() < 20, "never deleted");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(on_disk(&root).contains(&format!("text of {c}-2")));
}

#[test]
fn a_switch_of_servers_runs_what_waits_without_the_pool() {
    let (mut app, _root, _rx) = app("switch-thread");
    visit_two(&mut app);
    app.servers.others = vec![store::Profile { server: "https://b.test".into(), ..Default::default() }];
    // nothing to write at the switch, so the pool is not asked: only the switch's own thread can do this
    let (tx, done) = channel();
    offline::push(&app.copies().unwrap(), move |_| { let _ = tx.send(()); });
    app.switch_server(servers::Act::Switch("https://b.test".into()));
    assert!(done.recv_timeout(std::time::Duration::from_secs(20)).is_ok());
}

#[test]
fn a_page_before_the_account_is_known_deletes_no_copy() {
    let (mut old, root, _rx) = app("early-page");
    let (one, two) = visit_two(&mut old);
    let (mut app, _rx) = restarted(&old);
    app.events.send(no_connection());
    app.drain();
    assert!(app.offline.unverified && app.current.as_ref() == Some(&two));
    let both = || [&one, &two].map(|c| app_page(&old, c));
    hear(&mut app, vec![Evt::Retry(0), Evt::Posts(two.clone(), page(&two, 0..7))]);
    app.finish_copies();
    offline::run();
    assert_eq!(both(), [Some(5), Some(5)], "nothing written, nothing lost");
    hear(&mut app, vec![Evt::Me(old.me.clone().unwrap()), Evt::Teams(old.teams.clone())]);
    hear(&mut app, vec![Evt::Posts(two.clone(), page(&two, 0..7))]);
    assert_eq!(both(), [Some(5), Some(7)]);
    assert!(!on_disk(&root).is_empty());
}

/// How many messages the channel's copy has.
fn app_page(app: &App, channel: &str) -> Option<usize> {
    Some(app.copies()?.page(channel)?.posts.len())
}

#[test]
fn a_second_app_leaves_the_copies_of_the_first_alone() {
    let (mut first, root, _rx) = app("second-app");
    visit_two(&mut first);
    let (me, before) = (first.my_id().to_string(), on_disk(&root));
    let other = other_app(&root);
    // it signs in, and its settings go on naming me: the next start keeps the copies
    let (mut app, _rx) = restarted(&first);
    app.on_me(first.me.clone().unwrap());
    app.server = A.into();
    app.claim_copies(A);
    assert_eq!((on_disk(&root), app.offline.user.clone()), (before.clone(), me.clone()));
    assert!(app.copies().is_none() && !app.has_copies());
    let off = app.settings.clone();
    app.offline_switched(&Settings { offline_copy: false, ..off });
    assert_eq!((on_disk(&root), app.offline.user.clone()), (before.clone(), me.clone()));
    // also when it is to keep none itself
    app.login.stay = false;
    app.claim_copies(A);
    assert_eq!(on_disk(&root), before);
    app.login.stay = true;
    // the first has ended
    drop(other);
    let t = std::time::Instant::now();
    while app.copies().is_none() {
        assert!(t.elapsed().as_secs() < 20);
        thread::sleep(std::time::Duration::from_millis(5));
    }
    app.claim_copies(A);
    assert!(on_disk(&root).contains("text of") && app.offline.user == me);
    // not another app, but not allowed: nobody's copies stay
    app.login.stay = false;
    app.claim_copies(A);
    assert!(!on_disk(&root).contains("text of") && app.offline.user.is_empty());
}

#[test]
fn switching_on_says_when_there_is_no_place_for_the_key() {
    for (storage, says) in [(store::Storage::Keychain, false), (store::Storage::File, true), (store::Storage::Off, true)] {
        let (mut app, root, _rx) = app("on-says");
        offline::TEST.set(Some((root.clone(), storage)));
        app.login.stay = storage != store::Storage::Off; // (as the login form has it)
        let on = app.settings.clone();
        app.offline_switched(&Settings { offline_copy: false, ..on });
        assert_eq!(app.status.contains("keychain"), says, "{storage:?}: {}", app.status);
    }
}

#[test]
fn switching_off_takes_the_copy_off_the_screen() {
    let (mut app, root, _rx) = app("off-shown");
    let (other, c) = visit_two(&mut app);
    let first = format!("{c}-1");
    let replies = vec![app.posts[1].clone(), post(&c, "reply1", 2000, json!({"root_id": first}))];
    app.open_thread(first.clone());
    hear(&mut app, vec![Evt::ThreadPosts(first.clone(), THREAD_CAP, crate::api::ThreadFetch { posts: replies, ..Default::default() })]);
    app.on_retry(1);
    app.open_channel(other);
    app.open_channel(c);
    app.open_thread(first);
    assert!(app.offline.channel.is_some() && app.offline.thread.is_some());
    let before = app.settings.clone();
    app.settings.offline_copy = false;
    app.offline_switched(&before);
    assert!(app.posts.is_empty() && app.copy_line().is_none() && on_disk(&root).is_empty());
    assert!(app.thread.is_none(), "its first message is of the copy too");
}

#[test]
fn without_a_saved_sign_in_there_is_no_copy() {
    let (mut old, root, _rx) = app("no-sign-in");
    visit_two(&mut old);
    let mut app = App::with_config(egui::Context::default(), Default::default(), old.config(A), false);
    app.login.stay = true;
    app.boot = boot::Boot::new(true);
    app.on_stored(Ok(None));
    assert!(app.boot.phase() == boot::Phase::Login && on_disk(&root).is_empty() && app.offline.user.is_empty());
}

#[cfg(unix)]
#[test]
fn a_deletion_that_failed_at_sign_out_is_made_at_the_next_start() {
    let (mut app, root, _rx) = app("retry");
    visit_two(&mut app);
    let mode = |m| std::fs::set_permissions(offline::of_server(&root, A), std::os::unix::fs::PermissionsExt::from_mode(m)).unwrap();
    let file = app.config(A);
    mode(0o500);
    app.sign_out();
    mode(0o700);
    assert!(app.status.contains("could not be deleted") && offline::of_server(&root, A).exists(), "{}", app.status);
    // what is written then, whoever is signed in
    let written = app.name_nobody(A, || file).expect("the file names somebody");
    assert!(written.offline_user.is_empty() && written.server == A && written.settings.offline_copy);
    tidy(&Config { stay_signed_in: true, ..written }, || Ok(()));
    let t = std::time::Instant::now();
    while offline::of_server(&root, A).exists() {
        assert!(t.elapsed().as_secs() < 20, "still there");
        thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[cfg(unix)]
#[test]
fn a_deletion_that_failed_while_signed_in_is_said_once_and_left_to_the_next_start() {
    let (mut app, root, _rx) = app("retry-in");
    visit_two(&mut app);
    assert!(!app.config(A).offline_user.is_empty() && app.logged_in);
    let mode = |m| std::fs::set_permissions(offline::of_server(&root, A), std::os::unix::fs::PermissionsExt::from_mode(m)).unwrap();
    // what `wipe_copies` writes
    let me = app.offline.user.clone();
    let written = app.name_nobody(A, || panic!("signed in: not from the file")).expect("the settings named me");
    assert!(written.offline_user.is_empty() && written.server == A);
    app.offline.user = me;
    offline_key::TEST.set(Key::Pending);
    app.copy_gone(&HashSet::from(["gone".to_string()]));
    mode(0o500);
    app.finish_copies();
    assert!(app.status.contains("could not be deleted") && app.config(A).offline_user.is_empty(), "{}", app.status);
    offline_key::TEST.set(Key::Refused);
    app.status.clear();
    app.copy_gone(&HashSet::from(["gone2".to_string()]));
    app.offline_tick();
    assert!(app.status.is_empty() && !app.offline.waits(), "not said again: {}", app.status);
    mode(0o700);
    offline_key::TEST.set(Key::Ready);
}

#[test]
fn a_new_message_deletes_nothing_when_the_keychain_refused() {
    let (mut app, root, _rx) = app("refused-new");
    visit_two(&mut app);
    offline_key::TEST.set(Key::Refused);
    app.offline.dirty = true;
    app.offline_tick();
    assert!(!app.offline.dirty && on_disk(&root).contains("text of"), "(the start deletes them)");
    offline_key::TEST.set(Key::Ready);
}

#[test]
fn a_list_from_before_i_joined_does_not_delete_the_new_copy() {
    let (mut app, root, _rx) = app("list-first");
    let (_, c) = visit_two(&mut app);
    let old = c.clone();
    app.keep_copies(move |e| e.id != old); // a list without this channel still waits when it is written
    app.offline.dirty = true;
    app.save_copy();
    offline::run();
    assert!(!app.offline.waits() && on_disk(&root).contains(&format!("text of {c}")));
}

#[test]
fn a_copy_that_gets_too_old_goes_while_it_is_shown_and_answers_keep_it_young() {
    let (mut app, root, _rx) = app("too-old");
    let (_, c) = visit_two(&mut app);
    let old = |app: &App| {
        offline::push(&app.copies().unwrap(), |p| p.confirm(store::unix_now() - offline::MAX_AGE - 100));
        offline::run();
    };
    app.on_retry(1);
    app.open_channel(c.clone());
    assert!(app.offline.channel.is_some());
    old(&app);
    app.on_retry(2);
    offline::run();
    assert!(app.offline.channel.is_none() && app.posts.is_empty() && app.copy_line().is_none() && !on_disk(&root).contains("text of"));
    // the server's word is written down again after an hour, whatever it answers
    for answer in [|| Evt::Statuses(vec![("u2".into(), "away".into(), None)]), || Evt::Teams(demo::teams())] {
        visit_two(&mut app);
        app.offline.confirmed = store::unix_now() - 3700;
        offline::push(&app.copies().unwrap(), |p| p.confirm(store::unix_now() - 3700));
        hear(&mut app, vec![answer()]);
        assert!(app.offline.confirmed >= store::unix_now() - 5);
        assert!(app.copies().unwrap().index().unwrap().confirmed() >= store::unix_now() - 5);
    }
    app.offline.confirmed = 5;
    hear(&mut app, vec![Evt::Retry(3), Evt::Statuses(vec![])]);
    assert_eq!(app.offline.confirmed, 5, "these say nothing");
}

#[test]
fn nothing_is_fetched_for_a_message_of_a_copy() {
    let link = "https://www.youtube.com/watch?v=dQw4w9WgXcQ ![x](https://pic.test/a.png) https://x.com/a/status/12";
    for copy in [false, true] {
        let (mut app, _root, _rx) = app("fetch");
        let c = app.channels.iter().find(|c| c.kind == "O").unwrap().id.clone();
        app.open_channel(c.clone());
        hear(&mut app, vec![Evt::Posts(c.clone(), vec![post(&c, "p1", 1000, json!({"message": link}))])]);
        if copy {
            app.on_retry(1);
            app.open_channel(c);
            assert!(app.offline.channel.is_some());
        }
        let p = app.posts[0].clone();
        assert_eq!(p.saved_copy, copy);
        let ctx = app.ctx.clone();
        let mut text = String::new();
        for _ in 0..3 {
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 900.0));
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| app.main_ui(ui));
            out.textures_delta.clear();
            text = out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string() + "\n") } else { None }).collect();
        }
        // the video's card and the picture's button are what `embeds::draw` adds; the post on X is asked about there too
        assert_eq!(text.contains("Load image"), !copy, "{text}");
    }
}

#[test]
fn a_damaged_list_is_like_none() {
    let (mut old, root, _rx) = app("damaged");
    visit_two(&mut old);
    let dir = std::fs::read_dir(offline::of_server(&root, A)).unwrap().next().unwrap().unwrap().path();
    std::fs::write(dir.join("index.bin"), "{").unwrap();
    let (mut app, _rx) = restarted(&old);
    app.events.send(no_connection());
    app.drain();
    assert!(!app.logged_in && app.boot.phase() == boot::Phase::Login && app.status.contains("Could not reach"));
    offline::run();
    assert!(!dir.exists());
}

#[test]
fn the_start_deletes_what_should_not_be_there() {
    let root = place_for_copies("tidy");
    let servers = ["https://a.test", "https://b.test", "https://c.test", "https://gone.test"];
    let there = || servers.map(|s| offline::of_server(&root, s).exists());
    let start = |on: bool, key: Result<(), String>| {
        let readable = on && key.is_ok();
        for s in servers {
            Place::new(&root, s, "u1").unwrap().save(Open { entry: Entry { id: "c".into(), team: String::new(), kind: "D".into(), name: "d".into(), title: "t".into() }, at: 1, names: Default::default(), posts: vec![], whole: false, replies: true, thread: None, username: "u".into(), confirmed: store::unix_now(), teams: vec![] });
        }
        let other = |s: &str, stay| store::Profile { server: s.into(), stay_signed_in: stay, offline_user: "u1".into(), ..Default::default() };
        tidy(&Config { server: servers[0].into(), offline_user: "u1".into(), others: vec![other(servers[1], true), other(servers[2], false)], settings: Settings { offline_copy: on, ..Default::default() }, ..Default::default() }, move || key);
        let want = [readable, readable, false, false];
        let t = std::time::Instant::now();
        while there() != want {
            assert!(t.elapsed().as_secs() < 20, "{:?}", there());
            thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    start(true, Ok(()));
    start(false, Ok(()));
    start(true, Err("the keychain said no".into()));
}

/// (As `testserver::offline` has it, whose app is behind a cut connection.)
#[test]
fn a_start_whose_settings_name_somebody_else_deletes_the_first_users_copy() {
    let (mut old, root, _rx) = app("tidy-other");
    visit_two(&mut old);
    let me = old.my_id().to_string();
    assert!(on_disk(&root).contains(&me));
    tidy(&Config { offline_user: "somebody".into(), ..old.config(A) }, || Ok(()));
    let t = std::time::Instant::now();
    while on_disk(&root).contains(&me) {
        assert!(t.elapsed().as_secs() < 20, "still there");
        thread::sleep(std::time::Duration::from_millis(5));
    }
    // the server's own folder may stay, empty: the settings name somebody there
    assert!(!on_disk(&root).contains(".bin") && !on_disk(&root).contains("text of"));
}

#[test]
fn a_start_with_the_switch_off_deletes_the_key_if_it_can() {
    let root = place_for_copies("tidy-key");
    let asked = |storage| {
        offline::TEST.set(Some((root.clone(), storage)));
        let (tx, rx) = std::sync::mpsc::channel();
        tidy(&Config::default(), move || tx.send(()).map_err(|e| e.to_string()));
        rx.recv().is_ok() // (an error: the thread ended without asking)
    };
    assert!(!asked(store::Storage::Keychain), "never used");
    assert!(offline::root().is_some());
    assert!(!asked(store::Storage::Off), "MATTERLESS_NO_KEYCHAIN=1: the next start with one does it");
    assert!(asked(store::Storage::Keychain));
}
