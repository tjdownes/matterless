// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The whole app: files (sent, looked at, saved, refused) and the search.

use super::device::{Device, rest, shown, until};
use super::*;
use crate::attach::{self, Gate, Up};
use crate::files::{Saving, download};

/// A folder of files that goes with the test.
struct Folder(std::path::PathBuf);

impl Folder {
    fn new() -> Folder {
        let dir = std::env::temp_dir().join(unique());
        std::fs::create_dir(&dir).unwrap();
        Folder(dir)
    }

    fn put(&self, name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "needs the local test server"]
fn files_are_sent_looked_at_and_saved_unchanged() {
    let Some(s) = Server::get() else { return };
    let (alice, bob) = (s.login("alice"), s.login("bob"));
    let (_, channel) = room(&alice, &bob);
    let mut d = [Device::new(&s.url, &alice), Device::new(&s.url, &bob)];
    d.iter_mut().for_each(|d| d.open(&channel.id));
    let dir = Folder::new();
    // more than one read of the network, and no text
    let blob: Vec<u8> = (0..300_000u32).map(|n| (n.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    let all = [("notes.txt", b"line one\nline two".to_vec()), ("dot.png", png()), ("blob.bin", blob)];
    for (name, bytes) in &all {
        attach::add(&mut d[0].app.attach.open, &dir.put(name, bytes), &channel.id, attach::MAX_PENDING_ALL).unwrap();
    }
    until(&mut d, "uploads", |d| attach::gate(&d[0].app.attach.open) == Gate::Ready);
    d[0].app.draft = "three files".into();
    d[0].enter(false);
    until(&mut d, "the message with its files", |d| d.iter().all(|d| d.app.posts.iter().any(|p| p.message == "three files" && p.metadata.files.len() == 3)));
    let files = d[1].app.posts.iter().find(|p| p.message == "three files").unwrap().metadata.files.clone();
    let named = |name: &str| files.iter().find(|f| f.name == name).unwrap().clone();
    let there = dir.0.join("saved");
    std::fs::create_dir(&there).unwrap();
    for (name, bytes) in &all {
        let f = named(name); // (the server lists them as the uploads ended)
        let (path, _) = download(&bob, &Saving::of(&f.id), &f.name, Some(&there)).unwrap();
        assert!(path.file_name().unwrap() == *name && f.size == bytes.len() as i64 && std::fs::read(&path).unwrap() == *bytes, "{name} came back changed");
    }
    // the reader's app draws the picture, and shows the text
    until(&mut d, "the picture", |d| matches!(d[1].app.pics.files.get(&named("dot.png").id), Some(crate::pics::PicState::Ready(t)) if t.resolution()[0] > 0));
    d[1].app.media.viewer = Some(named("notes.txt"));
    shown(&mut d, 1, "line two");
    d[1].app.media.viewer = None;
    d[1].app.open_files();
    shown(&mut d, 1, "Files in Integration test");
    shown(&mut d, 1, "blob.bin");
}

#[test]
#[ignore = "needs the local test server"]
fn a_file_the_server_refuses_says_why_and_can_be_tried_again() {
    let Some(s) = Server::get() else { return };
    let (admin, alice, bob) = (s.login("admin"), s.login("alice"), s.login("bob"));
    let (_, channel) = room(&alice, &bob);
    let dir = Folder::new();
    let path = dir.put("big.txt", &[b'x'; 5000]);
    let _one = global();
    let small = patch(&admin, "FileSettings", json!({"MaxFileSize": 1000}));
    let mut d = [Device::new(&s.url, &alice)];
    d[0].open(&channel.id);
    attach::add(&mut d[0].app.attach.open, &path, &channel.id, attach::MAX_PENDING_ALL).unwrap();
    until(&mut d, "the refusal", |d| attach::gate(&d[0].app.attach.open) == Gate::Failed);
    assert!(matches!(&d[0].app.attach.open[0].up, Up::Failed(why) if why.contains("large") || why.contains("big") || why.contains("413")), "{:?}", d[0].texts());
    d[0].app.draft = "with a big file".into();
    d[0].enter(false);
    rest(&mut d, 1.0);
    assert!(d[0].app.draft == "with a big file" && d[0].app.status == attach::FAILED_FILE, "{}", d[0].app.status);
    assert!(bob.posts(&channel.id).unwrap().iter().all(|p| p.message != "with a big file"), "it went out without its file");
    drop(small);
    let uid = d[0].app.attach.open[0].uid;
    d[0].app.retry_upload(uid);
    until(&mut d, "the upload", |d| attach::gate(&d[0].app.attach.open) == Gate::Ready);
    d[0].enter(false);
    until(&mut d, "the message", |d| d[0].app.posts.iter().any(|p| p.message == "with a big file" && p.metadata.files.len() == 1));
}

#[test]
#[ignore = "needs the local test server"]
fn a_public_link_works_without_an_account_only_while_it_is_allowed() {
    let Some(s) = Server::get() else { return };
    let (admin, alice, bob) = (s.login("admin"), s.login("alice"), s.login("bob"));
    let (_, channel) = room(&alice, &bob);
    let file = alice.upload(&channel.id, "open.txt", &b"for all"[..], 7).unwrap();
    alice.send(&channel.id, "", "a file", std::slice::from_ref(&file), &SendOpts::default(), "").unwrap();
    assert!(refused(bob.public_link(&file), "403"), "links are off by default");
    let _one = global();
    let on = patch(&admin, "FileSettings", json!({"EnablePublicLink": true}));
    let mut d = [Device::new(&s.url, &bob)];
    assert!(d[0].app.caps.public_link);
    d[0].app.copy_public_link(&file);
    until(&mut d, "the link", |d| d[0].app.fl.note.as_ref().is_some_and(|n| n.text().starts_with("Public link to 127.0.0.1")));
    let link = bob.public_link(&file).unwrap();
    assert_eq!(outsider(&link, None), 200);
    drop(on);
    assert_ne!(outsider(&link, None), 200, "the link outlives the setting");
}

/// A word nobody else has written, of letters only (the server cuts words at digits).
fn word() -> String {
    unique().chars().map(|c| if c.is_ascii_digit() { (b'a' + (c as u8 - b'0')) as char } else { c }).collect()
}

/// What the search window lists for this query, as typed by a person.
fn search(d: &mut [Device], query: &str, all: bool) -> Vec<String> {
    d[0].app.find.open = Some(crate::search::PostSearch { query: query.into(), all, ..Default::default() });
    let mut s = d[0].app.find.open.take().unwrap();
    d[0].app.run_search(&mut s, 0);
    d[0].app.find.open = Some(s);
    until(d, query, |d| d[0].app.find.open.as_ref().unwrap().results.is_some());
    let mut found: Vec<String> = d[0].app.find.open.as_ref().unwrap().results.as_ref().unwrap().as_ref().unwrap_or_else(|e| panic!("{query}: {e}")).iter().map(|r| r.text.clone()).collect();
    found.sort();
    found
}

#[test]
#[ignore = "needs the local test server"]
fn the_search_understands_its_operators() {
    let Some(s) = Server::get() else { return };
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let rooms = [room(&alice, &bob).1, room(&alice, &bob).1];
    rooms.iter().for_each(|r| drop(me.c.join_channel(&r.id).unwrap()));
    let w = word();
    let texts = [format!("{w} red apple"), format!("{w} green apple"), format!("{w}tail"), format!("#{w} tagged")];
    send(&alice, &rooms[0].id, "", &texts[0]);
    let second = send(&bob, &rooms[1].id, "", &texts[1]).id;
    send(&bob, &rooms[1].id, "", &texts[2]);
    send(&bob, &rooms[1].id, "", &texts[3]);
    let mut d = [Device::new(&s.url, &me.c)];
    let mut found = |q: String, want: &[usize]| {
        let mut want: Vec<&String> = want.iter().map(|&i| &texts[i]).collect();
        want.sort();
        assert_eq!(search(&mut d, &q, false).iter().collect::<Vec<_>>(), want, "{}", q.replace(&w, "WORD"));
    };
    found(format!("{w} apple"), &[0, 1]);
    found(format!("{w} from:bob apple"), &[1]);
    found(format!("{w} in:{} apple", rooms[0].name), &[0]);
    found(format!("{w} apple -green"), &[0]);
    found(format!("{w} \"red apple\""), &[0]);
    found(format!("{w}t*"), &[2]);
    found(format!("#{w}"), &[3]);
    found(format!("{w}none"), &[]);
    // the searches are remembered, newest first, and a result opens its message
    assert_eq!(d[0].app.find.recent[..2], [format!("{w}none"), format!("#{w}")]);
    search(&mut d, &format!("{w} green"), false);
    rest(&mut d, 0.3);
    let head = d[0].app.find.open.as_ref().unwrap().results.as_ref().unwrap().as_ref().unwrap()[0].post_id.clone();
    assert_eq!(head, second);
    d[0].app.find.open = None;
    d[0].app.jump_to(head);
    until(&mut d, "the message found", |d| d[0].app.current.as_deref() == Some(rooms[1].id.as_str()) && d[0].app.posts.iter().any(|p| p.id == second));
    // an archived channel is searched only when asked for
    alice.archive_channel(&rooms[0].id).unwrap();
    assert!(search(&mut d, &format!("{w} red"), false).is_empty());
    assert_eq!(search(&mut d, &format!("{w} red"), true), [texts[0].clone()]);
    alice.raw("POST", &format!("/channels/{}/restore", rooms[0].id), None).or_else(|_| s.login("admin").raw("POST", &format!("/channels/{}/restore", rooms[0].id), None)).unwrap();
}

/// A day of the search is a day where I am: messages just after midnight and just before the next one, and their neighbours.
#[test]
#[ignore = "needs the local test server"]
fn a_day_in_the_search_is_my_day() {
    let Some(s) = Server::get() else { return };
    let (admin, alice, bob, me) = (s.login("admin"), s.login("alice"), s.login("bob"), person(&s));
    let (_, channel) = room(&alice, &bob);
    [&admin, &me.c].iter().for_each(|c| drop(c.join_channel(&channel.id).unwrap()));
    // far from UTC either way, and without daylight saving: the server takes one offset for the whole search (today's)
    for zone in ["Asia/Tokyo", "Pacific/Honolulu"] {
        me.c.patch_me(json!({"timezone": {"useAutomaticTimezone": "false", "automaticTimezone": "", "manualTimezone": zone}})).unwrap();
        let w = word();
        let tz = crate::dates::zone(zone).unwrap();
        // only an administrator may choose a message's time
        for at in ["2024-03-04 23:30", "2024-03-05 00:30", "2024-03-05 23:30", "2024-03-06 00:30"] {
            let ms = crate::dates::on_clock(&tz, jiff::civil::DateTime::strptime("%Y-%m-%d %H:%M", at).unwrap()).unwrap().compatible().unwrap().as_millisecond();
            admin.raw("POST", "/posts", Some(json!({"channel_id": channel.id, "message": format!("{w} {at}"), "create_at": ms}))).unwrap();
        }
        let mut d = [Device::new(&s.url, &me.c)];
        until(&mut d, "my zone", |_| crate::dates::name(&crate::dates::here()) == Some(zone));
        for (q, want) in [("on:2024-03-05", vec!["2024-03-05 00:30", "2024-03-05 23:30"]), ("before:2024-03-05", vec!["2024-03-04 23:30"]), ("after:2024-03-05", vec!["2024-03-06 00:30"])] {
            assert_eq!(search(&mut d, &format!("{w} {q}"), false), want.iter().map(|t| format!("{w} {t}")).collect::<Vec<_>>(), "{q} in {zone}");
        }
    }
}

#[test]
#[ignore = "needs the local test server"]
fn recent_mentions_list_what_names_me() {
    let Some(s) = Server::get() else { return };
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let (_, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    let hello = format!("hello @{}", me.name);
    send(&alice, &channel.id, "", "nobody in particular");
    send(&alice, &channel.id, "", &hello);
    let mut d = [Device::new(&s.url, &me.c)];
    d[0].click("@ Recent mentions");
    until(&mut d, "the mentions", |d| d[0].app.find.open.as_ref().is_some_and(|s| s.results.is_some()));
    let found = d[0].app.find.open.as_ref().unwrap().results.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(found.iter().map(|r| &r.text).collect::<Vec<_>>(), [&hello]);
    assert!(d[0].app.find.recent.is_empty(), "a search nobody typed is remembered");
}
