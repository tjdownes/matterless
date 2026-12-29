// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

use super::*;

fn cat(id: &str, kind: Kind, sort: Sort, ids: &[&str]) -> Category {
    Category { id: id.into(), kind, name: id.into(), raw_name: id.into(), sort, muted: false, collapsed: false, ids: ids.iter().map(|s| s.to_string()).collect() }
}

fn ch<'a>(id: &'a str, kind: &'a str, key: &str, recent: i64) -> Chan<'a> {
    Chan { id, kind, key: key.into(), recent }
}

fn standard() -> Vec<Category> {
    vec![cat("fav", Kind::Favorites, Sort::Alpha, &[]), cat("chs", Kind::Channels, Sort::Alpha, &[]), cat("dms", Kind::Direct, Sort::Recent, &[])]
}

fn names(l: &[Vec<usize>], chans: &[Chan], i: usize) -> Vec<String> {
    l[i].iter().map(|&j| chans[j].id.to_string()).collect()
}

#[test]
fn the_direct_category_hides_closed_conversations_and_obeys_the_limit_but_a_custom_one_does_not() {
    let ctx = egui::Context::default();
    let mut app = crate::demo::app(&ctx, "main");
    let me = crate::demo::me();
    app.me = Some(me.clone());
    let dm = |i: usize| -> crate::api::Channel { serde_json::from_value(json!({"id": format!("d{i:02}"), "display_name": "", "name": format!("{}__u{i}", me.id), "type": "D", "last_post_at": i + 1})).unwrap() };
    *app.channels = (0..28).map(dm).collect();
    let ids = |r: std::ops::Range<usize>| -> Vec<String> { r.map(|i| format!("d{i:02}")).collect() };
    let direct = ids(0..25);
    let mine = ids(25..28);
    *app.cats.list = vec![cat("dms", Kind::Direct, Sort::Recent, &direct.iter().map(String::as_str).collect::<Vec<_>>()), cat("mine", Kind::Custom, Sort::Alpha, &mine.iter().map(String::as_str).collect::<Vec<_>>())];
    app.current = Some("d00".into()); // the oldest: open, so exempt
    app.unread.insert("d01".into(), (1, 0)); // unread, so exempt
    app.close_conversation("d24"); // the newest, closed
    let rows = app.cat_rows();
    let got: Vec<&str> = rows[0].iter().map(|(_, c)| c.id.as_str()).collect();
    assert!(!got.contains(&"d24"), "closed");
    assert!(got.contains(&"d00") && got.contains(&"d01"), "open and unread stay");
    assert!(!got.contains(&"d02") && !got.contains(&"d03"), "older than the 20 most recent: {got:?}");
    assert_eq!(got.len(), 22);
    assert_eq!(rows[1].len(), 3, "a custom category is not limited");
}

#[test]
fn the_unread_filter_keeps_an_unread_channel_of_a_folded_category_and_never_changes_stepping() {
    let ctx = egui::Context::default();
    let mut app = crate::demo::app(&ctx, "main");
    let me = crate::demo::me();
    let dm = |i: usize| -> crate::api::Channel { serde_json::from_value(json!({"id": format!("d{i}"), "display_name": "", "name": format!("{}__u{i}", me.id), "type": "D", "last_post_at": i + 1})).unwrap() };
    app.me = Some(me.clone());
    *app.channels = (0..3).map(dm).collect();
    let mut folded = cat("mine", Kind::Custom, Sort::Alpha, &["d0", "d1", "d2"]);
    folded.collapsed = true;
    *app.cats.list = vec![folded];
    app.current = Some("d0".into());
    app.unread.insert("d1".into(), (1, 0));
    app.unread_only = true;
    let ids = |a: &crate::App| a.cat_rows()[0].iter().map(|(_, c)| c.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&app), ["d0", "d1"], "open and unread stay, the quiet one goes");
    app.unread_only = false;
    assert_eq!(ids(&app), ["d0", "d1", "d2"]);
    assert_eq!(app.cats_step_ids().len(), 2, "folded: the open and the unread one");
}

#[test]
fn parse_reads_the_servers_answer_in_its_order() {
    let v = json!({"order": ["b", "a"], "categories": [
        {"id": "a", "type": "channels", "display_name": "Channels", "sorting": "alpha", "channel_ids": ["x", "y", "x"], "collapsed": true},
        {"id": "b", "type": "favorites", "display_name": "Favorites", "sorting": "manual", "muted": true, "channel_ids": ["z"]},
        {"id": "c", "type": "direct_messages", "display_name": "", "channel_ids": []},
    ]});
    let l = parse(&v);
    assert_eq!(l.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["b", "a", "c"]); // listed order first, the rest after
    assert_eq!(l[1].ids, ["x", "y"]); // deduplicated
    assert!(l[1].collapsed && !l[0].collapsed && l[0].muted);
    assert_eq!((l[0].sort, l[1].sort, l[2].sort), (Sort::Manual, Sort::Alpha, Sort::Recent)); // a DM category with no sorting defaults to recent
    assert_eq!(l[2].name, "Direct messages"); // an empty name gets the standard one
}

#[test]
fn parse_accepts_a_bare_array_and_survives_nonsense() {
    assert_eq!(parse(&json!([{"id": "a", "type": "custom", "display_name": "Mine"}])).len(), 1);
    for bad in [json!(null), json!("x"), json!({"categories": 5}), json!({"categories": [1, null, {"id": 3}]}), json!([])] {
        assert!(parse(&bad).is_empty());
    }
}

#[test]
fn parse_is_hostile_proof() {
    let many: Vec<Value> = (0..200).map(|i| json!({"id": format!("c{i}"), "type": "custom", "display_name": "n"})).collect();
    assert_eq!(parse(&Value::Array(many)).len(), MAX_CATS);
    let long = "x".repeat(10_000);
    let ids: Vec<String> = (0..FLAGS_MAX + 50).map(|i| format!("id{i}")).collect();
    let l = parse(&json!([
        {"id": "a/../b", "type": "custom", "display_name": "bad id"},
        {"id": "a", "type": "weird", "display_name": "bad type"},
        {"id": "ok", "type": "custom", "display_name": long, "channel_ids": ids},
        {"id": "ok", "type": "custom", "display_name": "dup"},
        {"id": "ctl", "type": "custom", "display_name": "\u{202E}ev\u{0}il\n", "channel_ids": ["../x", "", "fine"]},
    ]));
    assert_eq!(l.len(), 2);
    assert!(l[0].name.chars().count() <= NAME_SHOW + 1 && l[0].raw_name.chars().count() <= NAME_RAW);
    assert_eq!(l[0].ids.len(), FLAGS_MAX);
    assert_eq!((l[1].name.as_str(), l[1].ids.as_slice()), ("evil", &["fine".to_string()][..]));
}

#[test]
fn an_unrenamed_name_goes_back_unchanged() {
    let l = parse(&json!([{"id": "a", "type": "custom", "display_name": "\u{2764}\u{FE0F} Team"}]));
    let body = update_body(&l, &[0], "me", "t", &HashSet::new());
    assert_eq!(body[0]["display_name"], "\u{2764}\u{FE0F} Team"); // the saved one is not
}

#[test]
fn layout_sorts_each_category_its_own_way() {
    let chans = [ch("a", "O", "bravo", 5), ch("b", "O", "alpha", 9), ch("c", "O", "charlie", 1), ch("d", "D", "dan", 7), ch("e", "D", "eve", 8)];
    let mut cats = standard();
    cats[1].ids = vec!["a".into(), "b".into(), "c".into()];
    cats[2].ids = vec!["d".into(), "e".into()];
    let l = layout(&cats, &chans);
    assert_eq!(names(&l, &chans, 1), ["b", "a", "c"]); // alphabetical
    assert_eq!(names(&l, &chans, 2), ["e", "d"]); // most recent first
    cats[1].sort = Sort::Manual;
    cats[1].ids = vec!["c".into(), "a".into()]; // b is unlisted: after the listed ones
    let l = layout(&cats, &chans);
    assert_eq!(names(&l, &chans, 1), ["c", "a", "b"]);
}

#[test]
fn layout_places_every_channel_exactly_once() {
    let chans = [ch("a", "O", "a", 0), ch("p", "P", "p", 0), ch("d", "D", "d", 0), ch("g", "G", "g", 0), ch("x", "O", "x", 0)];
    let mut cats = standard();
    cats[0].ids = vec!["a".into(), "ghost".into()]; // an id no channel has is skipped
    cats[1].ids = vec!["a".into(), "x".into()]; // a is already in Favorites: first wins
    let l = layout(&cats, &chans);
    assert_eq!(names(&l, &chans, 0), ["a"]);
    assert_eq!(names(&l, &chans, 1), ["p", "x"]); // p is unlisted: home is Channels
    assert_eq!(names(&l, &chans, 2), ["d", "g"]); // so are D and G: Direct messages
    let total: usize = l.iter().map(Vec::len).sum();
    assert_eq!(total, chans.len());
}

#[test]
fn layout_never_loses_a_channel_when_the_defaults_are_missing() {
    let chans = [ch("a", "O", "a", 0), ch("d", "D", "d", 0)];
    let cats = vec![cat("mine", Kind::Custom, Sort::Manual, &[])];
    assert_eq!(layout(&cats, &chans)[0].len(), 2);
    assert!(layout(&[], &chans).is_empty()); // no categories: nothing to place (the caller does not use them)
    // the same channel twice in the list is drawn once
    let dup = [ch("a", "O", "a", 0), ch("a", "O", "a", 0)];
    assert_eq!(layout(&standard(), &dup).iter().map(Vec::len).sum::<usize>(), 1);
}

#[test]
fn folded_categories_still_show_unread_and_the_open_channel() {
    assert!(is_shown(false, false, false));
    assert!(!is_shown(true, false, false));
    assert!(is_shown(true, true, false));
    assert!(is_shown(true, false, true));
}

#[test]
fn moving_a_channel_takes_it_out_of_the_old_category() {
    let mut cats = standard();
    cats[1].ids = vec!["a".into(), "b".into()];
    cats[0].ids = vec!["z".into()];
    let ch = move_to(&mut cats, "a", "fav");
    assert_eq!(ch, [1, 0]);
    assert_eq!(cats[0].ids, ["a", "z"]);
    assert_eq!(cats[1].ids, ["b"]);
    assert!(move_to(&mut cats, "a", "fav").is_empty()); // already first and alone there
    assert!(move_to(&mut cats, "a", "nope").is_empty());
    let ch = move_to(&mut cats, "q", "chs"); // an unlisted channel is just added
    assert_eq!((ch, cats[1].ids.clone()), (vec![1], vec!["q".to_string(), "b".to_string()]));
}

#[test]
fn a_channel_listed_twice_ends_up_in_one_place() {
    let mut cats = standard();
    cats[0].ids = vec!["a".into()];
    cats[1].ids = vec!["a".into()];
    move_to(&mut cats, "a", "dms");
    assert_eq!(cats.iter().filter(|c| c.ids.contains(&"a".to_string())).count(), 1);
}

#[test]
fn reorder_freezes_the_drawn_order_then_moves_one_step() {
    let mut c = cat("c", Kind::Custom, Sort::Alpha, &["a", "hidden"]);
    let shown: Vec<String> = ["a", "b", "c"].map(String::from).into();
    assert!(reorder(&mut c, &shown, "c", -1));
    assert_eq!(c.sort, Sort::Manual);
    assert_eq!(c.ids, ["a", "c", "b", "hidden"]); // ids I do not know stay, at the end
    assert!(!reorder(&mut c, &shown, "a", -1)); // already first
    assert!(!reorder(&mut c, &shown, "c", 1)); // already last
    assert!(!reorder(&mut c, &shown, "nope", 1));
}

#[test]
fn categories_swap_with_their_neighbour() {
    let mut cats = standard();
    assert!(shift_category(&mut cats, 2, -1));
    assert_eq!(cats.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["fav", "dms", "chs"]);
    assert!(!shift_category(&mut cats, 0, -1));
    assert!(!shift_category(&mut cats, 2, 1));
    assert!(!shift_category(&mut cats, 9, -1));
}

#[test]
fn requests_have_the_servers_shapes_and_check_ids() {
    let (m, p, b) = CatOp::Create("Work".into()).request("me", "t").unwrap();
    assert_eq!((m, p.as_str()), ("POST", "/users/me/teams/t/channels/categories"));
    let b = b.unwrap();
    assert_eq!((b["type"].as_str(), b["display_name"].as_str(), b["user_id"].as_str()), (Some("custom"), Some("Work"), Some("me")));
    assert_eq!(CatOp::Delete("c1".into()).request("me", "t").unwrap(), ("DELETE", "/users/me/teams/t/channels/categories/c1".into(), None));
    let (m, p, b) = CatOp::Order(vec!["a".into(), "b".into()]).request("me", "t").unwrap();
    assert_eq!((m, p.as_str(), b), ("PUT", "/users/me/teams/t/channels/categories/order", Some(json!(["a", "b"]))));
    assert!(CatOp::Delete("../x".into()).request("me", "t").is_err());
    assert!(CatOp::Update(json!([])).request("me/..", "t").is_err());
    assert!(CatOp::Update(json!([])).request("me", "").is_err());
}

#[test]
fn the_update_body_holds_whole_objects_for_the_changed_categories_only() {
    let mut cats = standard();
    cats[0].ids = vec!["a".into()];
    cats[1].collapsed = true;
    let b = update_body(&cats, &[1, 0, 7], "me", "t", &HashSet::new());
    let b = b.as_array().unwrap();
    assert_eq!(b.len(), 2); // an index that is gone is skipped
    assert_eq!(b[0]["id"], "chs");
    assert_eq!((b[0]["collapsed"].clone(), b[0]["sorting"].clone(), b[0]["type"].clone()), (json!(true), json!("alpha"), json!("channels")));
    assert_eq!((b[1]["channel_ids"].clone(), b[1]["team_id"].clone(), b[1]["user_id"].clone()), (json!(["a"]), json!("t"), json!("me")));
}

fn fetched(id: &str) -> Result<Fetched, String> {
    Ok((vec![cat(id, Kind::Channels, Sort::Alpha, &[])], vec![id.to_string()]))
}

#[test]
fn events_while_busy_become_one_fresh_fetch() {
    let mut s = CatState::default();
    assert!(!s.active());
    assert!(s.request()); // first fetch goes out
    assert!(!s.request()); // an event meanwhile: remembered
    assert!(s.on_fetched(fetched("a"))); // answer is out of date: another fetch is due...
    assert!(!s.active()); // ...and it was not applied
    assert!(s.request());
    assert!(!s.on_fetched(fetched("a")));
    assert!(s.active());
}

#[test]
fn a_write_in_flight_keeps_older_answers_from_undoing_it() {
    let mut s = CatState { list: vec![cat("a", Kind::Channels, Sort::Alpha, &[])].into(), ..Default::default() };
    assert!(s.request());
    s.enqueue(Pending::Update("a".into())); // I change something while the fetch is out
    assert!(s.next_op("me", "t").is_some());
    assert!(!s.on_fetched(Ok((vec![], vec![])))); // its answer predates my change: dropped, no refetch yet
    assert!(s.active());
    assert!(s.busy() && !s.request()); // no fetch while a write is out
    s.end_write();
    assert!(!s.busy());
    assert!(s.request());
    assert!(!s.on_fetched(fetched("b")));
    assert_eq!(s.list[0].id, "b");
    s.end_write(); // an end nobody began (a reset session) changes nothing
    assert!(!s.busy());
}

#[test]
fn writes_go_out_one_at_a_time_in_the_order_asked_and_are_built_late() {
    let mut s = CatState { list: standard().into(), order: vec!["fav".into(), "chs".into(), "dms".into()], ..Default::default() };
    s.enqueue(Pending::Update("chs".into()));
    s.enqueue(Pending::Order);
    s.enqueue(Pending::Order); // not queued twice
    s.enqueue(Pending::Create("Work".into()));
    s.enqueue(Pending::Update("fav".into()));
    let first = s.next_op("me", "t").unwrap();
    assert!(matches!(&first, CatOp::Update(b) if b[0]["id"] == "chs" && b[0]["collapsed"] == false));
    s.list[1].collapsed = true; // changed after the first went out, before the next is built
    assert!(s.next_op("me", "t").is_none()); // one in flight: nothing else leaves
    s.end_write();
    s.list.swap(0, 1); // a move made while the update was in flight is in the order sent after it
    assert_eq!(s.next_op("me", "t"), Some(CatOp::Order(vec!["chs".into(), "fav".into(), "dms".into()])));
    s.end_write();
    assert_eq!(s.next_op("me", "t"), Some(CatOp::Create("Work".into())));
    s.end_write();
    s.list.iter_mut().find(|c| c.id == "fav").unwrap().ids = vec!["late".into()];
    assert!(matches!(s.next_op("me", "t"), Some(CatOp::Update(b)) if b[0]["id"] == "fav" && b[0]["channel_ids"] == json!(["late"])));
    s.end_write();
    assert!(s.next_op("me", "t").is_none() && !s.busy());
}

#[test]
fn neighbouring_updates_share_one_body_and_a_deleted_category_is_skipped() {
    let mut s = CatState { list: standard().into(), ..Default::default() };
    for id in ["fav", "chs", "fav", "gone"] {
        s.queue.push_back(Pending::Update(id.into()));
    }
    let Some(CatOp::Update(b)) = s.next_op("me", "t") else { panic!("no update") };
    assert_eq!(b.as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect::<Vec<_>>(), ["fav", "chs"]);
    let mut s = CatState { list: standard().into(), ..Default::default() };
    s.enqueue(Pending::Update("gone".into()));
    assert!(s.next_op("me", "t").is_none() && !s.busy()); // nothing to send, nothing stuck
}

#[test]
fn the_update_body_keeps_unknown_ids_and_drops_channels_i_left() {
    let mut cats = standard();
    cats[1].ids = vec!["known".into(), "other-team-or-archived".into(), "left".into()];
    let gone: HashSet<String> = ["left".to_string()].into();
    let b = update_body(&cats, &[1], "me", "t", &gone);
    assert_eq!(b[0]["channel_ids"], json!(["known", "other-team-or-archived"]));
}

#[test]
fn leaving_a_channel_is_noticed_and_remembered() {
    let mut s = CatState::default();
    assert!(!s.note_channels(["a", "b"].into_iter())); // the first list is not a change
    assert!(!s.note_channels(["b", "a"].into_iter()));
    assert!(s.note_channels(["a"].into_iter()));
    assert!(s.gone.contains("b"));
    assert!(s.note_channels(["a", "b", "c"].into_iter())); // back again (and a new one)
    assert!(s.gone.is_empty());
}

#[test]
fn a_reset_moves_the_life_on_and_forgets_everything() {
    let mut s = CatState { list: standard().into(), ..Default::default() };
    s.enqueue(Pending::Order);
    let before = s.life;
    s.reset();
    assert_eq!(s.life, before + 1);
    assert!(!s.active() && !s.busy());
}

/// The ids the server gives its built-in categories: `{type}_{user}_{team}`, the longest is 69 characters.
#[test]
fn the_built_in_categories_of_the_server_are_all_known() {
    let (me, team) = ("u".repeat(26), "t".repeat(26));
    let ids = ["favorites", "channels", "direct_messages"].map(|k| format!("{k}_{me}_{team}"));
    let list: Vec<Value> = ids.iter().zip(["favorites", "channels", "direct_messages"]).map(|(id, k)| json!({"id": id, "type": k, "display_name": k, "channel_ids": []})).collect();
    let (mut cats, order) = parse_all(&json!({"categories": list, "order": ids}));
    assert_eq!(cats.iter().map(|c| c.kind).collect::<Vec<_>>(), [Kind::Favorites, Kind::Channels, Kind::Direct]);
    assert!(shift_category(&mut cats, 2, -1));
    assert_eq!(order_ids(&cats, &order), [0, 2, 1].map(|i| ids[i].clone())); // the server refuses an order that leaves one out
}

#[test]
fn a_failed_write_drops_what_was_queued_behind_it() {
    let mut s = CatState { list: standard().into(), ..Default::default() };
    s.enqueue(Pending::Update("fav".into()));
    s.enqueue(Pending::Order);
    assert!(s.next_op("me", "t").is_some());
    s.fail();
    assert!(!s.busy() && s.next_op("me", "t").is_none());
    assert!(s.request()); // the caller fetches the truth at once
}

#[test]
fn an_order_is_not_built_around_a_category_that_is_still_being_created() {
    let mut s = CatState { list: standard().into(), ..Default::default() };
    s.enqueue(Pending::Create("Work".into()));
    s.enqueue(Pending::Order); // refused: a Create is ahead
    assert_eq!(s.pending_names(), ["Work"]);
    assert_eq!(s.next_op("me", "t"), Some(CatOp::Create("Work".into())));
    s.enqueue(Pending::Order); // still refused while the create is in flight
    assert_eq!(s.pending_names(), ["Work"]);
    s.end_write();
    assert!(s.next_op("me", "t").is_none() && s.pending_names().is_empty());
    s.enqueue(Pending::Order);
    assert!(matches!(s.next_op("me", "t"), Some(CatOp::Order(_))));
}

#[test]
fn an_edit_during_a_plain_fetch_is_allowed_but_not_when_known_stale() {
    let mut s = CatState { list: standard().into(), ..Default::default() };
    assert!(s.request());
    assert!(!s.unsettled()); // only fetching
    assert!(!s.request()); // an event: now the list is known to be behind
    assert!(s.unsettled());
}

#[test]
fn deleting_a_category_hands_its_channels_to_their_homes() {
    let mut cats = standard();
    let mine = cat("mine", Kind::Custom, Sort::Manual, &["a", "d", "x", "fav-already", "unknown"]);
    cats[0].ids = vec!["fav-already".into()];
    let kinds = |id: &str| match id {
        "a" | "fav-already" => Some("O".to_string()),
        "d" => Some("D".to_string()),
        "x" => Some("P".to_string()),
        _ => None,
    };
    fold_into_homes(&mut cats, mine, kinds);
    assert_eq!(cats[1].ids, ["a", "x"]);
    assert_eq!(cats[2].ids, ["d"]);
    assert_eq!(cats[0].ids, ["fav-already"]); // already listed elsewhere: not duplicated
}

#[test]
fn a_failed_fetch_keeps_what_was_there() {
    let mut s = CatState { list: vec![cat("a", Kind::Channels, Sort::Alpha, &[])].into(), ..Default::default() };
    assert!(s.request());
    assert!(!s.on_fetched(Err("404".into())));
    assert!(s.active());
    assert!(s.request()); // and can be asked again
}

#[test]
fn the_order_put_keeps_every_id_the_server_listed() {
    let v = json!({"order": ["a", "weird", "b", "c", "a/../x"], "categories": [
        {"id": "a", "type": "favorites", "display_name": "F"}, {"id": "b", "type": "channels", "display_name": "C"},
        {"id": "c", "type": "direct_messages", "display_name": "D"}, {"id": "weird", "type": "future_kind", "display_name": "?"}]});
    let (mut cats, order) = parse_all(&v);
    assert_eq!(order, ["a", "weird", "b", "c"]); // the unsafe id is not kept, the unparsed one is
    assert_eq!(cats.len(), 3);
    shift_category(&mut cats, 2, -1); // c above b
    assert_eq!(order_ids(&cats, &order), ["a", "weird", "c", "b"]); // weird stays in its slot
    assert_eq!(order_ids(&cats, &[]), ["a", "c", "b"]); // no order known: mine
    assert_eq!(order_ids(&cats, &["a".into()]), ["a", "c", "b"]); // known ones the server did not list are appended
}

#[test]
fn moves_respect_what_the_server_accepts() {
    assert!(can_move_to(Kind::Favorites, "D") && can_move_to(Kind::Custom, "G") && can_move_to(Kind::Custom, "O"));
    assert!(can_move_to(Kind::Channels, "O") && can_move_to(Kind::Channels, "P") && !can_move_to(Kind::Channels, "D") && !can_move_to(Kind::Channels, "G"));
    assert!(can_move_to(Kind::Direct, "D") && can_move_to(Kind::Direct, "G") && !can_move_to(Kind::Direct, "O"));
}

#[test]
fn names_are_checked_like_the_server_does() {
    let cats = standard();
    assert_eq!(name_error("  ", &cats, None, &[]), Some("Type a name."));
    assert_eq!(name_error(&"x".repeat(23), &cats, None, &[]), Some("Too long."));
    assert_eq!(name_error(&"\u{e9}".repeat(22), &cats, None, &[]), None); // runes, not bytes
    assert_eq!(name_error("CHS", &cats, None, &[]), Some("A category with this name exists."));
    assert_eq!(name_error("chs", &cats, Some("chs"), &[]), None); // my own name is fine when renaming
    assert_eq!(name_error("Work", &cats, None, &[]), None);
    assert_eq!(name_error("work", &cats, None, &["Work".to_string()]), Some("A category with this name exists.")); // one still being created
}

#[test]
fn dropping_a_channel_puts_it_at_the_slot_in_manual_order() {
    let mut cats = standard();
    cats[1].ids = vec!["a".into(), "b".into(), "c".into(), "hid".into()];
    cats[0].ids = vec!["z".into()];
    let shown: Vec<Vec<String>> = vec![vec!["z".into()], ["a", "b", "c"].map(String::from).into(), vec![]];
    let mut c = cats.clone();
    assert_eq!(drop_channel(&mut c, &shown, "z", 1, 1), [1, 0]); // between a and b, from Favorites
    assert_eq!((c[1].ids.clone(), c[1].sort, c[0].ids.clone()), (["a", "z", "b", "c", "hid"].map(String::from).into(), Sort::Manual, vec![]));
    let mut c = cats.clone();
    assert_eq!(drop_channel(&mut c, &shown, "a", 1, 3), [1]); // to the end: slot after c, earlier rows shift up
    assert_eq!(c[1].ids, ["b", "c", "a", "hid"]); // the hidden id stays after the drawn ones
    let mut c = cats.clone();
    drop_channel(&mut c, &shown, "c", 1, 0); // first
    assert_eq!(c[1].ids, ["c", "a", "b", "hid"]);
}

#[test]
fn dropping_a_channel_where_it_is_changes_nothing() {
    let mut cats = standard();
    cats[1].ids = vec!["a".into(), "b".into()];
    let shown: Vec<Vec<String>> = vec![vec![], ["a", "b"].map(String::from).into(), vec![]];
    for at in [0, 1] {
        assert!(drop_channel(&mut cats, &shown, "a", 1, at).is_empty()); // before itself, and after itself
    }
    assert!(drop_channel(&mut cats, &shown, "b", 1, 2).is_empty());
    assert_eq!(cats[1].sort, Sort::Alpha, "a no-op must not turn the sort to manual");
    assert!(drop_channel(&mut cats, &shown, "a", 9, 0).is_empty()); // no such category
}

#[test]
fn dropping_into_an_empty_category_and_into_direct_messages() {
    let mut cats = standard();
    cats.push(cat("mine", Kind::Custom, Sort::Alpha, &[]));
    cats[1].ids = vec!["a".into()];
    cats[2].ids = vec!["d1".into()];
    let shown: Vec<Vec<String>> = vec![vec![], vec!["a".into()], vec!["d1".into()], vec![]];
    assert_eq!(drop_channel(&mut cats, &shown, "a", 3, 0), [3, 1]);
    assert_eq!((cats[3].ids.clone(), cats[1].ids.is_empty()), (vec!["a".to_string()], true));
    cats[0].ids = vec!["d2".into()];
    let shown: Vec<Vec<String>> = vec![vec!["d2".into()], vec![], vec!["d1".into()], vec![]];
    assert!(drop_channel(&mut cats, &shown, "d1", 2, 0).is_empty()); // already there: the server keeps no order
    assert_eq!(drop_channel(&mut cats, &shown, "d2", 2, 0), [0, 2]); // out of Favorites: a plain move
    assert_eq!(cats[2].sort, Sort::Recent);
}

#[test]
fn dropping_a_category_moves_it_before_the_slot() {
    let ids = |c: &[Category]| c.iter().map(|c| c.id.clone()).collect::<Vec<_>>().join(",");
    let mut cats = standard();
    assert!(drop_category(&mut cats, 2, 0));
    assert_eq!(ids(&cats), "dms,fav,chs");
    assert!(drop_category(&mut cats, 0, 3)); // to the end
    assert_eq!(ids(&cats), "fav,chs,dms");
    assert!(!drop_category(&mut cats, 1, 1) && !drop_category(&mut cats, 1, 2)); // onto itself: before or after it
    assert!(!drop_category(&mut cats, 5, 0) && !drop_category(&mut cats, 0, 9));
    assert_eq!(ids(&cats), "fav,chs,dms");
}

#[test]
fn a_dropped_order_goes_out_whole() {
    let mut cats = standard();
    let full: Vec<String> = ["fav", "unknown", "chs", "dms"].map(String::from).into();
    drop_category(&mut cats, 2, 0);
    assert_eq!(order_ids(&cats, &full), ["dms", "unknown", "fav", "chs"]); // every id, the unknown one in its slot
}

#[test]
fn a_drop_saves_what_the_menu_saves_and_leaves_filtered_rows_in_place() {
    let mut app = crate::demo::app(&egui::Context::default(), "main");
    let chan = |id: &str, kind: &str| -> crate::api::Channel { serde_json::from_value(json!({"id": id, "display_name": id, "name": id, "type": kind})).unwrap() };
    *app.channels = vec![chan("c1", "O"), chan("c2", "O"), chan("c3", "O"), chan("d1", "D")];
    *app.cats.list = vec![cat("fav", Kind::Favorites, Sort::Alpha, &[]), cat("mine", Kind::Custom, Sort::Alpha, &["c1", "c2", "c3"]), cat("chs", Kind::Channels, Sort::Alpha, &[])];
    app.current = None;
    app.unread_only = true;
    app.unread.insert("c1".into(), (1, 0));
    app.unread.insert("c3".into(), (1, 0)); // c2 is filtered out of the drawn rows
    app.cats.list[1].collapsed = true;
    app.cats_apply(CatAct::DropChan { channel: "c3".into(), to: "mine".into(), at: 0 });
    assert!(!app.cats.list[1].collapsed, "a folded category opens for what is dropped on it");
    assert_eq!(app.cats.list[1].ids, ["c3", "c1", "c2"]);
    assert_eq!(app.cats.list[1].sort, Sort::Manual);
    assert!(app.cats.queue.contains(&Pending::Update("mine".into())) || app.cats.inflight, "saved through the same write the menu uses");
    app.cats_apply(CatAct::DropChan { channel: "d1".into(), to: "chs".into(), at: 0 }); // a direct message may not go to Channels
    assert!(!app.cats.list[2].ids.contains(&"d1".to_string()));
    app.cats_apply(CatAct::DropCat { id: "mine".into(), before: Some("fav".into()) });
    assert_eq!(app.cats.list[0].id, "mine");
    app.cats_apply(CatAct::DropCat { id: "nope".into(), before: None });
    assert_eq!(app.cats.list.len(), 3);
}

/// One frame at 1280x800 with these pointer events (the sidebar's header rects are read from `icons::SEEN`).
fn frame(app: &mut crate::App, ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
    crate::icons::SEEN.with(|s| s.borrow_mut().clear());
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let time = Some(START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64());
    let input = egui::RawInput { time, events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), ..Default::default() };
    ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
    crate::icons::SEEN.with(|s| s.borrow().clone())
}

#[test]
fn the_menu_of_direct_messages_sets_how_many_are_listed() {
    let ctx = egui::Context::default();
    let mut app = crate::demo::app(&ctx, "main");
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
        app.demo_tick(&ctx);
    }
    *app.cats.list = vec![cat("dms", Kind::Direct, Sort::Alpha, &[]), cat("chs", Kind::Channels, Sort::Alpha, &[])];
    let title = |seen: Vec<(String, egui::Rect)>, n: &str| seen.iter().find(|(l, _)| l == n).unwrap_or_else(|| panic!("{n} not drawn")).1.center();
    let seen = frame(&mut app, &ctx, vec![]);
    let (dms, chs) = (title(seen.clone(), "header dms"), title(seen, "header chs"));
    // where this text stands after these events, a few frames later (menus fade in)
    let find = |app: &mut App, events: Vec<egui::Event>, text: &str| {
        let mut events = Some(events);
        (0..8).fold(None, |_, _| {
            let input = egui::RawInput { events: events.take().unwrap_or_default(), screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
            out.textures_delta.clear();
            out.shapes.iter().find_map(|s| if let egui::Shape::Text(t) = &s.shape { t.galley.text().starts_with(text).then(|| t.visual_bounding_rect().center()) } else { None })
        })
    };
    let press = |pos, button| [true, false].map(|pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() });
    let click = |pos, button| std::iter::once(egui::Event::PointerMoved(pos)).chain(press(pos, button)).collect::<Vec<_>>();
    let (left, right) = (egui::PointerButton::Primary, egui::PointerButton::Secondary);
    assert!(find(&mut app, click(chs, right), "Move category up").is_some() && find(&mut app, vec![], "Show…").is_none(), "not in the others");
    find(&mut app, vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }], "");
    let show = find(&mut app, click(dms, right), "Show…").expect("Show…");
    let forty = find(&mut app, click(show, left), "40 conversations").expect("the numbers");
    find(&mut app, click(forty, left), "");
    assert_eq!(app.settings.dm_limit, 40);
}

#[test]
fn dragging_a_category_header_onto_another_reorders_and_escape_cancels() {
    let ctx = egui::Context::default();
    let mut app = crate::demo::app(&ctx, "main");
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
        app.demo_tick(&ctx);
    }
    *app.cats.list = vec![cat("fav", Kind::Favorites, Sort::Alpha, &[]), cat("mine", Kind::Custom, Sort::Alpha, &[]), cat("chs", Kind::Channels, Sort::Alpha, &[])]; // (Channels, long with the demo's channels, goes last: off screen)
    let seen = frame(&mut app, &ctx, vec![]);
    let rect = |seen: &[(String, egui::Rect)], n: &str| seen.iter().find(|(l, _)| l == n).map(|(_, r)| *r).unwrap_or_else(|| panic!("{n} not drawn"));
    let (from, to) = (rect(&seen, "header mine").center(), rect(&seen, "header fav"));
    let ptr = |p: egui::Pos2| egui::Event::PointerMoved(p);
    let button = |p: egui::Pos2, pressed: bool| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    let above = to.center_top() + vec2(0.0, 3.0);
    frame(&mut app, &ctx, vec![ptr(from), button(from, true)]);
    frame(&mut app, &ctx, vec![ptr(from + vec2(0.0, -12.0))]);
    frame(&mut app, &ctx, vec![ptr(above)]);
    assert!(egui::DragAndDrop::has_payload_of_type::<Dragged>(&ctx), "the drag started");
    frame(&mut app, &ctx, vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
    assert!(!egui::DragAndDrop::has_any_payload(&ctx), "Escape cancels");
    frame(&mut app, &ctx, vec![button(above, false)]);
    assert_eq!(app.cats.list[0].id, "fav", "nothing was dropped");
    // again, and let go over the upper half of the first header
    frame(&mut app, &ctx, vec![ptr(from), button(from, true)]);
    frame(&mut app, &ctx, vec![ptr(from + vec2(0.0, -12.0))]);
    frame(&mut app, &ctx, vec![ptr(above)]);
    frame(&mut app, &ctx, vec![button(above, false)]);
    assert_eq!(app.cats.list.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["mine", "fav", "chs"]);
    assert!(app.cats.queue.contains(&Pending::Order) || app.cats.inflight, "the same order write as Move category up");
}
