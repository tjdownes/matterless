// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

use super::*;

fn draft(owner: &str, text: &str) -> store::Drafts {
    let mut d = store::Drafts::default();
    d.owner = owner.into();
    d.items = vec![store::Draft { key: "c:c1".into(), text: text.into(), at: store::unix_now(), channel: String::new(), plain: true }];
    d
}

fn two() -> Config {
    let b = Profile { server: "https://b.test".into(), name: "Bee".into(), username: "bob".into(), stay_signed_in: false, token_login: true, last_team: "tb".into(), drafts: draft("https://b.test\nu2", "for b"), ..Default::default() };
    Config { server: "https://a.test".into(), username: "ann".into(), last_team: "ta".into(), drafts: draft("https://a.test\nu1", "for a"), recent_searches: vec!["a secret".into()], others: vec![b], ..Default::default() }
}

#[test]
fn what_is_not_to_be_kept_is_written_for_no_server() {
    let mut app = crate::demo::app(&egui::Context::default(), "main");
    app.logged_in = true;
    app.server = "https://a.test".into();
    app.login.stay = true;
    app.drafts.store = draft("https://a.test\nu1", "words for a");
    (app.find.recent, app.find.owner) = (vec!["looked for a".into()], "a".into());
    app.servers.others = vec![Profile { recent_searches: vec!["looked for b".into()], recent_owner: "b".into(), ..two().others.remove(0) }];
    for (drafts, searches) in [(true, true), (true, false), (false, true)] {
        (app.settings.forget_drafts, app.settings.forget_searches) = (!drafts, !searches);
        let file = serde_json::to_string(&app.config("https://a.test")).unwrap();
        for text in ["words for a", "for b"] {
            assert_eq!(file.contains(&format!("\"{text}\"")), drafts, "{text}: {drafts} {searches}");
        }
        assert_eq!(file.matches("looked for").count(), if drafts && searches { 2 } else { 0 }, "{drafts} {searches}");
    }
}

#[test]
fn switching_and_back_keeps_each_servers_own_things() {
    let mut c = two();
    assert!(!c.switch_to("https://nowhere.test"));
    assert_eq!(c, two());
    assert!(c.switch_to("https://b.test"));
    assert_eq!((c.server.as_str(), c.name.as_str(), c.username.as_str(), c.stay_signed_in, c.token_login), ("https://b.test", "Bee", "bob", false, true));
    assert_eq!(c.drafts.items[0].text, "for b");
    assert!(c.recent_searches.is_empty());
    assert_eq!(c.others.len(), 1);
    assert!(c.switch_to("https://a.test"));
    assert_eq!((c.username.as_str(), c.last_team.as_str(), c.drafts.items[0].text.as_str()), ("ann", "ta", "for a"));
    c.park();
    assert!(c.server.is_empty() && c.username.is_empty() && c.drafts.items.is_empty() && c.stay_signed_in && !c.token_login);
    assert_eq!(c.others.len(), 2);
    c.park(); // nothing current: no empty entry
    assert_eq!(c.others.len(), 2);
}

#[test]
fn a_single_server_file_loads_as_it_was() {
    let c: Config = serde_json::from_str(r#"{"server":"https://x","username":"u","stay_signed_in":true,"last_team":"t9"}"#).unwrap();
    assert!(c.others.is_empty() && c.name.is_empty() && c.server == "https://x" && c.last_team == "t9" && c.stay_signed_in);
    // and a damaged list costs the list only
    let c: Config = serde_json::from_str(r#"{"server":"https://x","username":"u","stay_signed_in":true,"others":7}"#).unwrap();
    assert!(c.others.is_empty() && c.server == "https://x");
}

/// Signed in on A, in demo mode (no worker, no keychain, nothing written).
fn on_a() -> App {
    let mut app = demo::app(&egui::Context::default(), "main");
    app.drain();
    assert!(app.current.is_some() && !app.posts.is_empty() && !app.names.is_empty());
    (app.logged_in, app.login.stay, app.server, app.login.user) = (true, true, "https://a.test".into(), "ann".into());
    app.servers.others = two().others;
    app
}

#[test]
fn a_link_for_another_server_waits_for_a_keychain_change() {
    let mut app = on_a();
    crate::permalink::tests::agreed(&mut app, "https://b.test/t/pl/abc");
    let (answer, rx) = mpsc::channel();
    app.servers.storing.push_back((false, rx));
    app.leave_for_link();
    assert!(app.server == "https://a.test" && app.jump.is_some() && !app.chan_modal(), "the link is kept, and nothing is in the way");
    answer.send(Ok(())).unwrap();
    app.servers_tick();
    app.leave_for_link();
    assert_eq!(app.login.url, "https://b.test");
    assert_eq!(app.ext.pending.take(true, std::time::Instant::now()).as_deref(), Some("mattermost://b.test/_/pl/abc"));

    let mut app = on_a();
    crate::permalink::tests::agreed(&mut app, "https://b.test/t/pl/abc");
    let (_answer, rx) = mpsc::channel();
    app.servers.storing.push_back((false, rx));
    app.now += 61.0;
    app.leave_for_link();
    assert!(app.jump.is_none() && app.server == "https://a.test" && app.status.contains("dropped"), "not for ever");
}

#[test]
fn nothing_of_one_server_is_there_after_a_switch() {
    let mut app = on_a();
    app.draft = "typed on a".into();
    app.names.insert("u9".into(), "someone_on_a".into());
    app.ext.pending.push("mattermost://a.test/t/channels/c", std::time::Instant::now());
    let undo = egui::Id::NULL.with("box");
    app.ctx.data_mut(|d| d.insert_temp(undo, "typed on a".to_string()));
    let old_events = app.events.clone();
    let old_drafts_channel = app.current.clone().unwrap();
    app.on_server_unread("https://b.test".into(), (true, 3));
    app.on_picture(proto::Key::Emoji("e1".into()), Err("from a".into()));
    assert_eq!(embeds::why("emoji:e1").as_deref(), Some("from a"));
    app.switch_server(Act::Switch("https://b.test".into()));

    assert_eq!(app.login.url, "https://b.test");
    assert!(!app.logged_in && app.server.is_empty() && app.me.is_none());
    assert!(app.posts.is_empty() && app.channels.is_empty() && app.teams.is_empty() && app.names.is_empty() && app.current.is_none());
    assert!(app.draft.is_empty() && app.thread.is_none() && app.pics.files.is_empty() && app.pics.avatars.is_empty());
    assert_eq!(app.ctx.data_mut(|d| d.get_temp::<String>(undo)), None);
    assert_eq!(app.ext.pending.take(true, std::time::Instant::now()), None);
    assert_eq!(app.servers.total(), (false, 0));
    assert!(app.drafts.store.items.iter().all(|d| !d.text.contains("on a")));
    // a late answer (or a notification click) of the old worker goes to a channel nobody reads
    old_events.send(Evt::Err("from a".into()));
    old_events.send(Evt::OpenChannel { user: "me".into(), channel: old_drafts_channel.clone(), root: String::new() });
    assert!(app.rx.try_recv().is_err());
    // also once B is signed in: A says late that it has no image proxy, and that a picture failed (mtl-krqj)
    let attempt = app.gate.next();
    for e in [Evt::Attempt(attempt), Evt::Teams(vec![]), Evt::Caps(Default::default())] {
        app.events.send(e);
    }
    old_events.send(Evt::Caps(priority::Caps { no_image_proxy: true, ..Default::default() }));
    old_events.send(Evt::Picture(proto::Key::Emoji("late".into()), Err("from a".into())));
    app.drain();
    assert!(app.logged_in && !app.caps.no_image_proxy, "B has an image proxy: no direct loads");
    assert_eq!((embeds::why("emoji:e1"), embeds::why("emoji:late")), (None, None));
    // and A's unsent text is kept with A
    let a = &app.servers.others[0];
    assert_eq!(a.server, "https://a.test");
    assert!(a.drafts.items.iter().any(|d| d.text == "typed on a" && d.key == format!("c:{old_drafts_channel}")));
    assert!(a.drafts.owner.starts_with("https://a.test\n"));
    // signed in on B (signed out, the current server is read from the settings file, which demo mode does not have)
    (app.logged_in, app.login.stay, app.server) = (true, true, "https://b.test".into());
    app.switch_server(Act::Switch("https://a.test".into()));
    assert!(app.drafts.store.items.iter().any(|d| d.text == "typed on a"));
    assert_eq!(app.servers.others[0].server, "https://b.test");
}

/// The fields of a state by name, as text: what is in it, or how much. One that can only be told by its type ends in "?".
/// Every field has to be named, or it does not compile: a new one is in the test below at once.
macro_rules! fields {
    ($($t:ident)::+ of $from:expr => $($f:ident),* $(,)?) => {{
        let $($t)::+ { $($f),* } = $from;
        vec![$((stringify!($f), (&Show($f)).text())),*]
    }};
}
struct Show<'a, T>(&'a T);
impl<T: std::fmt::Debug> Show<'_, T> {
    fn text(&self) -> String { format!("{:?}", self.0) }
}
trait Amount { fn text(&self) -> String; }
impl<T> Amount for Show<'_, Option<T>> {
    fn text(&self) -> String { format!("there: {}", self.0.is_some()) }
}
impl<T> Amount for Show<'_, Vec<T>> {
    fn text(&self) -> String { format!("{} in it", self.0.len()) }
}
impl<K, V> Amount for Show<'_, HashMap<K, V>> {
    fn text(&self) -> String { format!("{} in it", self.0.len()) }
}
impl<T> Amount for Show<'_, sidebar::Tracked<Vec<T>>> {
    fn text(&self) -> String { format!("{} in it", self.0.len()) }
}
impl<K, V> Amount for Show<'_, sidebar::Tracked<HashMap<K, V>>> {
    fn text(&self) -> String { format!("{} in it", self.0.len()) }
}
impl<K, V> Amount for Show<'_, std::cell::RefCell<HashMap<K, V>>> {
    fn text(&self) -> String { format!("{} in it", self.0.borrow().len()) }
}
impl Amount for Show<'_, drafts::DraftMap> {
    fn text(&self) -> String { format!("{:?}", **self.0) }
}
trait Opaque { fn text(&self) -> String; }
impl<T> Opaque for &Show<'_, T> {
    fn text(&self) -> String { "?".into() }
}

fn app_fields(app: &App) -> Vec<(String, String)> {
    // (a group's own fields come as `group.field`, below)
    let mut all: Vec<(String, String)> = fields!(App of app =>
    tx, rx, login, logged_in, boot, gate, ext, quit_hold, me, teams, team, channels, current, posts, names, deactivated, lookups, draft,
    status, ok_status, switcher, unread_only, unread, token_login, ctx, demo, thread, list, panel, recall, alerts, settings, settings_open,
    admin, applied_theme, lang, last, find, last_notified, window_focused, badge, badge_focused, tray, md, prepared, links, drafts, dsync,
    missed, pics, media, edit, post_dlg, sched, history, picker, about, logo, chan, dm, details, details_seq, crt_owed, pins, bm, fl, threads,
    profile, security, fav, rows, sp, cats, row_cache, notif, unread_state, jump, visits, team_state, attach, attach_tx, attach_rx,
    who, cstat, recent, prefs_dirty, prefs_saved_at, mass, comp, custom, emoji_mgr, emoji_busy, cmdst, interact, boxes, reactions_in_flight,
    caps, send, burn, dels, offline, frame, ws_fails, announce, announce_flip, last_tick, last_tick_at, events, update, now, server, servers,
    ).into_iter().map(|(n, v)| (n.into(), v)).collect();
    let mut part = |group: &str, parts: Vec<(&str, String)>| {
        all.retain(|f| f.0 != group);
        all.extend(parts.into_iter().map(|(n, v)| (format!("{group}.{n}"), v)));
    };
    part("send", fields!(priority::SendState of &app.send => opts, kept, in_flight, echo_warn, unsent, next_id));
    part("burn", fields!(priority::BurnState of &app.burn => burns, opened, gone_files, burned, act_busy, members, asked, skew, secs, unburned, files));
    part("comp", fields!(autocomplete::State of &app.comp => open, dismissed, remote, sent, due, seq, click, rect));
    part("pics", fields!(pics::Pics of &app.pics => avatars, team_icons, files, retry, still_only, tiles, files_drawn, avatars_drawn, want_avatars, want_files, seen_files, video_len, video_ok, preview_ok));
    part("login", fields!(ui_login::Form of &app.login => url, user, pass, mfa, pat, stay, use_token, busy, sso));
    part("links", fields!(linkguard::Links of &app.links => known, known_key, known_at, known_gen, guard, ask, ok));
    part("recent", fields!(recent::State of &app.recent => list, top, loaded, dirty, saved_at));
    part("mass", fields!(massmention::State of &app.mass => open, focus, counts));
    part("last", fields!(store::Last of &app.last => team, channels, restore, dirty, saved_at, warned));
    part("team_state", fields!(teams::State of &app.team_state => browse, confirm, dlg, seq, admin, unread, unread_asked, unread_soon, unread_moved, read_there, muted, order, order_pending, open_after));
    part("attach", fields!(attach::State of &app.attach => open, stash, threads, pickers));
    part("edit", fields!(history::Edit of &app.edit => open, backup, stash, seen, confirm, confirm_in_thread));
    part("media", fields!(viewers::State of &app.media => viewer, player, prefs, yt, web, inline, placed));
    part("chan", fields!(channels::State of &app.chan => dlg, confirm, owed, server, converting, fetched_at, unknown, refresh, refreshed_at));
    part("list", fields!(around::List of &app.list => more, loading_older, known, window, cap, heights, anchor, at_bottom, fresh, counted));
    part("offline", fields!(offline_ui::State of &app.offline => user, unverified, asked, channel, thread, dirty, saved_at, changes, names, confirmed, lost, left, flooded, owed, gone, away));
    part("dels", fields!(drain_posts::Deletes of &app.dels => ids, known, drops, healed));
    part("boxes", fields!(composer::Boxes of &app.boxes => preview, ids, last, refocus));
    part("who", fields!(drain_misc::Who of &app.who => presence, presence_asked, my_status_set, typing, typing_sent));
    part("panel", fields!(ui_thread::Panel of &app.panel => drafts, heights, jump, last, focus));
    part("lookups", fields!(drain_misc::Lookups of &app.lookups => asked, pending, blocked_until));
    part("find", fields!(search::State of &app.find => open, recent, owner));
    part("drafts", fields!(drafts::State of &app.drafts => others, store, fp, unfolded));
    part("ext", fields!(extlink::State of &app.ext => inbox, pending, focus));
    part("servers", fields!(State of &app.servers => name, others, unread, saved, removing, store, storing, ending, dlg, act, discard_asked, live, ended, level, told, clicked, failed));
    all
}

/// After a sign-out every field is as in an app that has just started with the same settings file, but for what `start_over` and
/// `sign_out_keeping` carry over by name: that list is read from their source, so that a longer one has to be agreed to here.
/// Many values can only be told by their type ("?"): only the reading of the source guards those. So what is carried over must be a plain
/// assignment to `next.…` or `new.…` there; a `swap`, or a call that fills `next`, would not be seen.
#[test]
fn nothing_of_the_account_is_there_after_a_sign_out() {
    let assigned = |source: &str, of: &str| {
        let (_, body) = source.split_once(&format!("fn {of}(")).unwrap();
        let body = body.split_once("\n    }\n").unwrap().0;
        let body = body.split_once("self.start_over(cfg);").map_or(body, |b| b.1);
        let mut names: Vec<String> = vec![];
        for line in body.lines().filter(|l| l.contains(" = ")) {
            let to = line.split(" = ").next().unwrap();
            names.extend(to.split(['(', ',', ' ', ')']).filter_map(|w| ["next.", "new.", "self."].iter().find_map(|p| w.strip_prefix(p))).map(String::from));
        }
        names
    };
    assert_eq!(assigned(include_str!("../servers.rs"), "start_over"), ["demo", "now", "window_focused", "gate", "quit_hold", "update", "media.prefs", "badge", "badge_focused", "tray", "tray.back", "clicked", "unread", "failed", "ending", "removing", "store", "storing"]);
    assert_eq!(assigned(include_str!("../main.rs"), "sign_out_keeping"), ["login.url", "login.stay", "status"]);
    // the rest of what may differ: the clocks, and what is the same by its type only
    let carried = ["demo", "now", "window_focused", "gate", "quit_hold", "update", "media.prefs", "badge", "badge_focused", "tray", "login.url", "login.stay", "last_tick", "last_tick_at", "ctx", "servers.clicked", "servers.unread", "servers.failed", "servers.ending", "servers.removing", "servers.store", "servers.storing"];

    for on_purpose in [true, false] {
        let mut app = on_a();
        app.me = Some(demo::me());
        (*app.channels, app.teams) = (demo::channels(), demo::teams());
        let current = app.current.clone().unwrap();
        let t = || "LEAK".to_string();
        let post = app.posts[0].clone();
        let leaks = || HashMap::from([(t(), t())]);
        // what was typed, of each kind
        app.draft = "LEAK open box".into();
        app.drafts.others.insert("c-random".into(), "LEAK plain draft".into());
        app.drafts.others.insert("c-burn".into(), "LEAK burn-on-read".into());
        app.send.kept.insert("c-burn".into(), priority::SendOpts { channel: "c-burn".into(), burn: true, ..Default::default() });
        app.panel.drafts.insert(t(), t());
        app.thread = Some(Thread { root: t(), channel: current, posts: vec![post.clone()], draft: "LEAK reply".into(), attachments: vec![], error: String::new(), cap: 1, cut: false, newest_missing: false, filling: None });
        app.dsync.unshared.insert(draftsync::BoxKey::Thread(t()));
        *app.edit.open.borrow_mut() = Some((t(), t(), true));
        (app.edit.backup, app.edit.stash, app.edit.seen) = (leaks(), leaks(), HashMap::from([(t(), 1)]));
        (app.login.pass, app.login.mfa, app.login.pat) = (t(), t(), t());
        (app.find.recent, app.find.owner) = (vec![t()], t());
        // burn-on-read
        app.burn.unburned = Some((t(), t()));
        app.burn.files.borrow_mut().insert(t());
        app.burn.burned.insert(t());
        app.burn.opened.borrow_mut().insert(t(), post.clone());
        app.burn.gone_files.insert(t());
        app.burn.burns.insert(t(), priority::Deadline::after_ms(60_000));
        app.burn.members.insert(t(), 3);
        app.burn.asked.insert(t(), std::time::Instant::now());
        app.burn.act_busy.insert((t(), "ack"), std::time::Instant::now());
        (app.burn.skew, app.burn.secs) = (Some(5), 600);
        // caches and pictures
        app.names.insert(t(), t());
        let texture = app.ctx.load_texture("LEAK", egui::ColorImage::filled([1, 1], egui::Color32::RED), Default::default());
        for map in [&mut app.pics.avatars, &mut app.pics.files] {
            map.insert(t(), PicState::Ready(texture.clone()));
        }
        app.pics.team_icons.insert(t(), (1, PicState::Ready(texture)));
        app.list.counted.insert(t());
        app.last_notified.insert(t(), 1.0);
        app.team_state.unread.insert(t(), (1, 1));
        app.who.typing.insert(t(), vec![(t(), 1.0)]);
        (app.team_state.order, app.panel.last, app.links.ok) = (Some(t()), Some((t(), t())), Some(t()));
        (app.announce, app.ok_status, app.status) = ((t(), t()), t(), t());
        app.custom.set_list(Ok(vec![]));
        app.offline = offline_ui::State { unverified: true, asked: Some(1.0), channel: Some(offline_ui::Shown { at: 1, ids: HashSet::from([t()]) }), dirty: true, saved_at: Some(1.0), changes: HashMap::from([(t(), (t(), None))]), names: vec![t()], confirmed: 1, lost: HashSet::from([t()]), left: true, flooded: true, owed: vec![Box::new(|_| true)], gone: HashSet::from([t()]), ..Default::default() };
        app.servers.saved = true;
        (app.servers.dlg, app.servers.act, app.servers.discard_asked) = (Some(Dlg::Rename(t())), Some(Act::Add), Some(leaks()));
        app.servers.live.insert(t(), Default::default());
        app.servers.ended.insert(t(), "LEAK");
        app.servers.told.push((t(), t(), 1.0));
        app.servers.level.store(9, Ordering::Relaxed);
        app.servers.unread.insert(t(), (true, 1));
        // a picture pasted just now, its answer not read yet, and a file of mine
        let folder = crate::userdirs::cache().unwrap().join("matterless/paste");
        std::fs::create_dir_all(&folder).unwrap();
        let (pasted, mine) = (folder.join(format!("LEAK{on_purpose}.png")), crate::userdirs::cache().unwrap().join(format!("LEAK{on_purpose}.png")));
        for (file, ours) in [(&pasted, true), (&mine, false)] {
            std::fs::write(file, "x").unwrap();
            app.attach_tx.send(attach::Done { dest: Dest::Channel(t()), result: Ok(vec![file.clone()]), ours, picker: !ours }).unwrap();
        }
        app.ext.pending.push("mattermost://a.test/t/channels/leak", std::time::Instant::now());
        let undo = egui::Id::NULL.with("box");
        app.ctx.data_mut(|d| d.insert_temp(undo, t()));
        let (events, picked) = (app.events.clone(), app.attach_tx.clone());

        // (as the button does it: in the middle of a frame)
        app.ctx.clone().run_ui(Default::default(), |_| if on_purpose { app.sign_out() } else { app.sign_out_keeping(true, Cmd::Abandon) }).textures_delta.clear();

        assert!(!pasted.exists() && mine.exists());

        // late words of its threads
        app.logged_in = true;
        for e in [Evt::Notice(t()), Evt::PostedLive(post.clone(), "O".into()), Evt::Teams(demo::teams()), Evt::OpenChannel { user: t(), channel: t(), root: t() }] {
            events.send(e);
        }
        assert!(picked.send(attach::Done { dest: Dest::Channel(t()), result: Err(t()), ours: false, picker: false }).is_err());
        app.drain();
        app.logged_in = false;

        let kept = Config { stay_signed_in: false, ..app.config(&app.login.url) };
        let texts: Vec<&str> = kept.drafts.items.iter().map(|d| d.text.as_str()).collect();
        if on_purpose {
            assert!(texts.is_empty() && kept.recent_searches.is_empty() && kept.recent_owner.is_empty());
        } else {
            // a session that the server ended keeps on this computer what a restart would keep: never the burn-on-read text
            assert!(texts.contains(&"LEAK plain draft") && !texts.iter().any(|t| t.contains("burn-on-read") || *t == "LEAK reply"), "{texts:?}");
        }
        let mut fresh = App::with_config(egui::Context::default(), Default::default(), kept, false);
        fresh.drain(); // (it sets `servers.level`, and ran above)
        for ((name, now), (_, new)) in app_fields(&app).into_iter().zip(app_fields(&fresh)) {
            assert!(carried.contains(&name.as_str()) || now == new, "{name}: {now}, not {new}");
            assert!(!now.contains("LEAK") || (!on_purpose && ["find.recent", "find.owner"].contains(&name.as_str())), "{name}: {now}");
        }
        assert!(app.ext.pending.take(true, std::time::Instant::now()).is_none());
        assert_eq!(app.ctx.data_mut(|d| d.get_temp::<String>(undo)), None);
        assert_eq!(app.boot.phase(), boot::Phase::Login, "the form, not another sign-in with the saved token");
        demo::frame(&mut app, vec![]);
    }
}

#[test]
fn an_update_goes_on_and_a_failed_sign_out_is_told_after_a_sign_out() {
    let mut app = on_a();
    let job = Arc::new(AtomicBool::new(false));
    app.update.install = update::Install::Busy(job.clone());
    let old = app.events.clone();
    app.sign_out();
    old.send(Evt::LogoutFailed("offline".into()));
    old.send(Evt::UpdateStaged(job, Err("no room".into())));
    for _ in 0..500 {
        app.drain();
        app.servers_tick();
        if !app.status.is_empty() && !matches!(app.update.install, update::Install::Busy(_)) {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(app.status.contains("a.test: offline"), "{}", app.status);
    assert!(matches!(&app.update.install, update::Install::Failed(e) if e == "no room"));
}

/// Wait for the background thread of `remove_server`, then apply its answer.
fn finish(app: &mut App) {
    for _ in 0..500 {
        app.servers_tick();
        if app.servers.removing.is_none() {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("no answer");
}

/// Wait until the store has answered everything.
fn stored(app: &mut App) {
    app.finish_servers(Duration::from_secs(5));
    app.servers_tick();
    assert!(app.servers.storing.is_empty());
}

#[test]
fn signing_in_does_not_wait_for_the_keychain_and_nothing_switches_meanwhile() {
    let mut app = on_a();
    app.next_gen();
    let (answer, asked) = mpsc::channel::<()>();
    app.on_session("https://a.test".into(), "token".into(), move |_, _, _| asked.recv().map_err(|e| e.to_string()));
    app.servers_tick();
    assert!(!app.servers.saved && !app.servers.storing.is_empty(), "the system is still asking for permission");
    app.switch_server(Act::Switch("https://b.test".into()));
    assert!(app.server == "https://a.test" && app.status.contains("still being changed"), "{}", app.status);
    answer.send(()).unwrap();
    stored(&mut app);
    assert!(app.servers.saved);
}

#[test]
fn the_store_is_changed_in_the_order_asked_and_a_late_answer_is_not_the_next_sign_ins() {
    let mut app = on_a();
    app.next_gen();
    let (answer, asked) = mpsc::channel::<()>();
    let done = Arc::new(Mutex::new(vec![]));
    let step = |name: &'static str, r: Result<(), String>| {
        let done = done.clone();
        move || {
            done.lock().unwrap().push(name);
            r
        }
    };
    let save = step("save", Ok(()));
    app.change_store(true, move || {
        let _ = asked.recv();
        save()
    });
    app.change_store(false, step("delete", Err("denied".into())));
    app.next_gen();
    app.status = "Your session expired.".into();
    app.finish_servers(Duration::from_millis(50));
    assert!(done.lock().unwrap().is_empty(), "the wait before quitting has an end");
    answer.send(()).unwrap();
    stored(&mut app);
    assert_eq!((app.servers.saved, app.status.as_str()), (false, "Your session expired. (denied)"));
    app.change_store(true, step("save again", Ok(())));
    stored(&mut app);
    assert!(app.servers.saved);
    assert_eq!(*done.lock().unwrap(), ["save", "delete", "save again"]);
}

/// Run frames' worth of `servers_tick` until a background thread's failure is on the status line.
fn wait_for_failure(app: &mut App) {
    for _ in 0..500 {
        app.servers_tick();
        if !app.status.is_empty() {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_tray_menu_and_the_dock_still_reach_the_app_after_a_switch() {
    let mut app = on_a();
    let signals = app.tray.signals.clone();
    app.tray.back = Some(app.current.clone());
    app.switch_server(Act::Switch("https://b.test".into()));
    assert!(Arc::ptr_eq(&signals, &app.tray.signals) && app.tray.back.is_none());
}

#[test]
fn a_failed_sign_out_is_told_after_the_switch_once_no_sign_in_is_running() {
    let mut app = on_a();
    app.login.stay = false;
    let (tx, rx) = mpsc::sync_channel(4);
    app.rx = rx; // the old worker's answers
    app.switch_server(Act::Switch("https://b.test".into()));
    app.login.busy = true;
    tx.send(Evt::Err("from a".into())).unwrap();
    tx.send(Evt::LogoutFailed("offline".into())).unwrap();
    while app.servers.failed.lock().unwrap().is_empty() {
        thread::sleep(Duration::from_millis(5));
    }
    app.servers_tick();
    assert!(app.status.is_empty(), "a sign-in would wipe it");
    app.login.busy = false;
    app.servers_tick();
    assert!(app.status.contains("a.test: offline") && !app.status.contains("from a"), "{}", app.status);
}

#[test]
fn a_failed_delete_keeps_a_saved_server_and_a_failed_read_does_not() {
    let (no_read, no_delete) = (|_: &str| Err("no read".to_string()), |_: &str| Err("no delete".to_string()));
    let mut app = on_a();
    app.servers.others[0].stay_signed_in = true;
    app.remove_server("https://b.test", no_read, no_delete);
    finish(&mut app);
    assert!(app.servers.others.len() == 1 && app.status == "b.test was not removed: no delete", "{}", app.status);
    // the read alone fails: removed, and told that the session may live on
    app.status.clear();
    app.remove_server("https://b.test", no_read, |_| Ok(()));
    finish(&mut app);
    assert!(app.servers.others.is_empty() && app.status.contains("(b.test: no read)"), "{}", app.status);
    // nothing was saved for it: nothing can block or be left behind
    let mut app = on_a();
    app.remove_server("https://b.test", no_read, no_delete);
    finish(&mut app);
    assert!(app.servers.others.is_empty() && app.status.is_empty(), "{}", app.status);
}

#[test]
fn removing_tells_a_sign_out_that_failed() {
    let mut app = on_a();
    app.servers.others[0].server = "http://127.0.0.1:1".into(); // nothing listens there
    app.remove_server("http://127.0.0.1:1", |_| Ok(Some(("token".into(), false))), |_| Ok(()));
    finish(&mut app);
    assert!(app.servers.others.is_empty());
    wait_for_failure(&mut app);
    assert!(app.status.contains("did not confirm it (127.0.0.1:1: "), "{}", app.status);
}

#[test]
fn removing_does_not_wait_for_the_keychain_and_nothing_switches_meanwhile() {
    let mut app = on_a();
    app.servers.others[0].stay_signed_in = true;
    let (answer, asked) = mpsc::channel::<()>();
    app.remove_server("https://b.test", move |_| { let _ = asked.recv(); Ok(None) }, |_| if store::demo() { Ok(()) } else { Err("not in demo mode".into()) });
    app.servers_tick();
    assert!(app.servers.removing.is_some() && app.servers.others.len() == 1, "the system is still asking for permission");
    app.switch_server(Act::Switch("https://b.test".into()));
    assert!(app.server == "https://a.test" && app.status.contains("being removed"), "{}", app.status);
    // a second removal waits too
    app.remove_server("https://b.test", |_| panic!("asked twice"), |_| Ok(()));
    app.status.clear();
    answer.send(()).unwrap();
    finish(&mut app);
    assert!(app.servers.others.is_empty() && app.status.is_empty(), "{}", app.status);
}

#[test]
fn a_removal_that_ends_after_a_sign_out_keeps_the_current_server() {
    let mut app = on_a();
    let (tx, rx) = mpsc::channel();
    app.servers.removing = Some(("https://b.test".into(), rx));
    app.sign_out_keeping(true, Cmd::Abandon);
    assert!(app.server.is_empty());
    tx.send((Ok(None), Ok(()))).unwrap();
    let cfg = app.finish_remove(two).unwrap();
    assert_eq!(cfg, Config { others: vec![], ..two() }, "its last team and drafts too");
}

/// A server that accepts everything: its address, and the first request it gets.
fn a_server() -> (String, mpsc::Receiver<String>) {
    let (tx, rx) = mpsc::channel();
    let url = crate::testhttp::serve(usize::MAX, move |r| {
        let _ = tx.send(format!("{}\n{}", r.line, r.head.join("\n")).to_lowercase());
        crate::testhttp::answer(200, "{}")
    });
    (url, rx)
}

#[test]
fn a_removal_ends_only_the_earlier_session_when_i_signed_in_again_meanwhile() {
    let (b, requests) = a_server();
    let mut app = on_a();
    app.servers.others[0].server = b.clone();
    let (answer, asked) = mpsc::channel::<()>();
    app.remove_server(&b, move |_| { let _ = asked.recv(); Ok(Some(("earlier".into(), false))) }, |_| Ok(()));
    // signed out of A and in to B by hand, which takes B out of the list
    app.servers.others.clear();
    app.next_gen();
    app.on_session(b.clone(), "newer".into(), |_, _, _| Ok(()));
    answer.send(()).unwrap();
    stored(&mut app);
    assert!(app.servers.saved && app.server == b && app.servers.removing.is_none());
    let sent: Vec<String> = requests.try_iter().collect();
    assert!(sent.len() == 1 && sent[0].contains("/users/logout") && sent[0].contains("bearer earlier"), "{sent:?}");
}

#[test]
fn quitting_finishes_a_removal_and_waits_for_the_store() {
    let slow = || thread::sleep(Duration::from_millis(300));
    let (b, requests) = a_server();
    let mut app = on_a();
    app.servers.others[0].server = b.clone();
    app.servers.others[0].stay_signed_in = true;
    app.remove_server(&b, move |_| { slow(); Ok(Some(("token".into(), false))) }, |_| Ok(()));
    let (tx, deleted) = mpsc::channel();
    app.change_store(false, move || { slow(); tx.send(()).map_err(|e| e.to_string()) }); // a sign-out's delete
    eframe::App::on_exit(&mut app);
    assert!(app.servers.others.is_empty() && app.servers.removing.is_none());
    assert!(requests.try_recv().is_ok_and(|r| r.contains("/users/logout")), "the session is ended too");
    assert!(deleted.try_recv().is_ok());
}

#[test]
fn a_delete_left_from_the_last_run_is_made_at_the_start_and_ended_by_a_new_sign_in() {
    let p = crate::userdirs::temp().join("forget-start-test").join("forget.json");
    store::FORGET.set(Some(p.clone()));
    let left = || { let _ = store::Forget::ask("https://a.test"); }; // the app quit with the question open
    // the start
    left();
    let mut app = on_a();
    stored(&mut app);
    assert!(!p.exists());
    // a sign-in saved over it; one that could not be saved leaves it
    for ok in [true, false] {
        left();
        app.on_session("https://a.test".into(), "token".into(), move |_, _, _| if ok { Ok(()) } else { Err("denied".into()) });
        stored(&mut app);
        assert_eq!(p.exists(), !ok);
    }
    // a sign-out that cannot be noted says so at once
    std::fs::write(&p, "{").unwrap();
    app.sign_out();
    assert!(app.status.contains("before you quit"), "{}", app.status);
    stored(&mut app);
    store::FORGET.set(None);
    std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
}

#[test]
fn a_sign_out_deletes_the_saved_sign_in_unless_it_is_kept() {
    for (keep, deletes) in [(false, 1), (true, 0)] {
        let mut app = on_a();
        app.sign_out_keeping(keep, Cmd::Logout);
        assert_eq!(app.servers.storing.len(), deletes);
        assert!(!app.servers.saving());
    }
}

#[test]
fn a_rejected_access_token_is_called_saved_while_it_is_being_saved() {
    let mut app = on_a();
    app.next_gen();
    app.token_login = true;
    let (answer, asked) = mpsc::channel::<()>();
    app.on_session("https://a.test".into(), "token".into(), move |_, _, _| asked.recv().map_err(|e| e.to_string()));
    app.on_session_ended();
    assert!(app.status.contains("It is still saved"), "{}", app.status);
    answer.send(()).unwrap();
    stored(&mut app);
    assert!(app.servers.saved);
}

#[test]
fn a_removal_that_never_answers_keeps_the_server() {
    let mut app = on_a();
    app.servers.others[0].stay_signed_in = true;
    app.servers.removing = Some(("https://b.test".into(), mpsc::channel().1)); // its thread is gone
    app.servers_tick();
    assert!(app.servers.others.len() == 1 && app.servers.removing.is_none() && app.status.contains("was not removed"));
}

#[test]
fn every_server_that_failed_is_named_even_with_long_reasons() {
    let mut app = on_a();
    for server in ["https://one.test", "https://two.test", "https://three.test"] {
        note_failed(&app.servers.failed, &app.ctx, server, &"x".repeat(200));
    }
    app.servers_tick();
    assert!(app.status.contains("one.test, two.test, three.test: x"), "{}", app.status);
}

#[test]
fn a_switch_ends_a_session_whose_token_could_not_be_saved() {
    let refuse = |_: &str, _: &str, _: bool| Err("keychain locked".to_string());
    // what the old worker is told; `restored`: the token came from the store
    let told = |restored: bool, set: fn(&str, &str, bool) -> Result<(), String>| {
        let mut app = on_a();
        if restored {
            app.boot = boot::Boot::new(true);
            app.on_stored(Ok(Some(("token".into(), false))));
            (app.login.busy, app.logged_in, app.boot) = (false, true, boot::Boot::new(false));
        } else {
            app.next_gen();
        }
        app.on_session("https://a.test".into(), "token".into(), set);
        stored(&mut app);
        let (tx, rx) = mpsc::channel();
        app.tx = tx;
        app.switch_server(Act::Switch("https://b.test".into()));
        assert_eq!(app.login.url, "https://b.test");
        assert!(!app.servers.saved, "nothing is known of the next sign-in yet");
        rx.try_iter().filter(|c| matches!(c, Cmd::Logout | Cmd::Abandon)).map(|c| matches!(c, Cmd::Logout)).collect::<Vec<_>>()
    };
    assert_eq!(told(false, refuse), [true], "it could never be used again: signed out");
    assert_eq!(told(false, |_, _, _| Ok(())), [false], "kept");
    assert_eq!(told(true, refuse), [false], "the token it was restored from is still saved");
}

#[test]
fn a_session_the_server_ended_is_not_revoked() {
    let mut app = on_a();
    let (tx, rx) = mpsc::channel();
    app.tx = tx;
    app.on_session_ended();
    let sent: Vec<Cmd> = rx.try_iter().collect();
    assert!(!app.logged_in && sent.iter().any(|c| matches!(c, Cmd::Abandon)) && !sent.iter().any(|c| matches!(c, Cmd::Logout)));
}

#[test]
fn a_switch_that_would_lose_something_is_refused() {
    let mut app = on_a();
    app.send.in_flight.insert(1, Default::default());
    app.switch_server(Act::Add);
    assert!(app.logged_in && app.server == "https://a.test" && app.status.contains("not sent"));
    app.send.in_flight.clear();
    *app.edit.open.borrow_mut() = Some(("p".into(), "half".into(), false));
    app.switch_server(Act::Add);
    assert!(app.logged_in);
    *app.edit.open.borrow_mut() = None;
    app.settings.forget_drafts = true;
    app.draft = "not kept anywhere".into();
    app.switch_server(Act::Add);
    assert!(app.logged_in && app.draft == "not kept anywhere");
    app.draft.clear();
    app.settings.forget_drafts = false;
    // a scheduled message on its way
    app.sched.busy = Some(("c".into(), String::new()));
    app.switch_server(Act::Add);
    assert!(app.logged_in && app.status.contains("scheduled"));
    app.sched.busy = None;
    // burn-on-read text is never saved, in the open channel or in another
    let here = app.current.clone().unwrap();
    for channel in [here.clone(), "other".to_string()] {
        app.send.opts = priority::SendOpts { channel: channel.clone(), burn: true, ..Default::default() };
        if channel == here {
            app.draft = "secret".into();
        } else {
            app.drafts.others.insert(channel.clone(), "secret".into());
        }
        app.switch_server(Act::Add);
        assert!(app.logged_in && app.status.contains("Burn-on-read"), "{channel}");
        app.draft.clear();
        app.drafts.others.remove(&channel);
    }
    app.send.opts = Default::default();
    // unsaved edits: asked about once, and again when they change
    app.edit.stash.insert("p1".into(), "half".into());
    app.switch_server(Act::Add);
    assert!(app.logged_in && app.status.contains("switch again"));
    app.edit.stash.insert("p2".into(), "more".into());
    app.switch_server(Act::Add);
    assert!(app.logged_in);
    app.switch_server(Act::Add);
    assert!(!app.logged_in && app.login.url.is_empty() && app.edit.stash.is_empty());
    assert_eq!(app.servers.others.len(), 2);
}

#[test]
fn signing_in_elsewhere_keeps_the_old_entry_and_adopts_the_new_ones() {
    let mut app = on_a();
    let mut saved = two();
    saved.others.clear();
    app.settle_server(saved, "https://b.test");
    assert_eq!(app.servers.name, "Bee");
    assert_eq!(app.drafts.store.items[0].text, "for b");
    assert_eq!(app.last.team, "tb");
    assert_eq!(app.servers.others.iter().map(|p| p.server.as_str()).collect::<Vec<_>>(), ["https://a.test"]);
}

#[test]
fn a_deleted_message_takes_its_unsaved_edit_with_it() {
    let mut app = on_a();
    app.edit.stash.insert("p1".into(), "half".into());
    app.drop_post("p1".into(), String::new());
    assert!(app.edit.stash.is_empty());
}

#[test]
fn the_server_button_waits_for_the_session() {
    let mut app = on_a();
    let ctx = app.ctx.clone();
    for (server, ready) in [("", false), ("https://a.test", true)] {
        app.server = server.into();
        ctx.enable_accesskit();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), vec2(1200.0, 800.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
        out.textures_delta.clear();
        let tree = out.platform_output.accesskit_update.unwrap();
        let node = &tree.nodes.iter().find(|(_, n)| n.label() == Some("Servers")).unwrap().1;
        assert_eq!(node.is_disabled(), !ready);
    }
}

#[test]
fn removing_forgets_only_that_server_and_unread_counts_only_listed_ones() {
    let mut app = on_a();
    app.on_server_unread("https://gone.test".into(), (true, 9));
    assert_eq!(app.servers.total(), (false, 0));
    app.on_server_unread("https://b.test".into(), (true, 2));
    assert_eq!(app.servers.total(), (true, 2));
    app.remove_server("https://b.test", |_| Ok(None), |_| Ok(()));
    finish(&mut app);
    assert!(app.servers.others.is_empty() && app.servers.total() == (false, 0) && app.logged_in);
}

fn note(channel: &str, asked: bool) -> servers_live::Note {
    servers_live::Note { server: "https://b.test".into(), channel: channel.into(), post: "p1".into(), title: "bob".into(), body: "hi".into(), asked }
}

#[test]
fn another_servers_message_is_announced_with_its_name_once_in_a_while() {
    let mut app = on_a();
    app.alerts = true;
    app.settings.notify = settings::NotifyMode::Mentions;
    assert_eq!(app.server_note(&note("c1", false)), None);
    assert_eq!(app.server_note(&note("c1", true)), Some(("Bee: bob".into(), "hi".into())), "chatter before it does not use up its turn");
    assert_eq!(app.server_note(&note("c1", true)), None, "one per channel every 3 s");
    assert!(app.server_note(&note("c2", true)).is_some());
    app.now += TOLD_GAP;
    assert!(app.server_note(&note("c1", true)).is_some());
    // a server that invents channels gets its five, then waits
    let shown = (0..1000).filter(|i| app.server_note(&note(&format!("x{i}"), true)).is_some()).count();
    assert_eq!(shown, TOLD_MAX - 3);
    app.servers.others.push(Profile { server: "https://c.test".into(), ..Default::default() });
    assert!(app.server_note(&servers_live::Note { server: "https://c.test".into(), ..note("c1", true) }).is_some(), "another server has its own five");
    app.now += TOLD_SPAN;
    assert!(app.server_note(&note("c1", true)).is_some());
    assert_eq!(app.servers.told.len(), 1, "old ones are forgotten");
    app.now += TOLD_SPAN;
    app.alerts = false;
    assert_eq!(app.server_note(&note("c3", true)), None);
    app.alerts = true;
    app.servers.others.clear();
    assert_eq!(app.server_note(&note("c3", true)), None, "removed meanwhile");
}

#[test]
fn a_server_that_signed_me_out_loses_its_count_and_says_why() {
    let mut app = on_a();
    app.on_server_unread("https://b.test".into(), (true, 3));
    app.on_server_ended("https://b.test".into(), servers_live::SIGNED_OUT);
    app.on_server_ended("https://gone.test".into(), servers_live::SIGNED_OUT);
    assert_eq!((app.servers.total(), app.servers.ended.len()), ((false, 0), 1));
    assert_eq!(app.servers.row("Bee", "https://b.test"), "Bee  (signed out)");
    app.on_server_unread("https://b.test".into(), (true, 0));
    assert_eq!(app.servers.row("Bee", "https://b.test"), "Bee  (unread)");
}

#[test]
fn the_connections_hear_which_messages_the_app_wants() {
    let mut app = on_a();
    for (alerts, mode, level) in [(true, settings::NotifyMode::Mentions, 1), (false, settings::NotifyMode::All, 2), (true, settings::NotifyMode::All, 0)] {
        (app.alerts, app.settings.notify) = (alerts, mode);
        app.drain();
        assert_eq!(app.servers.level.load(Ordering::Relaxed), level);
    }
}

#[test]
fn a_clicked_notification_switches_and_then_opens_the_message() {
    let click = |app: &mut App, server: &str| {
        *app.servers.clicked.lock().unwrap() = Some((server.into(), "p1".into()));
        let ctx = app.ctx.clone();
        app.server_click(&ctx);
    };
    let waiting = |app: &mut App| app.ext.pending.take(true, std::time::Instant::now()).and_then(|u| permalink::parse("https://b.test", &u));
    let mut app = on_a();
    // refused: something would be lost
    app.send.in_flight.insert(1, Default::default());
    click(&mut app, "https://b.test");
    assert!(app.server == "https://a.test" && app.status.contains("not sent") && waiting(&mut app).is_none());
    app.send.in_flight.clear();
    // a server that is not listed any more
    click(&mut app, "https://gone.test");
    assert!(app.server == "https://a.test" && waiting(&mut app).is_none());
    // the slot outlives the switch
    let slot = app.servers.clicked.clone();
    click(&mut app, "https://b.test");
    assert_eq!(app.login.url, "https://b.test");
    assert_eq!(waiting(&mut app), Some(permalink::Link::Post("p1".into())));
    *slot.lock().unwrap() = Some(("https://b.test".into(), "p2".into()));
    // while signing in the click waits, then opens without another switch
    let ctx = app.ctx.clone();
    app.login.busy = true;
    app.server_click(&ctx);
    assert!(waiting(&mut app).is_none());
    app.login.busy = false;
    app.server_click(&ctx);
    assert_eq!(waiting(&mut app), Some(permalink::Link::Post("p2".into())));
    assert_eq!(app.servers.others.len(), 1);
    // a summary has no message to open: only the switch
    *slot.lock().unwrap() = Some(("https://b.test".into(), String::new()));
    app.server_click(&ctx);
    assert!(slot.lock().unwrap().is_none() && waiting(&mut app).is_none());
}

#[test]
fn a_click_waits_until_the_sign_in_is_saved() {
    let mut app = on_a();
    let (answer, asked) = mpsc::channel::<()>();
    app.change_store(true, move || asked.recv().map_err(|e| e.to_string()));
    *app.servers.clicked.lock().unwrap() = Some(("https://b.test".into(), "p1".into()));
    let ctx = app.ctx.clone();
    app.server_click(&ctx);
    assert!(app.server == "https://a.test" && app.status.is_empty() && app.servers.clicked.lock().unwrap().is_some(), "{}", app.status);
    answer.send(()).unwrap();
    stored(&mut app);
    app.server_click(&ctx);
    assert_eq!(app.login.url, "https://b.test");
}

#[test]
fn the_app_badge_counts_the_other_servers_signed_in_or_not() {
    let mut app = on_a();
    let ctx = app.ctx.clone();
    app.unread.clear();
    app.caps.crt = false;
    app.unread.insert("c1".into(), (4, 2));
    app.on_server_unread("https://b.test".into(), (true, 3));
    app.update_badge(&ctx);
    assert_eq!(app.badge, "5");
    app.logged_in = false;
    app.update_badge(&ctx);
    assert_eq!(app.badge, "3");
    app.on_server_unread("https://b.test".into(), (true, 0));
    app.update_badge(&ctx);
    assert_eq!(app.badge, "•");
    app.on_server_unread("https://b.test".into(), (false, 0));
    app.update_badge(&ctx);
    assert_eq!(app.badge, "");
}

#[test]
fn only_servers_with_a_kept_sign_in_get_a_connection() {
    let mut app = on_a(); // (b.test does not stay signed in)
    app.servers.live.insert("https://gone.test".into(), Default::default());
    app.servers.watch(&app.events);
    assert!(app.servers.live.is_empty());
}

#[test]
fn the_rail_and_the_login_form_draw_the_list() {
    let mut app = on_a();
    app.on_server_unread("https://b.test".into(), (true, 2));
    app.servers.dlg = Some(Dlg::Remove("https://b.test".into()));
    let ctx = app.ctx.clone();
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), vec2(1200.0, 800.0))), ..Default::default() };
    ctx.run_ui(input.clone(), |ui| app.main_ui(ui)).textures_delta.clear();
    assert!(app.servers.modal() && app.any_modal());
    app.servers.dlg = None;
    app.logged_in = false;
    ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
    assert!(app.servers.act.is_none());
}

/// Opens `dlg` and draws it until it has settled.
fn server_window(dlg: Dlg) -> App {
    let mut app = on_a();
    app.servers.dlg = Some(dlg);
    for _ in 0..4 {
        crate::demo::frame(&mut app, vec![]);
    }
    app
}

fn tap(app: &mut App, key: egui::Key) {
    for pressed in [true, false] {
        crate::demo::frame(app, vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() }]);
    }
}

#[test]
fn enter_in_the_rename_box_saves_the_name() {
    let mut app = server_window(Dlg::Rename("Work".into()));
    tap(&mut app, egui::Key::Enter);
    assert!(app.servers.dlg.is_none() && app.servers.name == "Work", "{:?}", app.servers.name);
}

#[test]
fn escape_on_a_changed_name_asks_before_dropping_it() {
    let mut app = server_window(Dlg::Rename("Work".into()));
    crate::icons::SEEN.with(|s| s.borrow_mut().clear());
    tap(&mut app, egui::Key::Escape);
    assert!(matches!(&app.servers.dlg, Some(Dlg::Rename(n)) if n == "Work") && app.servers.name.is_empty());
    assert!(crate::icons::SEEN.with(|s| s.borrow().iter().any(|(n, _)| n == "card discard_changes")));
}

#[test]
fn remove_focuses_nothing_and_enter_does_not_remove() {
    let mut app = server_window(Dlg::Remove("https://b.test".into()));
    assert_eq!(app.ctx.memory(|m| m.focused()), None);
    tap(&mut app, egui::Key::Enter);
    assert!(matches!(app.servers.dlg, Some(Dlg::Remove(_))) && app.servers.removing.is_none() && app.servers.others.len() == two().others.len());
}
