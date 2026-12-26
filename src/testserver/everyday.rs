// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The whole app: what goes on in a channel around the messages (typing, history, previews), and the smaller windows.

use super::device::{Device, rest, shown, until};
use super::*;
use crate::embeds::Embed;
use crate::teams::MenuAct;
use eframe::egui;

#[test]
#[ignore = "needs the local test server"]
fn typing_is_seen_by_the_others_in_the_channel_and_in_the_thread() {
    let Some(s) = Server::get() else { return };
    let (alice, bob) = (s.login("alice"), s.login("bob"));
    let (_, channel) = room(&alice, &bob);
    let root = send(&alice, &channel.id, "", "a question").id;
    let mut d = [Device::new(&s.url, &alice), Device::new(&s.url, &bob)];
    d.iter_mut().for_each(|d| d.open(&channel.id));
    until(&mut d, "the message", |d| d.iter().all(|d| d.app.posts.iter().any(|p| p.id == root)));
    let field = d[0].app.boxes.ids[0].expect("the message box");
    d[0].app.ctx.memory_mut(|m| m.request_focus(field));
    rest(&mut d, 0.3);
    d[0].frame(vec![egui::Event::Text("I am wri".into())]);
    shown(&mut d, 1, "alice is typing…");
    d[0].app.draft = "I am writing".into();
    d[0].enter(false);
    until(&mut d, "the message sent", |d| d[1].app.posts.iter().any(|p| p.message == "I am writing"));
    rest(&mut d, 0.3);
    assert!(d[1].all("alice is typing…").is_empty(), "still typing after the message");
    // in the thread: seen by who has the thread open, once, and not under the channel
    d.iter_mut().for_each(|d| d.app.open_thread(root.clone()));
    until(&mut d, "the thread on both", |d| d.iter().all(|d| d.app.thread.as_ref().is_some_and(|t| !t.posts.is_empty())));
    rest(&mut d, 0.3);
    let field = d[0].app.boxes.ids[1].expect("the reply box");
    d[0].app.ctx.memory_mut(|m| m.request_focus(field));
    rest(&mut d, 0.3);
    d[0].frame(vec![egui::Event::Text("I ans".into())]);
    shown(&mut d, 1, "alice is typing…");
    assert_eq!(d[1].all("alice is typing…").len(), 1);
    d[1].app.close_thread();
    rest(&mut d, 0.3);
    assert!(d[1].all("alice is typing…").is_empty(), "typing in a thread shows under the channel");
}

#[test]
#[ignore = "needs the local test server"]
fn older_messages_are_loaded_page_by_page() {
    let Some(s) = Server::get() else { return };
    let (alice, bob) = (s.login("alice"), s.login("bob"));
    let (_, channel) = room(&alice, &bob);
    const N: usize = 130; // three pages
    for n in 0..N {
        send(&alice, &channel.id, "", &format!("m{n:03}"));
    }
    let mut d = [Device::new(&s.url, &bob)];
    d[0].size.y = 9000.0; // (everything loaded is in view, and so is the button above it)
    d[0].open(&channel.id);
    let texts = |d: &Device| d.app.posts.iter().filter(|p| !p.is_system()).map(|p| p.message.clone()).collect::<Vec<_>>();
    until(&mut d, "the newest page", |d| texts(&d[0]).last().is_some_and(|t| t == "m129"));
    assert!(texts(&d[0]).len() < N, "all at once");
    for _ in 0..6 {
        if texts(&d[0]).len() == N { break }
        let had = texts(&d[0]).len();
        shown(&mut d, 0, "Load earlier messages");
        d[0].click("Load earlier messages");
        until(&mut d, "an older page", |d| texts(&d[0]).len() > had);
        rest(&mut d, 0.3);
    }
    assert_eq!(texts(&d[0]), (0..N).map(|n| format!("m{n:03}")).collect::<Vec<_>>());
}

/// What the channel says about itself, and the preview of a message that is linked and of a page of the web (the test is the web site).
#[test]
#[ignore = "needs the local test server"]
fn notices_and_previews_are_shown() {
    let Some(s) = Server::get() else { return };
    let (admin, alice, bob, me) = (s.login("admin"), s.login("alice"), s.login("bob"), person(&s));
    let (_, channel) = room(&alice, &bob);
    let mut d = [Device::new(&s.url, &bob)];
    d[0].open(&channel.id);
    me.c.join_channel(&channel.id).unwrap();
    me.c.leave_channel(&channel.id).unwrap();
    until(&mut d, "the notices", |d| ["system_join_channel", "system_leave_channel"].iter().all(|k| d[0].app.posts.iter().any(|p| p.kind == *k && p.message.contains(&me.name))));

    let quoted = send(&alice, &channel.id, "", "worth quoting").id;
    let link = crate::permalink::link(&s.url, "test", &quoted).unwrap();
    send(&alice, &channel.id, "", &link);
    until(&mut d, "the quote", |d| d[0].app.posts.iter().any(|p| p.message == link && matches!(p.metadata.embeds.first(), Some(Embed::Quote { text, .. }) if text == "worth quoting")));

    let _one = global();
    let _allowed = patch(&admin, "ServiceSettings", json!({"AllowedUntrustedInternalConnections": MAIL_HOST, "EnableLinkPreviews": true}));
    let html = r#"<html><head><meta property="og:title" content="A page"><meta property="og:site_name" content="The site"><meta property="og:description" content="About it"></head></html>"#;
    let site = crate::testhttp::serve(usize::MAX, move |_| format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", html.len()).into_bytes());
    let page = format!("http://{MAIL_HOST}:{}/{}", site.rsplit(':').next().unwrap(), unique());
    send(&alice, &channel.id, "", &page);
    until(&mut d, "the card", |d| d[0].app.posts.iter().any(|p| p.message == page && matches!(p.metadata.embeds.first(), Some(Embed::Card { site, title, text, .. }) if (site.as_str(), title.as_str(), text.as_str()) == ("The site", "A page", "About it"))));
    shown(&mut d, 0, "A page");
}

#[test]
#[ignore = "needs the local test server"]
fn the_switcher_finds_channels_and_people() {
    let Some(s) = Server::get() else { return };
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let team = alice.teams().unwrap().iter().find(|t| t.name == "test").unwrap().id.clone();
    let name = unique();
    let channel = Room(alice.clone(), alice.create_channel(&team, &name, &name, "", false).unwrap());
    me.c.join_channel(&channel.id).unwrap();
    let mut d = [Device::new(&s.url, &me.c)];
    let enter = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    for (query, section, kind) in [(name.as_str(), "Find channels", "O"), ("bob", "PEOPLE", "D")] {
        d[0].app.switcher = Some(Default::default());
        rest(&mut d, 0.3);
        d[0].type_in("Jump to a channel or person", query);
        shown(&mut d, 0, section);
        d[0].frame(vec![enter(true), enter(false)]);
        until(&mut d, "the place chosen", |d| d[0].app.switcher.is_none() && d[0].app.channels.iter().any(|c| Some(&c.id) == d[0].app.current.as_ref() && c.kind == kind));
    }
    assert_eq!(d[0].app.current, Some(me.c.direct(&bob.me().unwrap().id).unwrap().id));
}

#[test]
#[ignore = "needs the local test server"]
fn my_picture_is_changed_and_seen_by_others() {
    let Some(s) = Server::get() else { return };
    let me = person(&s);
    let mut d = [Device::new(&s.url, &me.c)];
    let path = std::env::temp_dir().join(format!("{}.png", unique()));
    let mut red = Vec::new();
    image::RgbaImage::from_pixel(64, 64, image::Rgba([200, 20, 20, 255])).write_to(&mut std::io::Cursor::new(&mut red), image::ImageFormat::Png).unwrap();
    std::fs::write(&path, red).unwrap();
    d[0].app.open_my_profile();
    d[0].app.upload_picture(path.clone());
    until(&mut d, "the picture", |d| d[0].app.ok_status == "Picture changed.");
    std::fs::remove_file(&path).unwrap();
    let seen = image::load_from_memory(&s.login("bob").avatar(&me.id).unwrap()).unwrap().to_rgba8();
    let p = seen.get_pixel(seen.width() / 2, seen.height() / 2).0;
    assert!(p[0] > 180 && p[1] < 60 && p[2] < 60, "{p:?}");
}

/// The team's windows, used by its owner while a member looks on.
#[test]
#[ignore = "needs the local test server"]
fn the_windows_of_a_team_change_it_for_its_members() {
    let Some(s) = Server::get() else { return };
    let (admin, owner, guest) = (s.login("admin"), person(&s), person(&s));
    let name = unique();
    let team = owner.c.raw("POST", "/teams", Some(json!({"name": name, "display_name": name, "type": "O"}))).unwrap()["id"].as_str().unwrap().to_string();
    let _undo = Undo("a test team's archiving", || admin.raw("DELETE", &format!("/teams/{team}"), None).map(drop).map_err(|e| e.to_string()));
    let mut d = [Device::new(&s.url, &owner.c), Device::new(&s.url, &guest.c)];
    let at = |d: &Device| d.app.teams.iter().position(|t| t.id == team);
    let i = at(&d[0]).unwrap();
    d[0].app.select_team(i);
    d[0].app.team_role_ask(i); // (asked when its menu opens)
    until(&mut d, "my rights in the team", |d| d[0].app.team_state.admin.get(&team) == Some(&true) && d[0].app.team_id() == Some(team.as_str()));

    // people of the server, by name
    d[0].app.team_act(i, MenuAct::Invite);
    rest(&mut d, 0.5);
    d[0].type_in("Search by name or username, then press Enter", &guest.name);
    let enter = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    d[0].frame(vec![enter(true), enter(false)]);
    let row = format!("@{} · In Test", guest.name);
    shown(&mut d, 0, &row);
    d[0].click(&row);
    d[0].click("Add to team…");
    shown(&mut d, 0, "Add 1 person");
    assert!(d[1].app.teams.iter().all(|t| t.id != team), "added without the answer");
    d[0].click("Add 1 person");
    until(&mut d, "the team in the other app", |d| at(&d[1]).is_some());
    d[0].app.team_state.dlg = None;

    d[0].app.team_act(i, MenuAct::Settings);
    shown(&mut d, 0, "Description");
    let new = format!("New {name}");
    d[0].type_in("Team name", &new);
    d[0].type_in("Description", "What it is for");
    d[0].click("Save");
    until(&mut d, "the new name in both apps", |d| d.iter().all(|d| d.app.teams.iter().any(|t| t.id == team && t.display_name == new)));
    let there = admin.get_value(&format!("/teams/{team}")).unwrap();
    assert_eq!(there["description"], "What it is for");
    d[0].click("Access");
    rest(&mut d, 0.3);
    d[0].click("Regenerate invite link");
    rest(&mut d, 0.3);
    d[0].click("Regenerate");
    until(&mut d, "another invite link", |_| owner.c.get_value(&format!("/teams/{team}")).unwrap()["invite_id"] != there["invite_id"]);
    d[0].app.team_state.dlg = None;

    let path = std::env::temp_dir().join(format!("{}.png", unique()));
    std::fs::write(&path, png()).unwrap();
    d[0].app.team_act(i, MenuAct::Settings);
    shown(&mut d, 0, "Description");
    d[0].app.team_icon_picked(&team, path.clone());
    until(&mut d, "the icon", |_| admin.get_value(&format!("/teams/{team}")).unwrap()["last_team_icon_update"].as_i64() > Some(0));
    std::fs::remove_file(&path).unwrap();
    shown(&mut d, 0, "Remove icon…");
    d[0].click("Remove icon…");
    rest(&mut d, 0.3);
    d[0].click("Remove icon");
    until(&mut d, "no icon", |_| admin.get_value(&format!("/teams/{team}")).unwrap()["last_team_icon_update"].as_i64().unwrap_or(0) == 0);
    d[0].app.team_state.dlg = None;

    // roles, and out of the team
    let role = || admin.get_value(&format!("/teams/{team}/members/{}", guest.id)).unwrap();
    d[0].app.team_act(i, MenuAct::Members);
    let on_row = |d: &mut [Device; 2], button: &str| {
        shown(d, 0, &guest.name);
        let y = d[0].all(&guest.name).pop().unwrap().y;
        let at = d[0].all(button).into_iter().min_by(|a, b| (a.y - y).abs().total_cmp(&(b.y - y).abs())).unwrap_or_else(|| panic!("no {button:?}"));
        d[0].press(at);
        rest(d, 0.3);
    };
    for (button, admin) in [("Make admin", true), ("Remove admin", false)] {
        on_row(&mut d, button);
        d[0].click(button);
        until(&mut d, button, |_| role()["scheme_admin"] == admin);
        rest(&mut d, 0.5);
    }
    on_row(&mut d, "Remove");
    d[0].click("Remove from team");
    until(&mut d, "the end of the team in the other app", |d| at(&d[1]).is_none());
    assert!(role()["delete_at"].as_i64() > Some(0));
}

#[test]
#[ignore = "needs the local test server"]
fn a_group_message_is_made_a_channel_in_its_details() {
    let Some(s) = Server::get() else { return };
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let group = me.c.group_channel(&[alice.me().unwrap().id, bob.me().unwrap().id]).unwrap().id;
    send(&me.c, &group, "", "from the group");
    let mut d = [Device::new(&s.url, &me.c)];
    d[0].size.y = 2000.0;
    d[0].open(&group);
    d[0].app.open_details();
    shown(&mut d, 0, "Convert to channel…");
    let name = unique();
    d[0].type_in("Channel name", &name);
    d[0].click("Convert to channel…");
    rest(&mut d, 0.3);
    d[0].click("Convert to channel");
    until(&mut d, "a private channel", |d| d[0].app.channels.iter().any(|c| c.id == group && c.kind == "P" && c.display_name == name));
    let _undo = Undo("a test channel", || me.c.archive_channel(&group).map_err(|e| e.to_string()));
    assert!(me.c.posts(&group).unwrap().iter().any(|p| p.message == "from the group"));
}

#[test]
#[ignore = "needs the local test server"]
fn the_message_box_offers_people_the_server_knows() {
    let Some(s) = Server::get() else { return };
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s)); // (alice's app has not heard of the new person)
    let (_, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    let mut d = [Device::new(&s.url, &alice)];
    d[0].open(&channel.id);
    let field = d[0].app.boxes.ids[0].expect("the message box");
    d[0].app.ctx.memory_mut(|m| m.request_focus(field));
    rest(&mut d, 0.3);
    let (start, _) = me.name.split_at(me.name.len() - 2);
    d[0].frame(vec![egui::Event::Text(format!("hi @{start}"))]);
    until(&mut d, "the person offered", |d| d[0].app.comp.open.is_some());
    shown(&mut d, 0, &format!("@{}  In Test", me.name));
    let enter = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    d[0].frame(vec![enter(true), enter(false)]);
    rest(&mut d, 0.3);
    assert_eq!(d[0].app.draft, format!("hi @{} ", me.name));
    assert!(bob.posts(&channel.id).unwrap().iter().all(|p| !p.message.starts_with("hi @")), "Enter sent the message");
}
