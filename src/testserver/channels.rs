// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The whole app: channels, direct messages and the sidebar, on two devices or for two people.

use super::device::{Device, rest, shown, until};
use super::*;
use crate::categories::{CatAct, Kind, Sort};
use crate::rowmenu::RowAct;
use crate::settings::Settings;
use crate::store::Config;

fn has(d: &Device, channel: &str) -> bool {
    d.app.channels.iter().any(|c| c.id == channel)
}

/// Waits until the `n`th window's channel list is down to the one searched for: the rows from before stay for a moment, and a click would
/// go to another channel's button. One button and the name once: its row (the text in the search box is not counted).
#[track_caller]
fn searched(d: &mut [Device], n: usize, button: &str, name: &str) {
    for _ in 0..300 {
        if d[n].all(button).len() == 1 && d[n].all(name).len() == 1 {
            return;
        }
        rest(d, 0.1);
    }
    panic!("the channel list never came down to {name}: {} {button} buttons, the name {} times", d[n].all(button).len(), d[n].all(name).len());
}

#[test]
#[ignore = "needs the local test server"]
fn a_channel_is_made_found_joined_left_archived_and_restored() {
    let s = Server::get();
    let (admin, me) = (s.login("admin"), person(&s));
    let mut d = [Device::new(&s.url, &admin), Device::new(&s.url, &me.c)];
    for private in [false, true] {
        let name = unique();
        d[0].app.open_chans_create();
        rest(&mut d, 0.3);
        d[0].type_in("Channel name", &name);
        d[0].type_in("Purpose (optional)", "Made by a test");
        d[0].click(if private { "Private channel" } else { "Public channel" });
        d[0].click("Create channel");
        until(&mut d, "the new channel", |d| d[0].app.current.as_ref().is_some_and(|c| d[0].app.channels.iter().any(|x| x.id == *c && x.display_name == name)));
        let id = d[0].app.current.clone().unwrap();
        let _undo = Undo("a test channel", || admin.archive_channel(&id).or(Ok(())));
        let made = admin.channel(&id).unwrap();
        assert_eq!((made.kind.as_str(), made.purpose.as_str(), made.display_name == name), (if private { "P" } else { "O" }, "Made by a test", true));

        d[1].app.open_chans();
        rest(&mut d, 0.3);
        d[1].type_in("Search channels", &name);
        if private {
            shown(&mut d, 1, "No channels found");
            d[1].app.chan.dlg = None;
            d[0].app.ask_leave(id.clone(), name.clone(), true, false);
            rest(&mut d, 0.3);
            d[0].click("Leave channel");
            until(&mut d, "the end of the channel here", |d| !has(&d[0], &id));
            continue;
        }
        searched(&mut d, 1, "Join", &name);
        d[1].click("Join");
        until(&mut d, "the joined channel", |d| d[1].app.current.as_deref() == Some(id.as_str()));
        assert_eq!(admin.member_count(&id).unwrap().0, 2);
        d[1].app.ask_leave(id.clone(), name.clone(), false, false);
        rest(&mut d, 0.3);
        d[1].click("Leave channel");
        until(&mut d, "the end of the channel here", |d| !has(&d[1], &id) && d[1].app.current.as_deref() != Some(id.as_str()));
        assert_eq!(admin.member_count(&id).unwrap().0, 1);

        me.c.join_channel(&id).unwrap();
        until(&mut d, "the channel joined elsewhere", |d| has(&d[1], &id));
        d[0].app.ask_leave(id.clone(), name.clone(), false, true);
        rest(&mut d, 0.3);
        d[0].click("Archive channel");
        rest(&mut d, 1.0);
        assert_eq!(admin.channel(&id).unwrap().delete_at, 0, "archived without its name typed");
        d[0].type_in(&format!("Type {name} to confirm"), &name);
        d[0].click("Archive channel");
        until(&mut d, "an archived channel", |d| d.iter().all(|d| d.app.channels.iter().all(|c| c.id != id || c.delete_at > 0)));
        assert!(admin.channel(&id).unwrap().delete_at > 0);
        d[0].app.open_chans();
        rest(&mut d, 0.3);
        d[0].click("Archived");
        d[0].type_in("Search channels", &name);
        searched(&mut d, 0, "Restore…", &name);
        d[0].click("Restore…");
        d[0].click("Restore");
        until(&mut d, "the restored channel", |d| d.iter().all(|d| d.app.channels.iter().any(|c| c.id == id && c.delete_at == 0)));
        assert_eq!(admin.channel(&id).unwrap().delete_at, 0);
        d[0].app.chan.dlg = None;
    }
}

#[test]
#[ignore = "needs the local test server"]
fn the_details_of_a_channel_change_for_everyone_in_it() {
    let s = Server::get();
    let (admin, alice, bob, me) = (s.login("admin"), s.login("alice"), s.login("bob"), person(&s));
    let (_, channel) = room(&alice, &bob);
    let mut d = [Device::new(&s.url, &alice), Device::new(&s.url, &bob)];
    d.iter_mut().for_each(|d| {
        d.size.y = 2000.0; // (the whole window without scrolling)
        d.open(&channel.id);
    });
    let held = |d: &Device| d.app.channels.iter().find(|c| c.id == channel.id).unwrap().clone();
    d[0].app.open_details();
    shown(&mut d, 0, "Rename…");
    d[0].type_in("Header", "the **new** header");
    d[0].type_in("Purpose", "a new purpose");
    d[0].click("Save");
    until(&mut d, "header and purpose", |d| d.iter().all(|d| held(d).header == "the **new** header" && held(d).purpose == "a new purpose"));
    let name = unique();
    d[0].type_in("Display name", &name);
    d[0].scroll("Members", 400.0);
    d[0].click("Rename…");
    shown(&mut d, 0, "Rename channel");
    d[0].click("Rename channel");
    until(&mut d, "the new name", |d| d.iter().all(|d| held(d).display_name == name));
    rest(&mut d, 0.5);
    // and each change stands in the channel, for the reader
    until(&mut d, "the notices", |d| ["system_header_change", "system_purpose_change", "system_displayname_change"].iter().all(|k| d[1].app.posts.iter().any(|p| p.kind == *k)));

    d[0].scroll("Display name", 600.0);
    d[0].type_in("Search people by name", &me.name);
    shown(&mut d, 0, "Add…");
    d[0].scroll("Display name", 600.0);
    d[0].click("Add…");
    shown(&mut d, 0, "Add to channel");
    d[0].click("Add to channel");
    let members = || alice.channel_members(&channel.id, 0, 50).unwrap().0;
    until(&mut d, "the new member", |_| members().len() == 3);
    let row = |d: &Device| d.app.details.as_ref().and_then(|x| x.roster.as_ref()).and_then(|r| r.as_ref().ok()).and_then(|r| r.rows.iter().find(|p| p.id == me.id).cloned());
    until(&mut d, "the new member in the list", |d| row(&d[0]).is_some());
    rest(&mut d, 0.5);
    d[0].scroll("Display name", -2000.0);
    // the buttons on the row of the new member
    let on_row = |d: &mut Device, button: &str| {
        let y = d.all(&me.name).pop().expect("the member's row").y;
        let at = d.all(button).into_iter().find(|p| (p.y - y).abs() < 12.0).unwrap_or_else(|| panic!("no {button:?} on the row"));
        d.press(at);
    };
    on_row(&mut d[0], "Make admin…");
    d[0].click("Make admin");
    until(&mut d, "the new admin", |d| row(&d[0]).is_some_and(|p| p.admin));
    rest(&mut d, 0.5);
    on_row(&mut d[0], "Remove");
    let yes = d[0].all("Remove").pop().unwrap();
    d[0].press(yes);
    until(&mut d, "the member gone", |d| row(&d[0]).is_none());
    assert_eq!(members().len(), 2);

    // private: only for who the server lets, and that is not a channel's admin
    d[0].scroll("Members", 600.0);
    assert!(d[0].all("Rename…").len() == 1 && d[0].all("Make private…").is_empty());
    assert!(refused(alice.raw("PUT", &format!("/channels/{}/privacy", channel.id), Some(json!({"privacy": "P"}))), "403"));
    let mut boss = [Device::new(&s.url, &admin)];
    boss[0].size.y = 2000.0;
    admin.join_channel(&channel.id).unwrap();
    until(&mut boss, "the channel", |b| b[0].app.channels.iter().any(|c| c.id == channel.id));
    boss[0].open(&channel.id);
    boss[0].app.open_details();
    shown(&mut boss, 0, "Members");
    rest(&mut boss, 0.5);
    boss[0].scroll("Members", 600.0);
    boss[0].click("Make private…");
    shown(&mut boss, 0, "Make private");
    boss[0].click("Make private");
    until(&mut d, "a private channel", |d| d.iter().all(|d| held(d).kind == "P"));
    assert!(refused(me.c.join_channel(&channel.id), "40"));
}

#[test]
#[ignore = "needs the local test server"]
fn conversations_are_opened_closed_and_come_back() {
    let s = Server::get();
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let mut d = [Device::new(&s.url, &me.c), Device::new(&s.url, &me.c)];
    let ids = [alice.me().unwrap().id, bob.me().unwrap().id];
    let pick = |d: &mut [Device; 2], names: &[&str]| {
        d[0].app.open_dm();
        rest(d, 0.3);
        for n in names {
            d[0].type_in("Search for people", n);
            shown(d, 0, &format!("@{n}"));
            d[0].click(&format!("@{n}"));
        }
        d[0].click("Go");
        until(d, "the conversation", |d| d[0].app.dm.is_none());
        d[0].app.current.clone().unwrap()
    };
    let dm = pick(&mut d, &["alice"]);
    assert_eq!(dm, me.c.direct(&ids[0]).unwrap().id);
    let group = pick(&mut d, &["alice", "bob"]);
    assert_eq!(group, me.c.group_channel(&ids).unwrap().id);
    // without a message a conversation is only where it was opened
    send(&alice, &dm, "", "hello");
    send(&alice, &group, "", "hello all");
    until(&mut d, "both conversations on both devices", |d| d.iter().all(|d| has(d, &dm) && has(d, &group)));
    d[1].open(&dm);
    d[1].open(&group);
    rest(&mut d, 1.0);
    let hidden = |d: &Device, id: &str| d.app.channels.iter().find(|c| c.id == id).is_none_or(|c| d.app.dm_hidden(c));
    d[1].open(me.c.channels(&d[1].app.teams[0].id).unwrap().iter().find(|c| c.name == "town-square").unwrap().id.as_str());
    for id in [&dm, &group] {
        assert!(!hidden(&d[0], id) && !hidden(&d[1], id));
        d[0].app.close_conversation(id);
        until(&mut d, "a closed conversation on both devices", |d| d.iter().all(|d| hidden(d, id)));
    }
    until(&mut d, "the closing on the server", |_| me.c.preferences().unwrap().iter().filter(|p| ["direct_channel_show", "group_channel_show"].contains(&p["category"].as_str().unwrap_or("")) && p["value"] == "false").count() == 2);
    assert!(hidden(&Device::new(&s.url, &me.c), &dm), "open again after a restart");
    // a new message brings it back
    send(&alice, &dm, "", "still there?");
    until(&mut d, "the conversation with its new message", |d| d.iter().all(|d| !hidden(d, &dm) && d.app.unread.contains_key(&dm)));
    assert!(hidden(&d[0], &group));
    // to myself
    d[0].app.open_my_profile();
    shown(&mut d, 0, "Message yourself");
    d[0].click("Message yourself");
    let mine = me.c.direct(&me.id).unwrap().id;
    until(&mut d, "my own conversation", |d| d[0].app.current.as_deref() == Some(mine.as_str()));
}

#[test]
#[ignore = "needs the local test server"]
fn favorites_mutes_and_read_marks_follow_to_the_other_device() {
    let s = Server::get();
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let (team, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    // one device with the app's own groups, one with the server's categories: the same favorites
    let cats = Config { settings: Settings { server_categories: Some(true), ..Default::default() }, ..Default::default() };
    let own = Config { settings: Settings { server_categories: Some(false), ..Default::default() }, ..Default::default() };
    let mut d = [Device::with(&s.url, &me.c, own), Device::with(&s.url, &me.c, cats)];
    until(&mut d, "categories", |d| d[1].app.cats.active());
    for (by, on) in [(0, true), (1, false), (1, true), (0, false)] {
        d[by].app.toggle_favorite(channel.id.clone());
        until(&mut d, &format!("favorite {on} by {by} on both"), |d| d.iter().all(|d| d.app.fav.favs.contains(&channel.id) == on));
        until(&mut d, "the favorite on the server", |_| me.c.favorite_ids().unwrap().contains(&channel.id) == on);
        rest(&mut d, 1.0);
        assert!(d.iter().all(|d| d.app.fav.favs.contains(&channel.id) == on && d.app.status.is_empty()), "it did not stay: {:?}", d[by].app.status);
    }
    for on in [true, false] {
        d[0].app.toggle_mute(channel.id.clone());
        until(&mut d, "the mute on both", |d| d.iter().all(|d| d.app.fav.muted.contains(&channel.id) == on));
        until(&mut d, "the answer", |d| !d[0].app.fav.is_busy(&format!("mute:{}", channel.id))); // (a click before it does nothing)
        until(&mut d, "the mute on the server", |_| me.c.my_notify_props(&channel.id).unwrap().mark_mentions_only == on);
    }
    for text in ["one", "two"] {
        send(&alice, &channel.id, "", text);
    }
    until(&mut d, "two unread", |d| d.iter().all(|d| d.app.unread.get(&channel.id).is_some_and(|u| u.0 == 2)));
    let ctx = d[0].app.ctx.clone();
    d[0].app.row_apply(&ctx, RowAct::Read(channel.id.clone()));
    until(&mut d, "a read channel", |d| d.iter().all(|d| !d.app.unread.contains_key(&channel.id)));
    until(&mut d, "a read channel on the server", |_| unread(&me.c, &team, &channel.id).0 == 0);
    d[0].app.row_apply(&ctx, RowAct::Unread(channel.id.clone()));
    until(&mut d, "one unread", |d| d.iter().all(|d| d.app.unread.get(&channel.id).is_some_and(|u| u.0 == 1)));
    assert_eq!(unread(&me.c, &team, &channel.id).0, 1);
    // everything, with the question
    d[1].app.ask_read_all();
    rest(&mut d, 0.3);
    d[1].click("Mark all read");
    until(&mut d, "nothing unread", |d| d.iter().all(|d| d.app.unread.is_empty()));
    until(&mut d, "nothing unread on the server", |_| unread(&me.c, &team, &channel.id).0 == 0);
}

#[test]
#[ignore = "needs the local test server"]
fn categories_are_made_filled_sorted_and_deleted_on_both_devices() {
    let s = Server::get();
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let rooms = [room(&alice, &bob).1, room(&alice, &bob).1];
    rooms.iter().for_each(|r| drop(me.c.join_channel(&r.id).unwrap()));
    let on = || Config { settings: Settings { server_categories: Some(true), ..Default::default() }, ..Default::default() };
    let mut d = [Device::with(&s.url, &me.c, on()), Device::with(&s.url, &me.c, on())];
    until(&mut d, "categories", |d| d.iter().all(|d| d.app.cats.active() && rooms.iter().all(|r| has(d, &r.id))));
    let team = d[0].app.team_id().unwrap().to_string();
    // the state both devices and the server must reach
    let all = |d: &mut [Device; 2], what: &str, is: &dyn Fn(&[crate::categories::Category]) -> bool| {
        until(d, what, |d| d.iter().all(|d| is(&d.app.cats.list) && !d.app.cats.busy()));
        let there = crate::categories::parse(&me.c.get_value(&format!("/users/{}/teams/{team}/channels/categories", me.id)).unwrap());
        assert!(is(&there), "{what}: not on the server");
        assert!(d[0].app.status.is_empty(), "{}", d[0].app.status);
    };
    let named = |l: &[crate::categories::Category], name: &str| l.iter().find(|c| c.kind == Kind::Custom && c.name == name).cloned();
    d[0].app.cats_apply(CatAct::New);
    rest(&mut d, 0.3);
    d[0].type_in("Category name", "Work");
    d[0].click("Create");
    all(&mut d, "the new category", &|l| named(l, "Work").is_some());
    let id = named(&d[0].app.cats.list, "Work").unwrap().id;
    for r in &rooms {
        d[0].app.cats_apply(CatAct::MoveChan { channel: r.id.clone(), to: id.clone() });
        all(&mut d, "the channel in it", &|l| named(l, "Work").is_some_and(|c| c.ids.contains(&r.id)));
    }
    let first = named(&d[0].app.cats.list, "Work").unwrap().ids[0].clone();
    d[0].app.cats_apply(CatAct::Sort(id.clone(), Sort::Manual));
    all(&mut d, "sorted by hand", &|l| named(l, "Work").is_some_and(|c| c.sort == Sort::Manual));
    d[0].app.cats_apply(CatAct::Shift { cat: id.clone(), channel: first.clone(), delta: 1 });
    all(&mut d, "the other order", &|l| named(l, "Work").is_some_and(|c| c.ids.len() == 2 && c.ids[1] == first));
    d[1].app.cats_apply(CatAct::Sort(id.clone(), Sort::Recent));
    all(&mut d, "sorted by time", &|l| named(l, "Work").is_some_and(|c| c.sort == Sort::Recent));
    d[1].app.cats_apply(CatAct::Collapse(id.clone()));
    all(&mut d, "folded", &|l| named(l, "Work").is_some_and(|c| c.collapsed));
    let place = |l: &[crate::categories::Category]| l.iter().position(|c| c.id == id).unwrap();
    let before = place(&d[0].app.cats.list);
    let delta = if before == 0 { 1 } else { -1 };
    d[0].app.cats_apply(CatAct::MoveCat(id.clone(), delta));
    all(&mut d, "the category moved", &|l| place(l) as i32 == before as i32 + delta);
    d[0].app.cats_apply(CatAct::Rename(id.clone()));
    rest(&mut d, 0.3);
    d[0].type_in("Category name", "Play");
    d[0].click("Rename");
    all(&mut d, "the new name", &|l| named(l, "Play").is_some() && named(l, "Work").is_none());
    d[1].app.cats_apply(CatAct::Delete(id.clone()));
    rest(&mut d, 0.3);
    d[1].click("Delete");
    all(&mut d, "the channels back home", &|l| named(l, "Play").is_none() && l.iter().any(|c| c.kind == Kind::Channels && rooms.iter().all(|r| c.ids.contains(&r.id))));
}

#[test]
#[ignore = "needs the local test server"]
fn everyone_in_a_big_channel_is_told_only_after_a_question() {
    let s = Server::get();
    let (admin, alice, bob) = (s.login("admin"), s.login("alice"), s.login("bob"));
    let others = [person(&s), person(&s), person(&s)];
    let (team, channel) = room(&alice, &bob);
    let mut d = [Device::new(&s.url, &alice), Device::new(&s.url, &others[0].c)];
    d[0].open(&channel.id);
    let say = |d: &mut [Device; 2], text: &str| {
        d[0].app.draft = text.into();
        d[0].enter(false);
    };
    // two people: sent at once
    say(&mut d, "@here you two");
    until(&mut d, "the message", |d| d[0].app.posts.iter().any(|p| p.message == "@here you two"));
    admin.join_channel(&channel.id).unwrap();
    others.iter().for_each(|o| drop(o.c.join_channel(&channel.id).unwrap()));
    until(&mut d, "the channel", |d| has(&d[1], &channel.id));
    others[0].c.mark_read(&channel.id).unwrap();
    // (the size of a channel is remembered for a while)
    d[0].app.mass.counts.clear();
    say(&mut d, "@channel all of you");
    shown(&mut d, 0, "This message can notify up to 5 people in this channel.");
    d[0].click("Cancel");
    rest(&mut d, 1.0);
    assert!(d[0].app.draft == "@channel all of you" && bob.posts(&channel.id).unwrap().iter().all(|p| p.message != "@channel all of you"));
    d[0].enter(false);
    shown(&mut d, 0, "This message can notify up to 5 people in this channel.");
    d[0].click("Send");
    until(&mut d, "the message and its mention", |d| d[0].app.posts.iter().any(|p| p.message == "@channel all of you") && d[1].app.unread.get(&channel.id).is_some_and(|u| u.1 == 1));
    assert_eq!(unread(&others[0].c, &team, &channel.id).1, 1);
}
