// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Drafts between two whole apps of one person, through the server's live events.

use super::device::{Device, Relay, rest, until};
use super::*;
use crate::draftsync::{BoxKey, ServerDraft};

/// Two devices of someone new, both with `room` open, and a third session that looks at what the server has.
fn pair(s: &Server, c: &Client, channel: &str) -> [Device; 2] {
    [(); 2].map(|()| {
        let mut d = Device::new(&s.url, c);
        d.open(channel);
        d
    })
}

fn stored(c: &Client, team: &str, channel: &str, root: &str) -> Option<ServerDraft> {
    c.drafts(team).unwrap().into_iter().find(|d| d.channel == channel && d.root == root)
}

#[test]
#[ignore = "needs the local test server"]
fn drafts_travel_between_two_apps() {
    let Some(s) = Server::get() else { return };
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let (team, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    let mut d = pair(&s, &me.c, &channel.id);
    d[0].app.draft = "one two three four".into();
    until(&mut d, "draft on the second device", |d| d[1].app.draft == "one two three four");

    // both change it before they hear of each other: the start here, the end there
    d[0].app.draft = "zero one two three four".into();
    d[1].app.draft = "one two three four five".into();
    until(&mut d, "merged draft", |d| d.iter().all(|d| d.app.draft == "zero one two three four five"));
    rest(&mut d, 3.0);
    assert_eq!(stored(&me.c, &team, &channel.id, "").unwrap().copy.text, "zero one two three four five");
    assert!(d.iter().all(|d| d.app.draft == "zero one two three four five" && d.app.dsync.kept.is_empty()));

    // sent from one: gone from the other and from the server
    d[0].enter(false);
    until(&mut d, "empty box after the send", |d| d.iter().all(|d| d.app.draft.is_empty() && d.app.posts.iter().any(|p| p.message == "zero one two three four five")));
    rest(&mut d, 4.0);
    assert!(stored(&me.c, &team, &channel.id, "").is_none() && d.iter().all(|d| d.app.draft.is_empty()), "the sent draft came back");
}

/// What the live connection says of my drafts and messages, for `check`.
fn watch(c: &Client) -> mpsc::Receiver<WsEvent> {
    let ((tx, rx), c) = (mpsc::channel(), c.clone());
    std::thread::spawn(move || ws_loop(c, Default::default(), move |e| drop(tx.send(e)))); // (ends with the process)
    wait(&rx, "connected", |e| matches!(e, WsEvent::Connected));
    rx
}

fn on_disk(d: &Device, text: &str) -> bool {
    serde_json::to_string(&d.app.config(&d.app.server).drafts).unwrap().contains(text)
}

/// The channel offers burn-on-read. What is typed with it on is never a draft on the server, and what was a plain draft is gone from there and
/// is plain nowhere, also what the other device had typed on.
#[test]
#[ignore = "needs the local test server"]
fn burn_on_read_text_is_never_a_draft_on_the_server() {
    let Some(s) = Server::get() else { return };
    let _one = global(); // another test switches burn-on-read off
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let (team, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    let key = BoxKey::Channel(channel.id.clone());
    let mut d = pair(&s, &me.c, &channel.id);
    assert!(d.iter().all(|d| d.app.caps.burn), "the server does not offer burn-on-read");
    let seen = watch(&me.c);
    // typed with it on
    d[0].app.send.opts.burn = true;
    d[0].app.draft = "the first secret".into();
    rest(&mut d, 4.0);
    assert!(stored(&me.c, &team, &channel.id, "").is_none() && d[1].app.draft.is_empty() && !on_disk(&d[0], "first secret"));
    d[0].enter(false);
    let sent = |d: &[Device], text: &str| d[0].app.posts.iter().any(|p| p.message == text && p.kind == "burn_on_read");
    until(&mut d, "burn-on-read message", |d| sent(d, "the first secret"));

    // a plain draft both have; the other device types on while this one turns the switch on, types on too and sends
    d[0].app.draft = "the second secret".into();
    until(&mut d, "draft on the second device", |d| d[1].app.draft == "the second secret");
    assert_eq!(stored(&me.c, &team, &channel.id, "").unwrap().copy.text, "the second secret");
    rest(&mut d, 3.0);
    d[1].app.draft += " typed on";
    d[0].app.send.opts.burn = true;
    d[0].app.draft += " of mine";
    rest(&mut d, 4.0);
    assert!(stored(&me.c, &team, &channel.id, "").is_none(), "the plain copy stayed on the server");
    assert_eq!(d[1].app.draft, "the second secret typed on");
    assert!(d[1].app.dsync.held.contains_key(&key), "text of a draft deleted elsewhere is held back here");
    d[0].enter(false);
    until(&mut d, "burn-on-read message", |d| sent(d, "the second secret of mine"));
    rest(&mut d, 4.0);
    assert!(stored(&me.c, &team, &channel.id, "").is_none() && d.iter().all(|d| !on_disk(d, "first secret")));
    assert!(!on_disk(&d[0], "second secret"));

    let (mut drafts, mut echoes) = (vec![], vec![]);
    for e in seen.try_iter() {
        match e {
            WsEvent::Draft(false, x) => drafts.push(x.copy.text),
            WsEvent::Post(p, ..) if p.kind == "burn_on_read" => echoes.push((p.message, p.pending_post_id.is_empty())),
            _ => {}
        }
    }
    assert_eq!(drafts, ["the second secret"], "a burn-on-read text was a draft on the server");
    // the author's own event has the text and the number this app gave the message: `App::note_sent` needs both
    assert_eq!(echoes, [("the first secret".into(), false), ("the second secret of mine".into(), false)]);
}

/// A file goes along with its draft, and with the message that the other device makes of it.
#[test]
#[ignore = "needs the local test server"]
fn a_draft_with_a_file_is_sent_from_the_other_device() {
    let Some(s) = Server::get() else { return };
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let (team, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    let mut d = pair(&s, &me.c, &channel.id);
    let path = std::env::temp_dir().join(format!("{}.txt", unique()));
    std::fs::write(&path, "the plan").unwrap();
    d[0].app.draft = "see the plan".into();
    crate::attach::add(&mut d[0].app.attach.open, &path, &channel.id, 1 << 20).unwrap();
    until(&mut d, "file on the second device", |d| d[1].app.draft == "see the plan" && d[1].app.attach.open.len() == 1);
    std::fs::remove_file(&path).unwrap();
    let there = &d[1].app.attach.open[0];
    assert_eq!((format!("{}.txt", there.name.trim_end_matches(".txt")), there.size), (path.file_name().unwrap().to_string_lossy().into_owned(), 8));
    let ids = crate::attach::ids(&d[1].app.attach.open);
    assert!(ids.len() == 1 && stored(&me.c, &team, &channel.id, "").unwrap().copy.files == ids);
    rest(&mut d, 3.0);
    d[1].enter(false);
    until(&mut d, "message and an empty box on both", |d| d.iter().all(|d| d.app.draft.is_empty() && d.app.attach.open.is_empty() && d.app.posts.iter().any(|p| p.message == "see the plan")));
    let post = alice.posts(&channel.id).unwrap().into_iter().find(|p| p.message == "see the plan").unwrap();
    assert!(post.metadata.files.iter().map(|f| &f.id).eq(&ids) && alice.file_bytes(&ids[0], 100).unwrap() == b"the plan");
    assert!(stored(&me.c, &team, &channel.id, "").is_none());
}

/// Words that another device takes out later can be brought back, in both boxes; what was made burn-on-read meanwhile comes back as that.
#[test]
#[ignore = "needs the local test server"]
fn words_taken_out_elsewhere_can_be_restored() {
    let Some(s) = Server::get() else { return };
    let _one = global(); // another test switches burn-on-read off
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let (team, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    let root = send(&alice, &channel.id, "", "a question");
    let keys = [BoxKey::Channel(channel.id.clone()), BoxKey::Thread(root.id.clone())];
    let mut d = [Device::new(&s.url, &me.c)];
    d[0].open(&channel.id);
    d[0].app.open_thread(root.id.clone());
    let seen = watch(&me.c);
    d[0].app.draft = "call Ann at noon".into();
    d[0].app.thread.as_mut().unwrap().draft = "tell Bob too".into();
    let there = |root: &str| stored(&me.c, &team, &channel.id, root).map(|d| (d.copy.text, d.burn));
    until(&mut d, "drafts on the server", |_| there("").is_some() && there(&root.id).is_some());
    // (within a minute it would count as written without knowing my words)
    rest(&mut d, 61.0);
    let write = |root: &str, text: &str, kind: &str| drop(me.c.raw("POST", "/drafts", Some(json!({"channel_id": channel.id, "root_id": root, "message": text, "type": kind}))).unwrap());
    write("", "call", "");
    write(&root.id, "tell", "");
    let reply = |d: &Device| d.app.thread.as_ref().unwrap().draft.clone();
    until(&mut d, "overwritten drafts", |d| d[0].app.draft == "call" && reply(&d[0]) == "tell");
    assert!(keys.iter().all(|k| d[0].app.dsync.kept.contains_key(k)), "nothing to restore");
    d[0].app.restore_mine(&keys[1]);
    until(&mut d, "restored reply on the server", |d| reply(&d[0]).contains("tell Bob too") && there(&root.id) == Some((reply(&d[0]), false)));

    // the channel's draft is made burn-on-read elsewhere, and sent there
    write("", "call at noon, burn this", "burn_on_read");
    until(&mut d, "burn-on-read draft noticed", |d| d[0].app.dsync.kept.get(&keys[0]).is_some_and(|k| k.burns));
    me.c.save_draft(&channel.id, "", None).unwrap();
    rest(&mut d, 2.0);
    seen.try_iter().count();
    d[0].app.restore_mine(&keys[0]);
    rest(&mut d, 5.0);
    assert!(d[0].app.draft.contains("Ann") && d[0].app.send.opts.burn, "{:?} came back as plain text", d[0].app.draft);
    assert!(there("").is_none() && !on_disk(&d[0], "Ann") && !seen.try_iter().any(|e| matches!(e, WsEvent::Draft(false, _))));
}

/// The program ends while the answer to a write is still out, and another device goes on with that draft; then without a connection.
#[test]
#[ignore = "needs the local test server"]
fn a_draft_survives_a_quit_and_a_lost_connection() {
    let Some(s) = Server::get() else { return };
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let (team, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    let relay = Relay::new(&s);
    let there = || stored(&me.c, &team, &channel.id, "").map(|d| d.copy.text);
    let mut d = Device::new(&relay.url, &me.c);
    d.open(&channel.id);
    d.app.draft = "hello".into();
    d.frame(vec![]);
    d.skip += 2.5; // past the pause after typing: written in this frame, and no other one takes the answer
    d.frame(vec![]);
    let start = Instant::now();
    while there().is_none() {
        assert!(start.elapsed() < Duration::from_secs(20), "not written");
    }
    let cfg = d.app.config(&relay.url);
    drop(d);
    me.c.save_draft(&channel.id, "", Some(&Remote { text: "hello from the other one".into(), ..Default::default() })).unwrap();
    let mut d = [Device::with(&relay.url, &me.c, cfg)];
    d[0].open(&channel.id);
    until(&mut d, "newer draft", |d| d[0].app.draft == "hello from the other one");

    relay.cut(true);
    d[0].app.draft += ", typed offline";
    rest(&mut d, 4.0);
    assert_eq!(there().as_deref(), Some("hello from the other one"));
    let cfg = d[0].app.config(&relay.url);
    drop(d);
    relay.cut(false);
    let mut d = [Device::with(&relay.url, &me.c, cfg)];
    d[0].open(&channel.id);
    until(&mut d, "draft typed offline on the server", |_| there().as_deref() == Some("hello from the other one, typed offline"));
    assert_eq!(d[0].app.draft, "hello from the other one, typed offline");
}

/// A draft typed on here while another program (the web app) makes it burn-on-read, or sends it that way: both orders of the two events, a
/// write of mine that crosses, and a reply.
#[test]
#[ignore = "needs the local test server"]
fn a_draft_made_burn_on_read_elsewhere_is_plain_nowhere() {
    let Some(s) = Server::get() else { return };
    let _one = global(); // another test switches burn-on-read off
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let mut d = [Device::new(&s.url, &me.c)];
    for how in ["sent, then deleted", "deleted, then sent", "crossing write", "reply"] {
        let (team, channel) = room(&alice, &bob);
        me.c.join_channel(&channel.id).unwrap();
        until(&mut d, "new channel", |d| d[0].app.channels.iter().any(|c| c.id == channel.id));
        d[0].open(&channel.id);
        let (root, key) = if how == "reply" {
            let root = send(&alice, &channel.id, "", "a question").id;
            until(&mut d, "question", |d| d[0].app.posts.iter().any(|p| p.id == root));
            d[0].app.open_thread(root.clone());
            (root.clone(), BoxKey::Thread(root.clone()))
        } else {
            (String::new(), BoxKey::Channel(channel.id.clone()))
        };
        let there = || stored(&me.c, &team, &channel.id, &root);
        fn text<'a>(d: &'a mut Device, root: &str) -> &'a mut String {
            if root.is_empty() { &mut d.app.draft } else { &mut d.app.thread.as_mut().unwrap().draft }
        }
        *text(&mut d[0], &root) = "my secret plan".into();
        until(&mut d, "draft on the server", |_| there().is_some());
        rest(&mut d, 3.0);
        *text(&mut d[0], &root) = "my secret plan and more".into();
        let burning = json!({"channel_id": channel.id, "root_id": root, "message": "my secret plan", "type": "burn_on_read"});
        let burned = || drop(me.c.send(&channel.id, "", "my secret plan", &[], &SendOpts { burn: true, ..Default::default() }, "").unwrap());
        match how {
            "sent, then deleted" => { burned(); me.c.save_draft(&channel.id, "", None).unwrap(); }
            "deleted, then sent" => { me.c.save_draft(&channel.id, "", None).unwrap(); burned(); }
            "crossing write" => {
                me.c.raw("POST", "/drafts", Some(burning)).unwrap();
                // what the window does between two frames, before it takes the event
                d[0].app.sync_drafts();
                d[0].app.draft_sync_tick();
                d[0].skip += 3.0;
                d[0].app.now += 3.0;
                d[0].app.draft_sync_tick();
            }
            _ => drop(me.c.raw("POST", "/drafts", Some(burning)).unwrap()),
        }
        rest(&mut d, 7.0);
        let left = there().map(|d| (d.copy.text, d.burn));
        assert!(left.as_ref().is_none_or(|l| *l == ("my secret plan".into(), true)), "{how}: {left:?} is on the server");
        assert_eq!(*text(&mut d[0], &root), "my secret plan and more", "{how}");
        let app = &d[0].app;
        if how == "deleted, then sent" {
            assert!(app.dsync.held.contains_key(&key), "{how}: not held back");
        } else {
            assert!(app.burns(&key) && !on_disk(&d[0], "secret"), "{how}: plain here ({})", app.status);
        }
        text(&mut d[0], &root).clear();
        d[0].app.send.opts.burn = false;
        me.c.save_draft(&channel.id, &root, None).unwrap();
        rest(&mut d, 1.0);
    }
}

/// An administrator switches burn-on-read off and on while the app is signed in: it knows after the next reconnect.
#[test]
#[ignore = "needs the local test server"]
fn burn_on_read_switched_on_by_the_administrator_is_known_after_a_reconnect() {
    let Some(s) = Server::get() else { return };
    let _one = global();
    let (admin, me, relay) = (s.login("admin"), person(&s), Relay::new(&s));
    let undo = patch(&admin, "ServiceSettings", json!({"EnableBurnOnRead": false}));
    let mut d = [Device::new(&relay.url, &me.c)];
    assert!(!d[0].app.caps.burn);
    drop(undo);
    relay.cut(true);
    until(&mut d, "lost connection", |d| d[0].app.ws_fails > 0);
    relay.cut(false);
    until(&mut d, "burn-on-read offered", |d| d[0].app.caps.burn);
}

/// Text left in the settings file by 0.5.0, which did not note that it was typed with burn-on-read on: it stays here until it is changed.
#[test]
#[ignore = "needs the local test server"]
fn a_draft_of_0_5_0_is_not_put_on_the_server_until_it_is_changed() {
    let Some(s) = Server::get() else { return };
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let (team, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    let root = alice.send(&channel.id, "", "a question", &[], &Default::default(), "").unwrap().id;
    let draft = |key: String, text: &str| serde_json::json!({"key": key, "text": text, "at": crate::store::unix_now() - 60});
    let file = serde_json::json!({
        "server": s.url, "username": "", "stay_signed_in": true, "notifications": true, "token_login": false, "last_team": "", "last_channels": {},
        "drafts": {"owner": format!("{}\n{}", s.url, me.id), "items": [draft(format!("c:{}", channel.id), "an old secret"), draft(format!("t:{root}"), "an old secret reply")]},
        "recent_searches": [], "recent_owner": "", "settings": {"theme": "Dark"}, "last_check": 0, "skipped_version": "",
    });
    let mut cfg = serde_json::from_value(file).unwrap();
    let seen = watch(&me.c);
    for _ in 0..2 {
        let mut d = [Device::with(&s.url, &me.c, cfg)];
        d[0].open(&channel.id);
        d[0].app.open_thread(root.clone());
        rest(&mut d, 6.0);
        assert_eq!((d[0].app.draft.as_str(), d[0].app.thread.as_ref().unwrap().draft.as_str()), ("an old secret", "an old secret reply"));
        assert!(me.c.drafts(&team).unwrap().is_empty(), "an old text is on the server");
        assert!(d[0].texts().iter().filter(|t| t.starts_with("Left from an earlier version")).count() == 2);
        cfg = d[0].app.config(&s.url);
    }
    assert!(!seen.try_iter().any(|e| matches!(e, WsEvent::Draft(..))), "an old text was on the server");
    let mut d = [Device::with(&s.url, &me.c, cfg)];
    d[0].open(&channel.id);
    d[0].app.draft.pop();
    rest(&mut d, 4.0);
    assert!(me.c.drafts(&team).unwrap().is_empty(), "a part of an old text is on the server");
    d[0].app.draft += ", changed";
    until(&mut d, "changed draft on the server", |_| stored(&me.c, &team, &channel.id, "").is_some_and(|d| d.copy.text == "an old secre, changed"));
    assert!(stored(&me.c, &team, &channel.id, &root).is_none());
}
