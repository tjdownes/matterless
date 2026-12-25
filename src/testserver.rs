// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The app's own client against a real Mattermost server on this computer (tools/testserver, docs/testing.md). Ignored by default and
//! run only with `MATTERLESS_TEST_SERVER` set; no other host is ever contacted. Nothing here touches the keychain or the app's files.

use crate::api::{Channel, Client, THREAD_CAP, WsEvent, ws_loop};
use crate::bookmarks::{Ans, Req, perform};
use crate::draftsync::Remote;
use crate::priority::{Level, Prio, SendOpts};
use crate::scheduled::{self, Ans as SchedAns, Item, Op};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, atomic::{AtomicBool, AtomicU64, Ordering}, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Only plain http on this computer: the tests create, delete and change server settings.
fn local(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| u.scheme() == "http" && matches!(u.host_str(), Some("localhost" | "127.0.0.1")))
}

pub(crate) struct Server {
    pub(crate) url: String,
    passwords: Value,
}

impl Server {
    /// None (the test does nothing) when the variable is not set.
    pub(crate) fn get() -> Option<Server> {
        let Ok(url) = std::env::var("MATTERLESS_TEST_SERVER") else {
            eprintln!("skipped: MATTERLESS_TEST_SERVER is not set");
            return None;
        };
        assert!(local(&url), "MATTERLESS_TEST_SERVER must be http://localhost or http://127.0.0.1");
        let home = std::env::var("HOME").expect("HOME");
        let seed = std::fs::read_to_string(format!("{home}/.matterless-testserver/seed.json")).expect("no seed.json: run tools/testserver/server.sh up");
        Some(Server { url, passwords: serde_json::from_str(&seed).expect("unreadable seed.json") })
    }

    /// The session all tests share for `user`. Many sign-ins at once count as failed attempts on the server and lock the account.
    pub(crate) fn login(&self, user: &str) -> Client {
        static SHARED: Mutex<BTreeMap<String, Client>> = Mutex::new(BTreeMap::new());
        SHARED.lock().unwrap_or_else(PoisonError::into_inner).entry(user.into()).or_insert_with(|| self.new_session(user)).clone()
    }

    /// A session of its own, as from a second device.
    fn new_session(&self, user: &str) -> Client {
        Client::login(&self.url, user, self.passwords[user].as_str().expect("unknown user"), "").expect("login")
    }
}

/// Held by a test that changes something server-wide (settings, roles): one at a time.
pub(crate) fn global() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Puts something back (it is named for the message) when the test ends, also when it fails. The closure must not panic.
pub(crate) struct Undo<F: FnMut() -> Result<(), String>>(pub &'static str, pub F);

impl<F: FnMut() -> Result<(), String>> Drop for Undo<F> {
    fn drop(&mut self) {
        if let Err(e) = (self.1)() {
            eprintln!("{} was not put back: {e}", self.0);
        }
    }
}

/// It was refused, and for this reason (a status or the app's words): a timeout is not a refusal.
pub(crate) fn refused<T>(r: Result<T, impl ToString>, why: &str) -> bool {
    r.err().map(|e| e.to_string()).is_some_and(|e| e.contains(why) || panic!("expected {why}, got: {e}"))
}

/// The status a program without an account gets at `url` (a GET, or a POST of `body`): never through a proxy, no redirects.
pub(crate) fn outsider(url: &str, body: Option<Value>) -> u16 {
    assert!(local(url), "not on this computer");
    let agent: ureq::Agent = ureq::Agent::config_builder().proxy(None).max_redirects(0).http_status_as_error(false).timeout_global(Some(Duration::from_secs(30))).build().into();
    let r = match body {
        Some(b) => agent.post(url).send_json(b),
        None => agent.get(url).call(),
    };
    r.expect("an answer").status().as_u16()
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64
}

/// An 8 x 8 PNG.
fn png() -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 30, 30, 255])).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

pub(crate) fn unique() -> String {
    // the clock alone repeats: tests run in parallel and macOS ticks in microseconds
    static N: AtomicU64 = AtomicU64::new(0);
    format!("it{}x{}", SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_micros(), N.fetch_add(1, Ordering::Relaxed))
}

/// A channel that is archived when the test ends (the server has no lasting delete for it by default).
pub(crate) struct Room(Client, Channel);

impl std::ops::Deref for Room {
    type Target = Channel;
    fn deref(&self) -> &Channel {
        &self.1
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        if let Err(e) = self.0.archive_channel(&self.1.id) {
            eprintln!("a test channel was not archived: {e}");
        }
    }
}

/// A new channel of alice's with bob in it, so that tests do not see each other's posts: (team id, channel).
pub(crate) fn room(alice: &Client, bob: &Client) -> (String, Room) {
    let team = alice.teams().unwrap().into_iter().find(|t| t.name == "test").expect("team").id;
    let channel = alice.create_channel(&team, &unique(), "Integration test", "", false).unwrap();
    let channel = Room(alice.clone(), channel);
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
    let (alice, bob) = (s.new_session("alice"), s.new_session("bob")); // signed out below
    let me = bob.me().unwrap();
    assert_eq!(me.username, "bob");
    let (team, channel) = room(&s.login("alice"), &bob);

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
    bob.delete_post(&sent.id).unwrap();

    let draft = Remote { text: "half written".into(), ..Default::default() };
    bob.save_draft(&channel.id, "", Some(&draft)).unwrap();
    assert!(bob.drafts(&team).unwrap().iter().any(|d| d.channel == channel.id && d.copy.text == draft.text));
    bob.save_draft(&channel.id, "", None).unwrap();
    assert!(!bob.drafts(&team).unwrap().iter().any(|d| d.channel == channel.id));

    let tomorrow = now_ms() + 86_400_000;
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
    let (listener, flag) = (s.new_session("bob"), stop.clone());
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

    let _one = global();
    let description = || admin.get_value("/config").unwrap()["TeamSettings"]["CustomDescriptionText"].as_str().expect("setting").to_string();
    let patch = |text: &str| admin.raw("PUT", "/config/patch", Some(json!({"TeamSettings": {"CustomDescriptionText": text}}))).map(drop).map_err(|e| e.to_string());
    let before = description();
    let _undo = Undo("the site description", || patch(&before));
    let after = unique();
    patch(&after).unwrap();
    assert_eq!(description(), after);
    assert!(alice.get_value("/config").unwrap_err().to_string().contains("403"), "a plain user was not refused the server settings");

    let roles = admin.post_value("/roles/names", json!(["system_user", "channel_user"])).unwrap();
    assert_eq!(roles.as_array().map(Vec::len), Some(2));
    let moderations = admin.get_value(&format!("/channels/{}/moderations", channel.id)).unwrap();
    assert!(moderations.as_array().is_some_and(|a| a.iter().any(|m| m["name"] == "create_post")));
}

#[test]
#[ignore = "needs the local test server"]
fn files_of_one_channel() {
    let Some(s) = Server::get() else { return };
    let (alice, bob) = (s.login("alice"), s.login("bob"));
    let (team, channel) = room(&alice, &bob);
    let (_, other) = room(&alice, &bob);
    let dm = alice.direct(&bob.me().unwrap().id).unwrap();
    let post = |channel: &str, name: &str, bytes: &[u8]| {
        let file = alice.upload(channel, name, bytes, bytes.len() as u64).unwrap();
        let post = alice.send(channel, "", "with a file", std::slice::from_ref(&file), &SendOpts::default(), "").unwrap();
        (file, post.id)
    };
    let (text, _) = post(&channel.id, "notes.txt", b"some notes");
    let (picture, _) = post(&channel.id, "dot.png", &png());
    let (elsewhere, _) = post(&other.id, "notes.txt", b"other notes");
    let (private, private_post) = post(&dm.id, &format!("{}.txt", unique()), b"between us");

    let page = bob.channel_files(&team, &channel.id, &channel.name, 0).unwrap();
    assert_eq!(page.rows.iter().map(|r| (r.id.as_str(), r.name.as_str(), r.thumb)).collect::<Vec<_>>(), [(picture.as_str(), "dot.png", true), (text.as_str(), "notes.txt", false)]);
    assert_eq!((page.sent, page.rows[1].size, page.rows[1].user_id.as_str()), (2, 10, alice.me().unwrap().id.as_str()));
    assert_eq!(bob.channel_files(&team, &channel.id, &channel.name, 1).unwrap().sent, 0);
    assert_eq!(bob.file_bytes(&text, 100).unwrap(), b"some notes");
    let there = bob.channel_files(&team, &other.id, &other.name, 0).unwrap();
    assert_eq!(there.rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), [elsewhere.as_str()]);
    let direct = bob.channel_files(&team, &dm.id, &dm.name, 0).unwrap();
    assert!(direct.rows.iter().any(|r| r.id == private), "a direct message's file was not found");
    alice.delete_post(&private_post).unwrap();
}

#[test]
#[ignore = "needs the local test server"]
fn thread_unread_counts_and_marks() {
    let Some(s) = Server::get() else { return };
    let (alice, bob) = (s.login("alice"), s.login("bob"));
    let (team, channel) = room(&alice, &bob);
    let root = send(&bob, &channel.id, "", "a question");
    let first = send(&alice, &channel.id, &root.id, "an answer");
    send(&alice, &channel.id, &root.id, "@bob another");
    // (replies, unread, mentions) of the thread in bob's list
    let mine = |unread: bool| crate::threads::parse(&bob.threads_page(&team, "", unread).unwrap()).rows.into_iter().find(|r| r.id == root.id).map(|r| (r.replies, r.unread, r.mentions));
    assert_eq!(mine(false), Some((2, 2, 1)));
    bob.thread_read(&team, &root.id, now_ms()).unwrap();
    assert_eq!((mine(false), mine(true)), (Some((2, 0, 0)), None));
    bob.thread_unread(&team, &root.id, &first.id).unwrap();
    assert_eq!(mine(true), Some((2, 2, 1)));
    bob.threads_read_all(&team).unwrap();
    assert_eq!(mine(false), Some((2, 0, 0)));

    bob.thread_follow(&team, &root.id, false).unwrap();
    assert!(mine(false).is_none());
    assert!(bob.thread_info(&team, &root.id).unwrap_err().to_string().starts_with("404"), "an unfollowed thread is not a 404");
    bob.thread_follow(&team, &root.id, true).unwrap();
    assert!(mine(false).is_some());
}

#[test]
#[ignore = "needs the local test server"]
fn drafts_of_a_channel_and_a_thread() {
    let Some(s) = Server::get() else { return };
    let (alice, bob, second) = (s.login("alice"), s.login("bob"), s.new_session("bob"));
    let (team, channel) = room(&alice, &bob);
    let root = send(&alice, &channel.id, "", "root");
    let file = bob.upload(&channel.id, "draft.txt", &b"x"[..], 1).unwrap();
    let urgent = Prio { level: Level::Urgent, ack: true, persistent: false };
    let of_channel = Remote { text: "first".into(), prio: urgent, files: vec![file] };
    let of_thread = Remote { text: "in the thread".into(), ..Default::default() };
    // as another device of bob's reads them: (channel box, thread box)
    let read = || {
        let all = second.drafts(&team).unwrap();
        let get = |root: &str| all.iter().find(|d| d.channel == channel.id && d.root == root).map(|d| d.copy.clone());
        (get(""), get(&root.id))
    };
    bob.save_draft(&channel.id, "", Some(&of_channel)).unwrap();
    bob.save_draft(&channel.id, &root.id, Some(&of_thread)).unwrap();
    assert!(read() == (Some(of_channel.clone()), Some(of_thread.clone())), "the drafts did not come back as written");
    let edited = Remote { text: "second".into(), prio: Prio::default(), ..of_channel };
    bob.save_draft(&channel.id, "", Some(&edited)).unwrap();
    assert!(read() == (Some(edited.clone()), Some(of_thread)), "the edited draft did not come back as written");
    bob.save_draft(&channel.id, &root.id, None).unwrap();
    assert!(read() == (Some(edited), None), "deleting the thread's draft touched the channel's");
    bob.save_draft(&channel.id, "", None).unwrap();
    assert!(read() == (None, None));
}

#[test]
#[ignore = "needs the local test server"]
fn custom_emoji() {
    let Some(s) = Server::get() else { return };
    let (alice, bob) = (s.login("alice"), s.login("bob"));
    let (_, channel) = room(&alice, &bob);
    let (me, name) = (alice.me().unwrap().id, unique());
    let made = alice.create_emoji(&me, &name, "png", &png()).unwrap();
    let emoji = crate::custom_emoji::parse_one(&made).expect("emoji");
    assert_eq!((emoji.name.as_str(), emoji.creator_id.as_str()), (name.as_str(), me.as_str()));
    assert!(bob.custom_emojis().unwrap().contains(&emoji));
    assert_eq!(image::load_from_memory(&bob.emoji_image(&emoji.id).unwrap()).unwrap().width(), 8);
    let post = send(&bob, &channel.id, "", "react");
    alice.add_reaction(&me, &post.id, &name).unwrap();
    assert!(refused(alice.create_emoji(&me, &name, "png", &png()), "400"), "a second emoji of the same name was taken");
    assert!(bob.delete_emoji(&emoji.id).unwrap_err().to_string().starts_with("403"));
    alice.delete_emoji(&emoji.id).unwrap();
    assert!(!bob.custom_emojis().unwrap().iter().any(|e| e.id == emoji.id));
}

#[test]
#[ignore = "needs the local test server"]
fn channel_bookmarks() {
    let Some(s) = Server::get() else { return };
    let (alice, bob) = (s.login("alice"), s.login("bob"));
    let (_, channel) = room(&alice, &bob);
    let list = || match perform(&bob, &channel.id, Req::List) {
        Ans::Listed(r) => r.unwrap(),
        Ans::Wrote(_) => unreachable!(),
    };
    let write = |req| match perform(&alice, &channel.id, req) {
        Ans::Wrote(r) => r.unwrap(),
        Ans::Listed(_) => unreachable!(),
    };
    let names = || list().into_iter().map(|m| m.name).collect::<Vec<_>>();
    assert!(list().is_empty());
    write(Req::AddLink { name: "One".into(), link: "https://example.com/1".into() });
    write(Req::AddLink { name: "Two".into(), link: "https://example.com/2".into() });
    let dir = std::env::temp_dir().join(unique());
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("plan.txt");
    std::fs::write(&path, "the plan").unwrap();
    write(Req::AddFile { name: "Plan".into(), path });
    std::fs::remove_dir_all(&dir).unwrap();
    let marks = list();
    assert_eq!(names(), ["One", "Two", "Plan"]);
    assert_eq!((marks[0].link.as_str(), marks[2].file_name.as_str()), ("https://example.com/1", "plan.txt"));
    assert_eq!(bob.file_bytes(&marks[2].file, 100).unwrap(), b"the plan");

    write(Req::Edit { id: marks[1].id.clone(), name: Some("Second".into()), link: None });
    assert_eq!((list()[1].name.as_str(), list()[1].link.as_str()), ("Second", "https://example.com/2"));
    write(Req::Move { id: marks[2].id.clone(), to: 0 });
    assert_eq!(names(), ["Plan", "One", "Second"]);
    write(Req::Delete { id: marks[0].id.clone() });
    assert_eq!(names(), ["Plan", "Second"]);
}

#[test]
#[ignore = "needs the local test server"]
fn scheduled_posts_keep_priority_and_burn_on_read() {
    let Some(s) = Server::get() else { return };
    let (alice, bob) = (s.login("alice"), s.login("bob"));
    let (team, channel) = room(&alice, &bob);
    let caps = bob.caps();
    assert!(caps.scheduled && caps.priority && caps.ack && caps.burn, "the server does not offer all of this: {caps:?}");
    let tomorrow = now_ms() + 86_400_000;
    let prio = Prio { level: Level::Urgent, ack: true, persistent: false };
    let list = || match scheduled::run(&bob, Op::List { team: team.clone() }) {
        SchedAns::List { result, .. } => result.unwrap().into_iter().filter(|i| i.channel == channel.id).collect::<Vec<_>>(),
        _ => unreachable!(),
    };
    let create = |msg: &str, burn: bool| {
        let opts = SendOpts { prio: if burn { Prio::default() } else { prio }, burn, ..Default::default() };
        let op = Op::Create { channel: channel.id.clone(), root: String::new(), msg: msg.into(), file_ids: vec![], uids: vec![], opts, at_ms: tomorrow };
        match scheduled::run(&bob, op) {
            SchedAns::Created { error, lost, .. } => (error, lost),
            _ => unreachable!(),
        }
    };
    assert_eq!(create("urgent later", false), (None, false), "priority was not kept");
    assert_eq!(create("burn later", true), (None, false), "burn-on-read was not kept");
    let of = |msg: &str| list().into_iter().find(|i| i.message == msg);
    let update = |item: Item, text: &str| match scheduled::run(&bob, Op::Update { team: team.clone(), item: Box::new(item), text: text.into(), at_ms: tomorrow + 60_000 }) {
        SchedAns::Updated(r) => r.map_err(|e| e.why),
        _ => unreachable!(),
    };
    let old = of("urgent later").unwrap();
    update(old.clone(), "urgent, edited").unwrap();
    assert!(refused(update(old, "from an old copy"), "changed on another device"), "an edit of a copy that has changed since was saved");
    let edited = of("urgent, edited").unwrap();
    assert_eq!(Prio::from_json(&edited.raw["priority"]), Some(prio), "the edit lost the priority");

    let me = bob.me().unwrap().id;
    for item in [edited, of("burn later").unwrap()] {
        let sent = scheduled::run(&bob, Op::SendNow { me: me.clone(), team: team.clone(), item: Box::new(item) });
        assert!(matches!(sent, SchedAns::Done(Ok(_))), "send now failed or lost priority or burn-on-read");
    }
    assert!(list().is_empty(), "a scheduled copy stayed");
    let posts = alice.posts(&channel.id).unwrap();
    assert_eq!(posts.iter().find(|p| p.message == "urgent, edited").expect("post").metadata.priority, Some(prio));
    let burn = posts.iter().find(|p| p.kind == "burn_on_read").expect("burn-on-read post");
    assert_eq!(burn.message, "", "the text was sent before it was opened");
    assert_eq!(alice.reveal(&burn.id).unwrap().0.message, "burn later");
    alice.burn(&burn.id).unwrap();
}
