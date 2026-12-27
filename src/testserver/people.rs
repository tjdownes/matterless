// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The whole app: people (cards, presence), teams, what is told and what is not, and links across teams.

use super::device::{Device, Relay, rest, shown, until};
use super::*;
use crate::custom_status::DndFor;
use crate::notify::SHOWN;
use crate::permalink::{self, Link};
use crate::store::Config;
use crate::teams::MenuAct;

#[test]
#[ignore = "needs the local test server"]
fn my_profile_is_changed_and_shown_on_my_card() {
    let Some(s) = Server::get() else { return };
    let me = person(&s);
    let mut d = [Device::new(&s.url, &me.c), Device::new(&s.url, &s.login("bob"))];
    d[0].app.open_my_profile();
    shown(&mut d, 0, "Message yourself");
    for (field, value) in [("First name", "Test"), ("Last name", "Person"), ("Nickname", "Testy"), ("Position", "Tester")] {
        d[0].type_in(field, value);
    }
    d[0].click("Save");
    until(&mut d, "the saved profile", |d| d[0].app.me.as_ref().is_some_and(|m| m.first_name == "Test"));
    let there = me.c.me().unwrap();
    assert_eq!([&there.first_name, &there.last_name, &there.nickname, &there.position], ["Test", "Person", "Testy", "Tester"]);
    d[1].app.open_profile(me.id.clone());
    for text in ["Test Person", "Tester"] {
        shown(&mut d, 1, text);
    }
    d[1].click("Message");
    until(&mut d, "the conversation", |d| d[1].app.current.as_ref().is_some_and(|c| d[1].app.channels.iter().any(|x| x.id == *c && x.kind == "D" && x.name.contains(&me.id))));
}

#[test]
#[ignore = "needs the local test server"]
fn presence_and_do_not_disturb_are_seen_by_others_and_kept() {
    let Some(s) = Server::get() else { return };
    let (alice, me) = (s.login("alice"), person(&s));
    let dm = alice.direct(&me.id).unwrap().id;
    send(&alice, &dm, "", "hello");
    let mut d = [Device::new(&s.url, &me.c), Device::new(&s.url, &alice)];
    d[1].open(&dm);
    let sees = |d: &Device| d.app.who.presence.get(&me.id).copied();
    for (word, look) in [("away", crate::Presence::Away), ("offline", crate::Presence::Offline), ("online", crate::Presence::Online)] {
        d[0].app.cmd(Cmd::SetStatus(me.id.clone(), word.into()));
        until(&mut d, word, |d| sees(&d[0]) == Some(look));
        d[1].skip += 61.0; // (the server tells others nothing: the app asks once a minute)
        until(&mut d, word, |d| sees(&d[1]) == Some(look));
    }
    let soon = DndFor::ALL[1];
    d[0].app.set_dnd(soon);
    until(&mut d, "do not disturb", |d| d[0].app.dnd_now());
    until(&mut d, "do not disturb on the server", |_| me.c.my_status(&me.id).unwrap().0 == "dnd");
    d[1].skip += 61.0;
    until(&mut d, "do not disturb", |d| sees(&d[1]) == Some(crate::Presence::Dnd));
    let (status, end) = me.c.my_status(&me.id).unwrap();
    let want = soon.end(&crate::dates::now()).unwrap();
    assert!(status == "dnd" && end.is_some_and(|e| (e - want).abs() < 90), "{status} {end:?} {want}");
    // another device of mine knows it, and when it ends
    let again = Device::new(&s.url, &me.c);
    assert!(again.app.dnd_now() && again.app.cstat.dnd_until == end && again.app.dnd_label().is_some());
}

/// Which messages make a notification: the rules of the account and of the channel, as the server delivers them.
#[test]
#[ignore = "needs the local test server"]
fn only_what_i_asked_for_is_told() {
    let Some(s) = Server::get() else { return };
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let (_, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    let dm = alice.direct(&me.id).unwrap().id;
    let mut d = [Device::with(&s.url, &me.c, Config { notifications: true, ..Default::default() })];
    rest(&mut d, 1.0);
    // what is told of one message (each is followed by one that must be told, so silence is not just slowness); one per channel in 3 s
    let told = |d: &mut [Device; 1], channel: &str, root: &str, text: &str| {
        SHOWN.with(|s| s.borrow_mut().clear());
        d[0].skip += 5.0;
        rest(d, 0.1);
        let id = send(&alice, channel, root, text).id;
        rest(d, 1.0);
        d[0].skip += 5.0;
        rest(d, 0.1);
        let last = unique();
        send(&bob, &bob.direct(&me.id).unwrap().id, "", &last);
        until(d, "the last notification", |_| SHOWN.with(|s| s.borrow().iter().any(|n| n.1 == last)));
        (id, SHOWN.with(|s| s.borrow().iter().filter(|n| n.1 != last).cloned().collect::<Vec<_>>()))
    };
    let room_title = "alice in # Integration test".to_string();
    let at_me = format!("@{} look", me.name);
    assert_eq!(told(&mut d, &dm, "", "hello you").1, [("alice".to_string(), "hello you".to_string())]);
    assert!(told(&mut d, &channel.id, "", "nobody in particular").1.is_empty());
    assert_eq!(told(&mut d, &channel.id, "", &at_me).1, [(room_title.clone(), at_me.clone())]);
    assert_eq!(told(&mut d, &channel.id, "", "@channel all").1, [(room_title.clone(), "@channel all".to_string())]);
    // a word of mine, and @channel switched off
    d[0].app.patch_notify("mention_keys", "pineapple");
    until(&mut d, "the word saved", |d| !d[0].app.sp.notify_busy); // (Settings waits as well)
    d[0].app.patch_notify("channel", "false");
    until(&mut d, "the settings on the server", |_| { let p = me.c.get_value("/users/me").unwrap()["notify_props"].clone(); p["mention_keys"] == "pineapple" && p["channel"] == "false" });
    rest(&mut d, 1.0);
    assert_eq!(told(&mut d, &channel.id, "", "a pineapple, please").1.len(), 1);
    assert!(told(&mut d, &channel.id, "", "@channel all again").1.is_empty());
    // a thread I wrote in (the server knows the settings of someone who just joined only after they saved one: mtl-gztg)
    me.c.set_muted(&channel.id, false).unwrap();
    let root = send(&me.c, &channel.id, "", "my question").id;
    rest(&mut d, 1.0);
    d[0].app.patch_notify("desktop_threads", "all");
    until(&mut d, "the settings on the server", |_| me.c.get_value("/users/me").unwrap()["notify_props"]["desktop_threads"] == "all");
    rest(&mut d, 1.0);
    assert_eq!(told(&mut d, &channel.id, &root, "an answer").1.len(), 1);
    // muted, and in do not disturb
    d[0].app.toggle_mute(channel.id.clone());
    until(&mut d, "the mute", |_| me.c.my_notify_props(&channel.id).unwrap().mark_mentions_only);
    rest(&mut d, 1.0);
    assert!(told(&mut d, &channel.id, "", "nobody in a muted channel").1.is_empty());
    d[0].app.set_dnd(DndFor::ALL[1]);
    until(&mut d, "do not disturb", |_| me.c.my_status(&me.id).unwrap().0 == "dnd");
    SHOWN.with(|s| s.borrow_mut().clear());
    d[0].skip += 5.0;
    send(&alice, &dm, "", "psst");
    until(&mut d, "the unread message", |d| d[0].app.unread.contains_key(&dm));
    rest(&mut d, 1.0);
    assert!(SHOWN.with(|s| s.borrow().is_empty()), "told in do not disturb");
}

#[test]
#[ignore = "needs the local test server"]
fn after_a_lost_connection_the_messages_and_counts_are_there() {
    let Some(s) = Server::get() else { return };
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let rooms = [room(&alice, &bob).1, room(&alice, &bob).1];
    rooms.iter().for_each(|r| drop(me.c.join_channel(&r.id).unwrap()));
    let old = send(&alice, &rooms[0].id, "", "before").id;
    let relay = Relay::new(&s);
    let mut d = [Device::new(&relay.url, &me.c)];
    d[0].open(&rooms[0].id);
    until(&mut d, "the first message", |d| d[0].app.posts.iter().any(|p| p.id == old));
    relay.cut(true);
    until(&mut d, "lost connection", |d| d[0].app.ws_fails > 0);
    let missed: Vec<String> = (0..3).map(|n| send(&alice, &rooms[0].id, "", &format!("missed {n}")).id).collect();
    alice.edit_post(&old, "before, edited").unwrap();
    alice.add_reaction(&alice.me().unwrap().id, &old, "+1").unwrap();
    send(&alice, &rooms[1].id, "", &format!("@{} there", me.name));
    send(&alice, &rooms[1].id, "", "and there");
    rest(&mut d, 1.0);
    assert!(d[0].app.posts.iter().all(|p| !missed.contains(&p.id)));
    relay.cut(false);
    super::device::within(60, &mut d, "what was missed", |d| {
        let a = &d[0].app;
        a.ws_fails == 0 && missed.iter().all(|m| a.posts.iter().any(|p| p.id == *m)) && a.unread.get(&rooms[1].id) == Some(&(2, 1)) && a.posts.iter().any(|p| p.id == old && p.message == "before, edited" && p.metadata.reactions.len() == 1)
    });
    // and it is live again
    let new = send(&alice, &rooms[0].id, "", "after").id;
    until(&mut d, "a new message", |d| d[0].app.posts.last().is_some_and(|p| p.id == new));
    let order: Vec<&str> = d[0].app.posts.iter().filter(|p| !p.is_system()).map(|p| p.message.as_str()).collect();
    assert_eq!(order, ["before, edited", "missed 0", "missed 1", "missed 2", "after"]);
}

#[test]
#[ignore = "needs the local test server"]
fn a_team_is_made_joined_ordered_and_left() {
    let Some(s) = Server::get() else { return };
    let (admin, owner, guest) = (s.login("admin"), person(&s), person(&s));
    let mut d = [Device::new(&s.url, &owner.c), Device::new(&s.url, &guest.c)];
    let home = d[0].app.teams[0].id.clone();
    let name = unique();
    d[0].app.open_create_team();
    rest(&mut d, 0.3);
    d[0].type_in("Team name", &name);
    d[0].click("Create team");
    until(&mut d, "the new team on screen", |d| d[0].app.teams.get(d[0].app.team).is_some_and(|t| t.display_name == name) && !d[0].app.channels.is_empty());
    let id = d[0].app.teams[d[0].app.team].id.clone();
    let _undo = Undo("a test team's archiving", || admin.raw("DELETE", &format!("/teams/{id}"), None).map(drop).map_err(|e| e.to_string()));

    // joined with the link of the invite window
    let code = owner.c.get_value(&format!("/teams/{id}")).unwrap()["invite_id"].as_str().unwrap().to_string();
    d[1].app.open_join_team();
    rest(&mut d, 0.3);
    d[1].type_in("Invite link or code", &crate::teamdlg::invite_link(&s.url, &code).unwrap());
    d[1].click("Join with invite");
    until(&mut d, "the joined team on screen", |d| d[1].app.team_id() == Some(id.as_str()) && !d[1].app.channels.is_empty());
    let square = |c: &Client, team: &str| c.channels(team).unwrap().into_iter().find(|c| c.name == "town-square").unwrap().id;

    // the badge of a team that is not open
    let back = d[1].app.teams.iter().position(|t| t.id == home).unwrap();
    d[1].app.select_team(back);
    until(&mut d, "the first team", |d| d[1].app.team_id() == Some(home.as_str()) && !d[1].app.channels.is_empty());
    rest(&mut d, 1.0);
    let post = send(&owner.c, &square(&owner.c, &id), "", &format!("@{} hello", guest.name)).id;
    until(&mut d, "a mention in the other team", |d| d[1].app.team_state.unread.get(&id).is_some_and(|u| u.1 == 1));

    // a link into the team that is not open
    let link = permalink::parse(&s.url, &permalink::link(&s.url, &name, &post).unwrap()).unwrap();
    assert_eq!(link, Link::Post(post.clone()));
    d[1].app.open_link(link);
    until(&mut d, "the linked message", |d| d[1].app.team_id() == Some(id.as_str()) && d[1].app.posts.iter().any(|p| p.id == post));

    // the order is the account's
    let slot = d[1].app.teams.iter().position(|t| t.id == home).unwrap();
    d[1].app.move_team(&id, if slot == 0 { 0 } else { 2 });
    let order: Vec<String> = d[1].app.teams.iter().map(|t| t.id.clone()).collect();
    until(&mut d, "the order on the server", |_| guest.c.teams_order().unwrap() == order.join(","));
    assert_eq!(Device::new(&s.url, &guest.c).app.teams.iter().map(|t| t.id.clone()).collect::<Vec<_>>(), order);

    let i = d[1].app.teams.iter().position(|t| t.id == id).unwrap();
    d[1].app.team_act(i, MenuAct::Leave);
    rest(&mut d, 0.3);
    d[1].click("Leave team");
    until(&mut d, "the end of the team here", |d| d[1].app.teams.iter().all(|t| t.id != id) && d[1].app.team_id() == Some(home.as_str()));
    assert!(guest.c.teams().unwrap().iter().all(|t| t.id != id));
}

#[test]
#[ignore = "needs the local test server"]
fn a_link_to_a_channel_i_am_not_in_asks_before_it_joins() {
    let Some(s) = Server::get() else { return };
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let (_, channel) = room(&alice, &bob);
    let post = send(&alice, &channel.id, "", "come and see").id;
    let secret = Room(alice.clone(), alice.create_channel(&alice.teams().unwrap().iter().find(|t| t.name == "test").unwrap().id, &unique(), "Private test", "", true).unwrap());
    let hidden = send(&alice, &secret.id, "", "not for you").id;
    let mut d = [Device::new(&s.url, &me.c)];
    d[0].app.open_link(Link::Post(post.clone()));
    shown(&mut d, 0, "Join channel");
    let member = || alice.channel_members(&channel.id, 0, 50).unwrap().0.iter().any(|m| m.0 == me.id);
    assert!(!member(), "joined without a question");
    d[0].click("Join channel");
    until(&mut d, "the linked message", |d| d[0].app.current.as_deref() == Some(channel.id.as_str()) && d[0].app.posts.iter().any(|p| p.id == post));
    assert!(member());
    d[0].app.open_link(Link::Post(hidden));
    until(&mut d, "a refusal", |d| !d[0].app.seeking_any() && !d[0].app.status.is_empty() && !d[0].app.status.ends_with('…'));
    assert!(d[0].app.jump.is_none() && d[0].app.current.as_deref() == Some(channel.id.as_str()) && d[0].app.posts.iter().all(|p| p.message != "not for you"));
    // to a person: the conversation, or their card
    d[0].app.open_link(permalink::parse(&s.url, &permalink::dm_link(&s.url, "test", "alice").unwrap()).unwrap());
    until(&mut d, "alice", |d| d[0].app.profile_modal() || d[0].app.channels.iter().any(|c| Some(&c.id) == d[0].app.current.as_ref() && c.kind == "D"));
}
