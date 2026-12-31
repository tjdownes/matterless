// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

#[test]
fn name_lookups_are_bounded() {
    let (mut asked, mut pending) = (HashSet::new(), Vec::new());
    assert!(admit_lookup(&mut asked, &mut pending, "a"));
    assert!(!admit_lookup(&mut asked, &mut pending, "a"), "asked once");
    for i in 0..5000 {
        admit_lookup(&mut asked, &mut pending, &format!("u{i}"));
    }
    assert_eq!(pending.len(), LOOKUP_PENDING, "waiting ids are capped");
    assert!(!asked.contains("u1500"), "an id that was not admitted is not marked asked");
    pending.clear();
    for i in 0..LOOKUP_ASKED + 10 {
        admit_lookup(&mut asked, &mut pending, &format!("v{i}"));
        pending.clear();
    }
    assert!(asked.len() <= LOOKUP_ASKED, "the asked set is emptied when full");
    assert_eq!(vec![0u8; 450].chunks(LOOKUP_BATCH).count(), 3);
}

use super::*;

#[test]
fn the_gate_sees_the_marker_and_the_attempt_events() {
    // the marker must be let through while signed out, or no sign-in can complete (review 2)
    assert_eq!(ev_kind(&Evt::Attempt(4)), boot::Ev::Attempt(4));
    assert_eq!(ev_kind(&Evt::Stored(Ok(None))), boot::Ev::Stored);
    assert_eq!(ev_kind(&Evt::Update { manual: false, result: Err(String::new()) }), boot::Ev::Always);
    assert_eq!(ev_kind(&Evt::Err(String::new())), boot::Ev::Attempted);
    assert_eq!(ev_kind(&Evt::ResumeFailed { url: String::new(), error: String::new(), expired: false, pat: false, unreachable: false }), boot::Ev::Attempted);
    assert_eq!(ev_kind(&Evt::DialogAnswer(1, Err(String::new()))), boot::Ev::Other);
}

#[test]
fn boot_host_is_the_bare_host() {
    assert_eq!(boot_host(" https://chat.example.com/team "), "chat.example.com");
    assert_eq!(boot_host("localhost:8065"), "localhost:8065");
}

#[test]
fn filter_is_case_insensitive_and_prefix_first() {
    let l: Vec<String> = ["off-topic", "Design-review", "desktop", "ops"].map(String::from).into();
    assert_eq!(filter(&l, "", 10), [0, 1, 2, 3]);
    assert_eq!(filter(&l, "DES", 10), [1, 2]);
    assert_eq!(filter(&l, "o", 2), [0, 3]); // prefixes (off-topic, ops) before substrings
    assert!(filter(&l, "zzz", 10).is_empty());
}

#[test]
fn a_message_is_kept_as_the_server_stores_it_and_cleaned_only_to_show() {
    let raw = "שלום\u{200F} world \u{202E}evil\u{200B}";
    let p: Post = serde_json::from_value(serde_json::json!({"id": "p", "user_id": "u", "channel_id": "c", "message": raw})).unwrap();
    assert_eq!(p.message, raw); // edit, copy and search see the stored text, so an edit cannot change text the user did not touch
    let shown = text::clean(&p.message);
    assert_eq!(shown, "שלום\u{200F} world evil\u{200B}"); // marks for scripts stay, the override goes
    assert_eq!(markdown::prepare("שלום\u{200F} *x*", &markdown::Known::default()), "שלום\u{200F} *x*");
    // names are strict
    let me: Me = serde_json::from_value(serde_json::json!({"id": "u", "username": "ad\u{200F}min\u{200D}"})).unwrap();
    assert_eq!(me.username, "admin");
}

/// Needs a color emoji font on the computer: with eframe's system font lookup an emoji must reach egui's glyph atlas with colour in it.
/// (If this machine has no color emoji font the check cannot pass, so it is reported and skipped rather than failed.)
#[test]
fn emoji_are_drawn_in_colour_through_the_system_font_lookup() {
    let ctx = egui::Context::default();
    ctx.set_fonts(font_definitions());
    ctx.add_font_provider(std::sync::Arc::new(egui_system_font_provider::SystemFontProvider::new()));
    let mut coloured = 0;
    for _ in 0..3 {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.label(RichText::new("hi 😄 🎉 👍").size(32.0));
            // a skin tone (and one inside a joined sequence) is one glyph, not a figure followed by a colour swatch
            let width = |s: &str| ui.painter().layout_no_wrap(s.into(), egui::FontId::proportional(32.0), Color32::WHITE).size().x;
            if std::path::Path::new("/System/Library/Fonts/Apple Color Emoji.ttc").exists() {
                for (toned, plain) in [("👍🏽", "👍"), ("👩🏽\u{200D}⚕\u{FE0F}", "👍")] {
                    assert!(width(toned) < width(plain) * 1.5, "{toned}: {} against {}", width(toned), width(plain));
                }
            }
        });
        for deltas in out.textures_delta.set.values() {
            for d in deltas {
                let egui::ImageData::Color(img) = &d.image;
                coloured += img
                        .pixels()
                        .iter()
                        .filter(|p| {
                            let [r, g, b, a] = p.to_array();
                            a > 20 && (r.abs_diff(g) > 12 || g.abs_diff(b) > 12 || r.abs_diff(b) > 12)
                        })
                        .count();
            }
        }
        out.textures_delta.clear(); // we are not a renderer: nothing to upload
    }
    if coloured == 0 && !std::path::Path::new("/System/Library/Fonts/Apple Color Emoji.ttc").exists() {
        eprintln!("no system colour emoji font found: skipped");
        return;
    }
    assert!(coloured > 500, "expected colour pixels from the emoji, got {coloured}");
}

#[test]
fn upload_names_are_only_the_last_path_part() {
    assert_eq!(upload_name(std::path::Path::new("/a/b/report.pdf")), "report.pdf");
    assert_eq!(upload_name(std::path::Path::new("/")), "file");
    assert_eq!(upload_name(std::path::Path::new("")), "file");
    assert_eq!(upload_name(std::path::Path::new("../..")), "file");
}

#[test]
fn a_notification_click_only_counts_for_the_same_account() {
    assert!(click_applies("u1", "u1"));
    assert!(!click_applies("u1", "u2"));
    assert!(!click_applies("u1", "")); // signed out
    assert!(!click_applies("", ""));
}

#[test]
fn stepping_between_channels_wraps_and_can_skip_to_unread() {
    let ids: Vec<(String, bool)> = [("a", false), ("b", true), ("c", false), ("d", true)].iter().map(|(i, u)| (i.to_string(), *u)).collect();
    assert_eq!(step_target(&ids, Some("a"), true, false).as_deref(), Some("b"));
    assert_eq!(step_target(&ids, Some("d"), true, false).as_deref(), Some("a")); // wraps
    assert_eq!(step_target(&ids, Some("a"), false, false).as_deref(), Some("d"));
    assert_eq!(step_target(&ids, Some("b"), true, true).as_deref(), Some("d")); // next unread
    assert_eq!(step_target(&ids, Some("b"), false, true).as_deref(), Some("d")); // wraps back to the only other unread
    assert_eq!(step_target(&ids, None, true, false).as_deref(), Some("a"));
    assert_eq!(step_target(&ids, None, false, false).as_deref(), Some("d"));
    assert_eq!(step_target(&ids, Some("zzz"), true, false).as_deref(), Some("a")); // current not in the list
    assert_eq!(step_target(&[], Some("a"), true, false), None);
    assert_eq!(step_target(&ids[..1], Some("a"), true, false), None); // nowhere else to go
    assert_eq!(step_target(&ids[..1], Some("a"), true, true), None);
}

#[test]
fn typing_line_names_one_two_or_several() {
    assert_eq!(typing_line(&[]), "");
    assert_eq!(typing_line(&["al"]), "al is typing…");
    assert_eq!(typing_line(&["al", "bo"]), "al and bo are typing…");
    assert_eq!(typing_line(&["al", "bo", "cy"]), "Several people are typing…");
}

#[test]
fn the_last_team_and_channel_come_back_when_they_still_exist() {
    let team = |id: &str| Team { id: id.into(), display_name: id.into(), name: id.into(), delete_at: 0, last_team_icon_update: 0 };
    let teams = [team("t1"), team("t2")];
    assert_eq!(pick_team("t2", &teams), 1);
    assert_eq!(pick_team("gone", &teams), 0);
    assert_eq!(pick_team("", &teams), 0);
    let chan = |id: &str, name: &str, kind: &str| Channel { id: id.into(), display_name: name.into(), name: name.into(), kind: kind.into(), purpose: String::new(), header: String::new(), total_msg_count: 0, last_post_at: 0, delete_at: 0, team_id: String::new() };
    let list = [chan("c1", "general", "O"), chan("c2", "town-square", "O"), chan("c3", "secret", "P")];
    assert_eq!(pick_channel(Some("c3"), &list).as_deref(), Some("c3"));
    assert_eq!(pick_channel(Some("gone"), &list).as_deref(), Some("c2")); // the default channel
    assert_eq!(pick_channel(None, &list).as_deref(), Some("c2"));
    assert_eq!(pick_channel(None, &list[..1]), None);
    assert_eq!(pick_channel(None, &[]), None);
    assert_eq!(remembered_id("abc123"), "abc123");
    assert_eq!(remembered_id("../x"), "");
}

fn burn_app() -> App {
    let mut app = demo::app(&egui::Context::default(), "main");
    (app.me, *app.channels) = (Some(demo::me()), demo::channels());
    app.logged_in = true;
    app
}

fn burn_post(id: &str, user: &str, text: &str) -> Post {
    serde_json::from_value(serde_json::json!({"id": id, "user_id": user, "channel_id": "c-engineering", "message": text, "type": "burn_on_read", "metadata": {"files": [{"id": "f-1", "name": "a.png"}], "expire_at": 5}})).unwrap()
}

#[test]
fn a_burn_post_is_sealed_on_every_ingest_path_unless_it_is_open_here() {
    let mut app = burn_app();
    let mut evs = vec![
        Evt::Posts("c".into(), vec![burn_post("a", "u-ann", "secret")]),
        Evt::Older("c".into(), "b".into(), vec![burn_post("a", "u-ann", "secret")]),
        Evt::Around { channel: "c".into(), post: "a".into(), result: Ok((vec![burn_post("a", "u-ann", "secret")], false)) },
        Evt::Newer { channel: "c".into(), after: "b".into(), result: Ok(vec![burn_post("a", "u-ann", "secret")]) },
        Evt::ThreadPage { root: "r".into(), from: None, result: Ok(vec![burn_post("a", "u-ann", "secret")]) },
        Evt::PostedLive(burn_post("a", "u-ann", "secret"), "O".into()),
        Evt::Posted(burn_post("a", "u-ann", "secret"), 1),
        Evt::Resolved { post: "a".into(), result: Ok(burn_post("a", "u-ann", "secret")) },
        Evt::PostEdited(burn_post("a", "u-ann", "secret")),
        Evt::SearchResults { team: "t".into(), terms: String::new(), all: false, page: 0, result: Ok((vec![burn_post("a", "u-ann", "secret")], false)) },
        Evt::PinnedList { channel: "c".into(), result: Ok(vec![burn_post("a", "u-ann", "secret")]) },
        Evt::SavedList { team: "t".into(), page: 0, result: Ok(vec![burn_post("a", "u-ann", "secret")]) },
        Evt::ThreadPosts("r".into(), 1, crate::api::ThreadFetch { posts: vec![burn_post("a", "u-ann", "secret")], ..Default::default() }),
    ];
    let text = |e: &Evt| match e {
        Evt::Posts(_, v) | Evt::Older(_, _, v) | Evt::Around { result: Ok((v, _)), .. } | Evt::Newer { result: Ok(v), .. } | Evt::ThreadPage { result: Ok(v), .. } => (v[0].message.clone(), v[0].metadata.files.len()),
        Evt::PostedLive(p, _) | Evt::PostEdited(p) | Evt::Posted(p, _) | Evt::Resolved { result: Ok(p), .. } => (p.message.clone(), p.metadata.files.len()),
        Evt::SearchResults { result: Ok((v, _)), .. } | Evt::PinnedList { result: Ok(v), .. } | Evt::SavedList { result: Ok(v), .. } => (v[0].message.clone(), v[0].metadata.files.len()),
        Evt::ThreadPosts(_, _, f) => (f.posts[0].message.clone(), f.posts[0].metadata.files.len()),
        _ => unreachable!(),
    };
    for e in &mut evs {
        app.seal_event(e);
        assert_eq!(text(e), (String::new(), 0));
    }
    // open here: kept; burned this session: not listed again
    app.burn.burns.insert("a".into(), priority::Deadline::after_ms(60_000));
    let mut e = Evt::Posts("c".into(), vec![burn_post("a", "u-ann", "secret")]);
    app.seal_event(&mut e);
    assert_eq!(text(&e).0, "secret");
    app.burn.burned.insert("a".into());
    let mut e = Evt::Posts("c".into(), vec![burn_post("a", "u-ann", "secret")]);
    app.seal_event(&mut e);
    assert!(matches!(e, Evt::Posts(_, v) if v.is_empty()));
}

#[test]
fn burn_now_asks_first_and_burns_only_on_purpose() {
    use egui::Key::{Enter, Escape, Space, Tab};
    // (the keys after the click, is the message still in the list, does it burn, is the question still open)
    for (keys, listed, burns, open) in [
        (vec![], true, false, true),
        (vec![Enter], true, false, true),
        (vec![Space], true, false, true),
        (vec![Escape], true, false, false),
        (vec![Tab, Tab, Enter], true, false, false), // Close, Cancel
        (vec![Tab, Tab, Tab, Enter], true, true, false),
        (vec![Tab, Tab, Tab, Enter], false, true, false), // never a deletion instead
    ] {
        let mut app = burn_app();
        let (tx, sent) = channel();
        app.tx = tx;
        app.burn.burns.insert("a".into(), priority::Deadline::after_ms(60_000));
        app.posts = vec![burn_post("a", "u-ann", "secret")];
        let mut fa = FrameActs::default();
        fa.actions.push(post_view::PostAction { burn: Some("a".into()), ..Default::default() });
        app.apply_post_actions(&mut fa);
        if !listed {
            app.posts.clear();
        }
        let ctx = app.ctx.clone();
        ctx.enable_accesskit();
        let mut frame = |key: Option<egui::Key>| {
            let events = key.into_iter().flat_map(|key| [true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() })).collect();
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| app.show_post_confirm(ui));
            out.textures_delta.clear();
            format!("{:?}", out.platform_output.accesskit_update)
        };
        let shown = (0..3).map(|_| frame(None)).last().unwrap();
        assert!(shown.contains("Burn this message now?") && shown.contains("cannot be undone") && !shown.contains("secret"));
        for k in &keys {
            frame(Some(*k));
            frame(None);
        }
        let sent: Vec<Cmd> = sent.try_iter().collect();
        assert!(!sent.iter().any(|c| matches!(c, Cmd::DeletePost(_))));
        assert_eq!(sent.iter().filter(|c| matches!(c, Cmd::Burn(id) if id == "a")).count(), usize::from(burns), "{keys:?}");
        assert_eq!(app.edit.confirm.is_some(), open, "{keys:?}");
        // its time runs out while the question is open
        app.drop_post("a".into(), String::new());
        assert!(app.edit.confirm.is_none());
    }
}

#[test]
fn dropping_a_burn_post_clears_the_viewer_the_player_and_the_caches() {
    let mut app = burn_app();
    app.burn.burns.insert("a".into(), priority::Deadline::after_ms(60_000));
    app.posts = vec![burn_post("a", "u-ann", "secret")];
    let file = app.posts[0].metadata.files[0].clone();
    app.media.viewer = Some(file.clone());
    app.media.player = Some(player::Player::new(&file));
    app.pics.files.insert("f-1".into(), PicState::Missing);
    app.prepared.borrow_mut().insert("a".into(), post_view::Prepared { text: String::new(), known_gen: 0, out: String::new(), spots: Vec::new(), images: Vec::new(), videos: Vec::new() });
    let ctx = app.ctx.clone();
    app.links.ask = Some(("secret.example".into(), "https://b.example/".into()));
    assert!(latex::scrubbed_by(&ctx, || app.drop_post("a".into(), String::new())));
    assert!(app.links.ask.is_none(), "the question quotes the message");
    app.links.ask = Some((linkguard::COMMAND_ASK.into(), "https://b.example/".into()));
    app.jump = permalink::elsewhere(&[store::Profile { server: "https://b.test".into(), ..Default::default() }], "https://b.test/t/pl/abc").map(permalink::Jump::Elsewhere);
    assert!(app.jump.is_some());
    app.scrub_burn(&burn_post("a", "u-ann", "secret"));
    assert!(app.links.ask.take().is_some() && app.jump.is_none());
    assert!(app.posts.is_empty() && app.media.viewer.is_none() && app.media.player.is_none());
    assert!(!app.pics.files.contains_key("f-1") && app.prepared.borrow().is_empty());
    assert!(app.burn.burned.contains("a") && !app.burn.burns.contains_key("a"));
    assert!(app.announce.1.starts_with("Message burned"));
    // the formulas also go for any other message that is deleted or changed, and with the switch
    assert!(latex::scrubbed_by(&ctx, || app.drop_post("another".into(), String::new())));
    assert!(latex::scrubbed_by(&ctx, || app.on_edited(burn_post("b", "u-ann", "x"))));
    assert!(!latex::scrubbed_by(&ctx, || { let same = app.settings.clone(); app.latex_switched(&same) }));
    app.prepared.borrow_mut().insert("c".into(), post_view::Prepared { text: String::new(), known_gen: 0, out: String::new(), spots: Vec::new(), images: Vec::new(), videos: Vec::new() });
    let before = app.settings.clone();
    app.settings.show_latex = Some(!before.latex_on());
    assert!(latex::scrubbed_by(&ctx, || app.latex_switched(&before)) && app.prepared.borrow().is_empty());
    // a second drop (the live echo) announces nothing new
    app.announce = Default::default();
    app.drop_post("a".into(), String::new());
    assert!(app.announce.1.is_empty());
    // a plain message that is deleted: its video goes too
    let (tx, sent) = channel();
    app.tx = tx;
    app.posts = vec![Post { kind: String::new(), ..burn_post("d", "u-ann", "x") }];
    app.drop_post("d".into(), String::new());
    assert!(sent.try_iter().any(|c| matches!(c, Cmd::ForgetVideos(ids) if ids == ["f-1"])));
}

#[test]
fn a_picture_that_arrives_after_its_message_burned_is_dropped() {
    let ctx = egui::Context::default();
    // on the screen, while another channel is open, or on the screen in a page that was read after the deadline
    for (here, reload) in [(true, false), (false, false), (true, true)] {
        let mut app = burn_app();
        let (tx, sent) = channel();
        app.tx = tx;
        app.posts = vec![burn_post("a", "u-ann", "")];
        let p = Post { metadata: api::Metadata { files: ["still", "gif", "video"].map(|id| api::FileInfo { id: id.into(), ..Default::default() }).into(), expire_at: 5, ..Default::default() }, ..burn_post("a", "u-ann", "secret") };
        app.caps.burn_secs = 60;
        app.on_revealed(Box::new(p), None);
        assert!(app.burn.burns.contains_key("a") && app.burn.opened.borrow()["a"].message.is_empty());
        let rgba = || media::Rgba { width: 1, height: 1, data: vec![9; 4] };
        let arrive = |app: &mut App| {
            app.on_picture(Key::Picture("still".into()), Ok(rgba()));
            app.on_animation("gif".into(), Ok(media::Animation { frames: vec![(rgba(), 50), (rgba(), 50)] }));
            app.on_video_length("video".into(), 9);
            app.on_picture(Key::Video("video".into()), Ok(rgba()));
            ["still", "gif", "video"].iter().filter(|id| app.pics.files.contains_key(**id)).count() + app.pics.video_len.len()
        };
        let ask = |app: &mut App| ["still", "gif", "video"].iter().for_each(|id| drop(app.pics.files.insert(id.to_string(), PicState::Loading)));
        ask(&mut app);
        assert_eq!(arrive(&mut app), 4);
        assert!(matches!((&app.pics.files["still"], &app.pics.files["gif"]), (PicState::Ready(_), PicState::Animated(_))));
        ask(&mut app);
        if !here {
            app.posts.clear();
        }
        app.burn.burns.insert("a".into(), priority::Deadline::after_ms(0));
        if reload {
            let mut e = Evt::Posts("c-engineering".into(), app.posts.clone());
            app.seal_event(&mut e);
            let Evt::Posts(_, page) = e else { unreachable!() };
            assert!(page[0].metadata.files.is_empty());
            app.posts = page;
        }
        app.sweep_burns(&ctx);
        assert!(app.burn.burned.contains("a") && app.burn.opened.borrow().is_empty());
        assert_eq!(app.announce.1.is_empty(), !here);
        assert!(sent.try_iter().any(|c| matches!(c, Cmd::ForgetVideos(ids) if ids == ["gif", "still", "video"])), "the worker keeps no video either");
        assert_eq!(arrive(&mut app), 0, "here: {here}, reload: {reload}");
    }
}

/// I never open my own message, so nothing but its arrival tells what to forget.
#[test]
fn my_own_message_that_burns_while_another_channel_is_open_is_cleaned_up() {
    let mut app = burn_app();
    let (tx, sent) = channel();
    app.tx = tx;
    let me = app.my_id().to_string();
    let mut post = burn_post("a", &me, "secret");
    post.metadata.files[0].name = "secret.png".into();
    post.metadata.embeds = vec![
        embeds::Embed::Card { site: "secret".into(), title: "secret".into(), text: "secret".into(), url: Some("https://a.example/".into()), image: None },
        embeds::Embed::Quote { user: "u".into(), channel: "c".into(), text: "secret".into(), bot: Default::default() },
    ];
    post.props.cards = serde_json::from_value::<Post>(serde_json::json!({"id": "x", "user_id": "u", "channel_id": "c", "message": "", "props": {"attachments": [{"text": "secret"}]}})).unwrap().props.cards;
    assert!(format!("{:?}", post.props).contains("secret"));
    let mut e = Evt::Posts("c-engineering".into(), vec![post.clone()]);
    app.seal_event(&mut e);
    let Evt::Posts(_, page) = e else { unreachable!() };
    assert_eq!(page[0].message, "secret");
    app.posts = page;
    app.pics.files.insert("f-1".into(), PicState::Loading);
    app.forget_history(); // another channel is opened
    let note = format!("{:?}", app.burn.opened.borrow()["a"]);
    assert!(!note.contains("secret") && note.contains("f-1") && note.contains("https://a.example/"), "{note}");
    app.drop_post("a".into(), String::new());
    app.on_picture(Key::Picture("f-1".into()), Ok(media::Rgba { width: 1, height: 1, data: vec![9; 4] }));
    assert!(!app.pics.files.contains_key("f-1") && app.burn.burned.contains("a") && app.burn.opened.borrow().is_empty());
    assert!(sent.try_iter().any(|c| matches!(c, Cmd::ForgetVideos(ids) if ids == ["f-1"])));
    // a late event about it notes nothing, and the notes are bounded
    app.note_burn_files(&burn_post("a", &me, "secret"));
    assert!(app.burn.opened.borrow().is_empty());
    (0..OWN_BURNS_MAX + 9).for_each(|n| app.note_burn_files(&burn_post(&format!("b{n}"), &me, "")));
    assert_eq!(app.burn.opened.borrow().len(), OWN_BURNS_MAX);
}

/// After a real frame drew it: nothing of a burned message is left in any cache, and what other messages keep stays (unless a disguised
/// link is watched, whose owner is not known).
#[test]
fn nothing_of_a_burned_message_is_left_in_the_caches() {
    for disguised in [false, true] {
        let mut app = burn_app();
        let ctx = app.ctx.clone();
        let link = if disguised { "[bank-sesame.com](https://evil-sesame.test)" } else { "" };
        app.burn.burns.insert("a".into(), priority::Deadline::after_ms(60_000));
        app.posts = vec![burn_post("a", "u-ann", &format!("**sesame** {link}\n```rust\nlet sesame = 1;\n```")), burn_post("b", "u-ann", "**other**")];
        app.posts[1].kind = String::new();
        let frame = |app: &mut App| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 700.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                let posts = app.posts.clone();
                let v = view_of!(app, false, true, None);
                for p in &posts {
                    post_view::markdown_body(ui, &p.id, &p.message, &[], &v);
                }
            });
            out.textures_delta.clear();
            format!("{:?}", out.shapes).contains("sesame")
        };
        assert!(frame(&mut app));
        let coloured = |ctx: &egui::Context| ctx.memory(|m| format!("{:?}", m.caches));
        assert_eq!((app.prepared.borrow().len(), app.links.guard.borrow().len()), (2, usize::from(disguised)));
        assert_ne!(coloured(&ctx), format!("{:?}", egui::cache::CacheStorage::default()), "the code block is cached");
        app.drop_post("a".into(), String::new());
        assert!(app.posts.iter().all(|p| p.id == "b") && app.links.guard.borrow().is_empty());
        assert!(app.prepared.borrow().iter().all(|(k, p)| k != "a" && !p.text.contains("sesame") && !p.out.contains("sesame")));
        assert_eq!(app.prepared.borrow().contains_key("b"), !disguised);
        assert_eq!(coloured(&ctx), format!("{:?}", egui::cache::CacheStorage::default()));
        assert!(!frame(&mut app) && ctx.has_requested_repaint(), "the next frame comes at once and does not hold it");
    }
}

/// Files of a burn-on-read post are view only: Save and Open are refused (nothing reaches Downloads or the open folder).
#[test]
fn files_of_a_burn_post_cannot_be_saved_or_opened() {
    let mut app = burn_app();
    app.posts.push(burn_post("b", "u-ann", "x"));
    assert!(app.is_burn_file("f-1") && !app.is_burn_file("other"));
    for open in [false, true] {
        app.fl.note = None;
        app.file_action("f-1", "a.png", open);
        assert!(app.fl.note.is_some());
        app.fl.note = None;
        app.save_as("f-1", "a.png");
        assert!(app.fl.note.is_some(), "no save dialog either");
    }
    assert_eq!(files::OPEN_COPY_MAX_AGE, std::time::Duration::from_secs(3600));
}

/// Whatever asks for it, the thread that downloads hears that this one must stay off the disk.
#[test]
fn a_file_of_a_burn_post_is_played_as_one() {
    let mut app = burn_app();
    let (tx, sent) = channel();
    app.tx = tx;
    app.posts.push(burn_post("b", "u-ann", "x"));
    let ctx = app.ctx.clone();
    for (id, is) in [("f-1", true), ("other", false)] {
        app.play_media(&ctx, &api::FileInfo { id: id.into(), name: "a.mp4".into(), size: 1 << 25, ..Default::default() });
        assert!(sent.try_iter().any(|c| matches!(c, Cmd::PlayVideo { id: i, burn, .. } if i == id && burn == is)), "{id}");
    }
}

/// A file of a burn post that is not on screen (a Files-window row, a search hit) stays view only, because its id was recorded when the
/// post passed through the seal.
#[test]
fn a_burn_file_of_an_unloaded_post_stays_view_only() {
    let mut app = burn_app();
    assert!(!app.is_burn_file("f-1"));
    let mut ev = Evt::Posts("c".into(), vec![burn_post("a", "u-ann", "secret")]);
    app.seal_event(&mut ev);
    let Evt::Posts(_, v) = ev else { unreachable!() };
    assert!(v[0].metadata.files.is_empty(), "sealed: no file on the post");
    assert!(app.posts.is_empty() && app.is_burn_file("f-1"), "but the id is remembered");
    app.fl.note = None;
    app.file_action("f-1", "a.png", false);
    assert!(app.fl.note.is_some(), "Save is refused for an unknown post's burn file");
    app.burn.files.borrow_mut().clear();
    assert!(!app.is_burn_file("f-1"));
}

#[test]
fn the_author_hears_who_opened_the_post_and_when_everyone_did() {
    let mut app = burn_app();
    let me = app.my_id().to_string();
    app.posts = vec![burn_post("mine", &me, "x"), burn_post("theirs", "u-ann", "")];
    for id in ["mine", "theirs", "unknown"] {
        app.on_burn_read(id, &["u-bob".into()]);
        app.on_burn_read(id, &["u-bob".into(), "u-cy".into()]);
        app.on_burn_all_read(id, 9_000);
    }
    assert_eq!(app.posts[0].metadata.recipients, ["u-bob", "u-cy"]);
    assert_eq!(app.posts[0].metadata.expire_at, 9_000);
    assert!(app.posts[1].metadata.recipients.is_empty() && app.posts[1].metadata.expire_at == 5, "only my own posts have a reader list");
    // the events are admitted only while signed in (the same gate as every other live event)
    assert!(matches!(ev_kind(&Evt::BurnRead("p".into(), vec![])), boot::Ev::Other) && matches!(ev_kind(&Evt::BurnAllRead("p".into(), 1)), boot::Ev::Other));
}

#[test]
fn a_burn_send_answered_as_a_normal_post_warns_and_offers_delete() {
    let mut app = burn_app();
    let burn = priority::SendOpts { channel: "c-engineering".into(), burn: true, ..Default::default() };
    let plain: Post = serde_json::from_value(serde_json::json!({"id": "n1", "user_id": "u-tj", "channel_id": "c-engineering", "message": "secret"})).unwrap();
    app.send.in_flight.insert(7, burn.clone());
    app.events.send(Evt::Posted(plain, 7));
    app.drain();
    assert!(app.status.contains("did not apply burn-on-read"));
    assert_eq!(app.burn.unburned.as_ref().map(|(c, i)| (c.as_str(), i.as_str())), Some(("c-engineering", "n1")));
    // a later warning that is not about burning keeps the offer
    let urgent = priority::SendOpts { channel: "c-engineering".into(), prio: priority::Prio { level: priority::Level::Urgent, ..Default::default() }, ..Default::default() };
    app.send.in_flight.insert(9, urgent);
    app.events.send(Evt::Posted(serde_json::from_value(serde_json::json!({"id": "n3", "user_id": "u-tj", "channel_id": "c-engineering", "message": "x"})).unwrap(), 9));
    app.drain();
    assert!(app.status.contains("urgent") && app.burn.unburned.as_ref().is_some_and(|(_, i)| i == "n1"));
    // an honoured send says nothing
    app.status.clear();
    app.burn.unburned = None;
    app.send.in_flight.insert(8, burn);
    app.events.send(Evt::Posted(burn_post("n2", "u-tj", "x"), 8));
    app.drain();
    assert!(app.status.is_empty() && app.burn.unburned.is_none());
    // deleting the post clears the banner
    app.burn.unburned = Some(("c-engineering".into(), "n1".into()));
    app.drop_post("n1".into(), String::new());
    assert!(app.burn.unburned.is_none());
}

/// Row and section menus stay shut under any window; a closed conversation leaves the categories' rows too, and a message opens it again.
#[test]
fn menus_wait_for_windows_and_closed_conversations_hide_in_both_groupings() {
    let ctx = egui::Context::default();
    let mut app = demo::app(&ctx, "main");
    (app.me, *app.channels) = (Some(demo::me()), demo::channels());
    assert!(!app.menus_blocked());
    app.about = true;
    assert!(app.menus_blocked(), "the About window");
    app.about = false;
    app.rows.confirm_read = Some(("Channels".into(), vec![], 0));
    assert!(app.menus_blocked(), "the mark-as-read question");
    app.rows.confirm_read = None;
    app.open_my_profile();
    assert!(app.menus_blocked(), "the profile window");
    app.profile = Default::default();
    app.threads.open = true;
    assert!(app.menus_blocked(), "the threads list");
    app.threads.open = false;
    assert!(!app.menus_blocked());
    let dm = app.channels.iter().find(|c| c.kind == "D" && app.current.as_deref() != Some(c.id.as_str()) && !app.unread.contains_key(&c.id)).cloned().expect("a quiet DM in the demo");
    let shown = |a: &App| a.sidebar_lists().iter().flatten().any(|(_, c)| c.id == dm.id);
    assert!(shown(&app));
    app.close_conversation(&dm.id);
    assert!(!shown(&app) && app.dm_hidden(&dm), "closed: gone from the list (and from the categories' rows, which use the same test)");
    app.reopen_conversation(&dm.id);
    assert!(shown(&app));
    // "Filter by unread": the quiet DM goes, the open and the unread channels stay; off again, it is back
    app.unread_only = true;
    assert!(!shown(&app) && app.row_hidden(&dm));
    let others: Vec<String> = app.channels.iter().filter(|c| c.id != dm.id && c.kind != "D").map(|c| c.id.clone()).take(2).collect();
    let (open_id, unread_id) = (others[0].clone(), others[1].clone());
    app.current = Some(open_id.clone());
    app.unread.insert(unread_id.clone(), (1, 0));
    let kept = app.sidebar_lists().iter().flatten().map(|(_, c)| c.id.clone()).collect::<Vec<_>>();
    assert!(kept.contains(&unread_id) && kept.contains(&open_id), "the unread and the open channel stay");
    assert!(kept.iter().all(|id| app.unread.contains_key(id) || *id == open_id) && kept.len() < app.channels.len());
    // Alt+Up / Down still walks everything, and the filter is back afterwards
    let at = app.current.clone();
    app.step_channel(true, false);
    assert!(app.unread_only && app.current != at, "stepping moved on");
    app.open_channel(at.unwrap());
    // an empty filter says so (only once channels are loaded)
    app.unread.clear();
    assert!(app.sidebar_lists().iter().flatten().all(|(_, c)| Some(c.id.as_str()) == app.current.as_deref()));
    app.unread_only = false;
    assert!(shown(&app));
    // a message in a closed conversation asks for the reopen once
    app.close_conversation(&dm.id);
    let key = dm.name.split("__").nth(1).unwrap().to_string();
    let post: Post = serde_json::from_value(serde_json::json!({"id": "p1", "user_id": key, "channel_id": dm.id, "message": "hi", "create_at": 5})).unwrap();
    app.on_posted(post.clone(), None);
    let first = app.rows.pending(&key).expect("the reopen is waiting for its answer");
    assert!(!app.dm_hidden(&dm) || app.unread.contains_key(&dm.id));
    app.on_posted(post, None);
    assert_eq!(app.rows.pending(&key), Some(first), "a second message writes nothing more");
}

#[test]
fn a_webhook_post_is_tagged_and_a_hashtag_click_searches() {
    fn walk(s: &egui::Shape, out: &mut Vec<String>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
            _ => {}
        }
    }
    let ctx = egui::Context::default();
    let mut app = demo::app(&ctx, "main");
    let draw = |app: &mut App| {
        let mut text = vec![];
        for _ in 0..8 {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
            out.textures_delta.clear();
            text.clear();
            out.shapes.iter().for_each(|s| walk(&s.shape, &mut text));
        }
        text
    };
    draw(&mut app);
    let me = app.my_id().to_string();
    let hook: Post = serde_json::from_value(serde_json::json!({"id": "hook1", "user_id": me, "channel_id": demo::MAIN, "message": "build done", "create_at": i64::MAX / 2, "props": {"from_webhook": "true", "override_username": "Deploy hook"}})).unwrap();
    app.on_posted(hook, None);
    let text = draw(&mut app);
    assert!(text.iter().any(|t| t == " BOT ") && !text.iter().any(|t| t == "Deploy hook"), "tagged, but no override until the server allows it");
    app.caps.override_name = true;
    assert!(draw(&mut app).iter().any(|t| t == "Deploy hook"));
    ctx.begin_pass(Default::default());
    ctx.output_mut(|o| o.commands.push(egui::OutputCommand::OpenUrl(egui::OpenUrl::new_tab("ml-tag:release"))));
    app.guard_links(&ctx);
    ctx.end_pass().textures_delta.clear();
    assert_eq!(app.find.open.as_ref().map(|s| (s.query.as_str(), s.quiet)), Some(("#release", true)));
}

#[test]
fn a_long_webhook_name_cannot_push_the_bot_tag_out_of_a_narrow_panel() {
    fn walk(s: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect())),
            _ => {}
        }
    }
    let ctx = egui::Context::default();
    let mut app = demo::app(&ctx, "main");
    app.caps.override_name = true;
    let name = format!("{}{}end", "M".repeat(40), "\u{3000}".repeat(30));
    let post: Post = serde_json::from_value(serde_json::json!({"id": "h", "user_id": "u9", "channel_id": demo::MAIN, "message": "x", "create_at": 1_700_000_000_000i64, "props": {"from_webhook": "true", "override_username": name}})).unwrap();
    let mut text = vec![];
    for _ in 0..3 {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(380.0, 400.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            let view = view_of!(app, false, false, None);
            draw_post(ui, &post, false, &view, &mut vec![], false);
        });
        out.textures_delta.clear();
        text.clear();
        out.shapes.iter().for_each(|s| walk(&s.shape, &mut text));
    }
    let tag = text.iter().find(|t| t.0 == " BOT ").expect("the tag is drawn");
    assert!(tag.1.right() <= 380.0 && text.iter().all(|t| t.1.right() <= 381.0), "{text:?}");
    assert!(text.iter().any(|t| t.0.contains(':') && t.0.ends_with('M')), "the time is still shown: {text:?}");
}

#[test]
fn a_live_notice_is_shown_but_is_not_a_message() {
    let ctx = egui::Context::default();
    let mut app = demo::app(&ctx, "main");
    for _ in 0..8 {
        ctx.run_ui(Default::default(), |ui| app.main_ui(ui)).textures_delta.clear();
    }
    let (held, unread) = (app.posts.len(), app.unread.clone());
    assert_eq!(app.current.as_deref(), Some(demo::MAIN));
    let notice: Post = serde_json::from_value(serde_json::json!({"id": "sys1", "user_id": "u9", "channel_id": demo::MAIN, "message": "ann left the channel.", "type": "system_leave_channel", "create_at": i64::MAX})).unwrap();
    let (tx, sent) = std::sync::mpsc::channel();
    app.tx = tx;
    let reads = || sent.try_iter().filter(|c| matches!(c, Cmd::Read(ch) if ch == demo::MAIN)).count();
    app.on_posted(notice.clone(), None);
    app.on_posted(notice.clone(), None);
    assert_eq!((app.posts.len(), app.posts.last().map(|p| p.id.as_str())), (held + 1, Some("sys1")), "shown once");
    assert_eq!((app.unread.clone(), reads()), (unread, 0), "the server does not count a leave notice");
    let mut header = notice;
    (header.id, header.kind) = ("sys2".into(), "system_header_change".into());
    app.on_posted(header, None);
    assert_eq!(reads(), 1, "a header change counts on the server, so the open channel is marked read");
}

/// Every text of a demo frame `secs` into the run, with the pointer where given.
fn demo_texts(ctx: &egui::Context, app: &mut App, secs: f64, pointer: Option<egui::Pos2>) -> Vec<(String, egui::Pos2)> {
    fn walk(s: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos)),
            _ => {}
        }
    }
    let mut input = egui::RawInput { time: Some(secs), screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), ..Default::default() };
    input.events.extend(pointer.map(egui::Event::PointerMoved));
    let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
    out.textures_delta.clear();
    let mut text = vec![];
    out.shapes.iter().for_each(|s| walk(&s.shape, &mut text));
    text
}

#[test]
fn hovering_a_time_shows_the_full_date_and_the_join_switch_remeasures_the_rows() {
    let ctx = egui::Context::default();
    let mut app = demo::app(&ctx, "main");
    for i in 0..8 {
        demo_texts(&ctx, &mut app, f64::from(i) * 0.1, None);
    }
    let mine: Post = app.posts.last().unwrap().clone();
    let at = mine.create_at + 1;
    let notice: Post = serde_json::from_value(serde_json::json!({"id": "sys1", "user_id": "u9", "channel_id": demo::MAIN, "message": "zed left the channel.", "type": "system_leave_channel", "create_at": at, "props": {"username": "zed"}})).unwrap();
    app.on_posted(notice, None);
    let mut after = mine.clone();
    (after.id, after.create_at, after.message) = ("after".into(), at + 1, "after the notice".into());
    app.on_posted(after, None);
    let mut secs = 1.0;
    for _ in 0..6 {
        secs += 0.1;
        demo_texts(&ctx, &mut app, secs, None);
    }
    // the time of the notice, and the time in the header above the message after it: each shows the full date after the pointer rests
    let texts = demo_texts(&ctx, &mut app, secs, None);
    let y_of = |needle: &str| texts.iter().find(|t| t.0.contains(needle)).unwrap_or_else(|| panic!("{needle} is not drawn")).1.y;
    let time = settings::format_time(when(at).unwrap().time(), app.settings.is_12h(&app.lang));
    for row in [y_of("zed left"), y_of("after the notice") - 20.0] {
        let pos = texts.iter().filter(|t| t.0 == time).min_by_key(|t| (t.1.y - row).abs() as i32).expect("a time is drawn").1 + vec2(4.0, 4.0);
        demo_texts(&ctx, &mut app, secs, Some(egui::pos2(1.0, 1.0)));
        let mut shown = false;
        for n in 0..20 {
            secs += 0.2;
            // moved there once, then at rest (a repeated move event would count as movement)
            shown |= demo_texts(&ctx, &mut app, secs, (n == 0).then_some(pos)).iter().any(|t| t.0.contains("day, "));
        }
        assert!(shown, "no full date when the pointer rests at {pos:?}");
    }
    // join and leave messages off: the notice goes, and the row after it (grouped now) is measured again
    let tall = app.list.heights.height("after", || (0, 0.0));
    app.settings.hide_join_leave = true;
    for _ in 0..4 {
        secs += 0.1;
        demo_texts(&ctx, &mut app, secs, Some(egui::pos2(1.0, 1.0)));
    }
    assert!(!demo_texts(&ctx, &mut app, secs, None).iter().any(|t| t.0.contains("zed left")));
    let short = app.list.heights.height("after", || (0, 0.0));
    assert!(short < tall, "the row after the notice kept its old height: {tall} then {short}");
    // another zone: a day begins at another row, so every row is measured again
    app.list.heights.insert("out of view", 77.0);
    demo_texts(&ctx, &mut app, secs, None);
    assert_eq!(app.list.heights.get("out of view"), Some(77.0));
    app.me.as_mut().unwrap().timezone = serde_json::from_value(serde_json::json!({"useAutomaticTimezone": "false", "manualTimezone": "Pacific/Kiritimati"})).unwrap();
    demo_texts(&ctx, &mut app, secs, None);
    assert_eq!(app.list.heights.get("out of view"), None, "an old height was kept");
}

/// The whole window, as `MATTERLESS_DEMO` shows it, drawn headlessly: the sidebar's top row must clear the header's divider. A toy `Ui`
/// had passed while the real sidebar (where the About button's `put` moved the cursor up) drew the row on top of the divider.
#[test]
fn the_real_sidebar_top_row_clears_the_header_divider() {
    for labels in [false, true] {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        app.settings.top_labels = labels;
        for _ in 0..8 {
            crate::demo::frame(&mut app, vec![]);
        }
        assert!(app.logged_in && app.current.as_deref() == Some(demo::MAIN) && app.posts.len() >= 35, "the demo session did not come up");
        let (entry, rects): (f32, [egui::Rect; icons::TOPS.len()]) = ctx.data(|d| d.get_temp(icons::geom_id())).expect("the row was drawn");
        let side = 64.0; // the team rail's width: the sidebar starts there
        assert!(entry >= SIDEBAR_HEAD, "the cursor is {entry}, above the header's divider at {SIDEBAR_HEAD}");
        for (i, r) in rects.iter().enumerate() {
            assert!(r.top() >= SIDEBAR_HEAD + 8.0, "button {i} (top {}) is closer than 8 pt to the divider at {SIDEBAR_HEAD}", r.top());
            assert!(r.right() <= side + 260.0 - 8.0, "button {i} runs past the sidebar's right margin");
        }
        let (l, r) = (rects[0].left() - side, side + 260.0 - rects[icons::TOPS.len() - 1].right());
        assert!((l - r).abs() <= 1.0, "the icon group is not centred in the sidebar: left margin {l}, right margin {r}");
    }
}

/// Bold is a real weight (the font is variable), and a mention of me is highlighted, in what the viewer paints.
#[test]
fn bold_is_heavier_and_my_mention_is_highlighted() {
    let ctx = egui::Context::default();
    theme(&ctx);
    let mut md = egui_commonmark::CommonMarkCache::default();
    let mut widths = (0.0, 0.0);
    let mut painted = vec![];
    for _ in 0..2 {
        painted.clear();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let width = |ui: &egui::Ui, w: f32| egui::WidgetText::from(RichText::new("Heavier words").variation("wght", w)).into_galley(ui, None, f32::INFINITY, egui::TextStyle::Body).size().x;
            widths = (width(ui, 400.0), width(ui, 700.0));
            egui_commonmark::CommonMarkViewer::new().show(ui, &mut md, "plain **bold** [@tj](ml-me:tj) [@bob](ml-user:bob) [@Ann\\_lee](ml-me:ann_lee) [words](ml-me:tj) [@eve](ml-me:x)");
        });
        for s in &out.shapes {
            if let egui::Shape::Text(t) = &s.shape {
                let job = &t.galley.job;
                painted.extend(job.sections.iter().map(|x| (job.text[x.byte_range.start.0..x.byte_range.end.0].to_string(), x.format.coords.as_ref().len(), x.format.background)));
            }
        }
        out.textures_delta.clear();
    }
    assert!(widths.1 > widths.0, "the weight axis changes nothing: {widths:?}");
    let of = |t: &str| painted.iter().find(|p| p.0.trim() == t).unwrap_or_else(|| panic!("{t} not painted: {painted:?}"));
    assert!(of("bold").1 == 1 && of("plain").1 == 0);
    assert!(of("@tj").2 == settings::pal().warn_bg && of("@bob").2 == egui::Color32::TRANSPARENT);
    assert!(of("@Ann_lee").2 == settings::pal().warn_bg, "a name the parser splits is still one mention");
    assert!(of("words").2 == egui::Color32::TRANSPARENT && of("@eve").2 == egui::Color32::TRANSPARENT, "a hand-written link is not a mention");
}

/// An image in a message's text is offered, and nothing is asked for until the click.
#[test]
fn a_message_image_is_loaded_only_on_a_click() {
    let ctx = egui::Context::default();
    let mut app = demo::app(&ctx, "main");
    let frames = |app: &mut App| {
        for _ in 0..6 {
            crate::demo::frame(app, vec![]);
        }
    };
    frames(&mut app);
    let url = "https://img.example.com/cat.png";
    let last = app.posts.last_mut().expect("demo posts");
    last.message = format!("look ![cat]({url})");
    let id = last.id.clone();
    frames(&mut app);
    assert_eq!(app.prepared.borrow()[&id].images, [url]);
    let asked = |app: &App| app.pics.files.keys().any(|k| k.ends_with(url));
    assert!(!asked(&app), "fetched without a click");
    app.pics.preview_ok.borrow_mut().insert(url.into()); // what the button does
    frames(&mut app);
    assert!(asked(&app), "the click did not load it (is the post on screen?)");
    // edited to plain text: the old picture is not offered (or fetched) any more
    app.pics.files.clear();
    app.posts.last_mut().expect("demo posts").message = "no picture now".into();
    frames(&mut app);
    assert!(!asked(&app), "a picture of the text before the edit");
}

/// The real sidebar with the pointer parked at `at` (None: off the window) for a few frames; what `icons::SEEN` held in the last one.
fn side_hover(app: &mut App, ctx: &egui::Context, at: Option<egui::Pos2>) -> Vec<(String, egui::Rect)> {
    for _ in 0..4 {
        icons::SEEN.with(|s| s.borrow_mut().clear());
        let events = vec![at.map_or(egui::Event::PointerGone, egui::Event::PointerMoved)];
        // tall, so that every section title is in view
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 1800.0))), events, ..Default::default() };
        ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
    }
    icons::SEEN.with(|s| s.borrow().clone())
}

/// Hovering a section title shows its "+" (Direct messages) and "…"; moving onto either button keeps both (the button over the title
/// used to take the hover from it, so the "+" vanished when the pointer reached the "…"), in both sidebar modes.
#[test]
fn a_section_title_keeps_both_buttons_while_the_pointer_is_on_either() {
    for categories in [false, true] {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        if categories {
            let cat = |id: &str, kind: &str, name: &str| serde_json::json!({"id": format!("{id:x<26}"), "type": kind, "display_name": name, "channel_ids": []});
            *app.cats.list = crate::categories::parse(&serde_json::json!([cat("catfav", "favorites", "Favorites"), cat("catchan", "channels", "Channels"), cat("catdm", "direct_messages", "Direct Messages")]));
        }
        let get = |seen: &[(String, egui::Rect)], k: String| seen.iter().find(|(l, _)| *l == k).map(|(_, r)| *r);
        let idle = side_hover(&mut app, &ctx, None);
        let titles: Vec<String> = idle.iter().filter_map(|(l, _)| l.strip_prefix("header ").map(String::from)).collect();
        assert!(titles.len() >= 3, "categories {categories}: headers {titles:?}");
        for title in &titles {
            let row = get(&idle, format!("header {title}")).unwrap();
            assert!(get(&idle, format!("more {title}")).is_none() && get(&idle, format!("plus {title}")).is_none(), "{title}: buttons shown with no pointer");
            let seen = side_hover(&mut app, &ctx, Some(row.left_center() + vec2(40.0, 0.0)));
            let more = get(&seen, format!("more {title}")).unwrap_or_else(|| panic!("{title} (categories {categories}): no \"…\" on the title hover"));
            let plus = get(&seen, format!("plus {title}"));
            assert_eq!(plus.is_some(), title.to_lowercase() == "direct messages", "{title}: the \"+\" is only on Direct messages");
            let on_more = side_hover(&mut app, &ctx, Some(more.center()));
            assert!(get(&on_more, format!("more {title}")).is_some(), "{title}: the \"…\" vanished under the pointer");
            assert_eq!(get(&on_more, format!("plus {title}")).is_some(), plus.is_some(), "{title} (categories {categories}): the \"+\" changed when the pointer reached the \"…\"");
            // keyboard: Tab until the "+" has the focus; the "…" must exist then, and stay when Tab moves on to it
            if plus.is_some() && !categories {
                side_hover(&mut app, &ctx, None);
                let tab = |pressed| egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
                let mut shown = None;
                for n in 0..800 {
                    icons::SEEN.with(|s| s.borrow_mut().clear());
                    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 1800.0))), events: if n % 2 == 0 { vec![tab(true), tab(false)] } else { vec![] }, ..Default::default() }; // (a frame to draw in between)
                    ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
                    let seen = icons::SEEN.with(|s| s.borrow().clone());
                    if get(&seen, format!("focused plus {title}")).is_some() {
                        shown = Some(seen);
                        break;
                    }
                }
                let seen = shown.unwrap_or_else(|| panic!("Tab never focused the \"+\" of {title}"));
                assert!(get(&seen, format!("more {title}")).is_some(), "{title}: the \"…\" is not drawn while the \"+\" has the focus, so Tab cannot reach it");
            }
            if let Some(plus) = plus {
                let on_plus = side_hover(&mut app, &ctx, Some(plus.center()));
                assert!(get(&on_plus, format!("more {title}")).is_some() && get(&on_plus, format!("plus {title}")).is_some(), "{title}: a button vanished when the pointer reached the \"+\"");
            }
        }
    }
}

/// The real window at several widths: the header's icon buttons are 28 pt squares, never overlap each other or the title, stay inside
/// the column, and what does not fit moves into "More actions"; the footer's three buttons sit under the account row inside the sidebar.
#[test]
fn the_real_header_and_footer_buttons_never_overlap_or_leave_their_bars() {
    for (scene, widths) in [("main", [1280.0, 900.0, 640.0, 520.0, 500.0]), ("thread", [1280.0, 1100.0, 1000.0, 940.0, 900.0])] {
        for width in widths {
            let ctx = egui::Context::default();
            let mut app = demo::app(&ctx, scene);
            for _ in 0..8 {
                icons::SEEN.with(|s| s.borrow_mut().clear());
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 800.0))), ..Default::default() };
                ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
                app.demo_tick(&ctx); // the scene's set-up (the thread is opened here)
                // a long header must not push the buttons off the bar, and a known member count widens the count button
                for c in app.channels.iter_mut() {
                    c.header = "a very long header ".repeat(50);
                }
                let id = app.current.clone().unwrap();
                app.burn.members.insert(id, 123_456);
            }
            assert_eq!(app.thread.is_some(), scene == "thread", "{scene}: the thread panel");
            let seen = icons::SEEN.with(|s| s.borrow().clone());
            let get = |n: &str| seen.iter().find(|(l, _)| l == n).map(|(_, r)| *r);
            let head = ["Notifications", "Mute", "Favorite", "Pinned messages", "Files", "Details", "More actions"];
            let btns: Vec<(String, egui::Rect)> = seen.iter().filter(|(l, _)| head.contains(&l.as_str())).cloned().collect();
            if let (Some(m), Some((_, first))) = (get("Members"), btns.first()) {
                let title = get("title").expect("the title was drawn");
                assert!(m.left() >= title.right() + 4.0 && m.right() < first.left(), "{scene} {width}: the member button overlaps: {m:?}");
                assert!(get("purpose").is_none_or(|p| p.left() >= m.right() && p.right() <= first.left()), "{scene} {width}: the header text overlaps");
            }
            assert!(scene != "main" || width < 900.0 || get("Members").is_some(), "{scene} {width}: no member button");
            assert!(btns.windows(2).all(|w| w[0].1.left() < w[1].1.left()), "{scene} {width}: header buttons are not created left to right (Tab order): {btns:?}");
            let title = get("title").expect("the title was drawn");
            assert!(get("More actions").is_some(), "{scene} {width}: a public channel can be left, so the menu is always there");
            let right_edge = width - if scene == "thread" { 380.0 } else { 0.0 };
            let more = get("More actions").unwrap();
            assert!((more.right() - (right_edge - 24.0)).abs() < 1.0, "{scene} {width}: the icons are not at the right edge of the bar: {more:?}");
            for (i, (name, r)) in btns.iter().enumerate() {
                assert_eq!((r.width(), r.height()), (28.0, 28.0), "{scene} {width}: {name}");
                assert!(r.top() >= 0.0 && r.bottom() <= 56.0, "{scene} {width}: {name} leaves the 56 pt header: {r:?}");
                assert!(r.left() >= title.right() + 4.0, "{scene} {width}: {name} overlaps the title ({r:?} vs {title:?})");
                assert!(r.right() <= right_edge - 8.0, "{scene} {width}: {name} runs past the column: {r:?}");
                for (n2, r2) in &btns[..i] {
                    assert!(!r.expand(-0.5).intersects(*r2), "{scene} {width}: {name} overlaps {n2}");
                }
            }
            if width >= 1280.0 {
                assert_eq!(btns.len(), 7, "{scene}: at full width every icon fits beside the menu");
            }
            let side = 64.0;
            let account_right = side + 260.0 - 102.0;
            let foot: Vec<(String, egui::Rect)> = seen.iter().filter(|(l, _)| ["Sign out", "Settings", "Desktop alerts"].contains(&l.as_str())).cloned().collect();
            assert_eq!(foot.len(), 3, "{scene} {width}: footer buttons {foot:?}");
            assert!(foot.windows(2).all(|w| w[0].1.left() < w[1].1.left()), "footer buttons are not created left to right (Tab order)");
            for (i, (name, r)) in foot.iter().enumerate() {
                assert_eq!((r.width(), r.height()), (28.0, 28.0), "{name}");
                assert!(r.top() >= 800.0 - SIDEBAR_FOOT && r.bottom() <= 800.0 && r.left() >= account_right, "{scene} {width}: {name} is not in the footer, right of the account button: {r:?}");
                assert!(r.left() >= side && r.right() <= side + 260.0 - 4.0, "{scene} {width}: {name} leaves the sidebar: {r:?}");
                for (n2, r2) in &foot[..i] {
                    assert!(!r.intersects(*r2), "{name} overlaps {n2}");
                }
            }
        }
    }
}

/// Draws the demo channel with the formatting bar toggled mid-run; returns per frame (viewport bottom, content bottom, scroll offset,
/// content height) of the message list, and whether the last frames asked for a repaint.
fn bar_toggle_run(scrolled_up: bool, on: bool) -> (Vec<(f32, f32, f32, f32)>, bool) {
    toggle_run(scrolled_up, |a| a.settings.format_bar = !on, |a| a.settings.format_bar = on)
}

/// `before` sets the state the run starts in, `after` is the change that is measured.
fn toggle_run(scrolled_up: bool, before: impl Fn(&mut App), after: impl Fn(&mut App)) -> (Vec<(f32, f32, f32, f32)>, bool) {
    let ctx = egui::Context::default();
    let mut app = demo::app(&ctx, "main");
    app.caps = priority::Caps { priority: true, ack: true, persistent: true, interval_min: 5, burn: true, burn_secs: 600, ..Default::default() };
    before(&mut app);
    let mut t = 0.0f64;
    let mut frame = |app: &mut App, events: Vec<egui::Event>| {
        t += 1.0 / 60.0;
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), time: Some(t), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
        out.textures_delta.clear();
        let again = out.viewport_output.values().any(|v| v.repaint_delay < std::time::Duration::from_secs(1));
        let (r, off, h): (egui::Rect, f32, f32) = ctx.data(|d| d.get_temp(egui::Id::NULL.with("t_list"))).expect("the list was drawn");
        ((r.bottom(), r.top() - off + h, off, h), again)
    };
    for _ in 0..40 {
        frame(&mut app, vec![]);
    }
    if scrolled_up {
        frame(&mut app, vec![egui::Event::PointerMoved(egui::pos2(700.0, 300.0)), egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, 500.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: Default::default() }]);
        for _ in 0..30 {
            frame(&mut app, vec![]);
        }
    }
    let mut rec = vec![frame(&mut app, vec![]).0]; // the last frame before the toggle
    after(&mut app);
    for _ in 0..30 {
        rec.push(frame(&mut app, vec![]).0);
    }
    let mut busy = false;
    for _ in 0..5 {
        busy |= frame(&mut app, vec![]).1;
    }
    (rec, busy)
}

/// Turning the formatting bar on or off must move the message list smoothly, like a window resize from the bottom: the composer grows
/// over the animation (many small steps, never one jump), a list stuck to the bottom stays stuck (no frame where it is off by a step), a
/// list scrolled up does not move, and nothing repaints afterwards.
#[test]
fn the_real_format_bar_toggle_moves_the_list_smoothly() {
    for on in [true, false] {
        for up in [false, true] {
            let (rec, busy) = bar_toggle_run(up, on);
            smooth(&format!("bar {} scrolled_up={up}", if on { "on" } else { "off" }), &rec, busy, up);
        }
    }
}

/// The viewport moved by a real amount, in many small monotonic steps, stuck to the bottom or not moving the scroll offset, then quiet.
fn smooth(name: &str, rec: &[(f32, f32, f32, f32)], busy: bool, up: bool) {
    assert!(!busy, "{name}: still repainting after the animation");
    let total = rec[0].0 - rec[rec.len() - 1].0;
    assert!(total.abs() > 20.0, "{name}: the viewport did not change height ({total})");
    let steps: Vec<f32> = rec.windows(2).map(|w| w[1].0 - w[0].0).collect();
    eprintln!("{name}: total {total:.1}, steps {steps:?}");
    let max = steps.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(max <= total.abs() * 0.4, "{name}: the composer jumps by {max} of {total} in one frame: {steps:?}");
    assert!(steps.iter().all(|s| s * total.signum() <= 0.01) && steps.iter().filter(|s| s.abs() > 0.01).count() >= 5, "{name}: not a smooth monotonic move: {steps:?}");
    if up {
        assert!(rec.iter().all(|r| (r.2 - rec[0].2).abs() < 0.5), "{name}: the scroll offset moved: {rec:?}");
    } else {
        assert!(rec.iter().all(|r| (r.1 - r.0).abs() < 1.5), "{name}: the list came off the bottom edge: {rec:?}");
    }
}

/// Burn-on-read and priority chips add or remove a row above the text: the same smooth move as the formatting bar.
#[test]
fn the_real_chip_row_moves_the_list_smoothly() {
    let prio = priority::Prio { level: priority::Level::Urgent, ack: true, persistent: false };
    for up in [false, true] {
        for set in [true, false] {
            let (a, b) = (priority::SendOpts { channel: demo::MAIN.into(), burn: true, ..Default::default() }, priority::SendOpts { channel: demo::MAIN.into(), prio, ..Default::default() });
            for (what, o) in [("burn", a), ("priority", b)] {
                let (on, off) = (o.clone(), priority::SendOpts { channel: demo::MAIN.into(), ..Default::default() });
                let (from, to) = if set { (off, on) } else { (on, off) };
                let (rec, busy) = toggle_run(up, |a| a.send.opts = from.clone(), |a| a.send.opts = to.clone());
                smooth(&format!("{what} chip {} scrolled_up={up}", if set { "set" } else { "cleared" }), &rec, busy, up);
            }
        }
    }
}

/// A click on the priority button opens its popover (it once never did: the demo's "open it" override replaced egui's own click
/// handler), the popover stays open while it is used, and Esc closes it.
#[test]
fn the_real_priority_button_opens_its_popover() {
    let ctx = egui::Context::default();
    let mut app = demo::app(&ctx, "main");
    app.caps = priority::Caps { priority: true, ack: true, persistent: true, interval_min: 5, burn: true, burn_secs: 600, ..Default::default() };
    let mut t = 0.0f64;
    let mut frame = |app: &mut App, events: Vec<egui::Event>| {
        t += 1.0 / 60.0;
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), time: Some(t), events, ..Default::default() };
        icons::SEEN.with(|s| s.borrow_mut().clear());
        ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
    };
    for _ in 0..20 {
        frame(&mut app, vec![]);
    }
    let at = icons::SEEN.with(|s| s.borrow().iter().find(|(l, _)| l == "Message priority").map(|(_, r)| r.center())).expect("the priority button is drawn");
    let click = |down| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: down, modifiers: Default::default() };
    frame(&mut app, vec![egui::Event::PointerMoved(at)]);
    frame(&mut app, vec![click(true)]);
    frame(&mut app, vec![click(false)]);
    for _ in 0..3 {
        frame(&mut app, vec![]);
    }
    assert!(egui::Popup::is_any_open(&ctx), "the click did not open the popover");
    frame(&mut app, vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
    frame(&mut app, vec![]);
    assert!(!egui::Popup::is_any_open(&ctx), "Esc did not close the popover");
}

#[test]
fn dm_other_picks_the_other_user() {
    assert_eq!(dm_other("aaa__bbb", "aaa"), Some("bbb"));
    assert_eq!(dm_other("aaa__bbb", "bbb"), Some("aaa"));
    assert_eq!(dm_other("aaa__aaa", "aaa"), Some("aaa")); // note to self
    assert_eq!(dm_other("not-a-dm", "aaa"), None);
}

#[test]
fn a_window_that_has_the_keyboard_is_focused_even_if_no_event_said_so() {
    let ctx = egui::Context::default();
    let mut app = demo::app(&ctx, "main");
    for (window, event, want) in [(Some(true), false, true), (Some(false), false, false), (None, true, true)] {
        let mut raw = egui::RawInput { focused: event, ..Default::default() };
        raw.viewports.entry(raw.viewport_id).or_default().focused = window;
        eframe::App::raw_input_hook(&mut app, &ctx, &mut raw);
        assert_eq!(raw.focused, want, "window: {window:?}, event: {event}");
    }
}

/// Settings is tied to the gear that opens it, at the default window size and at every text size, and never covers it.
#[test]
fn settings_stands_beside_its_lit_gear_and_off_it_at_every_text_size() {
    use crate::settings::TextSize;
    let ctx = egui::Context::default();
    let mut app = demo::app(&ctx, "main");
    for _ in 0..8 {
        crate::demo::frame(&mut app, vec![]);
    }
    app.settings_open = Some(Default::default());
    for size in [TextSize::Default, TextSize::ExtraLarge, TextSize::Small, TextSize::Default] {
        app.settings.text_size = size;
        for _ in 0..30 {
            crate::demo::frame(&mut app, vec![]);
        }
        icons::SEEN.with(|s| s.borrow_mut().clear());
        crate::demo::frame(&mut app, vec![]);
        let seen = icons::SEEN.with(|s| s.borrow().clone());
        let find = |name: &str| seen.iter().rev().find(|(n, _)| n == name).map(|(_, r)| *r);
        assert!(find("preview").is_some(), "{:?}: the preview is beside the page or heads it", size.zoom());
        let (card, gear) = (find("card settings").expect("drawn"), find("Settings").expect("the gear"));
        assert!(!card.intersects(gear), "{:?}: the card {card:?} covers the gear {gear:?}", size.zoom());
        assert!(ctx.content_rect().expand(1.0).contains_rect(card), "{:?}: off the window: {card:?}", size.zoom());
        if size == TextSize::Default {
            assert!(find("lit settings").is_some_and(|l| l.contains_rect(gear)), "the gear is lit: {seen:?}");
        }
    }
}
