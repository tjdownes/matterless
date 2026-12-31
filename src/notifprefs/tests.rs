// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

use super::*;

use serde_json::json;
use std::time::Instant;

/// Signed in to two teams, the first open; "ops-1" is a channel of the other one.
fn two_teams() -> App {
    let mut app = demo::app(&egui::Context::default(), "main");
    app.drain(); // what the demo itself says first
    (app.teams, app.team, app.me) = (demo::teams(), 0, Some(demo::me()));
    *app.channels = demo::channels();
    let me = serde_json::from_value(json!({"id": "me", "username": "tj", "notify_props": {"desktop": "mention"}})).unwrap();
    app.notif = NotifState { prefs: Prefs::of(&me), ..Default::default() };
    app.missed.status_known = true;
    answer(&mut app, Some(ops(json!({}))));
    app
}

fn ops(props: serde_json::Value) -> HashMap<String, Away> {
    let channel = |id: &str, team: &str, gone: i64| serde_json::from_value(json!({"id": id, "team_id": team, "type": "O", "name": "alarms", "display_name": "Al\u{202E}arms", "total_msg_count": 10, "delete_at": gone})).unwrap();
    let member = |id: &str| serde_json::from_value(json!({"channel_id": id, "msg_count": 10, "mention_count": 0, "notify_props": props})).unwrap();
    Away::join(vec![channel("ops1", "t-ops", 0), channel("dm", "", 0), channel("gone", "t-ops", 5), channel("nomember", "t-ops", 0), channel("../x", "t-ops", 0)], ["ops1", "dm", "gone", "../x"].map(member).into())
}

fn said(channel: &str, text: &str, data: serde_json::Value) -> Evt {
    let p: Post = serde_json::from_value(json!({"id": "p1", "user_id": "u-ann", "channel_id": channel, "message": text})).unwrap();
    Evt::PostedLive(p.told_by(&data), "O".into())
}

fn told(app: &mut App, e: Evt) -> bool {
    app.last_notified.clear();
    app.events.send(e);
    app.drain();
    !app.last_notified.is_empty()
}

/// The list of all my channels, as the answer to a request made just now.
fn answer(app: &mut App, r: Option<HashMap<String, Away>>) {
    app.notif.away_seq += 1;
    app.on_away(app.notif.away_seq, r);
}

/// What the `posted` event says when it names me.
fn named(app: &App) -> serde_json::Value {
    json!({"mentions": json!([app.my_id()]).to_string()})
}

#[test]
fn a_mention_in_another_team_notifies_by_that_channels_settings() {
    let mut app = two_teams();
    assert_eq!(app.notif.away.len(), 1, "{:?}", app.notif.away);
    assert_eq!(app.away_title("ops1").as_deref(), Some("Alarms (Operations)"));
    assert!(!told(&mut app, said("ops1", "chatter", json!({}))));
    // the server's word counts, not the text, and only about me
    let (me, for_me) = (app.my_id().to_string(), named(&app));
    assert!(told(&mut app, said("ops1", "chatter", for_me.clone())));
    assert!(!told(&mut app, said("ops1", "`@tj` @channel", json!({}))));
    assert!(!told(&mut app, said("ops1", "chatter", json!({"mentions": r#"["someone"]"#}))));
    assert!(!told(&mut app, said("ops1", "chatter", json!({"mentions": "junk"}))));
    // changed on another device
    app.on_member_props("ops1", &me, ChannelProps { mark_mentions_only: true, ..Default::default() });
    assert!(!told(&mut app, said("ops1", "look @tj", for_me.clone())), "muted");
    app.on_member_props("ops1", "someone", ChannelProps::default());
    assert!(!told(&mut app, said("ops1", "look @tj", for_me.clone())), "not my settings");
    // a click goes to the other team
    assert!(matches!(app.away_link("ops1"), Some(permalink::Link::Channel { team, name }) if team == "ops" && name == "alarms"));
    app.logged_in = true;
    app.on_open_channel(me, "ops1".into(), String::new());
    assert_eq!(app.team, 1);
}

#[test]
fn an_unknown_channel_asks_for_the_list_again_now_and_then() {
    let mut app = two_teams();
    let (tx, rx) = std::sync::mpsc::channel();
    app.tx = tx;
    let asked = || rx.try_iter().filter(|c| matches!(c, Cmd::Away(_))).count();
    assert!(!told(&mut app, said("new", "@tj", json!({}))) && !told(&mut app, said("new", "@tj", json!({}))));
    assert_eq!(asked(), 1);
    app.now += AWAY_EVERY;
    told(&mut app, said("new", "@tj", json!({})));
    assert_eq!(asked(), 1);
    app.teams.truncate(1);
    app.ask_away();
    assert_eq!(asked(), 0, "one team: every channel is in the list");
}

#[test]
fn what_arrived_offline_in_any_team_is_one_summary() {
    let mut app = two_teams();
    let (tx, _rx) = std::sync::mpsc::channel();
    app.tx = tx;
    (app.now, app.window_focused) = (100.0, false);
    app.threads.missed = None;
    // told live before the connection dropped: not told again
    let for_me = named(&app);
    assert!(told(&mut app, said("ops1", "@tj", for_me)));
    assert_eq!((app.notif.away["ops1"].total, app.notif.away["ops1"].mentions), (11, 1));
    app.now = 200.0;
    app.on_resync();
    app.threads.missed = None;
    let later = |total: i64, seen: i64, mentions: i64| {
        let mut all = ops(json!({}));
        let a = all.get_mut("ops1").unwrap();
        (a.total, a.seen, a.mentions) = (total, seen, mentions);
        Some(all)
    };
    answer(&mut app, later(16, 10, 3)); // five more, two of them mentions
    assert_eq!(app.missed.found.iter().map(|m| (m.n, m.place.as_str())).collect::<Vec<_>>(), [(2, "Alarms (Operations)")]);
    app.on_statuses(vec![(app.my_id().to_string(), "online".into(), None)]);
    assert!(app.missed_due().is_none() && app.missed.tell_by.is_some(), "the open team's list is still to come");
    let c = app.channels.iter().find(|c| c.kind == "D").unwrap().clone();
    app.channels.iter_mut().find(|x| x.id == c.id).unwrap().total_msg_count += 1;
    app.on_members(vec![serde_json::from_value(json!({"channel_id": c.id, "msg_count": c.total_msg_count, "mention_count": 1})).unwrap()], Instant::now());
    assert_eq!(app.missed.found.len(), 2);
    assert!(app.missed_due().unwrap().0.starts_with("3 new messages in ") && app.missed_due().is_none(), "told once, together");

    // read on another device meanwhile: the one mention waiting now is new
    app.now = 300.0;
    app.missed_starts();
    answer(&mut app, later(18, 17, 1));
    assert_eq!(app.missed.found.iter().map(|m| m.n).collect::<Vec<_>>(), [1]);
    app.now += missed::MISSED_WAIT;
    app.missed.here.waiting = Some((0.0, HashMap::new())); // that answer never came
    assert!(app.missed_due().is_none(), "Do Not Disturb may have been switched on meanwhile");
    app.on_statuses(vec![(app.my_id().to_string(), "online".into(), None)]);
    assert!(app.missed_due().is_some());

    // a failed list, or alerts off: nothing, also not later
    app.now = 400.0;
    app.missed_starts();
    answer(&mut app, None);
    answer(&mut app, later(30, 17, 9));
    assert!(app.missed.found.is_empty());
    for (status, alerts) in [("dnd", true), ("ooo", true), ("online", false)] {
        app.now += 100.0;
        app.missed_starts();
        app.missed.here.waiting = None; // (this is about the other teams)
        app.alerts = alerts;
        answer(&mut app, later(40, 17, 19));
        assert!(app.missed_due().is_none() && app.missed.tell_by.is_some());
        app.on_statuses(vec![(app.my_id().to_string(), status.into(), None)]);
        assert!(app.missed_due().is_none() && app.missed.tell_by.is_none(), "{status}: not later either");
        answer(&mut app, later(30, 17, 9));
    }
}

/// After a connection that held only for a moment the app reads everything again 10 s after the next one: a list that comes before that
/// must not make what was missed look known.
#[test]
fn a_list_read_before_the_resync_does_not_hide_what_was_missed() {
    let mut app = two_teams();
    (app.missed.here.waiting, app.alerts, app.now) = (None, true, 100.0);
    let c = app.channels.iter().find(|c| c.kind == "D").unwrap().clone();
    let list = |app: &mut App, new: i64| {
        app.channels.iter_mut().find(|x| x.id == c.id).unwrap().total_msg_count = c.total_msg_count + new;
        app.on_members(vec![serde_json::from_value(json!({"channel_id": c.id, "msg_count": c.total_msg_count, "mention_count": new})).unwrap()], Instant::now());
    };
    list(&mut app, 0);
    app.on_retry(1);
    app.on_retry(2); // still what was known at the drop
    app.on_retry(0);
    list(&mut app, 2);
    answer(&mut app, Some(ops(json!({}))));
    app.now = 110.0;
    app.on_resync();
    (app.threads.missed, app.missed.away.waiting) = (None, None);
    list(&mut app, 2);
    assert_eq!(app.missed.found.iter().map(|m| (m.n, m.channel.as_str())).collect::<Vec<_>>(), [(2, c.id.as_str())]);
    // the next drop starts from what is known then, and a team opened meanwhile has no counts from before
    app.on_retry(1);
    app.on_resync();
    list(&mut app, 2);
    assert_eq!(app.missed.found.len(), 1);
    app.on_retry(1);
    app.select_team(1);
    assert!(app.missed.here.at_drop.is_none());
}

/// Drops in quick succession: what was told live, or by a summary, is not told again, and hides nothing else.
#[test]
fn what_was_told_between_two_drops_hides_nothing_else() {
    let start = || {
        let mut app = two_teams();
        (app.missed.here.waiting, app.alerts, app.now) = (None, true, 100.0);
        app
    };
    let c = start().channels.iter().find(|c| c.kind == "D").unwrap().clone();
    // the answers to a resync: `n` more messages in the direct messages, `n` more mentions in the other team's channel
    let lists = |app: &mut App, n: i64| {
        app.channels.iter_mut().find(|x| x.id == c.id).unwrap().total_msg_count = c.total_msg_count + n;
        app.on_members(vec![serde_json::from_value(json!({"channel_id": c.id, "msg_count": c.total_msg_count, "mention_count": n})).unwrap()], Instant::now());
        let mut all = ops(json!({}));
        let a = all.get_mut("ops1").unwrap();
        (a.total, a.mentions) = (a.total + n, n);
        answer(app, Some(all));
    };
    let found = |app: &App| {
        let sum = |id: &str| app.missed.found.iter().filter(|m| m.channel == id).map(|m| m.n).sum::<i64>();
        (sum(&c.id), sum("ops1"))
    };
    let resync = |app: &mut App| {
        app.now += 10.0;
        app.on_resync();
        app.threads.missed = None;
    };

    for live in [false, true] {
        let mut app = start();
        lists(&mut app, 0);
        app.on_retry(1);
        app.on_retry(0);
        app.now += 3.0;
        if live {
            let for_me = named(&app);
            assert!(told(&mut app, said("ops1", "@tj", for_me)));
            let dm = serde_json::from_value(json!({"id": "p2", "user_id": "u-ann", "channel_id": c.id, "message": "hi"})).unwrap();
            app.events.send(Evt::PostedLive(dm, "D".into()));
            app.drain();
            assert!(app.last_notified.contains_key(&c.id));
        }
        app.on_retry(1);
        app.on_retry(0);
        resync(&mut app);
        lists(&mut app, 8);
        let n = 8 - i64::from(live);
        assert_eq!(found(&app), (n, n), "told live: {live}");
    }

    // dropped again before the lists were here
    let mut app = start();
    lists(&mut app, 0);
    app.on_retry(1);
    resync(&mut app);
    app.on_retry(1);
    lists(&mut app, 2);
    assert_eq!(found(&app), (2, 2));
    resync(&mut app);
    lists(&mut app, 7);
    assert_eq!(found(&app), (7, 7), "2, then the 5 since");

    // ... and those lists never came: a message told live after the first resync hides nothing at the second
    let mut app = start();
    lists(&mut app, 0);
    app.on_retry(1);
    resync(&mut app);
    let for_me = named(&app);
    assert!(told(&mut app, said("ops1", "@tj", for_me)));
    app.on_retry(1);
    resync(&mut app);
    lists(&mut app, 4);
    assert_eq!(found(&app), (4, 3));
}

/// The list of the first resync comes only after the second one: what it adds is told, and the second list tells the rest, each once.
#[test]
fn a_list_from_before_the_last_reconnect_is_not_the_last_word() {
    for live in [false, true] {
        let mut app = two_teams();
        (app.missed.here.waiting, app.alerts, app.now) = (None, true, 100.0);
        let c = app.channels.iter().find(|c| c.kind == "D").unwrap().clone();
        let here = |app: &mut App, n: i64, read: Instant| {
            app.channels.iter_mut().find(|x| x.id == c.id).unwrap().total_msg_count = c.total_msg_count + n;
            app.on_members(vec![serde_json::from_value(json!({"channel_id": c.id, "msg_count": c.total_msg_count, "mention_count": n})).unwrap()], read);
        };
        let there = |app: &mut App, n: i64, seq: u64| {
            let mut all = ops(json!({}));
            let a = all.get_mut("ops1").unwrap();
            (a.total, a.mentions) = (a.total + n, n);
            app.on_away(seq, Some(all));
        };
        let found = |app: &App| ["ops1", &c.id].map(|id| app.missed.found.iter().filter(|m| m.channel == id).map(|m| m.n).sum::<i64>());
        here(&mut app, 0, Instant::now());
        app.on_retry(1);
        app.on_resync();
        let (first, seq) = (Instant::now(), app.notif.away_seq);
        app.on_retry(1);
        app.now += 10.0;
        app.on_resync();
        if live {
            // told live, and not in the lists that were read before it
            let for_me = named(&app);
            assert!(told(&mut app, said("ops1", "@tj", for_me)));
            let dm = serde_json::from_value(json!({"id": "p2", "user_id": "u-ann", "channel_id": c.id, "message": "hi"})).unwrap();
            app.events.send(Evt::PostedLive(dm, "D".into()));
            app.drain();
        }
        here(&mut app, 2, first);
        there(&mut app, 2, seq);
        assert_eq!(found(&app), if live { [0, 0] } else { [2, 2] });
        let n = 7 + i64::from(live);
        here(&mut app, n, Instant::now());
        let seq = app.notif.away_seq;
        there(&mut app, n, seq);
        assert_eq!(found(&app), [7, 7], "told live: {live}");
        // settled: a later list is no news
        here(&mut app, n + 3, Instant::now());
        assert_eq!((found(&app), app.missed.here.waiting.is_none(), app.missed.away.waiting.is_none()), ([7, 7], true, true));
    }
}

#[test]
fn a_mute_made_here_holds_after_a_team_switch() {
    for echo in [true, false] {
        let mut app = two_teams();
        let (me, for_me) = (app.my_id().to_string(), named(&app));
        let c = app.channels.iter().find(|c| c.kind == "O").unwrap().clone();
        app.notif.away.insert(c.id.clone(), Away { team: "t-america".into(), ..app.notif.away["ops1"].clone() });
        app.notif.known.insert(c.id.clone());
        app.fav.begin(format!("mute:{}", c.id));
        app.set_muted_here(&c.id, true);
        if echo {
            app.on_member_props(&c.id, &me, ChannelProps { mark_mentions_only: true, ..Default::default() }); // before the answer to the click
        }
        app.select_team(1);
        app.notif_apply_members(&[]); // the other team's list
        assert!(app.props_of(&c.id).muted() && !told(&mut app, said(&c.id, "@tj", for_me.clone())), "echo: {echo}");
        let (tx, rx) = std::sync::mpsc::channel();
        (app.tx, app.chan.refresh) = (tx, false);
        app.status.clear();
        // refused, or the answer got lost after the server had taken it: then the echo says so
        app.on_mute_result(c.id.clone(), true, Some("timed out".into()));
        assert_eq!(app.props_of(&c.id).muted(), echo);
        assert_eq!(told(&mut app, said(&c.id, "@tj", for_me)), !echo);
        assert_eq!((app.status.is_empty(), app.chan.refresh, rx.try_iter().any(|c| matches!(c, Cmd::Away(_)))), (echo, !echo, !echo), "the server settles it");
    }
}

#[test]
fn a_change_whose_answer_got_lost_stays_when_the_server_took_it() {
    let mut app = two_teams();
    let me = app.my_id().to_string();
    let id = app.channels.iter().find(|c| c.kind == "O").unwrap().id.clone();
    app.notif.known.insert(id.clone());
    app.toggle_mute(id.clone());
    app.on_member_props(&id, &me, ChannelProps { mark_mentions_only: true, ..Default::default() });
    app.on_mute_result(id.clone(), true, Some("timed out".into()));
    assert!(app.props_of(&id).muted() && app.status.is_empty());
    // the settings dialog, the same way; and a word of the server about something else is no yes, but still the newest known
    let (before, quiet) = (app.props_of(&id), ChannelProps { desktop: Level::Nothing, ..Default::default() });
    for (echo, after, said_so) in [(Some(quiet), quiet, false), (Some(ChannelProps::default()), ChannelProps::default(), true), (None, before, true)] {
        app.status.clear();
        app.fav.begin(format!("mute:{id}"));
        app.notif.member.insert(id.clone(), quiet);
        app.set_muted_here(&id, false);
        if let Some(p) = echo {
            app.on_member_props(&id, &me, p);
        }
        app.on_notify_result(id.clone(), before, Some("timed out".into()));
        assert_eq!((app.props_of(&id), !app.status.is_empty()), (after, said_so));
    }
    assert!(app.notif.echoes.is_empty());
}

#[test]
fn an_older_list_does_not_undo_what_was_heard_since() {
    let mut app = two_teams();
    let me = app.my_id().to_string();
    let muted = ChannelProps { mark_mentions_only: true, ..Default::default() };
    app.ask_away(); // read by the server before the mute, delivered after its echo
    let old = app.notif.away_seq;
    app.on_member_props("ops1", &me, muted);
    app.ask_away();
    app.on_away(old, Some(ops(json!({}))));
    assert!(app.props_of("ops1").muted());
    // the list asked for after it is the newer word, and nothing older counts after that
    app.on_away(old + 1, Some(ops(json!({"desktop": "all"}))));
    assert_eq!(app.props_of("ops1"), ChannelProps { desktop: Level::All, ..Default::default() });
    app.on_away(old, Some(ops(json!({}))));
    assert_eq!(app.props_of("ops1").desktop, Level::All);
    assert!(app.notif.heard.is_empty());
    // a click of mine that is on its way
    app.fav.begin("mute:ops1".into());
    app.set_muted_here("ops1", true);
    answer(&mut app, Some(ops(json!({}))));
    assert!(app.props_of("ops1").muted());
}

#[test]
fn live_messages_wait_for_my_status_after_a_reconnect() {
    for (status, shown) in [("online", 1), ("dnd", 0), ("ooo", 0)] {
        let mut app = two_teams();
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        let (me, for_me) = (app.my_id().to_string(), named(&app));
        app.now = 100.0;
        app.on_resync();
        let asked = || rx.try_iter().filter(|c| matches!(c, Cmd::Statuses(_))).count();
        assert_eq!(asked(), 1);
        told(&mut app, said("ops1", "hi", for_me.clone()));
        assert_eq!((app.missed.held.len(), asked()), (1, 0));
        app.now += STATUS_AGAIN;
        app.drain();
        assert_eq!(asked(), 1, "no answer: asked again");
        app.on_statuses(vec![(me, status.into(), None)]);
        assert_eq!(app.released().len(), shown, "{status}");
        assert_eq!(told(&mut app, said("ops1", "hi", for_me)), shown == 1, "{status}: from now on at once");
        assert!(app.missed.held.is_empty());
    }
    let mut app = two_teams();
    let p: Post = serde_json::from_value(json!({"id": "p", "user_id": "u", "channel_id": "ops1", "message": "x"})).unwrap();
    (0..HELD_MAX + 5).for_each(|_| app.hold_post(&p, "O"));
    assert_eq!(app.missed.held.len(), HELD_MAX);
}

#[test]
fn a_server_with_statuses_off_does_not_hold_notifications_for_ever() {
    let mut app = two_teams();
    let (me, for_me) = (app.my_id().to_string(), named(&app));
    app.who.presence.insert(me.clone(), crate::sidebar::Presence::Dnd); // from before they were switched off
    app.on_resync();
    told(&mut app, said("ops1", "hi", for_me));
    assert_eq!(app.missed.held.len(), 1);
    // such a server answers with an empty list
    let base = crate::api::tests::serve(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n[]".to_vec());
    let c = crate::api::Client::from_token(&base, "t").unwrap();
    app.on_statuses(c.statuses(std::slice::from_ref(&me)));
    assert!(app.missed.status_known && !app.who.presence.contains_key(&me));
    assert_eq!(app.released().len(), 1);
}

#[test]
fn the_summary_of_threads_follows_desktop_threads() {
    let mut app = two_teams();
    let channel = app.channels.iter().find(|c| c.kind == "O").unwrap().id.clone();
    let row = |unread: i64, mentions: i64| crate::threads::Row { id: "root".into(), channel: channel.clone(), unread, mentions, last_reply_at: unread, author: String::new(), text: String::new(), replies: 0 };
    let then = crate::threads::Snapshot::of(1, &[row(1, 0)]);
    for (props, n) in [(json!({"desktop": "mention", "desktop_threads": "all"}), 5), (json!({"desktop": "mention", "desktop_threads": "mention"}), 2), (json!({"desktop": "mention"}), 2), (json!({"desktop": "all", "desktop_threads": "mention"}), 5)] {
        app.notif.prefs = Prefs::of(&serde_json::from_value(json!({"id": "me", "username": "tj", "notify_props": props})).unwrap());
        app.missed.found.clear();
        app.notify_missed_threads(&then, &[row(6, 2)]);
        assert_eq!(app.missed.found.iter().map(|m| m.n).collect::<Vec<_>>(), [n], "{props}");
    }
}

#[test]
fn a_list_that_cannot_be_read_is_said_once_and_asked_for_again() {
    let mut app = two_teams();
    let (tx, rx) = std::sync::mpsc::channel();
    app.tx = tx;
    app.notif.away.clear();
    answer(&mut app, None);
    assert!(app.status.contains("other teams"));
    app.status.clear();
    app.tell_missed();
    assert_eq!(rx.try_iter().filter(|c| matches!(c, Cmd::Away(_))).count(), 0);
    app.now += AWAY_EVERY;
    app.tell_missed();
    app.tell_missed();
    assert_eq!(rx.try_iter().filter(|c| matches!(c, Cmd::Away(_))).count(), 1);
    answer(&mut app, None);
    assert!(app.status.is_empty(), "once");
}

#[test]
fn a_reconnect_reads_my_settings_and_status_before_the_lists() {
    let mut app = two_teams();
    let (tx, rx) = std::sync::mpsc::channel();
    app.tx = tx;
    app.on_resync();
    let sent: Vec<Cmd> = rx.try_iter().collect();
    let at = |f: fn(&Cmd) -> bool| sent.iter().position(f).unwrap();
    assert!(at(|c| matches!(c, Cmd::MyProps)) < at(|c| matches!(c, Cmd::Channels(_))) && sent.iter().any(|c| matches!(c, Cmd::Statuses(l) if l.len() == 1)));
}

#[test]
fn a_clicked_reply_in_another_team_opens_its_thread() {
    let mut app = two_teams();
    (app.caps.crt, app.logged_in) = (true, true);
    app.on_open_channel(app.my_id().to_string(), "ops1".into(), "root1".into());
    assert!(app.team == 1 && app.thread.is_none());
    app.on_channels(vec![serde_json::from_value(json!({"id": "ops1", "team_id": "t-ops", "type": "O", "name": "alarms", "display_name": "Alarms"})).unwrap()]);
    assert_eq!((app.current.as_deref(), app.thread.as_ref().map(|t| t.root.as_str())), (Some("ops1"), Some("root1")));
}

#[test]
fn a_group_message_at_mention_is_left_out_of_the_summary() {
    let mut app = two_teams();
    let c = app.channels.iter().find(|c| c.kind == "G").unwrap().clone();
    let n = |app: &App| app.missed_in(&c.id, &c.kind, (9, 0, 9), 1.0, &HashMap::new());
    assert_eq!(n(&app), 9);
    app.notif.member.insert(c.id.clone(), ChannelProps { desktop: Level::Mention, ..Default::default() });
    assert_eq!(n(&app), 0);
}

#[test]
fn the_summary_leaves_out_the_open_channel_only_while_its_latest_messages_show() {
    let mut app = two_teams();
    let id = app.channels.iter().find(|c| c.kind == "O").unwrap().id.clone();
    let m: Member = serde_json::from_value(json!({"channel_id": id, "msg_count": 0, "mention_count": 3})).unwrap();
    (app.current, app.window_focused) = (Some(id), true);
    for (window, n) in [(None, 0), (Some(Default::default()), 1)] {
        (app.list.window, app.missed.here.waiting) = (window, Some((app.now, HashMap::new())));
        app.last_notified.clear();
        app.missed.found.clear();
        app.notify_missed(std::slice::from_ref(&m), Instant::now());
        assert_eq!(app.missed.found.len(), n);
    }
}

#[test]
fn a_team_that_is_left_is_compared_with_what_was_known_here() {
    let mut app = two_teams();
    let id = app.channels.iter().find(|c| c.kind == "O").unwrap().id.clone();
    app.notif.away.insert(id.clone(), Away { team: "t-america".into(), ..app.notif.away["ops1"].clone() });
    app.unread.insert(id.clone(), (4, 2));
    let total = app.channels.iter().find(|c| c.id == id).unwrap().total_msg_count;
    app.select_team(1);
    assert_eq!((app.notif.away[&id].total, app.notif.away[&id].mentions), (total, 2));
}

#[test]
fn my_settings_changed_elsewhere_apply_at_once() {
    let mut app = two_teams();
    let me = |id: &str, props: serde_json::Value| Some(Box::new(serde_json::from_value::<Me>(json!({"id": id, "username": "tj2", "notify_props": props})).unwrap()));
    app.on_my_props(me("someone", json!({"desktop": "none"})));
    app.on_my_props(None);
    assert_eq!(app.notif.prefs.desktop(), Level::Mention);
    let id = app.my_id().to_string();
    app.on_my_props(me(&id, json!({"desktop": "all", "mention_keys": "deploy"})));
    assert_eq!((app.notif.prefs.desktop(), app.me.as_ref().unwrap().username.as_str()), (Level::All, "tj2"));
    assert_eq!(app.me.as_ref().unwrap().email, "tj@example.com", "the rest of me stays");
    assert_eq!(serverprefs::notify_get(app.me.as_ref(), "mention_keys", [], ""), "deploy", "what Settings shows, and sends back whole");
    // a channel of the open team, while a change of mine is on its way and after
    let quiet = ChannelProps { desktop: Level::Nothing, ..Default::default() };
    app.notif.known.insert("c-design".into());
    app.fav.begin("mute:c-design".into());
    app.on_member_props("c-design", &id, quiet);
    assert_eq!(app.props_of("c-design").desktop, Level::Default);
    app.fav.end("mute:c-design");
    app.on_member_props("c-design", &id, quiet);
    assert_eq!(app.props_of("c-design").desktop, Level::Nothing);
}

#[test]
fn a_save_in_flight_blocks_a_second_one_until_it_ends() {
    let mut f = FavState::default();
    assert!(!f.is_busy("mute:c"));
    f.begin("mute:c".into());
    assert!(f.is_busy("mute:c") && !f.is_busy("mute:d"));
    assert!(f.end("mute:c"));
    assert!(!f.end("mute:c")); // a late answer from an ended session finds nothing to end
}
