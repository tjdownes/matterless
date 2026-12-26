// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The whole app: what others change while I look at it (the people of a channel in its details window, a status with the server's own emoji).

use super::device::{Device, rest, until};
use super::*;
use crate::custom_status::{Clear, set_body};

#[test]
#[ignore = "needs the local test server"]
fn people_who_come_and_go_show_in_the_open_details_window() {
    let Some(s) = Server::get() else { return };
    let (alice, bob, me, guest) = (s.login("alice"), s.login("bob"), person(&s), person(&s));
    let (_, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    let mut d = [Device::new(&s.url, &me.c)];
    d[0].open(&channel.id);
    d[0].app.open_details();
    let listed = |d: &mut [Device; 1], name: &str, want: bool| {
        let start = Instant::now();
        // (as painted, but not in the message list behind the window: there it is part of a longer notice)
        while d[0].all(name).is_empty() == want {
            assert!(start.elapsed().as_secs() < 30, "{name} in the window should be {want}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    listed(&mut d, "bob", true);
    listed(&mut d, &guest.name, false);
    alice.add_channel_member(&channel.id, &guest.id).unwrap();
    listed(&mut d, &guest.name, true);
    // my own role: the buttons for the others' roles come and go
    assert!(d[0].all("Make admin…").is_empty());
    for admin in [true, false] {
        alice.set_channel_admin(&channel.id, &me.id, admin).unwrap();
        listed(&mut d, "Make admin…", admin);
    }
    alice.remove_channel_member(&channel.id, &guest.id).unwrap();
    listed(&mut d, &guest.name, false);
    listed(&mut d, "bob", true);
}

#[test]
#[ignore = "needs the local test server"]
fn a_status_with_the_servers_own_emoji_is_drawn_as_its_picture() {
    let Some(s) = Server::get() else { return };
    let (alice, me, friend) = (s.login("alice"), person(&s), person(&s));
    let (by, name) = (alice.me().unwrap().id, unique());
    let emoji = crate::custom_emoji::parse_one(&alice.create_emoji(&by, &name, "png", &png()).unwrap()).unwrap();
    let _undo = Undo("a test emoji", || alice.delete_emoji(&emoji.id).map_err(|e| e.to_string()));
    let dm = me.c.direct(&friend.id).unwrap().id;
    send(&me.c, &dm, "", "hello"); // so that the conversation is listed
    let mut all = [Device::new(&s.url, &me.c), Device::new(&s.url, &friend.c)];
    all[0].app.cmd(Cmd::SetCustom(set_body(&name, "with the dog", Clear::Never, &crate::dates::now()).unwrap()));
    until(&mut all, "status on both", |d| d[0].app.my_custom().is_some_and(|c| c.emoji == name) && d[1].app.custom_of(&me.id).is_some_and(|c| c.emoji == name));
    until(&mut all, "its picture on both", |d| d.iter().all(|d| d.app.custom.texture(&name).is_some()));
    for d in &mut all {
        let id = d.app.custom.texture(&name).unwrap().id();
        let drawn = d.frame(vec![]).iter().filter(|s| s.shape.texture_id() == id).count();
        assert!(drawn >= 1, "at my name, and in the friend's list of conversations");
    }
}

/// The server's categories are the sidebar unless the settings file says no; one made elsewhere shows at once.
#[test]
#[ignore = "needs the local test server"]
fn the_servers_categories_are_the_sidebar_unless_switched_off() {
    let Some(s) = Server::get() else { return };
    let me = person(&s);
    let team = me.c.teams().unwrap().into_iter().find(|t| t.name == "test").expect("team").id;
    let off = crate::settings::Settings { server_categories: Some(false), ..Default::default() };
    let mut all = [Device::new(&s.url, &me.c), Device::with(&s.url, &me.c, crate::store::Config { settings: off, ..Default::default() })];
    until(&mut all[..1], "categories", |d| d[0].app.cats.active());
    let body = json!({"user_id": me.id, "team_id": team, "display_name": "Lab", "type": "custom"});
    me.c.raw("POST", &format!("/users/{}/teams/{team}/channels/categories", me.id), Some(body)).unwrap();
    until(&mut all, "the new category", |d| d[0].app.cats.list.iter().any(|c| c.name == "Lab"));
    rest(&mut all, 1.0);
    assert_eq!((all[0].all("LAB").len(), all[1].all("LAB").len()), (1, 0));
    assert!(!all[1].app.cats.active() && !all[1].all("CHANNELS").is_empty(), "the app's own sections");
}
