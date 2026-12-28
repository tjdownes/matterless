// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The whole app: what can be done with a message, as the sender and a reader see it.

use super::device::{Device, rest, shown, until};
use super::*;
use crate::api::Post;

/// The apps of alice and bob, both with a new channel open.
fn both(s: &Server) -> (String, Room, [Device; 2]) {
    let (alice, bob) = (s.login("alice"), s.login("bob"));
    let (team, channel) = room(&alice, &bob);
    let mut d = [Device::new(&s.url, &alice), Device::new(&s.url, &bob)];
    d.iter_mut().for_each(|d| d.open(&channel.id));
    (team, channel, d)
}

/// The message with this text, as this app holds it.
fn held<'a>(d: &'a Device, text: &str) -> Option<&'a Post> {
    d.app.posts.iter().find(|p| p.message == text && !p.id.is_empty() && d.app.send.unsent.is_empty())
}

/// Typed and sent with Enter by the first app, shown by all: its id.
fn say(d: &mut [Device], text: &str) -> String {
    d[0].app.draft = text.into();
    d[0].enter(false);
    until(d, text, |d| d.iter().all(|d| held(d, text).is_some()));
    rest(d, 0.3);
    held(&d[0], text).unwrap().id.clone()
}

#[test]
#[ignore = "needs the local test server"]
fn a_message_is_sent_edited_and_deleted() {
    let Some(s) = Server::get() else { return };
    let (_, channel, mut d) = both(&s);
    let bob = s.login("bob");
    let id = say(&mut d, "first words");
    assert!(d[0].app.draft.is_empty() && bob.post_by_id(&id).unwrap().message == "first words");
    assert!(!d[1].all("first words").is_empty(), "the reader does not see it");
    d[1].tool("first words", "More actions");
    assert!(d[1].all("Edit").is_empty() && d[1].all("Delete").is_empty() && !d[1].all("Copy text").is_empty(), "a reader is offered to change it");

    d[0].menu("first words", "Edit");
    rest(&mut d, 0.3);
    d[0].replace("better words");
    d[0].click("Save");
    until(&mut d, "the edit", |d| d.iter().all(|d| held(d, "better words").is_some_and(|p| p.id == id && p.edit_at > 0)));
    assert_eq!(bob.post_by_id(&id).unwrap().message, "better words");
    rest(&mut d, 0.3);
    d[0].click("(edited)");
    shown(&mut d, 0, "first words"); // in the window
    d[0].app.history.open = None;

    d[0].menu("better words", "Delete");
    rest(&mut d, 0.3);
    d[0].click("Delete");
    until(&mut d, "the end of the message", |d| d.iter().all(|d| d.app.posts.iter().all(|p| p.id != id)));
    assert!(refused(bob.post_by_id(&id), "404"));
    assert!(bob.posts(&channel.id).unwrap().iter().all(|p| p.id != id));
}

#[test]
#[ignore = "needs the local test server"]
fn an_administrator_changes_and_deletes_the_message_of_another() {
    let Some(s) = Server::get() else { return };
    let (admin, alice, bob) = (s.login("admin"), s.login("alice"), s.login("bob"));
    let (_, channel) = room(&alice, &bob);
    admin.join_channel(&channel.id).unwrap();
    let id = send(&alice, &channel.id, "", "by alice").id;
    let mut d = [Device::new(&s.url, &admin), Device::new(&s.url, &alice)];
    d.iter_mut().for_each(|d| d.open(&channel.id));
    until(&mut d, "message and rights", |d| d.iter().all(|d| held(d, "by alice").is_some()) && d[0].app.history.rights.get(&channel.id).is_some_and(|(_, r)| r.edit && r.delete));
    rest(&mut d, 0.3);
    d[0].menu("by alice", "Edit");
    rest(&mut d, 0.3);
    d[0].replace("by the administrator");
    d[0].click("Save");
    rest(&mut d, 0.3);
    assert_eq!(alice.post_by_id(&id).unwrap().message, "by alice", "changed before the question was answered");
    d[0].click("Save"); // of the question, on top
    until(&mut d, "the edit", |d| d.iter().all(|d| held(d, "by the administrator").is_some_and(|p| p.id == id && p.edit_at > 0)));
    rest(&mut d, 0.3);
    d[0].menu("by the administrator", "Delete");
    rest(&mut d, 0.3);
    d[0].click("Delete");
    until(&mut d, "the end of the message", |d| d.iter().all(|d| d.app.posts.iter().all(|p| p.id != id)));
    assert!(refused(alice.post_by_id(&id), "404"));
}

#[test]
#[ignore = "needs the local test server"]
fn reactions_come_and_go_for_everyone() {
    let Some(s) = Server::get() else { return };
    let (_, _channel, mut d) = both(&s);
    let bob = s.login("bob");
    let id = say(&mut d, "react to this");
    let on_server = || bob.get_value(&format!("/posts/{id}/reactions")).unwrap().as_array().map_or(0, Vec::len);
    d[1].app.toggle_reaction(id.clone(), "+1".into());
    until(&mut d, "the reaction", |d| d.iter().all(|d| held(d, "react to this").unwrap().metadata.reactions.len() == 1));
    rest(&mut d, 1.0);
    assert_eq!(on_server(), 1);
    // a click on the chip joins in, a second one takes it back
    let chip = |n: usize| format!("{} {n}", crate::emoji::lookup("+1").unwrap().glyph);
    for (before, after) in [(1, 2), (2, 1)] {
        d[0].click(&chip(before));
        until(&mut d, "the other count", |d| d.iter().all(|d| held(d, "react to this").unwrap().metadata.reactions.len() == after));
        rest(&mut d, 1.0);
        assert!(on_server() == after && !d[1].all(&chip(after)).is_empty());
    }
}

#[test]
#[ignore = "needs the local test server"]
fn a_message_is_pinned_and_saved_and_found_in_the_windows() {
    let Some(s) = Server::get() else { return };
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let (_, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    // two devices of one person, and another person
    let mut d = [Device::new(&s.url, &me.c), Device::new(&s.url, &me.c), Device::new(&s.url, &bob)];
    d.iter_mut().for_each(|d| d.open(&channel.id));
    let id = say(&mut d, "keep this");
    d[0].menu("keep this", "Pin to channel");
    until(&mut d, "the pin", |d| d.iter().all(|d| held(d, "keep this").unwrap().is_pinned));
    until(&mut d, "the pin on the server", |_| bob.pinned_posts(&channel.id).unwrap().iter().any(|p| p.id == id));
    assert!(!d[2].all("Pinned").is_empty() && held(&d[2], "keep this").unwrap().edit_at == 0);
    d[2].app.open_pinned();
    shown(&mut d, 2, "Jump to message");
    d[2].app.pins.close_lists();

    d[0].tool("keep this", "Save");
    until(&mut d, "the save on both devices", |d| d[..2].iter().all(|d| d.app.pins.flags.contains(&id)));
    until(&mut d, "the save on the server", |_| me.c.flagged_ids().unwrap() == [id.clone()]);
    assert!(!d[2].app.pins.flags.contains(&id), "what one person saves another sees");
    d[1].app.open_saved();
    shown(&mut d, 1, "Unsave");
    d[1].click("Unsave");
    until(&mut d, "the end of the save", |d| d[..2].iter().all(|d| !d.app.pins.flags.contains(&id)));
    until(&mut d, "the end of the save on the server", |_| me.c.flagged_ids().unwrap().is_empty());

    d[0].menu("keep this", "Unpin from channel");
    until(&mut d, "the end of the pin", |d| d.iter().all(|d| !held(d, "keep this").unwrap().is_pinned));
    until(&mut d, "the end of the pin on the server", |_| bob.pinned_posts(&channel.id).unwrap().is_empty());
}

#[test]
#[ignore = "needs the local test server"]
fn marked_unread_from_a_message_on() {
    let Some(s) = Server::get() else { return };
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let (team, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    for text in ["one", "two", "three"] {
        send(&alice, &channel.id, "", text);
    }
    let mut d = [Device::new(&s.url, &me.c), Device::new(&s.url, &me.c)];
    d[0].open(&channel.id);
    until(&mut d, "a read channel", |d| held(&d[0], "three").is_some() && d.iter().all(|d| !d.app.unread.contains_key(&channel.id)));
    until(&mut d, "a read channel on the server", |_| unread(&me.c, &team, &channel.id).0 == 0);
    rest(&mut d, 0.5);
    d[0].menu("two", "Mark as unread");
    until(&mut d, "two unread on both devices", |d| d.iter().all(|d| d.app.unread.get(&channel.id).is_some_and(|u| u.0 == 2)));
    assert_eq!(unread(&me.c, &team, &channel.id).0, 2);
    // open, it stays unread until Esc
    rest(&mut d, 1.0);
    assert_eq!(unread(&me.c, &team, &channel.id).0, 2);
    d[0].app.mark_current_read();
    until(&mut d, "a read channel again", |d| d.iter().all(|d| !d.app.unread.contains_key(&channel.id)));
    until(&mut d, "a read channel on the server again", |_| unread(&me.c, &team, &channel.id).0 == 0);
}

#[test]
#[ignore = "needs the local test server"]
fn a_thread_is_answered_followed_and_left() {
    let Some(s) = Server::get() else { return };
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let (team, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    let mut d = [Device::new(&s.url, &me.c), Device::new(&s.url, &bob)];
    d.iter_mut().for_each(|d| d.open(&channel.id));
    let root = say(&mut d, "a question");
    d[1].tool("a question", "Reply");
    until(&mut d, "the thread", |d| d[1].app.thread.as_ref().is_some_and(|t| t.root == root));
    let answer = |d: &mut [Device; 2], text: &str| {
        d[1].app.thread.as_mut().unwrap().draft = text.into();
        d[1].enter(true);
        until(d, text, |d| d[1].app.thread.as_ref().unwrap().posts.iter().any(|p| p.message == text && p.root_id == root) && d[1].app.send.unsent.is_empty());
    };
    answer(&mut d, "an answer");
    // the one who asked follows it; the reply is in the thread, not in the channel
    until(&mut d, "an unread thread", |d| d[0].app.threads.badge() == 1);
    assert!(held(&d[0], "a question").unwrap().reply_count == 1 && d[0].all("an answer").is_empty());
    d[0].app.open_thread(root.clone());
    until(&mut d, "the thread read", |d| d[0].app.threads.badge() == 0 && d[0].app.thread.as_ref().is_some_and(|t| t.posts.iter().any(|p| p.message == "an answer")));
    let on_server = || me.c.thread_info(&team, &root).unwrap();
    until(&mut d, "the thread read on the server", |_| on_server()["unread_replies"] == 0);
    until(&mut d, "the button", |d| d[0].app.threads.follow_label(&root) == Some(true));
    rest(&mut d, 0.3);
    d[0].click("Unfollow");
    let follows = || me.c.thread_info(&team, &root).is_ok(); // (a 404 when I do not)
    until(&mut d, "the thread not followed", |_| !follows());
    d[0].app.close_thread();
    answer(&mut d, "another answer");
    rest(&mut d, 2.0);
    assert_eq!(d[0].app.threads.badge(), 0, "a thread that was left still counts");
    d[0].app.open_thread(root.clone());
    rest(&mut d, 0.5);
    d[0].click("Follow");
    until(&mut d, "the thread followed", |_| follows());
    d[0].app.close_thread();
    answer(&mut d, "the last answer");
    until(&mut d, "an unread thread again", |d| d[0].app.threads.badge() == 1);
    d[0].app.read_all_threads();
    until(&mut d, "all threads read", |d| d[0].app.threads.badge() == 0 && on_server()["unread_replies"] == 0);
}

#[test]
#[ignore = "needs the local test server"]
fn a_message_is_forwarded_only_out_of_public_channels() {
    let Some(s) = Server::get() else { return };
    let (alice, bob) = (s.login("alice"), s.login("bob"));
    let (team, from) = room(&alice, &bob);
    let name = unique();
    let to = Room(alice.clone(), alice.create_channel(&team, &name, &name, "", false).unwrap());
    bob.join_channel(&to.id).unwrap();
    let secret = Room(alice.clone(), alice.create_channel(&team, &unique(), "Private test", "", true).unwrap());
    let mut d = [Device::new(&s.url, &alice), Device::new(&s.url, &bob)];
    d[0].open(&from.id);
    d[1].open(&to.id);
    let id = send(&alice, &from.id, "", "worth telling").id;
    until(&mut d, "the message", |d| held(&d[0], "worth telling").is_some());
    rest(&mut d, 0.3);
    d[0].menu("worth telling", "Forward");
    rest(&mut d, 0.3);
    d[0].type_in("Find a channel or person", &name);
    d[0].click(&name);
    d[0].click("Forward");
    // the reader sees the link and, under it, the message itself
    let link = format!("/test/pl/{id}");
    until(&mut d, "the forwarded message", |d| d[1].app.posts.iter().any(|p| p.message.ends_with(&link)));
    rest(&mut d, 0.5);
    assert!(!d[1].all("worth telling").is_empty(), "no preview of the forwarded message: {:?}", d[1].texts());
    assert_eq!(d[0].app.current.as_deref(), Some(to.id.as_str()));

    d[0].open(&secret.id);
    say(&mut d[..1], "between us");
    d[0].menu("between us", "Forward");
    rest(&mut d, 0.3);
    assert!(d[0].texts().iter().any(|t| t.contains("can only be shared in ~Private test")));
    d[0].click("Forward");
    until(&mut d, "the message in its own channel", |d| d[0].app.posts.iter().filter(|p| p.channel_id == secret.id && p.message.contains("/test/pl/")).count() == 1);
}

#[test]
#[ignore = "needs the local test server"]
fn an_urgent_message_is_acknowledged() {
    let Some(s) = Server::get() else { return };
    let (_, _channel, mut d) = both(&s);
    let bob = s.login("bob");
    assert!(d[0].app.caps.priority && d[0].app.caps.ack);
    d[0].tap("Message priority");
    d[0].click("Urgent");
    d[0].click("Request acknowledgement");
    d[0].press(eframe::egui::pos2(640.0, 300.0)); // closes the popover
    assert!(d[0].app.send.opts.prio.ack && d[0].app.send.opts.prio.level == Level::Urgent);
    let id = say(&mut d, "read this now");
    assert!(!d[0].app.send.opts.is_set(), "the next message would be urgent too");
    let acks = || bob.post_by_id(&id).unwrap().metadata.acks.len();
    assert!(!d[1].all("URGENT").is_empty() && d[0].all("Acknowledge").is_empty());
    d[1].click("Acknowledge");
    until(&mut d, "the acknowledgement", |d| d.iter().all(|d| held(d, "read this now").unwrap().metadata.acks.len() == 1));
    rest(&mut d, 0.5);
    assert!(acks() == 1 && !d[0].all("1 acknowledged").is_empty());
    d[1].click("Acknowledged");
    until(&mut d, "the acknowledgement taken back", |d| d.iter().all(|d| held(d, "read this now").unwrap().metadata.acks.is_empty()));
    until(&mut d, "none on the server", |_| acks() == 0);
}

#[test]
#[ignore = "needs the local test server"]
fn a_burn_on_read_message_is_revealed_and_burned() {
    let Some(s) = Server::get() else { return };
    let _one = global(); // another test switches burn-on-read off for a while
    let (_, channel, mut d) = both(&s);
    let bob = s.login("bob");
    assert!(d[0].app.caps.burn, "not offered");
    let send = |d: &mut [Device; 2], text: &str| {
        d[0].tap("Burn on read");
        assert!(d[0].app.send.opts.burn);
        d[0].app.draft = text.into();
        d[0].enter(false);
        until(d, "the sealed message", |d| d[0].app.send.unsent.is_empty() && d[1].app.posts.last().is_some_and(crate::priority::is_burn));
        rest(d, 0.5);
        d[1].app.posts.last().unwrap().id.clone()
    };
    let id = send(&mut d, "for one pair of eyes");
    assert!(d[1].all("for one pair of eyes").is_empty() && d[1].app.posts.iter().all(|p| !p.message.contains("eyes")), "the text is there before it is opened");
    assert!(!bob.get_value(&format!("/posts/{id}")).unwrap().to_string().contains("eyes"));
    assert!(!d[0].all("for one pair of eyes").is_empty() && !d[0].all("READ BY 0 OF 1").is_empty(), "{:?}", d[0].texts());
    d[1].click("Click to reveal");
    until(&mut d, "the text", |d| d[1].app.posts.iter().any(|p| p.id == id && p.message == "for one pair of eyes") && d[1].app.burn.burns.contains_key(&id));
    shown(&mut d, 0, "READ BY 1 OF 1");
    d[1].click("Burn now");
    rest(&mut d, 0.3);
    assert!(d[1].app.burn.burns.contains_key(&id), "it asks first");
    d[1].click("Burn now"); // the button of the question, drawn last
    until(&mut d, "nothing left of it", |d| d[1].app.burn.burned.contains(&id) && d[1].app.posts.iter().all(|p| !p.message.contains("eyes")));
    assert!(!bob.get_value(&format!("/channels/{}/posts", channel.id)).unwrap().to_string().contains("eyes"));

    // the author takes one back that nobody opened
    let id = send(&mut d, "never mind");
    d[0].click("Delete for everyone");
    rest(&mut d, 0.3);
    d[0].click("Delete");
    until(&mut d, "the end of the message", |d| d.iter().all(|d| d.app.posts.iter().all(|p| p.id != id)));
    assert!(refused(bob.reveal(&id), "4"));
}

#[test]
#[ignore = "needs the local test server"]
fn a_message_is_scheduled_changed_sent_now_and_deleted() {
    let Some(s) = Server::get() else { return };
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let (team, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    let mut d = [Device::new(&s.url, &me.c), Device::new(&s.url, &bob)];
    d.iter_mut().for_each(|d| d.open(&channel.id));
    assert!(d[0].app.caps.scheduled, "not offered");
    let listed = || me.c.scheduled(&team).unwrap().to_string();
    let schedule = |d: &mut [Device; 2], text: &str| {
        d[0].app.draft = text.into();
        d[0].app.open_schedule(channel.id.clone(), String::new());
        rest(d, 0.3);
        d[0].click("Schedule");
        until(d, "the scheduled message", |d| d[0].app.sched.busy.is_none() && d[0].app.sched.list.iter().any(|i| i.message == text));
        assert!(d[0].app.draft.is_empty() && listed().contains(text), "{}", d[0].app.status);
    };
    let open = |d: &mut [Device; 2], act: fn(String) -> crate::scheduled::Side| {
        let id = d[0].app.sched.list[0].id.clone();
        d[0].app.sched_side(act(id));
        rest(d, 0.3);
    };
    use crate::scheduled::Side;
    schedule(&mut d, "for tomorrow");
    open(&mut d, Side::Edit);
    let Some(crate::forward::PostDlg::Scheduled(crate::scheduled::Dlg::Edit { text, .. })) = &mut d[0].app.post_dlg else { panic!("no window") };
    *text = "for tomorrow, better".into();
    d[0].click("Save");
    until(&mut d, "the change", |d| d[0].app.sched.busy.is_none() && d[0].app.sched.list.iter().any(|i| i.message == "for tomorrow, better"));
    assert!(listed().contains("for tomorrow, better"), "{}", d[0].app.status);
    assert!(bob.posts(&channel.id).unwrap().iter().all(|p| !p.message.contains("tomorrow")), "it went out at once");
    open(&mut d, Side::Send);
    d[0].click("Send now");
    until(&mut d, "the message", |d| held(&d[1], "for tomorrow, better").is_some() && d[0].app.sched.list.is_empty());
    assert!(!listed().contains("for tomorrow"));
    schedule(&mut d, "never to be sent");
    open(&mut d, Side::Delete);
    d[0].click("Delete");
    until(&mut d, "an empty list", |d| d[0].app.sched.list.is_empty());
    assert!(!listed().contains("never to be sent"));
}

#[test]
#[ignore = "needs the local test server"]
fn a_reminder_is_taken_by_the_server() {
    let Some(s) = Server::get() else { return };
    let (_, _channel, mut d) = both(&s);
    let id = say(&mut d, "remember this");
    // shortcut: the server looks for due reminders every five minutes; that it comes is not waited for
    d[0].menu("remember this", "Remind me");
    rest(&mut d, 0.3);
    d[0].click("Custom…");
    rest(&mut d, 0.3);
    assert!(matches!(&d[0].app.post_dlg, Some(crate::forward::PostDlg::Remind { post, .. }) if *post == id));
    d[0].click("Set reminder");
    until(&mut d, "the server's answer", |d| !d[0].app.status.is_empty());
    assert_eq!(d[0].app.status, d[0].app.ok_status);
}

#[test]
#[ignore = "needs the local test server"]
fn a_message_that_failed_is_sent_again_or_dropped() {
    let Some(s) = Server::get() else { return };
    let (alice, bob) = (s.login("alice"), s.login("bob"));
    let (_, channel) = room(&alice, &bob);
    let relay = device::Relay::new(&s);
    let mut d = [Device::new(&relay.url, &alice)];
    d[0].open(&channel.id);
    relay.cut(true);
    for text in ["again", "forget it"] {
        d[0].app.draft = text.into();
        d[0].enter(false);
        until(&mut d, "a failed message", |d| d[0].app.send.unsent.last().is_some_and(|u| u.msg == text && u.error.is_some()));
    }
    relay.cut(false);
    until(&mut d, "connection", |d| d[0].app.ws_fails == 0);
    rest(&mut d, 0.5);
    let (retry, delete) = (d[0].all("Retry"), d[0].all("Delete"));
    assert_eq!((retry.len(), delete.len()), (2, 2), "{:?}", d[0].texts());
    d[0].press(delete[1]);
    d[0].click("Retry");
    until(&mut d, "the message", |d| held(&d[0], "again").is_some());
    let there: Vec<String> = bob.posts(&channel.id).unwrap().into_iter().filter(|p| !p.is_system()).map(|p| p.message).collect();
    assert_eq!(there, ["again"], "sent twice, or the dropped one was sent");
}

#[test]
#[ignore = "needs the local test server"]
fn an_emoji_of_ours_is_added_used_and_deleted() {
    let Some(s) = Server::get() else { return };
    let (_, _channel, mut d) = both(&s);
    let (name, path) = (unique(), std::env::temp_dir().join(format!("{}.png", unique())));
    std::fs::write(&path, png()).unwrap();
    until(&mut d, "my rights", |d| d[0].app.me.is_some());
    d[0].app.open_emoji_manage();
    shown(&mut d, 0, "Choose a picture…");
    d[0].type_in("Name of a new emoji", &name);
    d[0].app.emoji_mgr.as_mut().unwrap().file = Some(path.clone());
    rest(&mut d, 0.2);
    d[0].click("Add emoji");
    until(&mut d, "the emoji in both apps", |d| d.iter().all(|d| d.app.custom.id(&name).is_some()));
    std::fs::remove_file(&path).unwrap();
    let emoji = d[1].app.custom.id(&name).unwrap().to_string();
    let _undo = Undo("a test emoji", || { let _ = s.login("admin").delete_emoji(&emoji); Ok(()) });
    d[0].app.emoji_mgr = None;
    // written in a message and as a reaction: the reader gets its picture
    let text = format!("look :{name}:");
    let id = say(&mut d, &text);
    d[1].app.toggle_reaction(id.clone(), name.clone());
    until(&mut d, "the reaction", |d| d.iter().all(|d| held(d, &text).is_some_and(|p| p.metadata.reactions.iter().any(|r| r.emoji_name == name))));
    until(&mut d, "the picture in both apps", |d| d.iter().all(|d| d.app.custom.texture(&name).is_some()));
    // for another person's there is no Delete
    d[1].app.open_emoji_manage();
    shown(&mut d, 1, &format!(":{name}:"));
    assert!(d[1].all("Delete").is_empty(), "the emoji of another can be deleted");
    d[1].app.emoji_mgr = None;
    d[0].app.open_emoji_manage();
    rest(&mut d, 0.3);
    d[0].type_in("Search custom emoji", &name);
    shown(&mut d, 0, "Delete");
    d[0].click("Delete");
    rest(&mut d, 0.3);
    d[0].click("Delete");
    until(&mut d, "the end of the emoji", |d| d[0].app.custom.id(&name).is_none());
    assert!(s.login("bob").custom_emojis().unwrap().iter().all(|e| e.id != emoji));
}
