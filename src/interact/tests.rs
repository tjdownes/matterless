// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

use super::*;

#[test]
fn only_a_dialog_i_caused_here_opens() {
    let req = |t: &str| parse_event(&json!({"trigger_id": t, "url": "http://x", "dialog": {"title": "T"}}).to_string()).unwrap();
    let mut s = State::default();
    s.arrived(req("other-device"));
    assert!(s.open.is_none());
    s.asked("mine".into(), "c1".into(), "t1".into());
    assert!(s.open.is_none());
    s.arrived(req("mine"));
    let d = s.open.as_ref().unwrap();
    assert_eq!((d.req.channel.as_str(), d.late), ("c1", false));
    let body = d.body("dialog_submission", &d.req.url, Map::new());
    assert_eq!((&body["team_id"], &body["channel_id"]), (&json!("t1"), &json!("c1")));
    s.arrived(req("mine")); // used up
    s.open = None;
    s.show_next();
    assert!(s.open.is_none() && s.waiting.len() <= WAITING_MAX);
    for junk in ["", "{}", "[1]", r#"{"trigger_id":"t"}"#, r#"{"url":"u"}"#] {
        assert!(parse_event(junk).is_none(), "{junk}");
    }
}

#[test]
fn a_form_is_drawn_and_nothing_is_sent_by_drawing_it() {
    let ctx = egui::Context::default();
    let mut app = demo::app(&ctx, "main");
    let dialog = json!({"title": "Open a ticket", "introduction_text": "Tell us more", "elements": [
        {"name": "s", "display_name": "Summary", "type": "text", "default": "Broken"},
        {"name": "d", "display_name": "Details", "type": "textarea", "help_text": "What happened"},
        {"name": "u", "display_name": "Owner", "type": "select", "data_source": "users"},
        {"name": "p", "display_name": "Urgent", "type": "bool"},
        {"name": "r", "display_name": "Area", "type": "radio", "options": [{"text": "Backend", "value": "b"}]},
    ]});
    let event = json!({"trigger_id": "t", "url": "http://x", "dialog": dialog}).to_string();
    let mut seen = String::new();
    for i in 0..6 {
        if i == 2 {
            app.interact.arrived(parse_event(&event).unwrap());
            app.interact.asked("t".into(), demo::MAIN.into(), "team".into());
        }
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), egui::vec2(1280.0, 900.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
        out.textures_delta.clear();
        seen = out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect::<Vec<_>>().join("|");
    }
    for want in ["Open a ticket", "Tell us more", "Summary", "Broken", "What happened", "Owner", "Urgent", "Backend", "Submit", "Cancel"] {
        assert!(seen.contains(want), "{want}: {seen}");
    }
    assert!(app.chan_modal() && app.interact.open.as_ref().is_some_and(|d| d.sending.is_none()));
}

fn demo_app() -> (egui::Context, App) {
    let ctx = egui::Context::default();
    let app = demo::app(&ctx, "main");
    (ctx, app)
}

fn frame(ctx: &egui::Context, app: &mut App, events: Vec<egui::Event>) {
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), egui::vec2(1280.0, 900.0))), events, ..Default::default() };
    ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
}

fn password_event() -> Request {
    let dialog = json!({"title": "Sign in", "elements": [{"name": "p", "display_name": "Secret", "type": "text", "subtype": "password"}]});
    parse_event(&json!({"trigger_id": "t", "url": "http://x", "dialog": dialog}).to_string()).unwrap()
}

#[test]
fn a_text_area_for_a_password_is_masked_and_goes_only_with_submit() {
    for (subtype, hidden) in [("password", true), ("", false)] {
        let (ctx, mut app) = demo_app();
        (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
        opened(&mut app, "t", json!({"title": "Key", "source_url": "http://x/form", "elements": [{"name": "k", "display_name": "Private key", "type": "textarea", "subtype": subtype, "default": "hunter2"}]}));
        (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
        assert_eq!(text_at(&ctx, &mut app, "hunter2").is_none(), hidden);
        assert_eq!(text_at(&ctx, &mut app, "•••••••").is_some(), hidden);
        let d = open(&mut app);
        d.due = Some((0.0, "k".into()));
        assert_eq!(d.refresh(1.0, 5).unwrap().to_string().contains("hunter2"), !hidden);
        assert_eq!(d.submit().unwrap()["submission"], json!({"k": "hunter2"}));
    }
}

#[test]
fn a_typed_password_leaves_no_undo_history_and_no_state() {
    let (ctx, mut app) = demo_app();
    (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
    for round in ["closed", "next step", "signed out"] {
        app.interact.asked("t".into(), "c".into(), "team".into());
        app.interact.arrived(password_event());
        (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
        for ch in ["h", "u", "n", "t"] {
            frame(&ctx, &mut app, vec![egui::Event::Text(ch.into())]);
        }
        let d = app.interact.open.as_ref().unwrap();
        assert_eq!(d.req.form.fields[0].value, Entry::Text("hunt".into()), "{round}");
        let id = *d.boxes.iter().next().unwrap();
        let state = egui::TextEdit::load_state(&ctx, id).unwrap();
        let now = (egui::text_selection::CCursorRange::default(), "hunt".to_string());
        assert!(!state.undoer().has_undo(&now), "{round}: nothing to undo back to");
        match round {
            "closed" => app.close_dialog(),
            "next step" => {
                app.interact.open.as_mut().unwrap().sending = Some(7);
                app.on_dialog_answer(7, Ok(json!({"type": "form", "form": {"title": "Two"}})));
            }
            _ => app.sign_out_keeping(true, Cmd::Abandon),
        }
        assert!(egui::TextEdit::load_state(&ctx, id).is_none(), "{round}");
        app.interact.open = None;
        (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
    }
}

#[test]
fn a_form_closed_while_sending_still_says_how_it_went() {
    let (_, mut app) = demo_app();
    for (result, want) in [(Ok(json!({})), "was sent."), (Ok(json!({"error": "No room"})), "was not accepted: No room"), (Err("timed out".to_string()), "may not have been sent: timed out")] {
        app.interact.asked("t".into(), "c".into(), "team".into());
        app.interact.arrived(password_event());
        app.interact.open.as_mut().unwrap().sending = Some(3);
        app.close_dialog();
        app.on_dialog_answer(3, result);
        assert!(app.status.contains("Sign in") && app.status.ends_with(want), "{}", app.status);
    }
}

#[test]
fn a_late_form_does_not_take_the_keyboard() {
    let (ctx, mut app) = demo_app();
    (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
    app.interact.asked("t".into(), "c".into(), "team".into());
    app.interact.asked[0].at -= LATE * 2;
    app.interact.arrived(password_event());
    (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
    frame(&ctx, &mut app, vec![egui::Event::Text("x".into())]);
    assert_eq!(app.interact.open.as_ref().unwrap().req.form.fields[0].value, Entry::Text(String::new()));
}

fn key(key: egui::Key) -> Vec<egui::Event> {
    vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]
}

#[test]
fn a_form_leaves_the_keyboard_to_a_message_being_typed_until_tab() {
    for late in [false, true] {
        let (ctx, mut app) = demo_app();
        (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
        let composer = app.boxes.ids[0].unwrap();
        ctx.memory_mut(|m| m.request_focus(composer));
        frame(&ctx, &mut app, vec![egui::Event::Text("hel".into())]);
        app.interact.asked("t".into(), "c".into(), "team".into());
        if late {
            app.interact.asked[0].at -= LATE * 2;
        }
        app.interact.arrived(password_event());
        for ch in ["l", "o", " ", "you"] {
            frame(&ctx, &mut app, vec![egui::Event::Text(ch.into())]);
        }
        assert_eq!(app.draft, "hello you");
        frame(&ctx, &mut app, key(egui::Key::Enter));
        frame(&ctx, &mut app, vec![egui::Event::Text("next".into())]);
        assert_eq!(app.draft, "next", "Enter sent the message, not the form");
        assert_eq!(app.interact.open.as_ref().unwrap().req.form.fields[0].value, Entry::Text(String::new()));
        frame(&ctx, &mut app, key(egui::Key::Tab));
        frame(&ctx, &mut app, vec![]);
        let (focused, d) = (ctx.memory(|m| m.focused()).expect("Tab goes into the form"), app.interact.open.as_ref().unwrap());
        assert!(d.boxes.contains(&focused), "late {late}");
    }
}

#[test]
fn a_click_into_a_form_beside_a_message_being_typed_counts_in_a_box_but_not_yet_on_submit() {
    let two = json!({"trigger_id": "t", "url": "http://x", "dialog": {"title": "Two", "elements": [{"name": "a", "type": "text", "optional": true}, {"name": "b", "type": "text", "optional": true}]}}).to_string();
    for target in ["second box", "Submit"] {
        let (ctx, mut app) = demo_app();
        (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
        ctx.memory_mut(|m| m.request_focus(app.boxes.ids[0].unwrap()));
        frame(&ctx, &mut app, vec![egui::Event::Text("hello".into())]);
        app.interact.asked("t".into(), "c".into(), "team".into());
        app.interact.arrived(parse_event(&two).unwrap());
        (0..4).for_each(|_| frame(&ctx, &mut app, vec![]));
        crate::icons::SEEN.with(|s| s.borrow_mut().clear());
        frame(&ctx, &mut app, vec![]);
        let submit = crate::icons::SEEN.with(|s| s.borrow().iter().find(|(l, _)| l == "button Submit").unwrap().1);
        let d = app.interact.open.as_ref().unwrap();
        assert!(d.typing.is_some());
        let low = d.boxes.iter().filter_map(|id| ctx.read_response(*id)).max_by(|a, b| a.rect.top().total_cmp(&b.rect.top())).unwrap();
        let pos = if target == "Submit" { submit.center() } else { low.rect.center() };
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for events in [vec![egui::Event::PointerMoved(pos)], vec![button(true)], vec![], vec![button(false)], vec![], vec![egui::Event::Text("x".into())]] {
            frame(&ctx, &mut app, events);
        }
        let d = app.interact.open.as_ref().unwrap();
        assert_eq!((app.draft.as_str(), d.typing), ("hello", None), "{target}");
        assert!(d.sending.is_none(), "{target}");
        assert_eq!(d.req.form.fields[1].value == Entry::Text("x".into()), target != "Submit", "{target}");
        rested(&mut app);
        press(&ctx, &mut app, submit.center());
        assert!(open(&mut app).sending.is_some(), "after a second it counts");
    }
}

#[test]
fn enter_sends_the_form_only_after_a_pause_in_the_typing() {
    let (ctx, mut app) = demo_app();
    (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
    app.interact.asked("t".into(), "c".into(), "team".into());
    app.interact.arrived(password_event());
    (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
    let ago = |app: &mut App| app.interact.open.as_mut().unwrap().opened -= SETTLE * 6 / 10;
    ago(&mut app);
    frame(&ctx, &mut app, vec![egui::Event::Text("x".into())]);
    ago(&mut app); // 1.2 s after it opened, 0.6 s after the last letter
    frame(&ctx, &mut app, key(egui::Key::Enter));
    assert!(app.interact.open.as_ref().unwrap().sending.is_none());
    frame(&ctx, &mut app, vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE }]);
    ago(&mut app);
    frame(&ctx, &mut app, key(egui::Key::Enter));
    assert!(app.interact.open.as_ref().unwrap().sending.is_some());
}

#[test]
fn enter_in_a_one_line_box_sends_the_form_once_it_has_been_open_a_moment() {
    let enter = || vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];
    for (settled, area, held, sends) in [(true, false, false, true), (false, false, false, false), (true, true, false, false), (true, false, true, false)] {
        let (ctx, mut app) = demo_app();
        (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
        app.interact.asked("t".into(), "c".into(), "team".into());
        let mut r = password_event();
        r.form.fields[0].kind = Kind::Text { area, number: false, password: false };
        app.interact.arrived(r);
        (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
        frame(&ctx, &mut app, vec![egui::Event::Text("x".into())]);
        if held {
            frame(&ctx, &mut app, enter()); // too early, and never released: the next one is the system's key repeat
        }
        if settled {
            app.interact.open.as_mut().unwrap().opened -= SETTLE;
        }
        frame(&ctx, &mut app, enter());
        frame(&ctx, &mut app, vec![]);
        let d = app.interact.open.as_ref().unwrap();
        assert_eq!(d.sending.is_some(), sends, "settled {settled}, area {area}, held {held}");
        assert!(ctx.memory(|m| m.focused()).is_some_and(|f| d.boxes.contains(&f)), "the box keeps the focus");
    }
}

#[test]
fn a_button_s_web_address_is_asked_about_not_opened() {
    let (ctx, mut app) = demo_app();
    (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
    let click = Click { post: "p".into(), channel: "c".into(), team: "t".into(), action: "a".into(), cookie: String::new(), selected: None };
    app.on_action_done(click, Ok(json!({"goto_location": "https://elsewhere.example/x"})));
    app.cmdst.open.as_deref().expect("waits for the question");
}

#[test]
fn an_action_id_fits_the_server_s_route() {
    assert!(valid_action_id("abc_DEF-9") && !valid_action_id("../x") && !valid_action_id(""));
}

fn opened(app: &mut App, trigger: &str, dialog: Value) {
    app.interact.asked(trigger.into(), "u".repeat(26), "team".into());
    app.interact.arrived(parse_event(&json!({"trigger_id": trigger, "url": "http://x", "dialog": dialog}).to_string()).unwrap());
}

fn open(app: &mut App) -> &mut Open {
    app.interact.open.as_mut().unwrap()
}

/// As if the form had been on screen for a while.
fn rested(app: &mut App) {
    let d = open(app);
    (d.opened, d.uncovered) = (d.opened - SETTLE, None);
}

fn button_at(ctx: &egui::Context, app: &mut App, label: &str) -> egui::Pos2 {
    crate::icons::SEEN.with(|s| s.borrow_mut().clear());
    frame(ctx, app, vec![]);
    crate::icons::SEEN.with(|s| s.borrow().iter().find(|(l, _)| l == &format!("button {label}")).unwrap().1.center())
}

/// Draws frames until `secs` have passed on egui's clock.
fn later(ctx: &egui::Context, app: &mut App, secs: f64) {
    let time = Some(ctx.input(|i| i.time) + secs);
    let input = egui::RawInput { time, screen_rect: Some(egui::Rect::from_min_size(Default::default(), egui::vec2(1280.0, 900.0))), ..Default::default() };
    ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
}

fn press(ctx: &egui::Context, app: &mut App, pos: egui::Pos2) {
    let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    for events in [vec![egui::Event::PointerMoved(pos)], vec![button(true)], vec![button(false)], vec![]] {
        frame(ctx, app, events);
    }
}

/// The place of a text on screen.
fn text_at(ctx: &egui::Context, app: &mut App, want: &str) -> Option<egui::Pos2> {
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), egui::vec2(1280.0, 900.0))), ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
    out.textures_delta.clear();
    out.shapes.iter().find_map(|s| if let egui::Shape::Text(t) = &s.shape { (t.galley.text() == want).then(|| t.visual_bounding_rect().center()) } else { None })
}

fn all_kinds() -> Value {
    json!({"title": "Everything", "source_url": "http://x/form", "elements": [
        {"name": "pw", "display_name": "Code", "type": "text", "subtype": "password", "optional": true},
        {"name": "r", "display_name": "Area", "type": "radio", "refresh": true, "options": [{"text": "Backend", "value": "b"}, {"text": "Web side", "value": "f"}]},
        {"name": "day", "display_name": "Day", "type": "date", "optional": true},
        {"name": "g", "display_name": "Teams", "type": "checkbox_group", "optional": true, "options": [{"text": "Alpha", "value": "a"}]},
        {"name": "m", "display_name": "Slots", "type": "checkbox_matrix", "optional": true, "matrix_config": {"rows": [{"text": "Monday", "value": "mo"}], "columns": [{"text": "Morning", "value": "am"}]}},
        {"name": "f", "display_name": "Proof", "type": "file", "optional": true},
        {"name": "c", "display_name": "Advanced", "type": "collapsible", "collapsible_config": {"collapsed": true, "elements": [{"name": "in", "display_name": "Hidden box", "type": "text"}]}},
        {"display_name": "Schedule", "type": "action_button", "action_button": {"url": "/plugins/p/go", "context": {"k": "v"}}},
    ]})
}

#[test]
fn every_kind_is_drawn_and_only_a_choice_asks_for_the_form_again() {
    let (ctx, mut app) = demo_app();
    (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
    opened(&mut app, "t", all_kinds());
    (0..4).for_each(|_| later(&ctx, &mut app, 1.0));
    for want in ["Alpha", "Monday", "Morning", "Choose a file…", "Advanced", "Schedule", "YYYY-MM-DD"] {
        assert!(text_at(&ctx, &mut app, want).is_some(), "{want}");
    }
    assert!(text_at(&ctx, &mut app, "Hidden box").is_none(), "the section is closed");
    let d = open(&mut app);
    assert!(d.due.is_none() && d.asked.is_none() && d.acting.is_none() && !d.dirty(), "drawing asks nothing");
    d.req.form.fields[0].value = Entry::Text("hunter2".into());
    let at = text_at(&ctx, &mut app, "Web side").unwrap();
    press(&ctx, &mut app, at);
    assert!(open(&mut app).due.is_some() && open(&mut app).asked.is_none(), "after a pause");
    later(&ctx, &mut app, 1.0);
    let (seq, _) = open(&mut app).asked.clone().expect("asked once");
    let d = open(&mut app);
    d.due = Some((0.0, "r".into()));
    assert!(d.refresh(1e9, 99).is_none(), "one at a time");
    d.due = None;
    // what was typed meanwhile stays, and so does the password; a section with an error opens
    d.req.form.fields[2].value = Entry::Text("2026-01-02".into());
    app.on_dialog_answer(seq, Ok(json!({"type": "form", "form": all_kinds()})));
    let d = open(&mut app);
    assert!(d.asked.is_none() && d.dirty());
    assert_eq!([0, 1, 2].map(|i| d.req.form.fields[i].value.clone()), [Entry::Text("hunter2".into()), Entry::Chosen(vec!["f".into()]), Entry::Text("2026-01-02".into())]);
    assert!(d.submit().is_none() && d.errors.contains_key("in"));
    (0..3).for_each(|_| later(&ctx, &mut app, 1.0));
    assert!(text_at(&ctx, &mut app, "Hidden box").is_some());
}

#[test]
fn a_password_goes_only_with_submit_and_earlier_steps_come_along() {
    let (_, mut app) = demo_app();
    opened(&mut app, "t", all_kinds());
    let d = open(&mut app);
    d.req.form.fields[0].value = Entry::Text("hunter2".into());
    d.req.form.fields[1].value = Entry::Chosen(vec!["b".into()]);
    d.req.form.fields[7].value = Entry::Text("deep".into());
    d.due = Some((0.0, "r".into()));
    let body = d.refresh(1.0, 5).unwrap();
    assert_eq!((&body["type"], &body["url"], &body["submission"]["selected_field"], &body["submission"]["r"]), (&json!("refresh"), &json!("http://x/form"), &json!("r"), &json!("b")));
    assert!(!body.to_string().contains("hunter2"));
    let sent = d.submit().unwrap();
    assert_eq!(sent["submission"], json!({"pw": "hunter2", "r": "b", "g": [], "m": [], "in": "deep"}));
    assert!(sent.get("file_ids").is_none() && sent["cancelled"] == false);
    d.sending = Some(6);
    app.on_dialog_answer(6, Ok(json!({"type": "form", "form": {"title": "Two", "source_url": "http://x/form", "elements": [{"name": "r", "type": "text", "default": "new"}]}})));
    open(&mut app).due = Some((0.0, "r".into()));
    let again = open(&mut app).refresh(1.0, 7).unwrap();
    assert!(again["submission"]["in"] == "deep" && !again.to_string().contains("hunter2"), "nor a password of an earlier step");
    assert_eq!(open(&mut app).submit().unwrap()["submission"], json!({"pw": "hunter2", "r": "new", "g": [], "m": [], "in": "deep"}));
}

#[test]
fn a_button_s_form_opens_above_and_only_that_one() {
    let (ctx, mut app) = demo_app();
    (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
    let mut parent = all_kinds();
    parent["refresh_on_return"] = json!(true);
    opened(&mut app, "t", parent);
    (0..4).for_each(|_| later(&ctx, &mut app, 1.0));
    opened(&mut app, "other", json!({"title": "Other"}));
    assert_eq!(open(&mut app).req.form.title, "Everything", "a form of something else waits");
    let at = text_at(&ctx, &mut app, "Schedule").unwrap();
    press(&ctx, &mut app, at);
    assert!(open(&mut app).acting.is_none(), "the form has just come");
    rested(&mut app);
    press(&ctx, &mut app, at);
    let seq = open(&mut app).acting.expect("the button was pressed");
    app.interact.arrived(parse_event(&json!({"trigger_id": "child", "url": "http://x", "dialog": {"title": "Child"}}).to_string()).unwrap());
    app.on_dialog_executed(seq, Ok("child".into()));
    assert_eq!(open(&mut app).req.form.title, "Child");
    assert_eq!(app.interact.under.len(), 1);
    app.close_dialog();
    assert_eq!(open(&mut app).req.form.title, "Everything");
    assert!(open(&mut app).due.is_some() && app.interact.under.is_empty(), "it is asked for again");
    app.close_dialog();
    assert_eq!(open(&mut app).req.form.title, "Other");
    app.on_dialog_executed(seq, Ok("late".into())); // its form is gone
    assert!(app.interact.asked.is_empty());
}

#[test]
fn files_of_a_form_are_bounded_and_hold_back_submit_until_they_are_uploaded() {
    let (_, mut app) = demo_app();
    opened(&mut app, "t", json!({"title": "Files", "elements": [{"name": "one", "type": "file"}, {"name": "many", "type": "file", "allow_multiple": true, "optional": true}]}));
    let dir = std::env::temp_dir().join(format!("matterless-form-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let paths: Vec<_> = (0..12).map(|i| dir.join(format!("{i}.txt"))).collect();
    paths.iter().for_each(|p| std::fs::write(p, "x").unwrap());
    let id = open(&mut app).id;
    app.interact.add_files(id + 100, "one", &paths, 1000);
    app.interact.add_files(id, "nothing", &paths, 1000);
    assert_eq!(app.all_atts().count(), 0);
    assert!(open(&mut app).submit().is_none() && open(&mut app).errors.contains_key("one"));
    app.interact.add_files(id, "one", &paths[..2], 1000);
    app.interact.add_files(id, "one", &paths[1..2], 1000);
    assert_eq!(app.interact.files().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["1.txt"], "the new one takes its place");
    assert!(open(&mut app).submit().is_none() && open(&mut app).error == attach::STILL);
    app.interact.add_files(id, "many", &paths, 1000);
    assert_eq!(app.all_atts().count(), FILES_MAX);
    assert!(open(&mut app).error.contains("At most"));
    app.interact.files_mut().enumerate().for_each(|(i, a)| a.up = attach::Up::Done(format!("id{i}")));
    let body = open(&mut app).submit().unwrap();
    assert_eq!(body["file_ids"].as_array().unwrap().len(), FILES_MAX);
    assert_eq!(body["submission"]["many"].as_str().unwrap().split(',').count(), FILES_MAX - 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_menu_searches_after_a_pause_one_question_at_a_time() {
    let (ctx, mut app) = demo_app();
    (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
    opened(&mut app, "t", json!({"title": "Pick", "elements": [
        {"name": "pw", "type": "text", "subtype": "password", "default": "hunter2"},
        {"name": "d", "display_name": "City", "type": "select", "data_source": "dynamic", "data_source_url": "/plugins/p/cities"},
    ]}));
    (0..4).for_each(|_| later(&ctx, &mut app, 1.0));
    assert!(app.interact.looking.is_none(), "a closed menu asks nothing");
    let at = text_at(&ctx, &mut app, "Choose").unwrap();
    press(&ctx, &mut app, at);
    assert!(app.interact.looking.is_none() && Look::load(&ctx).is_some());
    let body = open(&mut app).lookup(&Look::load(&ctx).unwrap()).unwrap();
    assert_eq!((&body["url"], &body["submission"]["selected_field"], &body["submission"]["query"]), (&json!("/plugins/p/cities"), &json!("d"), &json!("")));
    assert!(!body.to_string().contains("hunter2"));
    (0..2).for_each(|_| later(&ctx, &mut app, 1.0));
    let first = app.interact.looking.expect("asked");
    (0..3).for_each(|_| later(&ctx, &mut app, 1.0));
    assert_eq!(app.interact.looking, Some(first), "once");
    app.on_dialog_lookup(first, Ok(vec![("Oslo".into(), "osl".into())]));
    let at = text_at(&ctx, &mut app, "Oslo").expect("the answer is listed");
    press(&ctx, &mut app, at);
    let f = &open(&mut app).req.form.fields[1];
    assert_eq!((&f.value, f.known.as_slice()), (&Entry::Chosen(vec!["osl".into()]), &[("Oslo".to_string(), "osl".to_string())][..]));
    (0..3).for_each(|_| later(&ctx, &mut app, 1.0));
    assert!(app.interact.looking.is_none() && Look::load(&ctx).is_none(), "closed");
}

#[test]
fn what_was_typed_does_not_go_out_when_a_form_above_closes() {
    let (_, mut app) = demo_app();
    let form = json!({"title": "One", "source_url": "http://x/form", "refresh_on_return": true, "elements": [
        {"name": "note", "type": "text", "default": "given"}, {"name": "same", "type": "text", "default": "old"}, {"type": "action_button", "action_button": {"url": "/plugins/p/go"}},
    ]});
    opened(&mut app, "t", form.clone());
    let id = open(&mut app).id;
    open(&mut app).req.form.fields[0].value = Entry::Text("private".into());
    app.interact.asked_over("child".into(), "u".repeat(26), "team".into(), Some(id));
    app.interact.arrived(parse_event(&json!({"trigger_id": "child", "url": "http://x", "dialog": {"title": "Child"}}).to_string()).unwrap());
    app.close_dialog();
    let d = open(&mut app);
    let body = d.refresh(1.0, 5).expect("asked for again");
    assert_eq!((&body["type"], &body["submission"]), (&json!("refresh"), &json!({})));
    let mut new = form;
    new["elements"][1]["default"] = json!("new");
    d.on_refreshed(&Ok(json!({"type": "form", "form": new})));
    assert_eq!(d.submit().unwrap()["submission"], json!({"note": "private", "same": "new"}), "it stays in the box");
}

#[test]
fn a_form_that_changed_or_came_back_cannot_be_sent_at_once() {
    let two = json!({"type": "form", "form": {"title": "Two", "submit_label": "Delete all", "elements": [{"name": "a", "type": "text", "default": "all"}]}});
    for how in ["refresh", "next step", "return"] {
        for by in ["Enter", "click"] {
            let (ctx, mut app) = demo_app();
            (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
            opened(&mut app, "t", if how == "return" { two["form"].clone() } else { json!({"title": "One", "submit_label": "Save", "elements": [{"name": "a", "type": "text", "default": "x"}]}) });
            (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
            rested(&mut app);
            match how {
                "refresh" => {
                    let values = open(&mut app).values();
                    open(&mut app).asked = Some((7, values));
                    app.on_dialog_answer(7, Ok(two.clone()));
                }
                "next step" => {
                    open(&mut app).sending = Some(7);
                    app.on_dialog_answer(7, Ok(two.clone()));
                }
                _ => {
                    let id = open(&mut app).id;
                    app.interact.asked_over("child".into(), "u".repeat(26), "team".into(), Some(id));
                    app.interact.arrived(password_event_of("child"));
                    (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
                    let cancel = button_at(&ctx, &mut app, "Cancel");
                    press(&ctx, &mut app, cancel);
                    assert_eq!(open(&mut app).req.form.title, "Two");
                    press(&ctx, &mut app, cancel); // the second click of a double-click
                    let below = button_at(&ctx, &mut app, "Cancel");
                    press(&ctx, &mut app, below);
                    assert_eq!(open(&mut app).req.form.title, "Two", "Cancel does not take the form below along");
                }
            }
            let act = |app: &mut App| if by == "Enter" {
                frame(&ctx, app, vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE }]);
                frame(&ctx, app, key(egui::Key::Enter));
            } else {
                let at = button_at(&ctx, app, "Delete all");
                press(&ctx, app, at);
            };
            act(&mut app);
            assert!(open(&mut app).sending.is_none(), "{how}, {by}");
            rested(&mut app);
            (0..2).for_each(|_| frame(&ctx, &mut app, vec![]));
            act(&mut app);
            assert!(open(&mut app).sending.is_some(), "{how}, {by}: after a second");
        }
    }
}

fn password_event_of(trigger: &str) -> Request {
    Request { trigger: trigger.into(), ..password_event() }
}

#[test]
fn a_removed_field_leaves_nothing_behind() {
    let (_, mut app) = demo_app();
    let text = |name: &str| json!({"name": name, "type": "text", "optional": true});
    let secret = json!({"name": "pw", "type": "text", "subtype": "password"});
    let step = |fields: Vec<Value>| Ok(json!({"type": "form", "form": {"title": "F", "source_url": "http://x/form", "elements": fields}}));
    opened(&mut app, "t", json!({"title": "F", "source_url": "http://x/form", "elements": [secret, text("a")]}));
    let d = open(&mut app);
    d.req.form.fields[0].value = Entry::Text("hunter2".into());
    assert_eq!(d.submit().unwrap()["submission"]["pw"], "hunter2");
    d.sending = Some(1);
    app.on_dialog_answer(1, Ok(json!({"error": "refused"})));
    let d = open(&mut app);
    d.asked = Some((2, d.values()));
    d.on_refreshed(&step(vec![text("a")]));
    d.req.form.fields[0].value = Entry::Text("one".into());
    assert_eq!(d.submit().unwrap()["submission"], json!({"a": "one"}), "the password went with its field");
    // an accepted step comes along, but not for a field that was shown again and then removed
    d.sending = Some(3);
    app.on_dialog_answer(3, step(vec![text("a"), text("b")]));
    let d = open(&mut app);
    d.asked = Some((4, d.values()));
    d.on_refreshed(&step(vec![text("b")]));
    assert_eq!(d.submit().unwrap()["submission"], json!({}));
}

#[test]
fn a_cancel_notice_carries_no_values() {
    let (_, mut app) = demo_app();
    opened(&mut app, "t", all_kinds());
    let d = open(&mut app);
    d.req.form.fields[0].value = Entry::Text("hunter2".into());
    d.kept.insert("earlier".into(), json!("step"));
    let body = d.cancelled();
    assert_eq!((&body["cancelled"], &body["submission"]), (&json!(true), &json!({})));
    assert!(!body.to_string().contains("hunter2"));
}

#[test]
fn forms_are_stacked_only_so_high() {
    let (_, mut app) = demo_app();
    opened(&mut app, "f0", json!({"title": "f0"}));
    for i in 1..=STACK_MAX {
        let id = open(&mut app).id;
        app.interact.asked_over(format!("f{i}"), "u".repeat(26), "team".into(), Some(id));
        app.interact.arrived(password_event_of(&format!("f{i}")));
        assert_eq!(app.interact.under.len(), i.min(STACK_MAX - 1));
    }
}

#[test]
fn every_field_that_sends_early_says_so_and_text_and_files_never_do() {
    let o = json!([{"text": "Choice", "value": "a"}]);
    let grid = json!({"rows": o, "columns": o});
    for (kind, tells) in [
        (json!({"type": "text"}), false), (json!({"type": "textarea"}), false), (json!({"type": "file"}), false),
        (json!({"type": "bool"}), true), (json!({"type": "radio", "options": o}), true), (json!({"type": "select", "options": o}), true),
        (json!({"type": "checkbox_group", "options": o}), true), (json!({"type": "checkbox_matrix", "matrix_config": grid}), true),
        (json!({"type": "date"}), true), (json!({"type": "datetime"}), true),
    ] {
        let (ctx, mut app) = demo_app();
        (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
        let mut e = kind.clone();
        (e["name"], e["refresh"]) = (json!("f"), json!(true));
        opened(&mut app, "t", json!({"title": "F", "source_url": "http://x/form", "elements": [e]}));
        (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
        assert_eq!(text_at(&ctx, &mut app, crate::forms_ui::TOLD).is_some(), tells, "{kind}");
        if matches!(open(&mut app).req.form.fields[0].kind, Kind::Text { .. }) {
            frame(&ctx, &mut app, vec![egui::Event::Text("typed".into())]);
            assert_eq!(open(&mut app).req.form.fields[0].value, Entry::Text("typed".into()));
        } else if kind["type"] == "file" {
            let id = open(&mut app).id;
            app.interact.add_files(id, "f", &[std::env::current_exe().unwrap()], u64::MAX);
            frame(&ctx, &mut app, vec![]);
        }
        assert!(open(&mut app).due.is_none(), "{kind}");
    }
    let (ctx, mut app) = demo_app();
    (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
    opened(&mut app, "t", json!({"title": "F", "elements": [{"name": "f", "type": "select", "data_source": "dynamic", "data_source_url": "/plugins/p/x"}]}));
    (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
    assert!(text_at(&ctx, &mut app, crate::forms_ui::TOLD).is_some(), "a looked-up menu");
}

#[test]
fn a_menu_s_filter_stays_with_its_form() {
    let menu = json!({"title": "F", "elements": [{"name": "d", "type": "select", "data_source": "dynamic", "data_source_url": "/plugins/p/x"}]});
    for end in ["closed", "signed out"] {
        let (ctx, mut app) = demo_app();
        (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
        opened(&mut app, "t", menu.clone());
        (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
        let at = text_at(&ctx, &mut app, "Choose").unwrap();
        press(&ctx, &mut app, at);
        let fid = crate::forms_ui::filter_id(menu_salt(open(&mut app).id, "d"));
        ctx.memory_mut(|m| m.request_focus(fid));
        frame(&ctx, &mut app, vec![egui::Event::Text("private".into())]);
        frame(&ctx, &mut app, vec![]);
        assert_eq!(ctx.data(|d| d.get_temp::<String>(fid)).as_deref(), Some("private"), "{end}");
        if end == "closed" { app.close_dialog() } else { app.sign_out_keeping(true, Cmd::Abandon) }
        assert!(ctx.data(|d| d.get_temp::<String>(fid)).is_none() && egui::TextEdit::load_state(&ctx, fid).is_none(), "{end}");
        if end == "closed" {
            opened(&mut app, "t2", menu.clone());
            assert_ne!(crate::forms_ui::filter_id(menu_salt(open(&mut app).id, "d")), fid);
        }
    }
}
