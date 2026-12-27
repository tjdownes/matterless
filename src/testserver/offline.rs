// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The whole app and its saved copy of recent messages (spec 078): without a connection, after a restart, and for another user.

use super::device::{Device, Relay, rest, until, within};
use super::*;
use crate::offline::tests::{on_disk, place_for_copies};
use crate::store::Config;
use std::path::Path;

/// The settings with the switch on.
fn on() -> Config {
    let mut cfg = Config::default();
    cfg.settings.offline_copy = true;
    cfg
}

fn shows(d: &Device, id: &str) -> bool {
    d.app.posts.iter().any(|p| p.id == id)
}

fn has_line(d: &mut Device) -> bool {
    d.frame(vec![]).iter().any(|s| matches!(&s.shape, eframe::egui::Shape::Text(t) if t.galley.text().starts_with("Offline: saved copy from ")))
}

/// Signed in behind `relay`, with these channels opened one after the other and saved.
fn visited(relay: &Relay, c: &Client, root: &Path, channels: &[&str]) -> Device {
    let mut d = Device::with(&relay.url, c, on());
    until(std::slice::from_mut(&mut d), "session", |d| !d[0].app.server.is_empty());
    for id in channels {
        d.open(id);
        until(std::slice::from_mut(&mut d), "the copy", |_| on_disk(root).contains(&format!("c-{id}.bin")));
    }
    rest(std::slice::from_mut(&mut d), 6.0); // (the last write of the open channel)
    d
}

#[test]
#[ignore = "needs the local test server"]
fn without_a_connection_a_channel_shows_its_copy_until_it_can_be_loaded() {
    let Some(s) = Server::get() else { return };
    let _one = global(); // another test switches burn-on-read off
    let root = place_for_copies("server-cut");
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let (one, two) = (room(&alice, &bob).1, room(&alice, &bob).1);
    for r in [&one, &two] {
        me.c.join_channel(&r.id).unwrap();
    }
    let sent: Vec<String> = (0..5).map(|n| send(&alice, &one.id, "", &format!("line {n}")).id).collect();
    let reply = send(&alice, &one.id, &sent[0], "a reply");
    let burn = SendOpts { burn: true, ..Default::default() };
    let secret = alice.send(&one.id, "", "the burning secret", &[], &burn, "").unwrap();
    assert_eq!(secret.kind, "burn_on_read");
    let relay = Relay::new(&s);
    let mut d = [visited(&relay, &me.c, &root, &[&one.id, &two.id])];
    // a live delete and a live edit in a channel that is not open
    alice.delete_post(&sent[1]).unwrap();
    alice.edit_post(&sent[2], "line 2, better").unwrap();
    until(&mut d, "the delete and the edit in the file", |_| !on_disk(&root).contains(&sent[1]) && on_disk(&root).contains("line 2, better"));
    assert!(!on_disk(&root).contains(&secret.id) && !on_disk(&root).contains("burn") && !on_disk(&root).contains(me.c.token()));

    relay.cut(true);
    until(&mut d, "lost connection", |d| d[0].app.ws_fails > 0);
    d[0].app.open_channel(one.id.clone());
    assert!(shows(&d[0], &sent[4]) && shows(&d[0], &sent[2]) && !shows(&d[0], &sent[1]) && !shows(&d[0], &secret.id));
    assert!(has_line(&mut d[0]));
    // meanwhile: one deleted, one burned, one new
    alice.delete_post(&sent[3]).unwrap();
    alice.burn(&secret.id).unwrap();
    let new = send(&bob, &one.id, "", "news");
    rest(&mut d, 2.0);
    assert!(shows(&d[0], &sent[3]) && !shows(&d[0], &new.id));

    relay.cut(false);
    within(90, &mut d, "the server's messages", |d| shows(&d[0], &new.id));
    assert!(!shows(&d[0], &sent[3]) && !shows(&d[0], &secret.id) && shows(&d[0], &sent[4]) && !has_line(&mut d[0]));
    let mut ids: Vec<&str> = d[0].app.posts.iter().map(|p| p.id.as_str()).collect();
    let all = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), all, "a message is there twice");
    until(&mut d, "the file without the deleted message", |_| !on_disk(&root).contains(&sent[3]) && on_disk(&root).contains(&new.id));
    assert!(on_disk(&root).contains(&sent[0]) && !on_disk(&root).contains(&secret.id));

    // the reply is deleted, and I am taken out of the other channel
    alice.delete_post(&reply.id).unwrap();
    alice.remove_channel_member(&two.id, &me.id).unwrap();
    until(&mut d, "no reply and no second channel", |_| !on_disk(&root).contains(&reply.id) && !on_disk(&root).contains(&two.id));
    d[0].app.sign_out_keeping(true, Cmd::Abandon); // (the session is this test's client's too)
    assert_eq!(on_disk(&root), "");
}

/// The app started again behind `relay`, with the settings `cfg` and this sign-in saved.
fn restarted(relay: &Relay, c: &Client, cfg: Config) -> Device {
    let mut d = Device::start(cfg);
    d.app.login.stay = true;
    d.app.login.url = relay.url.clone();
    d.app.boot = crate::boot::Boot::new(true);
    d.app.on_stored(Ok(Some((c.token().into(), false))));
    d
}

#[test]
#[ignore = "needs the local test server"]
fn a_start_without_the_server_shows_the_copy_and_only_to_its_user() {
    let Some(s) = Server::get() else { return };
    let root = place_for_copies("server-start");
    let (alice, bob, me, other) = (s.login("alice"), s.login("bob"), person(&s), person(&s));
    let (_, room) = room(&alice, &bob);
    me.c.join_channel(&room.id).unwrap();
    let sent: Vec<String> = (0..3).map(|n| send(&alice, &room.id, "", &format!("line {n}")).id).collect();
    let relay = Relay::new(&s);
    let old = visited(&relay, &me.c, &root, &[&room.id]);
    let file = serde_json::to_value(old.app.config(&relay.url)).unwrap();
    let cfg = || serde_json::from_value::<Config>(file.clone()).unwrap();
    assert_eq!(cfg().offline_user, me.id);
    drop(old);
    relay.cut(true);

    let mut d = [restarted(&relay, &me.c, cfg())];
    until(&mut d, "the copy", |d| shows(&d[0], &sent[2]));
    assert!(d[0].app.logged_in && d[0].app.current.as_deref() == Some(&room.id) && has_line(&mut d[0]));
    alice.delete_post(&sent[1]).unwrap();
    relay.cut(false);
    within(90, &mut d, "the server's messages", |d| !shows(&d[0], &sent[1]) && d[0].app.list.known);
    assert!(shows(&d[0], &sent[2]) && !has_line(&mut d[0]) && d[0].app.current.as_deref() == Some(&room.id));
    until(&mut d, "the file without the deleted message", |_| !on_disk(&root).contains(&sent[1]));

    // somebody else's sign-in, with settings that still name the first user
    relay.cut(true);
    drop(d);
    let mut d = [restarted(&relay, &other.c, cfg())];
    until(&mut d, "the copy", |d| shows(&d[0], &sent[2]));
    relay.cut(false);
    within(90, &mut d, "the end of it", |d| !d[0].app.logged_in);
    assert!(d[0].app.posts.is_empty() && d[0].app.names.is_empty() && on_disk(&root).is_empty());
    // and with settings that name the other one: the start deletes the first user's copy
    drop((d, visited(&relay, &me.c, &root, &[&room.id])));
    assert!(on_disk(&root).contains(&sent[2]));
    relay.cut(true);
    let mut d = [restarted(&relay, &other.c, Config { offline_user: other.id.clone(), ..cfg() })];
    until(&mut d, "the failed sign-in", |d| d[0].app.status.contains("Could not reach") && !on_disk(&root).contains(&me.id)); // (his folder; the server's stays, empty)
    assert!(!d[0].app.logged_in && d[0].app.posts.is_empty() && !on_disk(&root).contains(".bin"));
    relay.cut(false);
    // signed in properly over the first user's copy
    drop((d, visited(&relay, &me.c, &root, &[&room.id])));
    assert!(on_disk(&root).contains(&sent[2]));
    let mut d = [Device::with(&relay.url, &other.c, cfg())];
    until(&mut d, "session", |d| !d[0].app.server.is_empty());
    assert!(!on_disk(&root).contains(&sent[2]) && d[0].app.my_id() == other.id);
}
