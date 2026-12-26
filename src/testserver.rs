// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The app's own client against a real Mattermost server on this computer (tools/testserver, docs/testing.md). Ignored by default and
//! run only with `MATTERLESS_TEST_SERVER` set; no other host is ever contacted. Nothing here touches the keychain or the app's files.

use crate::admin::testserver::{new_user, off, password, revoke_sessions, set};
use crate::api::{Channel, Client, THREAD_CAP, WsEvent, ws_loop};
use crate::bookmarks::{Ans, Change, Req, perform};
use crate::draftsync::Remote;
use crate::priority::{Level, Prio, SendOpts};
use crate::proto::{Cmd, Evt};
use crate::security::{self, Act, Done, Reply};
use crate::teamdlg::TeamReq;
use crate::servers_live::{Note, SIGNED_OUT, connect_with, unread_total};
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

/// A new account in the test team that no other test writes to, deactivated when `_undo` is dropped.
pub(crate) struct Person<U> {
    pub(crate) c: Client,
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) password: String,
    _undo: U,
}

pub(crate) fn person(s: &Server) -> Person<impl Drop> {
    let (admin, name, password) = (s.login("admin"), unique(), password());
    let id = new_user(&admin, &name, &password);
    let undo = { let (admin, id) = (admin.clone(), id.clone()); Undo("a test user's deactivation", move || off(&admin, &id)) };
    let team = admin.teams().unwrap().into_iter().find(|t| t.name == "test").expect("team").id;
    admin.join_team(&team, &id).unwrap();
    Person { c: Client::login(&s.url, &name, &password, "").expect("login"), id, name, password, _undo: undo }
}

/// One change to my own account, as the security window makes it.
pub(crate) fn my(c: &Client, act: Act) -> Result<Done, String> {
    match security::perform(c, security::Req::Do(act)) {
        Reply::Done(Ok(Done::Lost(e))) => Err(format!("lost: {e}")),
        Reply::Done(r) => r,
        _ => unreachable!(),
    }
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
fn many_files_of_a_private_channel_and_archived() {
    let Some(s) = Server::get() else { return };
    let (alice, bob) = (s.login("alice"), s.login("bob"));
    let team = alice.teams().unwrap().into_iter().find(|t| t.name == "test").expect("team").id;
    let channel = Room(alice.clone(), alice.create_channel(&team, &unique(), "Private integration test", "", true).unwrap());
    alice.add_channel_member(&channel.id, &bob.me().unwrap().id).unwrap();
    // one more than the page the app asks for; a message takes at most ten
    let ids: Vec<String> = (0..51).map(|i| alice.upload(&channel.id, &format!("{i}.txt"), &b"x"[..], 1).unwrap()).collect();
    for some in ids.chunks(10) {
        alice.send(&channel.id, "", "files", some, &SendOpts::default(), "").unwrap();
    }
    let page = |c: &Client, n| c.channel_files(&team, &channel.id, &channel.name, n).unwrap();
    let (first, second) = (page(&bob, 0), page(&bob, 1));
    // without a search engine the server does not page: it answers with up to 100 files at once, and nothing after (bead mtl-bfhp)
    assert_eq!((first.sent, second.sent), (51, 0));
    let mut all: Vec<String> = first.rows.into_iter().map(|r| r.id).collect();
    let mut want = ids;
    all.sort();
    want.sort();
    assert_eq!(all, want, "a file was missing or came twice");
    assert_eq!(page(&s.login("admin"), 0).sent, 0, "someone outside sees the files of a private channel");
    alice.archive_channel(&channel.id).unwrap();
    let archived = page(&bob, 0).sent;
    s.login("admin").restore_channel(&channel.id).unwrap(); // the clean-up archives it
    assert_eq!(archived, 0, "the search now has archived channels");
}

#[test]
#[ignore = "needs the local test server"]
fn team_windows_and_archived_channels() {
    let Some(s) = Server::get() else { return };
    let (admin, alice, bob) = (s.login("admin"), s.login("alice"), s.login("bob"));
    let run = |c: &Client, team: &str, req: TeamReq| crate::teamdlg::run(c, team, &req);
    let team = run(&alice, "", TeamReq::Create(json!({"name": unique(), "display_name": "Team windows", "type": "O"}))).unwrap()["id"].as_str().unwrap().to_string();
    let _undo = Undo("a test team's archiving", || admin.raw("DELETE", &format!("/teams/{team}"), None).map(drop).map_err(|e| e.to_string()));
    let me = bob.me().unwrap().id;
    let invite = || run(&alice, &team, TeamReq::Info).unwrap()["invite_id"].as_str().unwrap().to_string();
    let join = |code: &str| bob.join_invite(&crate::teams::parse_invite(&s.url, &format!("{}/signup_user_complete/?id={code}", s.url)).expect("an invite link"));
    let old = invite();
    run(&alice, &team, TeamReq::Regenerate).unwrap();
    let new = invite();
    assert!(old != new && refused(join(&old), "404"), "the old invite link still works");
    assert_eq!(join(&new).unwrap(), team);
    let members = |term: &str| run(&alice, &team, TeamReq::Members { page: 0, term: term.into() }).unwrap()["users"].as_array().unwrap().len();
    assert_eq!((members(""), members("bob")), (2, 1));
    let is_admin = || run(&bob, &team, TeamReq::MyRole { me: me.clone() }).unwrap()["admin"] == true;
    assert!(!is_admin() && refused(run(&bob, &team, TeamReq::Patch(json!({"description": "x"}))), "403"));
    run(&alice, &team, TeamReq::SetAdmin { user: me.clone(), admin: true }).unwrap();
    assert!(is_admin());
    assert_eq!(run(&bob, &team, TeamReq::Patch(json!({"description": "By bob"}))).unwrap()["description"], "By bob");

    // what "Browse channels" shows of this team: member counts, and archived channels, a private one only to its members
    let make = |name: &str, private| alice.create_channel(&team, &unique(), name, "", private).unwrap();
    let (open, private) = (make("Open", false), make("Private", true));
    bob.join_channel(&open.id).unwrap();
    let mut counts = alice.channel_counts(&[open.id.clone(), private.id.clone()]).unwrap();
    counts.sort_by_key(|c| c.1);
    assert_eq!(counts, [(private.id.clone(), 1), (open.id.clone(), 2)]);
    alice.archive_channel(&open.id).unwrap();
    alice.archive_channel(&private.id).unwrap();
    let archived = |c: &Client| c.archived_channels(&team).unwrap().into_iter().map(|c| c.id).collect::<Vec<_>>();
    assert!(archived(&alice).len() == 2 && archived(&bob) == [open.id.clone()]);
    alice.restore_channel(&open.id).unwrap();
    assert_eq!(archived(&alice), [private.id]);

    run(&alice, &team, TeamReq::Remove { user: me }).unwrap();
    assert_eq!(members(""), 1);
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
    write(Req::AddLink { name: "One".into(), link: "https://example.com/1".into(), emoji: "book".into() });
    write(Req::AddLink { name: "Two".into(), link: "https://example.com/2".into(), emoji: String::new() });
    let dir = std::env::temp_dir().join(unique());
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("plan.txt");
    std::fs::write(&path, "the plan").unwrap();
    write(Req::AddFile { name: "Plan".into(), path, emoji: String::new() });
    let marks = list();
    assert_eq!(names(), ["One", "Two", "Plan"]);
    assert_eq!((marks[0].link.as_str(), marks[2].file_name.as_str()), ("https://example.com/1", "plan.txt"));
    assert_eq!(bob.file_bytes(&marks[2].file, 100).unwrap(), b"the plan");

    write(Req::Edit { id: marks[1].id.clone(), change: Change { name: Some("Second".into()), ..Default::default() } });
    assert_eq!((list()[1].name.as_str(), list()[1].link.as_str()), ("Second", "https://example.com/2"));
    let new = dir.join("plan-2.txt");
    std::fs::write(&new, "the new plan").unwrap();
    write(Req::Edit { id: marks[0].id.clone(), change: Change { emoji: Some(String::new()), ..Default::default() } });
    write(Req::Edit { id: marks[2].id.clone(), change: Change { emoji: Some("rocket".into()), file: Some(new), ..Default::default() } });
    std::fs::remove_dir_all(&dir).unwrap();
    let now = list();
    assert_eq!((marks[0].emoji.as_str(), now[0].emoji.as_str(), now[2].emoji.as_str(), now[2].name.as_str()), ("book", "", "rocket", "Plan"));
    assert_eq!(bob.file_bytes(&now[2].file, 100).unwrap(), b"the new plan");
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

    // repeated notifications need someone to notify: a direct message (never sent here, it would go on notifying)
    let dm = bob.direct(&alice.me().unwrap().id).unwrap().id;
    let opts = SendOpts { prio: Prio { persistent: true, ack: false, ..prio }, ..Default::default() };
    let op = Op::Create { channel: dm.clone(), root: String::new(), msg: "insist".into(), file_ids: vec![], uids: vec![], opts, at_ms: tomorrow };
    let SchedAns::Created { error, lost, .. } = scheduled::run(&bob, op) else { unreachable!() };
    let SchedAns::List { result, .. } = scheduled::run(&bob, Op::List { team: team.clone() }) else { unreachable!() };
    let mine: Vec<Item> = result.unwrap().into_iter().filter(|i| i.channel == dm && i.message == "insist").collect();
    for item in &mine {
        bob.unschedule(item.raw["id"].as_str().unwrap()).unwrap();
    }
    assert_eq!((error, lost, mine.len()), (None, false, 1), "persistent notifications were not kept");
    assert_eq!(Prio::from_json(&mine[0].raw["priority"]).map(|p| p.persistent), Some(true));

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

/// What a live connection told the app, up to and with the first event `last` accepts: the counts and the notifications, in order.
/// (200 s: a refused sign-in is only believed the second time.)
fn told(rx: &mpsc::Receiver<Evt>, what: &str, last: impl Fn(&Evt) -> bool) -> (Vec<(bool, i64)>, Vec<Note>) {
    let (end, mut counts, mut notes) = (Instant::now() + Duration::from_secs(200), Vec::new(), Vec::new());
    loop {
        let Ok(e) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) else { panic!("no {what}; counts so far: {counts:?}") };
        let done = last(&e);
        match e {
            Evt::ServerUnread(_, n) => counts.push(n),
            Evt::ServerPost(n) => notes.push(*n),
            Evt::ServerEnded(_, why) => assert!(done, "the connection ended: {why}"),
            _ => {}
        }
        if done {
            return (counts, notes);
        }
    }
}

fn counted(want: (bool, i64)) -> impl Fn(&Evt) -> bool {
    move |e| matches!(e, Evt::ServerUnread(_, n) if *n == want)
}

fn noted(post: &str) -> impl Fn(&Evt) -> bool {
    move |e| matches!(e, Evt::ServerPost(n) if n.post == post)
}

fn live(server: &Server, token: &str) -> (crate::servers_live::Link, mpsc::Receiver<Evt>) {
    let (tx, rx) = mpsc::sync_channel(64);
    let token = token.to_string();
    (connect_with(&server.url, || Ok(token), &crate::worker::Out(tx, eframe::egui::Context::default(), None), &Default::default()), rx)
}

#[test]
#[ignore = "needs the local test server"]
fn live_connection_of_another_server() {
    let Some(s) = Server::get() else { return };
    let _one = global(); // another test switches statuses off for everyone
    let (alice, bob, carol) = (s.login("alice"), s.login("bob"), person(&s));
    let (team, channel) = room(&alice, &bob);
    let me = &carol.c;
    me.join_channel(&channel.id).unwrap();
    assert!(me.my_crt().unwrap(), "a new server has collapsed reply threads on");
    me.crt.store(true, Ordering::Relaxed); // as the worker does after signing in
    let waiting = || unread_total(&me.server_unread(true).unwrap(), true);
    let dm = alice.direct(&carol.id).unwrap().id;
    send(&alice, &dm, "", "while you were away");

    let (_link, rx) = live(&s, me.token());
    let (counts, notes) = told(&rx, "first count", |e| matches!(e, Evt::ServerUnread(..)));
    assert_eq!((counts, notes.len()), (vec![(true, 1)], 0));

    let p = send(&alice, &dm, "", "psst");
    let (counts, notes) = told(&rx, "direct message", noted(&p.id));
    assert_eq!((counts.last(), waiting()), (Some(&(true, 2)), (true, 2)));
    let n = &notes[0];
    assert_eq!((n.server.as_str(), n.channel.as_str(), n.title.as_str(), n.body.as_str(), n.asked), (s.url.as_str(), dm.as_str(), "alice", "psst", true));

    let p = send(&alice, &channel.id, "", &format!("@{} look", carol.name));
    let (counts, notes) = told(&rx, "mention", noted(&p.id));
    assert_eq!((counts.last(), waiting()), (Some(&(true, 3)), (true, 3)));
    assert_eq!((notes[0].title.as_str(), notes[0].asked), ("alice in # Integration test", true));
    let p = send(&alice, &channel.id, "", "@channel all of you");
    let (_, notes) = told(&rx, "channel mention", noted(&p.id));
    assert!(notes[0].asked && waiting() == (true, 4));
    // chatter is only for people who want every message, and no mention
    let p = send(&alice, &channel.id, "", "chatter");
    assert!(!told(&rx, "chatter", noted(&p.id)).1[0].asked && waiting() == (true, 4));

    // a reply in a thread of mine: `followers`. The server goes by a remembered list of the channel's members and their settings, which has
    // someone who just joined only after they saved one (mtl-gztg).
    me.set_muted(&channel.id, false).unwrap();
    let root = send(me, &channel.id, "", "my question");
    let p = send(&alice, &channel.id, &root.id, "an answer");
    let (_, notes) = told(&rx, "followed reply", noted(&p.id));
    assert_eq!(notes.iter().map(|n| (n.body.as_str(), n.asked)).collect::<Vec<_>>(), [("an answer", true)]);

    // reading it all, as on another device (`multiple_channels_viewed`)
    me.mark_read(&dm).unwrap();
    me.mark_read(&channel.id).unwrap();
    assert_eq!(waiting(), (true, 0), "the thread is still unread");
    told(&rx, "lower count", counted((true, 0)));
    me.threads_read_all(&team).unwrap();
    told(&rx, "count after the thread", counted((false, 0)));

    let root = send(me, &dm, "", "just us");
    let p = send(&alice, &dm, &root.id, "a direct reply");
    let (counts, notes) = told(&rx, "direct reply", noted(&p.id));
    // the server counts it too: as an unread thread of "no team"
    assert_eq!((notes[0].asked, counts.last(), waiting()), (true, Some(&(true, 1)), (true, 1)));

    // muted: neither a count nor a notification, and a mention only counts; the direct message after them is the next one told
    me.set_muted(&channel.id, true).unwrap();
    send(&alice, &channel.id, "", "into the void");
    send(&alice, &channel.id, "", &format!("@{} psst", carol.name));
    let p = send(&alice, &dm, "", "still there?");
    let (counts, notes) = told(&rx, "message after the muted one", noted(&p.id));
    assert_eq!((notes.len(), counts.last(), waiting()), (1, Some(&(true, 3)), (true, 3)));

    // Do Not Disturb: counted, not announced
    me.set_dnd(&carol.id, None).unwrap();
    send(&alice, &dm, "", "quiet");
    assert!(told(&rx, "count in Do Not Disturb", counted((true, 4))).1.is_empty());
    me.set_status(&carol.id, "online").unwrap();
    let p = send(&alice, &dm, "", "loud");
    assert_eq!(told(&rx, "message after Do Not Disturb", noted(&p.id)).1.len(), 1);

    // signed out elsewhere
    me.logout().unwrap();
    told(&rx, "end of the session", |e| matches!(e, Evt::ServerEnded(u, SIGNED_OUT) if *u == s.url));
}

/// The server on screen: an administrator revokes my session while I am connected, and while I am not. The server does not say so on the
/// live connection: it leaves an open one silent, and closes a new one without a word.
#[test]
#[ignore = "needs the local test server"]
fn a_revoked_session_ends_the_server_on_screen() {
    let Some(s) = Server::get() else { return };
    let (admin, carol) = (s.login("admin"), person(&s));
    // (each ends by itself; should the test fail, with the process)
    let start = |c: Client| {
        let (tx, rx) = mpsc::sync_channel(4096);
        std::thread::spawn(move || crate::worker::live_events(c, &crate::worker::Out(tx, eframe::egui::Context::default(), None), Default::default(), crate::worker::SESSION_CHECK));
        rx
    };
    let open = start(carol.c.clone());
    told(&open, "connection", |e| matches!(e, Evt::Retry(0)));
    assert_eq!(carol.c.session_refused(), Some(false));
    revoke_sessions(&admin, &carol.id);
    let revoked = Instant::now();
    let new = start(Client::from_token(&s.url, carol.c.token()).unwrap());
    // the saved sign-in at the next start
    let ((cmds, todo), (tx, rx)) = (mpsc::channel(), mpsc::sync_channel(64));
    cmds.send(Cmd::Resume { url: s.url.clone(), token: carol.c.token().into(), pat: false, attempt: 0 }).unwrap();
    drop(cmds);
    crate::worker::worker(todo, crate::worker::Out(tx, eframe::egui::Context::default(), None));
    assert!(rx.try_iter().any(|e| matches!(e, Evt::ResumeFailed { expired: true, .. })), "the saved session was not found to be over");
    // what the app asks every minute, or any other request
    assert!(carol.c.statuses(std::slice::from_ref(&carol.id)).is_empty() && carol.c.refused.load(Ordering::Relaxed));
    assert_eq!(carol.c.session_refused(), Some(true), "the version header or the error's id is not what the app looks for");
    let ended = |e: &Evt| matches!(e, Evt::SessionEnded);
    told(&open, "end of the open connection", ended);
    eprintln!("open connection: signed out {:?} after the revocation", revoked.elapsed());
    told(&new, "end of the new connection", ended);
    eprintln!("new connection: signed out {:?} after the revocation", revoked.elapsed());
}

/// What the live connection asks when the server leaves collapsed reply threads to people, or has statuses off.
#[test]
#[ignore = "needs the local test server"]
fn thread_preference_and_statuses_off() {
    let Some(s) = Server::get() else { return };
    let (admin, alice, carol) = (s.login("admin"), s.login("alice"), person(&s));
    let me = &carol.c;
    let _one = global();
    // (for everyone who chose nothing the same as before, so other tests may run)
    let _undo = set(&admin, "ServiceSettings.CollapsedThreads", "default_on");
    let mine = || me.get_value("/users/me/preferences/display_settings/name/collapsed_reply_threads").map_err(|e| e.to_string());
    assert!(refused(mine(), "400"), "an unset preference is no longer a 400");
    assert!(me.my_crt().unwrap());
    me.put_preferences(&carol.id, "display_settings", &[("collapsed_reply_threads", "off")]).unwrap();
    assert!(mine().is_ok() && !me.my_crt().unwrap());

    // (not on a page of the console)
    let statuses = |on: bool| admin.raw("PUT", "/config/patch", Some(json!({"ServiceSettings": {"EnableUserStatuses": on}}))).map(drop).map_err(|e| e.to_string());
    let _undo_status = Undo("the status setting", || statuses(true));
    statuses(true).unwrap(); // a run that was killed here left them off
    assert!(!me.my_status(&carol.id).unwrap().0.is_empty());
    statuses(false).unwrap();
    assert!(refused(me.get_value(&format!("/users/{}/status", carol.id)), "404"));
    assert_eq!(me.my_status(&carol.id).unwrap(), (String::new(), None));

    // it still counts, replies as messages of their channel, and announces: no status is no Do Not Disturb
    let dm = alice.direct(&carol.id).unwrap().id;
    let root = send(&alice, &dm, "", "root");
    let (_link, rx) = live(&s, me.token());
    told(&rx, "first count", counted((true, 1)));
    let p = send(&alice, &dm, &root.id, "a reply");
    let (counts, notes) = told(&rx, "reply", noted(&p.id));
    assert_eq!((counts.last(), notes[0].asked), (Some(&(true, 2)), true));
    assert_eq!(unread_total(&me.server_unread(false).unwrap(), false), (true, 2));
}

/// The server closes the live connection without a word: it is the count that is refused (401), and asked again later (mtl-gztg).
#[test]
#[ignore = "needs the local test server"]
fn live_connection_with_a_wrong_token() {
    let Some(s) = Server::get() else { return };
    let (_link, rx) = live(&s, &"x".repeat(26));
    assert!(told(&rx, "end", |e| matches!(e, Evt::ServerEnded(_, SIGNED_OUT))).0.is_empty());
}

#[test]
#[ignore = "needs the local test server"]
fn what_was_deleted_and_edited_while_offline() {
    let Some(s) = Server::get() else { return };
    let (alice, bob) = (s.login("alice"), s.login("bob"));
    let (_, channel) = room(&alice, &bob);
    let (root, gone, edited) = (send(&alice, &channel.id, "", "root"), send(&alice, &channel.id, "", "gone"), send(&alice, &channel.id, "", "one"));
    let reply = send(&alice, &channel.id, &root.id, "a reply");
    let since = edited.create_at;
    assert!(bob.deleted_since(&channel.id, since).unwrap().is_empty());
    alice.edit_post(&edited.id, "two").unwrap();
    alice.edit_post(&edited.id, "three").unwrap();
    alice.delete_post(&gone.id).unwrap();
    alice.delete_post(&reply.id).unwrap();
    let mut deleted = bob.deleted_since(&channel.id, since).unwrap();
    deleted.sort();
    let mut want = vec![(gone.id.clone(), String::new()), (reply.id.clone(), root.id.clone())];
    want.sort();
    assert_eq!(deleted, want);
    let old = crate::history::load_versions(&alice, &edited.id).unwrap();
    assert_eq!(old.iter().map(|v| v.text.as_str()).collect::<Vec<_>>(), ["two", "one"]);
    // what tells an old text from a deleted message
    let raw = alice.get_value(&format!("/posts/{}/edit_history", edited.id)).unwrap();
    assert!(raw.as_array().unwrap().iter().all(|p| p["original_id"] == edited.id.as_str() && p["delete_at"].as_i64() > Some(0)));
    assert!(refused(crate::history::load_versions(&bob, &edited.id), "403"));
}

#[test]
#[ignore = "needs the local test server"]
fn my_username_password_and_email() {
    let Some(s) = Server::get() else { return };
    let (alice, bob, me) = (s.login("alice"), s.login("bob"), person(&s));
    let login = |name: &str, password: &str| Client::login(&s.url, name, password, "");
    let new = unique();
    let Ok(Done::Me(now, _)) = my(&me.c, Act::Username(new.clone())) else { panic!("the username was not changed") };
    assert_eq!((now.username.as_str(), alice.user(&me.id).unwrap().username.as_str()), (new.as_str(), new.as_str()));
    assert!(refused(login(&me.name, &me.password), "401") && login(&new, &me.password).is_ok());
    assert!(refused(my(&me.c, Act::Username("alice".into())).map(drop), "400"), "a taken username was accepted");
    // a mention by the new name counts
    let (_, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    send(&alice, &channel.id, "", &format!("@{new} hello"));
    assert_eq!(unread_total(&me.c.server_unread(true).unwrap(), true), (true, 1));

    let secret = |p: &str| crate::admin::Secret(p.into());
    let next = password();
    assert!(refused(my(&me.c, Act::Password { current: secret("wrong"), new: secret(&next) }).map(drop), "400"));
    my(&me.c, Act::Password { current: secret(&me.password), new: secret(&next) }).unwrap_or_else(|e| panic!("{e}"));
    assert!(refused(login(&new, &me.password), "401"));
    let address = format!("{new}@example.net");
    assert!(refused(my(&me.c, Act::Email { email: address.clone(), password: secret("wrong") }).map(drop), "401"));
    let Ok(Done::Me(now, _)) = my(&me.c, Act::Email { email: address.clone(), password: secret(&next) }) else { panic!("the email was not changed") };
    assert_eq!(now.email, address);

    let sessions = || match security::perform(&me.c, security::Req::Sessions) {
        Reply::Sessions(r) => r.unwrap(),
        _ => unreachable!(),
    };
    let before = sessions();
    let other = login(&new, &next).unwrap();
    let added: Vec<_> = sessions().into_iter().filter(|x| !before.contains(x)).collect();
    assert_eq!(added.len(), 1);
    my(&me.c, Act::Revoke(added[0].id.clone())).unwrap_or_else(|e| panic!("{e}"));
    assert!(refused(other.me(), "401") && me.c.me().is_ok());
}

