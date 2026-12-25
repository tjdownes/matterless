// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The app's own client against a real Mattermost server on this computer (tools/testserver, docs/testing.md). Ignored by default and
//! run only with `MATTERLESS_TEST_SERVER` set; no other host is ever contacted. Nothing here touches the keychain or the app's files.

use crate::api::{Channel, Client, THREAD_CAP, WsEvent, ws_loop};
use crate::draftsync::Remote;
use crate::priority::SendOpts;
use serde_json::{Value, json};
use std::sync::{Arc, atomic::{AtomicBool, AtomicU64, Ordering}, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Only plain http on this computer: the tests create, delete and change server settings.
fn local(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| u.scheme() == "http" && matches!(u.host_str(), Some("localhost" | "127.0.0.1")))
}

struct Server {
    url: String,
    passwords: Value,
}

impl Server {
    /// None (the test does nothing) when the variable is not set.
    fn get() -> Option<Server> {
        let Ok(url) = std::env::var("MATTERLESS_TEST_SERVER") else {
            eprintln!("skipped: MATTERLESS_TEST_SERVER is not set");
            return None;
        };
        assert!(local(&url), "MATTERLESS_TEST_SERVER must be http://localhost or http://127.0.0.1");
        let home = std::env::var("HOME").expect("HOME");
        let seed = std::fs::read_to_string(format!("{home}/.matterless-testserver/seed.json")).expect("no seed.json: run tools/testserver/server.sh up");
        Some(Server { url, passwords: serde_json::from_str(&seed).expect("unreadable seed.json") })
    }

    fn login(&self, user: &str) -> Client {
        Client::login(&self.url, user, self.passwords[user].as_str().expect("unknown user"), "").expect("login")
    }
}

fn unique() -> String {
    // the clock alone repeats: tests run in parallel and macOS ticks in microseconds
    static N: AtomicU64 = AtomicU64::new(0);
    format!("it{}x{}", SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_micros(), N.fetch_add(1, Ordering::Relaxed))
}

/// A new channel of alice's with bob in it, so that tests do not see each other's posts: (team id, channel).
fn room(alice: &Client, bob: &Client) -> (String, Channel) {
    let team = alice.teams().unwrap().into_iter().find(|t| t.name == "test").expect("team").id;
    let channel = alice.create_channel(&team, &unique(), "Integration test", "", false).unwrap();
    bob.join_channel(&channel.id).unwrap();
    (team, channel)
}

fn send(c: &Client, channel: &str, root: &str, text: &str) -> crate::api::Post {
    c.send(channel, root, text, &[], &SendOpts::default(), "").unwrap()
}

/// (unread messages, mentions) of one channel for `c`.
fn unread(c: &Client, team: &str, channel: &str) -> (i64, i64) {
    let total = c.channels(team).unwrap().into_iter().find(|x| x.id == channel).expect("channel").total_msg_count;
    let m = c.members(team).unwrap().into_iter().find(|x| x.channel_id == channel).expect("member");
    (total - m.msg_count, m.mention_count)
}

#[test]
fn only_this_computer_is_accepted() {
    assert!(local("http://localhost:18065") && local("http://127.0.0.1:18065"));
    for url in ["https://chat.example.com", "http://localhost.example.com", "http://localhost@example.com", "http://192.168.1.2:8065", "https://127.0.0.1", "localhost:18065"] {
        assert!(!local(url), "{url}");
    }
}

#[test]
#[ignore = "needs the local test server"]
fn posts_threads_and_unread_counts() {
    let Some(s) = Server::get() else { return };
    let (alice, bob) = (s.login("alice"), s.login("bob"));
    let me = bob.me().unwrap();
    assert_eq!(me.username, "bob");
    let (team, channel) = room(&alice, &bob);

    bob.mark_read(&channel.id).unwrap();
    let root = send(&alice, &channel.id, "", "first");
    send(&alice, &channel.id, "", "@bob second");
    assert_eq!(unread(&bob, &team, &channel.id), (2, 1));
    bob.mark_read(&channel.id).unwrap();
    assert_eq!(unread(&bob, &team, &channel.id), (0, 0));

    let reply = send(&bob, &channel.id, &root.id, "a reply");
    assert!(alice.thread(&root.id, THREAD_CAP).unwrap().posts.iter().any(|p| p.id == reply.id && p.root_id == root.id));
    assert_eq!(bob.edit_post(&reply.id, "an edited reply").unwrap().message, "an edited reply");
    bob.delete_post(&reply.id).unwrap();
    assert!(!alice.posts(&channel.id).unwrap().iter().any(|p| p.id == reply.id));
    bob.logout().unwrap();
    alice.logout().unwrap();
    assert!(bob.me().unwrap_err().to_string().contains("401"), "a signed-out token was not refused");
}

#[test]
#[ignore = "needs the local test server"]
fn direct_message_draft_sync_and_scheduled_post() {
    let Some(s) = Server::get() else { return };
    let (alice, bob) = (s.login("alice"), s.login("bob"));
    let (team, channel) = room(&alice, &bob);

    let dm = bob.direct(&alice.me().unwrap().id).unwrap();
    assert_eq!(dm.kind, "D");
    let sent = send(&bob, &dm.id, "", "just us");
    assert!(alice.posts(&dm.id).unwrap().iter().any(|p| p.id == sent.id));

    let draft = Remote { text: "half written".into(), ..Default::default() };
    bob.save_draft(&channel.id, "", Some(&draft)).unwrap();
    assert!(bob.drafts(&team).unwrap().iter().any(|d| d.channel == channel.id && d.copy.text == draft.text));
    bob.save_draft(&channel.id, "", None).unwrap();
    assert!(!bob.drafts(&team).unwrap().iter().any(|d| d.channel == channel.id));

    let tomorrow = (SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() + 86_400_000) as i64;
    let made = bob.schedule(crate::scheduled::new_body(&channel.id, "", "later", &[], &SendOpts::default(), tomorrow)).unwrap();
    let id = made["id"].as_str().expect("scheduled post id");
    assert!(bob.scheduled(&team).unwrap().to_string().contains(id));
    bob.unschedule(id).unwrap();
    assert!(!bob.scheduled(&team).unwrap().to_string().contains(id));
}

/// The first event `pick` accepts; fails after 30 s.
fn wait(rx: &mpsc::Receiver<WsEvent>, what: &str, pick: impl Fn(&WsEvent) -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while let Ok(e) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
        if pick(&e) {
            return;
        }
    }
    panic!("no {what} event");
}

#[test]
#[ignore = "needs the local test server"]
fn websocket_events() {
    let Some(s) = Server::get() else { return };
    let (alice, bob) = (s.login("alice"), s.login("bob"));
    let (_, channel) = room(&alice, &bob);
    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let (listener, flag) = (s.login("bob"), stop.clone());
    let socket = std::thread::spawn(move || ws_loop(listener, flag, move |e| drop(tx.send(e))));
    wait(&rx, "connected", |e| matches!(e, WsEvent::Connected));

    let post = send(&alice, &channel.id, "", "live");
    wait(&rx, "posted", |e| matches!(e, WsEvent::Post(p, ..) if p.id == post.id));
    alice.edit_post(&post.id, "live, edited").unwrap();
    wait(&rx, "post_edited", |e| matches!(e, WsEvent::PostEdited(p) if p.id == post.id));
    alice.add_reaction(&alice.me().unwrap().id, &post.id, "+1").unwrap();
    wait(&rx, "reaction_added", |e| matches!(e, WsEvent::Reaction(true, r) if r.post_id == post.id));
    alice.delete_post(&post.id).unwrap();
    wait(&rx, "post_deleted", |e| matches!(e, WsEvent::PostDeleted(id, _) if *id == post.id));
    // written by another of bob's sessions, as from a second device
    bob.save_draft(&channel.id, "", Some(&Remote { text: "from elsewhere".into(), ..Default::default() })).unwrap();
    wait(&rx, "draft_created", |e| matches!(e, WsEvent::Draft(false, d) if d.channel == channel.id));

    stop.store(true, Ordering::Relaxed);
    socket.join().unwrap();
}

#[test]
#[ignore = "needs the local test server"]
fn config_roles_and_moderation() {
    let Some(s) = Server::get() else { return };
    let (admin, alice, bob) = (s.login("admin"), s.login("alice"), s.login("bob"));
    let (_, channel) = room(&alice, &bob);

    let description = || admin.get_value("/config").unwrap()["TeamSettings"]["CustomDescriptionText"].as_str().expect("setting").to_string();
    let patch = |text: &str| admin.raw("PUT", "/config/patch", Some(json!({"TeamSettings": {"CustomDescriptionText": text}}))).map(drop);
    let before = description();
    let after = unique();
    patch(&after).unwrap();
    let read = description();
    patch(&before).unwrap();
    assert_eq!(read, after);
    assert!(alice.get_value("/config").unwrap_err().to_string().contains("403"), "a plain user was not refused the server settings");

    let roles = admin.post_value("/roles/names", json!(["system_user", "channel_user"])).unwrap();
    assert_eq!(roles.as_array().map(Vec::len), Some(2));
    let moderations = admin.get_value(&format!("/channels/{}/moderations", channel.id)).unwrap();
    assert!(moderations.as_array().is_some_and(|a| a.iter().any(|m| m["name"] == "create_post")));
}
