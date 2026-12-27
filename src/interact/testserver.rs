// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Forms against the local test server (docs/testing.md). The test is the integration too: the server in the container calls it.

use super::*;
use crate::testserver::device::{Device, until};
use crate::testserver::{MAIL_HOST, Server, Undo, global, outsider, person, room, unique};
use crate::{admin::testserver::set, testhttp};
use std::sync::mpsc;

/// What the server asked the integration, in order: (path, body).
type Calls = mpsc::Receiver<(String, Value)>;

/// The integration's address for the server, and what it is asked. `/open` (a slash command or a button) opens `dialogs[0]`, `/second` (a button
/// inside a form) `dialogs[1]`; anything else is answered by `reply`.
fn integration(s: &Server, dialogs: impl FnOnce(&str) -> [Value; 2], reply: impl Fn(&str, &Value) -> Value + Send + 'static) -> (String, Calls) {
    let (tx, rx) = mpsc::channel();
    let (url_tx, url_rx) = mpsc::channel::<(String, [Value; 2])>();
    let open = format!("{}/api/v4/actions/dialogs/open", s.url);
    let mut ready = None;
    let here = testhttp::serve(usize::MAX, move |r| {
        let (url, dialogs) = ready.get_or_insert_with(|| url_rx.recv().unwrap());
        let path = r.line.split(' ').nth(1).unwrap_or("").to_string();
        // a slash command comes as a form, the rest as JSON
        let body: Value = serde_json::from_slice(&r.body).unwrap_or_else(|_| url::form_urlencoded::parse(&r.body).map(|(k, v)| (k.into_owned(), Value::from(v))).collect::<Map<_, _>>().into());
        let which = match path.as_str() { "/open" => Some(0), "/second" => Some(1), _ => None };
        let answer = match which {
            Some(i) => {
                let status = outsider(&open, Some(json!({"trigger_id": body["trigger_id"], "url": format!("{url}/submit"), "dialog": dialogs[i]})));
                json!({"text": if status == 200 { "" } else { "the form was refused" }})
            }
            None => reply(&path, &body),
        };
        let _ = tx.send((path, body));
        testhttp::answer(200, &answer.to_string())
    });
    let url = format!("http://{MAIL_HOST}:{}", here.rsplit(':').next().unwrap());
    url_tx.send((url.clone(), dialogs(&url))).unwrap();
    (url, rx)
}

/// The next question at `path` (others are skipped).
fn asked(d: &mut Device, calls: &Calls, path: &str) -> Value {
    let start = std::time::Instant::now();
    loop {
        match calls.try_recv() {
            Ok((p, body)) if p == path => return body,
            Ok(_) => {}
            Err(_) => {
                assert!(start.elapsed().as_secs() < 30, "nothing came to {path}; form: {:?}, status: {}", d.app.interact.open.as_ref().map(|o| (&o.error, &o.errors)), d.app.status);
                d.frame(vec![]);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
}

fn form_on(d: &mut Device) -> &mut Open {
    d.app.interact.open.as_mut().expect("a form")
}

fn titled(d: &mut Device, title: &str) {
    until(std::slice::from_mut(d), title, |d| d[0].app.interact.open.as_ref().is_some_and(|o| o.req.form.title == title && !o.new));
}

/// Fields as a person leaves them.
fn fill(d: &mut Device, values: &[(&str, Entry)]) {
    for (name, v) in values {
        form_on(d).req.form.fields.iter_mut().find(|f| f.name == *name).unwrap_or_else(|| panic!("no field {name}")).value = v.clone();
    }
}

/// Submit, once the form has been on screen for its second.
fn submit(d: &mut Device, label: &str) {
    until(std::slice::from_mut(d), "rest", |d| d[0].app.interact.open.as_ref().is_some_and(|o| o.opened.elapsed() >= SETTLE && o.uncovered.is_none_or(|t| t.elapsed() >= SETTLE)));
    d.click(label);
}

fn text(s: &str) -> Entry {
    Entry::Text(s.into())
}

fn chosen(v: &[&str]) -> Entry {
    Entry::Chosen(v.iter().map(|s| s.to_string()).collect())
}

fn options(v: &[&str]) -> Value {
    v.iter().map(|s| json!({"text": s.to_uppercase(), "value": s})).collect()
}

#[test]
#[ignore = "needs the local test server"]
fn every_kind_of_field_reaches_the_integration() {
    let Some(s) = Server::get() else { return };
    let _one = global();
    let (admin, alice, bob, me) = (s.login("admin"), s.login("alice"), s.login("bob"), person(&s));
    let _undo = set(&admin, "ServiceSettings.AllowedUntrustedInternalConnections", MAIL_HOST);
    let (team, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    let kinds = |_: &str| json!([
        {"name": "text", "display_name": "Text", "type": "text", "max_length": 50},
        {"name": "area", "display_name": "Area", "type": "textarea", "max_length": 500},
        {"name": "number", "display_name": "Number", "type": "text", "subtype": "number", "max_length": 50},
        {"name": "empty", "display_name": "Empty", "type": "text", "optional": true, "max_length": 50},
        {"name": "yes", "display_name": "Yes", "type": "bool", "optional": true},
        {"name": "one", "display_name": "One", "type": "select", "options": options(&["a", "b"])},
        {"name": "some", "display_name": "Some", "type": "select", "multiselect": true, "options": options(&["a", "b", "c"])},
        {"name": "who", "display_name": "Who", "type": "select", "data_source": "users"},
        {"name": "where", "display_name": "Where", "type": "select", "data_source": "channels"},
        {"name": "radio", "display_name": "Radio", "type": "radio", "options": options(&["x", "y"])},
        {"name": "group", "display_name": "Group", "type": "checkbox_group", "options": options(&["g1", "g2", "g3"])},
        {"name": "none", "display_name": "None", "type": "checkbox_group", "optional": true, "options": options(&["n1"])},
        {"name": "grid", "display_name": "Grid", "type": "checkbox_matrix", "matrix_config": {"rows": options(&["mo", "tu"]), "columns": options(&["am", "pm"])}},
        {"name": "bare", "display_name": "Bare", "type": "checkbox_matrix", "optional": true, "matrix_config": {"rows": options(&["mo"]), "columns": options(&["am"])}},
        {"name": "day", "display_name": "Day", "type": "date"},
        {"name": "moment", "display_name": "Moment", "type": "datetime", "datetime_config": {"location_timezone": "America/New_York", "time_interval": 30}},
        {"name": "proof", "display_name": "Proof", "type": "file", "allow_multiple": true},
        {"name": "more", "display_name": "More", "type": "collapsible", "collapsible_config": {"collapsed": true, "elements": [{"name": "inside", "display_name": "Inside", "type": "text", "default": "folded", "max_length": 50}]}},
    ]);
    let next = json!({"title": "Step two", "elements": [{"name": "last", "display_name": "Last", "type": "text", "max_length": 50}]});
    let reply = move |_: &str, body: &Value| match (&body["submission"]["text"], &body["submission"]["last"]) {
        (t, _) if t == "wrong" => json!({"errors": {"text": "Not that one"}, "error": "Look again"}),
        (_, Value::Null) => json!({"type": "form", "form": next}),
        _ => json!({}),
    };
    let (url, calls) = integration(&s, |u| [json!({"callback_id": "cb-1", "state": "st-1", "title": "All kinds", "introduction_text": "Fill it in", "submit_label": "Go", "elements": kinds(u)}), json!({})], reply);
    let word = unique();
    let made = admin.raw("POST", "/commands", Some(json!({"team_id": team, "trigger": word, "method": "P", "url": format!("{url}/open")}))).unwrap();
    let _gone = Undo("a slash command", || admin.raw("DELETE", &format!("/commands/{}", made["id"].as_str().unwrap()), None).map(drop).map_err(|e| e.to_string()));

    let mut d = Device::new(&s.url, &me.c);
    until(std::slice::from_mut(&mut d), "command", |d| d[0].app.cmdst.is_command(&format!("/{word}")));
    d.open(&channel.id);
    d.app.draft = format!("/{word} now");
    d.enter(false);
    assert_eq!(asked(&mut d, &calls, "/open")["text"], "now");
    titled(&mut d, "All kinds");
    let form = &form_on(&mut d).req.form;
    assert_eq!((form.intro.as_str(), form.submit_label.as_str(), form.blocked), ("Fill it in", "Go", None));

    let path = std::env::temp_dir().join(format!("{}.txt", unique()));
    std::fs::write(&path, "proof").unwrap();
    let id = form_on(&mut d).id;
    d.app.interact.add_files(id, "proof", std::slice::from_ref(&path), 1 << 20);
    until(std::slice::from_mut(&mut d), "upload", |d| d[0].app.interact.files().all(|a| matches!(a.up, attach::Up::Done(_))));
    std::fs::remove_file(&path).unwrap();
    let file = attach::ids(&form_on(&mut d).files["proof"]).remove(0);
    fill(&mut d, &[
        ("text", text("wrong")), ("area", text("two\nlines")), ("number", text("42")), ("yes", Entry::Bool(true)), ("one", chosen(&["b"])), ("some", chosen(&["a", "c"])),
        ("who", chosen(&[&me.id])), ("where", chosen(&[&channel.id])), ("radio", chosen(&["y"])), ("group", chosen(&["g1", "g3"])), ("grid", chosen(&["mo:am", "mo:pm", "tu:pm"])),
        ("day", text("2027-02-03")), ("moment", text("2027-07-01 09:30")),
    ]);
    submit(&mut d, "Go");
    // refused by the integration: the form stays, with the reasons
    let first = asked(&mut d, &calls, "/submit");
    until(std::slice::from_mut(&mut d), "errors", |d| d[0].app.interact.open.as_ref().is_some_and(|o| o.error == "Look again" && o.errors.get("text").is_some_and(|e| e == "Not that one")));
    let mut want = json!({
        "type": "dialog_submission", "callback_id": "cb-1", "state": "st-1", "user_id": me.id, "channel_id": channel.id, "team_id": team, "cancelled": false, "file_ids": [file],
        "submission": {
            "text": "wrong", "area": "two\nlines", "number": 42, "yes": true, "one": "b", "some": ["a", "c"], "who": me.id, "where": channel.id, "radio": "y", "group": ["g1", "g3"], "none": [],
            "grid": ["mo:am,pm", "tu:pm"], "bare": [], "day": "2027-02-03", "moment": "2027-07-01T13:30:00Z", "proof": file, "inside": "folded",
        },
    });
    assert_eq!(first, want);

    // the next step sends what the one before had
    fill(&mut d, &[("text", text("right"))]);
    submit(&mut d, "Go");
    titled(&mut d, "Step two");
    fill(&mut d, &[("last", text("done"))]);
    submit(&mut d, "Submit");
    until(std::slice::from_mut(&mut d), "end of the form", |d| d[0].app.interact.open.is_none());
    want["submission"]["text"] = json!("right");
    assert_eq!(asked(&mut d, &calls, "/submit"), want);
    let last = asked(&mut d, &calls, "/submit");
    want["submission"]["last"] = json!("done");
    assert_eq!(last["submission"], want["submission"]);
}

/// A form from a button of a bot's message: a choice that changes the form, a menu the integration looks up, a button that opens a second form,
/// and Cancel.
#[test]
#[ignore = "needs the local test server"]
fn a_form_that_talks_to_the_integration_before_it_is_sent() {
    let Some(s) = Server::get() else { return };
    let _one = global();
    let (admin, alice, bob, me) = (s.login("admin"), s.login("alice"), s.login("bob"), person(&s));
    let _undo = set(&admin, "ServiceSettings.AllowedUntrustedInternalConnections", MAIL_HOST);
    let (team, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    fn trip(u: &str, more: bool) -> Value {
        let mut fields = vec![
            json!({"name": "code", "display_name": "Code", "type": "text", "subtype": "password", "max_length": 50}),
            json!({"name": "region", "display_name": "Region", "type": "radio", "refresh": true, "options": [{"text": "North", "value": "n"}, {"text": "South", "value": "s"}]}),
            json!({"name": "city", "display_name": "City", "type": "select", "data_source": "dynamic", "data_source_url": format!("{u}/cities")}),
            json!({"name": "add", "display_name": "Add guest", "type": "action_button", "action_button": {"url": format!("{u}/second"), "context": {"k": "v"}}}),
        ];
        if more {
            fields.push(json!({"name": "skis", "display_name": "Skis", "type": "bool", "optional": true}));
        }
        json!({"callback_id": "trip", "state": "s1", "title": "Trip", "source_url": format!("{u}/form"), "notify_on_cancel": true, "refresh_on_return": true, "elements": fields})
    }
    let at = std::sync::Arc::new(std::sync::OnceLock::<String>::new());
    let known = at.clone();
    let reply = move |path: &str, _: &Value| match path {
        "/form" => json!({"type": "form", "form": trip(known.get().unwrap(), true)}),
        "/cities" => json!({"items": [{"text": "Oslo", "value": "osl"}, {"text": "Bergen", "value": "bgo"}]}),
        _ => json!({}),
    };
    let guest = json!({"title": "Guest", "elements": [{"name": "guest", "display_name": "Guest", "type": "text", "max_length": 50}]});
    let (url, calls) = integration(&s, |u| [trip(u, false), guest], reply);
    at.set(url.clone()).unwrap();

    let hook = admin.raw("POST", "/hooks/incoming", Some(json!({"channel_id": channel.id}))).unwrap();
    let hook = hook["id"].as_str().unwrap();
    let _gone = Undo("a webhook", || admin.raw("DELETE", &format!("/hooks/incoming/{hook}"), None).map(drop).map_err(|e| e.to_string()));
    let mut d = Device::new(&s.url, &me.c);
    d.open(&channel.id);
    let card = json!({"attachments": [{"text": "Where to?", "actions": [
        {"id": "plan", "name": "Plan a trip", "type": "button", "integration": {"url": format!("{url}/open"), "context": {"from": "card"}}},
        {"id": "pick", "name": "Pick one", "type": "select", "options": [{"text": "First", "value": "1"}, {"text": "Second", "value": "2"}], "integration": {"url": format!("{url}/picked"), "context": {}}},
    ]}]});
    assert_eq!(outsider(&format!("{}/hooks/{hook}", s.url), Some(card)), 200);
    let one = std::slice::from_mut;
    until(one(&mut d), "bot message", |d| d[0].app.posts.iter().any(|p| p.kind == "slack_attachment"));
    crate::testserver::device::rest(one(&mut d), 1.0);

    d.click("Pick one");
    d.click("Second");
    let picked = asked(&mut d, &calls, "/picked");
    assert_eq!((&picked["context"]["selected_option"], &picked["user_id"]), (&json!("2"), &json!(me.id)));
    d.click("Plan a trip");
    let body = asked(&mut d, &calls, "/open");
    assert_eq!((&body["context"]["from"], &body["channel_id"], &body["team_id"]), (&json!("card"), &json!(channel.id), &json!(team)));
    titled(&mut d, "Trip");
    fill(&mut d, &[("code", text("hunter2"))]);

    // a choice in a field that says so: the form is asked for again, without the password
    d.click("North");
    let body = asked(&mut d, &calls, "/form");
    assert_eq!((&body["type"], &body["callback_id"], &body["state"], &body["submission"]), (&json!("refresh"), &json!("trip"), &json!("s1"), &json!({"region": "n", "selected_field": "region"})));
    until(one(&mut d), "changed form", |d| d[0].app.interact.open.as_ref().is_some_and(|o| o.req.form.fields.iter().any(|f| f.name == "skis")));
    let value = |d: &mut Device, name: &str| form_on(d).req.form.fields.iter().find(|f| f.name == name).unwrap().value.clone();
    assert_eq!((value(&mut d, "code"), value(&mut d, "region")), (text("hunter2"), chosen(&["n"])));

    d.click("Choose");
    let body = asked(&mut d, &calls, "/cities");
    assert_eq!((&body["type"], &body["submission"]), (&json!("dialog_lookup"), &json!({"region": "n", "skis": false, "query": "", "selected_field": "city"})));
    until(one(&mut d), "choices", |d| d[0].app.interact.looking.is_none());
    d.click("Oslo");
    assert_eq!(value(&mut d, "city"), chosen(&["osl"]));

    // a second form above it; when that is sent, the first one is asked for again, with nothing of what was entered
    submit(&mut d, "Add guest");
    let body = asked(&mut d, &calls, "/second");
    assert_eq!((&body["type"], &body["context"], &body["channel_id"], &body["team_id"]), (&json!("dialog_action"), &json!({"k": "v"}), &json!(channel.id), &json!(team)));
    titled(&mut d, "Guest");
    fill(&mut d, &[("guest", text("Ann"))]);
    submit(&mut d, "Submit");
    assert_eq!(asked(&mut d, &calls, "/submit")["submission"], json!({"guest": "Ann"}));
    titled(&mut d, "Trip");
    let body = asked(&mut d, &calls, "/form");
    assert_eq!((&body["type"], &body["submission"]), (&json!("refresh"), &json!({})));
    until(one(&mut d), "first form again", |d| d[0].app.interact.open.as_ref().is_some_and(|o| o.asked.is_none()));
    assert_eq!((value(&mut d, "code"), value(&mut d, "city")), (text("hunter2"), chosen(&["osl"])));

    submit(&mut d, "Cancel");
    let body = asked(&mut d, &calls, "/submit");
    assert_eq!((&body["cancelled"], &body["callback_id"], &body["submission"]), (&json!(true), &json!("trip"), &json!({})));
    assert!(d.app.interact.open.is_none() && !body.to_string().contains("hunter2"));
}

/// Slash commands and webhooks as people in the channel see them.
#[test]
#[ignore = "needs the local test server"]
fn commands_and_webhooks_show_in_the_channel() {
    let Some(s) = Server::get() else { return };
    let _one = global();
    let (admin, alice, bob, me) = (s.login("admin"), s.login("alice"), s.login("bob"), person(&s));
    let _undo = set(&admin, "ServiceSettings.AllowedUntrustedInternalConnections", MAIL_HOST);
    let _names = set(&admin, "ServiceSettings.EnablePostUsernameOverride", "true");
    let (team, channel) = room(&alice, &bob);
    me.c.join_channel(&channel.id).unwrap();
    let reply = |path: &str, body: &Value| match path {
        "/said" => json!({"text": format!("heard {}", body["text"].as_str().unwrap_or(""))}),
        _ if body["text"] == "loud" => json!({"response_type": "in_channel", "text": "for everyone"}),
        _ => json!({"response_type": "ephemeral", "text": "just for you"}),
    };
    let (url, calls) = integration(&s, |_| [json!({}), json!({})], reply);
    let word = unique();
    let made = admin.raw("POST", "/commands", Some(json!({"team_id": team, "trigger": word, "method": "P", "url": format!("{url}/run"), "auto_complete": true, "auto_complete_hint": "[how]", "auto_complete_desc": "Says it"}))).unwrap();
    let _gone = Undo("a slash command", || admin.raw("DELETE", &format!("/commands/{}", made["id"].as_str().unwrap()), None).map(drop).map_err(|e| e.to_string()));

    let mut d = [Device::new(&s.url, &me.c), Device::new(&s.url, &bob)];
    d.iter_mut().for_each(|d| d.open(&channel.id));
    let run = |d: &mut [Device; 2], text: &str| {
        d[0].app.draft = text.into();
        d[0].enter(false);
    };
    let has = |d: &Device, text: &str| d.app.posts.iter().any(|p| p.message == text);
    // offered while it is typed, with its hint and what it does
    until(&mut d, "the command in the list", |d| !d[0].app.cmdst.suggest(&word).is_empty());
    let offered = format!("{:?}", d[0].app.cmdst.suggest(&word));
    assert!(offered.contains("[how]") && offered.contains("Says it"), "{offered}");

    run(&mut d, &format!("/{word} softly"));
    let body = asked(&mut d[0], &calls, "/run");
    assert_eq!((&body["text"], &body["channel_id"], &body["user_name"], &body["command"]), (&json!("softly"), &json!(channel.id), &json!(me.name), &json!(format!("/{word}"))));
    crate::testserver::device::shown(&mut d, 0, "just for you");
    assert_eq!((d[0].app.cmdst.notes.len(), d[0].app.draft.as_str()), (1, ""));
    run(&mut d, &format!("/{word} loud"));
    until(&mut d, "the answer for all", |d| d.iter().all(|d| has(d, "for everyone")));
    assert!(d[1].app.cmdst.notes.is_empty() && !has(&d[1], "just for you"), "a private answer reached another person");

    // the server's own commands, and one that does not exist: the text comes back
    run(&mut d, "/me waves");
    until(&mut d, "the /me message", |d| d.iter().all(|d| d.app.posts.iter().any(|p| p.kind == "me" && p.message.contains("waves"))));
    run(&mut d, "/shrug so");
    until(&mut d, "the shrug", |d| d[1].app.posts.iter().any(|p| p.message.starts_with("so ") && p.message.contains("ツ")));
    let none = format!("/{word}x hello");
    run(&mut d, &none);
    until(&mut d, "the text back", |d| d[0].app.draft == none);
    assert!(!has(&d[0], &none) && !has(&d[1], &none));
    d[0].app.draft.clear();

    // a webhook in, under its own name; and one out, whose answer is posted
    let hook = admin.raw("POST", "/hooks/incoming", Some(json!({"channel_id": channel.id}))).unwrap();
    let hook = hook["id"].as_str().unwrap();
    let _gone_in = Undo("a webhook", || admin.raw("DELETE", &format!("/hooks/incoming/{hook}"), None).map(drop).map_err(|e| e.to_string()));
    assert_eq!(outsider(&format!("{}/hooks/{hook}", s.url), Some(json!({"text": "the build is **green**", "username": "Builder"}))), 200);
    until(&mut d, "the webhook's message", |d| d.iter().all(|d| has(d, "the build is **green**")));
    crate::testserver::device::shown(&mut d, 1, "Builder");
    let out = admin.raw("POST", "/hooks/outgoing", Some(json!({"team_id": team, "channel_id": channel.id, "display_name": "test", "trigger_words": [word], "callback_urls": [format!("{url}/said")], "content_type": "application/json"}))).unwrap();
    let _gone_out = Undo("a webhook", || admin.raw("DELETE", &format!("/hooks/outgoing/{}", out["id"].as_str().unwrap()), None).map(drop).map_err(|e| e.to_string()));
    run(&mut d, &format!("{word} hello out there"));
    until(&mut d, "the outgoing webhook's answer", |d| d.iter().all(|d| has(d, &format!("heard {word} hello out there"))));
}
