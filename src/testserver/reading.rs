// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The whole app: a link to an old message, the notification settings of a channel, and what is told after a lost connection.

use super::device::{Device, Relay, rest, until, within};
use super::*;
use crate::notify::{ChannelProps, Ignore, Level as Notify, SHOWN};
use crate::permalink::{self, Link};
use crate::store::Config;

#[test]
#[ignore = "needs the local test server"]
fn a_link_to_an_old_message_shows_it_among_its_neighbours() {
    let s = Server::get();
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let (_, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    let sent: Vec<String> = (0..200).map(|n| send(&alice, &channel.id, "", &format!("line {n}")).id).collect();
    // which of them are held, by number
    let held = |d: &Device| d.app.posts.iter().filter_map(|p| sent.iter().position(|id| *id == p.id)).collect::<Vec<_>>();
    let mut d = [Device::new(&s.url, &me.c)];
    let go = |d: &mut [Device; 1], n: usize| {
        let url = permalink::link(&s.url, "test", &sent[n]).unwrap();
        let link = permalink::parse(&s.url, &url).expect("a link into this server");
        assert_eq!(link, Link::Post(sent[n].clone()));
        d[0].app.open_link(link);
        until(d, "the linked message", |d| held(&d[0]).contains(&n) && !d[0].app.seeking_any());
        rest(d, 0.5);
        assert!(!d[0].all(&format!("line {n}")).is_empty(), "it is held but not in view");
    };
    // from another channel, far back
    go(&mut d, 70);
    assert!(d[0].app.current.as_deref() == Some(&channel.id) && d[0].app.in_past());
    let h = held(&d[0]);
    assert!(h.contains(&69) && h.contains(&71) && !h.contains(&199) && h.windows(2).all(|w| w[1] == w[0] + 1), "{h:?}");
    // what arrives meanwhile is counted, not put after a gap
    let new = send(&bob, &channel.id, "", "news");
    until(&mut d, "count of new messages", |d| d[0].app.list.window.as_ref().is_some_and(|w| w.missed == 1));
    assert!(d[0].app.posts.iter().all(|p| p.id != new.id));
    // on to the end, page by page
    for _ in 0..10 {
        if !d[0].app.in_past() {
            break;
        }
        let last = d[0].app.posts.last().unwrap().id.clone();
        d[0].app.load_newer();
        until(&mut d, "newer messages", |d| !d[0].app.in_past() || d[0].app.posts.last().is_some_and(|p| p.id != last));
    }
    until(&mut d, "the newest message", |d| !d[0].app.in_past() && d[0].app.posts.last().is_some_and(|p| p.id == new.id));
    let h = held(&d[0]);
    assert!(h.contains(&70) && h.last() == Some(&199) && h.windows(2).all(|w| w[1] == w[0] + 1), "a gap: {h:?}");
    // and straight back from the past
    d[0].app.open_channel(me.c.channels(&d[0].app.teams[0].id).unwrap().iter().find(|c| c.name == "town-square").unwrap().id.clone());
    go(&mut d, 5);
    d[0].app.show_latest();
    until(&mut d, "latest messages", |d| !d[0].app.in_past() && d[0].app.posts.last().is_some_and(|p| p.id == new.id));
    assert!(!held(&d[0]).contains(&5));
}

#[test]
#[ignore = "needs the local test server"]
fn the_notification_settings_of_a_channel_reach_the_server_and_another_device() {
    let s = Server::get();
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let (_, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    let mut all = [Device::new(&s.url, &me.c), Device::new(&s.url, &me.c)];
    all[0].open(&channel.id);
    until(&mut all, "channel on both", |d| d.iter().all(|d| d.app.channels.iter().any(|c| c.id == channel.id)));
    let mut choose = |clicks: &[&str], want: ChannelProps| {
        all[0].app.open_notif_dialog(channel.id.clone());
        rest(&mut all, 0.5);
        clicks.iter().for_each(|c| all[0].click(c));
        all[0].click("Save");
        until(&mut all, "the settings on both", |d| d.iter().all(|d| d.app.props_of(&channel.id) == want && d.app.fav.muted.contains(&channel.id) == want.mark_mentions_only));
        rest(&mut all, 0.5); // (the first one shows them before the server has them)
        assert!(all[0].app.status.is_empty(), "{}", all[0].app.status);
        assert!(me.c.my_notify_props(&channel.id).unwrap() == want);
    };
    let props = |desktop, mark_mentions_only, ignore| ChannelProps { desktop, mark_mentions_only, ignore, ..Default::default() };
    choose(&["Nothing"], props(Notify::Nothing, false, Ignore::Default));
    choose(&["Only mentions (muted)"], props(Notify::Nothing, true, Ignore::Default));
    choose(&["Mentions only", "All new messages"], props(Notify::Mention, false, Ignore::Default));
    choose(&["Ignore @channel, @here and @all"], props(Notify::Mention, false, Ignore::On));
}

#[test]
#[ignore = "needs the local test server"]
fn one_summary_tells_what_was_missed_while_offline() {
    let s = Server::get();
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let rooms = [room(&alice, &bob).1, room(&alice, &bob).1];
    rooms.iter().for_each(|r| drop(me.c.join_channel(&r.id).unwrap()));
    me.c.set_muted(&rooms[1].id, true).unwrap();
    let hello = format!("@{} hello", me.name);
    send(&alice, &rooms[0].id, "", &hello); // read by nobody, but known before
    let relay = Relay::new(&s);
    let mut d = [Device::with(&relay.url, &me.c, Config { notifications: true, ..Default::default() })];
    rest(&mut d, 2.0);
    SHOWN.with(|s| s.borrow_mut().clear());
    relay.cut(true);
    until(&mut d, "lost connection", |d| d[0].app.ws_fails > 0);
    for r in &rooms {
        send(&alice, &r.id, "", &hello);
        send(&alice, &r.id, "", &hello);
        send(&alice, &r.id, "", "nothing for you");
    }
    rest(&mut d, 1.0);
    assert!(SHOWN.with(|s| s.borrow().is_empty()));
    relay.cut(false);
    // it held for less than 10 s before, so everything is read again 10 s after it is back; a channel list that comes sooner changes nothing (mtl-ri2c)
    within(60, &mut d, "connection", |d| d[0].app.ws_fails == 0);
    d[0].app.chan.refresh = true;
    until(&mut d, "summary", |_| SHOWN.with(|s| !s.borrow().is_empty()));
    rest(&mut d, 6.0);
    // (one muted, and neither the old mention nor what names nobody)
    assert_eq!(SHOWN.with(|s| s.borrow().clone()), [("While you were offline".to_string(), "2 new messages in Integration test".to_string())]);
}

/// With collapsed threads: the list of threads is read again before the app asks for everything, and must not make the replies look known.
#[test]
#[ignore = "needs the local test server"]
fn replies_missed_on_a_bad_connection_are_told_once() {
    let s = Server::get();
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let (_, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    let root = send(&me.c, &channel.id, "", "root").id;
    send(&alice, &channel.id, &root, "known before");
    let relay = Relay::new(&s);
    let mut d = [Device::with(&relay.url, &me.c, Config { notifications: true, ..Default::default() })];
    assert!(d[0].app.caps.crt, "a new server has collapsed reply threads on");
    until(&mut d, "the thread", |d| d[0].app.threads.waiting().1);
    for (replies, text) in [(2, "2 new replies to threads you follow in Integration test"), (1, "1 new reply to threads you follow in Integration test")] {
        SHOWN.with(|s| s.borrow_mut().clear());
        relay.cut(true);
        until(&mut d, "lost connection", |d| d[0].app.ws_fails > 0);
        (0..replies).for_each(|_| drop(send(&alice, &channel.id, &root, "a reply")));
        relay.cut(false);
        within(60, &mut d, "connection", |d| d[0].app.ws_fails == 0);
        d[0].app.threads_stale();
        until(&mut d, "summary", |_| SHOWN.with(|s| !s.borrow().is_empty()));
        rest(&mut d, 6.0);
        assert_eq!(SHOWN.with(|s| s.borrow().clone()), [("While you were offline".to_string(), text.to_string())]);
    }
}

#[test]
#[ignore = "needs the local test server"]
fn a_channels_notification_setting_changes_what_notifies() {
    let s = Server::get();
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let rooms: Vec<_> = (0..4).map(|_| room(&alice, &bob).1).collect();
    rooms.iter().for_each(|r| drop(me.c.join_channel(&r.id).unwrap()));
    let [all, nothing, muted, usual] = [0, 1, 2, 3].map(|i| rooms[i].id.clone());
    for (channel, desktop) in [(&all, "all"), (&nothing, "none")] {
        me.c.set_notify_props(channel, &json!({"desktop": desktop})).unwrap();
    }
    me.c.set_muted(&muted, true).unwrap();
    let mut d = [Device::with(&s.url, &me.c, Config { notifications: true, ..Default::default() })];
    until(&mut d, "the channels and their settings", |d| {
        let a = &d[0].app;
        a.props_of(&nothing).desktop == Notify::Nothing && a.props_of(&all).desktop == Notify::All && a.fav.muted.contains(&muted) && a.missed.status_known
    });
    rest(&mut d, 1.0);
    SHOWN.with(|s| s.borrow_mut().clear());
    let mention = format!("@{} mention", me.name);
    send(&alice, &nothing, "", &mention);
    send(&alice, &muted, "", &mention);
    send(&alice, &all, "", "no mention, everything is wanted");
    send(&alice, &usual, "", "no mention, the usual setting");
    // (last: once this one is told, the earlier events have been dealt with)
    send(&alice, &usual, "", &mention);
    until(&mut d, "the last one", |_| SHOWN.with(|s| s.borrow().iter().any(|(_, body)| *body == mention)));
    let bodies: Vec<String> = SHOWN.with(|s| s.borrow().iter().map(|(_, body)| body.clone()).collect());
    assert_eq!(bodies, ["no mention, everything is wanted".to_string(), mention]);
}
