// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

use super::*;

fn chan(id: &str, name: &str, kind: &str) -> Channel {
    serde_json::from_value(serde_json::json!({"id": id, "display_name": name, "name": name, "type": kind})).unwrap()
}

#[test]
fn archiving_asks_for_the_name_or_a_fixed_word() {
    assert_eq!(confirm_word(" design "), "design");
    assert_eq!(confirm_word(""), "ARCHIVE");
    assert_eq!(confirm_word("de\u{200B}sign"), "ARCHIVE");
    for c in ['\u{061C}', '\u{00AD}', '\u{FE0F}', '\u{E0100}'] {
        assert_eq!(confirm_word(&format!("a{c}b")), "ARCHIVE", "{c:?}");
    }
}

#[test]
fn url_names_come_from_display_names() {
    assert_eq!(slug("Design Review").as_deref(), Some("design-review"));
    assert_eq!(slug("  Q4 -- Plans!! ").as_deref(), Some("q4-plans"));
    assert_eq!(slug("snake_case ok").as_deref(), Some("snake_case-ok"));
    assert_eq!(slug("__x__y__").as_deref(), Some("x__y"));
    assert_eq!(slug("Café Ünï").as_deref(), Some("cafe-uni"));
    assert_eq!(slug("Straße Ærø").as_deref(), Some("strasse-aero"));
    assert_eq!(slug("cafe\u{301} au lait").as_deref(), Some("cafe-au-lait")); // decomposed accent
    assert_eq!(slug("Ł"), None); // one letter: too short
    // as `cleanUpUrlable` of the web app names them
    for (name, web) in [("Việt Nam", "viet-nam"), ("Tiếng Việt Phở Ngữ", "tieng-viet-pho-ngu"), ("Vie\u{323}\u{302}t", "viet"), ("Ĉu ĝi ŭ Ķ", "cu-gi-u-k"), ("Łódź", "lodz"), ("Lǎoshī", "laoshi"), ("Nǐ hǎo", "ni-hao"), ("Ṣaḥīḥ", "sahih"), ("Àḃc", "abc"), ("Ŵẃ ǿ ƒ ﬁ ĳ ʀ", "ww-o-f-fi-ij-r"), ("a≠b", "ab"), ("a日b", "ab"), ("日本 team", "team"), ("Команда ops", "ops"), ("don’t", "dont"), ("Þórður", "orur")] {
        assert_eq!(slug(name).as_deref(), Some(web), "{name}");
    }
}

#[test]
fn unusable_names_give_none() {
    for s in ["", "   ", "日本語", "!!!", "a", "-a-", "😀😀"] {
        assert_eq!(slug(s), None, "{s:?}");
    }
    assert_eq!(slug("ab").as_deref(), Some("ab"));
}

#[test]
fn long_names_are_cut_to_64_without_a_trailing_hyphen() {
    let s = slug(&"x".repeat(200)).unwrap();
    assert_eq!(s.len(), 64);
    let s = slug(&format!("{} {}", "a".repeat(63), "b".repeat(10))).unwrap(); // the cut lands on the hyphen
    assert_eq!(s, "a".repeat(63));
    assert!(slug(&format!("{}日", "a".repeat(100))).unwrap().len() == 64);
}

#[test]
fn slug_output_is_always_a_valid_server_name() {
    for s in ["Hello, World", "ＡＢＣ ｄｅｆ", "a\u{202E}b c", "İstanbul", "x\u{0}y\nz", "UPPER lower 123", "_a_"] {
        if let Some(n) = slug(s) {
            assert!((2..=64).contains(&n.len()), "{n}");
            assert!(n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_'), "{n}");
            assert!(n.starts_with(|c: char| c.is_ascii_alphanumeric()) && n.ends_with(|c: char| c.is_ascii_alphanumeric()), "{n}");
        }
    }
}

#[test]
fn a_web_name_is_refused_when_reserved_or_taken() {
    let taken = ["design", "ops"];
    assert_eq!(url_problem("new-one", &taken), None);
    for t in ["design", "town-square", "off-topic"] {
        assert_eq!(url_problem(t, &taken).as_deref(), Some(TAKEN), "{t}");
    }
    assert!(url_problem("a", &taken).is_some() && url_problem("-ab", &taken).is_some() && url_problem("Ab", &taken).is_some());
    assert_eq!(url_problem(" design ", &taken).as_deref(), Some(TAKEN)); // the name sent is trimmed
}

#[test]
fn the_kind_follows_what_i_may_create() {
    assert_eq!(effective_private(true, true, true), Some(true));
    assert_eq!(effective_private(false, true, true), Some(false));
    assert_eq!(effective_private(true, true, false), Some(false));
    assert_eq!(effective_private(false, false, true), Some(true));
    assert_eq!(effective_private(false, false, false), None);
}

#[test]
fn the_preview_has_the_host_team_and_name() {
    assert_eq!(url_preview("https://chat.example.com/", "eng", "ops"), "chat.example.com/eng/channels/ops");
    assert_eq!(url_preview("http://localhost:8065", "t", ""), "localhost:8065/t/channels/");
}

#[test]
fn the_plus_menus_have_the_web_lines_in_order() {
    use Plus::*;
    assert_eq!(plus_items(true, true), [NewChannel, Browse, DirectMessage, NewCategory, Invite]);
    assert_eq!(plus_items(true, false), [NewChannel, Browse, DirectMessage, Invite], "no category line outside categories mode");
    assert_eq!(plus_items(false, true), [NewChannel, Browse, DirectMessage], "the Add Channels row has the first three");
    assert!(Browse.shortcut().unwrap().ends_with("+Shift+L") && DirectMessage.shortcut().unwrap().ends_with("+Shift+K") && NewChannel.shortcut().is_none());
}

#[test]
fn names_are_checked_like_the_server() {
    assert_eq!(check_display_name("  Ab ").as_deref(), Ok("Ab"));
    assert!(check_display_name("a").is_err() && check_display_name("   ").is_err() && check_display_name(&"x".repeat(65)).is_err());
    assert!(check_display_name(&"é".repeat(64)).is_ok()); // characters, not bytes
    for ok in ["ab", "a-b_c9", &"x".repeat(64)] {
        assert!(check_url_name(ok).is_ok(), "{ok}");
    }
    for bad in ["a", "Ab", "a b", "-ab", "ab_", "日本", "a/../b", &"x".repeat(65)] {
        assert!(check_url_name(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_rename_sends_only_what_changed() {
    assert_eq!(rename_body("Old", "old", " Old ", "old"), Ok(None));
    assert_eq!(rename_body("Old", "old", "New", "old").unwrap().unwrap(), serde_json::json!({"display_name": "New"}));
    assert_eq!(rename_body("Old", "old", "New", "new").unwrap().unwrap(), serde_json::json!({"display_name": "New", "name": "new"}));
    assert_eq!(rename_body("X", "old", "X", "old"), Ok(None)); // an unchanged short or odd old name is not an error
    assert!(rename_body("Old", "old", "N", "new").is_err() && rename_body("Old", "old", "New", "N e w").is_err());
}

#[test]
fn archived_rows_keep_public_and_private_safe_unique_sorted_clean() {
    let mut evil = chan("e1", "x", "P");
    evil.display_name = "Zeta\u{202E}\nchan".into();
    let rows = archived_rows(vec![chan("b1", "beta", "O"), evil, chan("d1", "dm", "D"), chan("a1", "Alpha", "P"), chan("b1", "beta", "O"), chan("bad/id", "x", "O")]);
    assert_eq!(rows.iter().map(|r| (r.id.as_str(), r.private)).collect::<Vec<_>>(), [("a1", true), ("b1", false), ("e1", true)]);
    assert_eq!(rows[2].title, "Zetachan");
}

#[test]
fn the_filters_decide_what_is_listed() {
    let rows = |v: &[(&str, &str)]| v.iter().map(|(n, k)| chan_row(chan(n, n, k))).collect::<Vec<_>>();
    let public = rows(&[("b", "O"), ("d", "O")]);
    let mine = rows(&[("a", "P"), ("c", "P"), ("z", "P")]);
    let arch = archived_rows(vec![chan("e", "e", "O"), chan("aa", "aa", "P")]);
    let joined: HashSet<&str> = ["a", "c", "d", "z"].into();
    let ids = |kind, show, hide, term: &str, more| view(kind, show, hide, term, &public, &mine, &arch, &joined, more).iter().map(|r| r.id.clone()).collect::<Vec<_>>().join(" ");
    use TypeFilter::*;
    assert_eq!(ids(All, false, false, "", false), "a b c d z");
    assert_eq!(ids(All, false, false, "", true), "a b c d", "nothing past the last public row while pages remain");
    assert_eq!(ids(All, true, false, "", false), "a aa b c d e z");
    assert_eq!(ids(All, false, true, "", false), "b");
    assert_eq!(ids(Public, true, false, "", false), "b d e");
    assert_eq!(ids(Private, false, false, "", true), "a c z");
    assert_eq!(ids(Private, true, false, "", false), "a aa c z");
    assert_eq!(ids(Archived, false, false, "", false), "aa e");
    assert_eq!(ids(Private, false, false, "Z", false), "z", "my own rows are filtered here; the public ones by the server");
}

#[test]
fn a_changed_channel_is_listed_once() {
    let public = vec![chan_row(chan("a", "a", "O")), chan_row(chan("b", "b", "O"))]; // older than what follows
    let mine = vec![chan_row(chan("a", "a", "P")), chan_row(chan("c", "c", "P"))];
    let arch = archived_rows(vec![chan("b", "b", "O"), chan("c", "c", "P")]);
    let none = HashSet::new();
    let ids = |kind, show| view(kind, show, false, "", &public, &mine, &arch, &none, false).iter().map(|r| (r.id.as_str(), r.private, r.archived)).collect::<Vec<_>>();
    assert_eq!(ids(TypeFilter::All, true), [("a", true, false), ("b", false, true), ("c", true, true)]);
    assert_eq!(ids(TypeFilter::Public, false), [("b", false, false)], "a became private: not public any more");
}

#[test]
fn changing_filters_asks_failed_lists_again() {
    let failed = || Some(Err("x".to_string()));
    let asked = ("t".to_string(), String::new());
    let mut d = ChanDlg { list: failed(), arch: failed(), asked: asked.clone(), arch_asked: "t".into(), ..Default::default() };
    d.filters_changed(TypeFilter::All); // a checkbox: the public list waits for a type change
    assert!(d.asked == asked && d.arch.is_none() && d.arch_asked.is_empty());
    d.kind = TypeFilter::Public;
    d.filters_changed(TypeFilter::All);
    assert_eq!(d.asked, Default::default());
    (d.kind, d.arch, d.arch_asked) = (TypeFilter::Archived, Some(Ok(vec![])), "t".into());
    d.filters_changed(TypeFilter::Public);
    assert!(d.arch_asked.is_empty() && d.arch.is_some(), "read again, the old rows stay meanwhile");
}

#[test]
fn the_count_is_marked_while_more_is_coming() {
    assert_eq!([result_count(0, true), result_count(0, false), result_count(1, false), result_count(1, true), result_count(5, true)], ["", "0 results", "1 result", "1+ results", "5+ results"]);
}

#[test]
fn a_row_says_archived_joined_and_how_many() {
    let mut r = chan_row(chan("a", "a", "O"));
    assert_eq!(row_note(false, None, &r), "");
    assert_eq!(row_note(true, Some(1), &r), "Joined · 1 member");
    r.purpose = "why".into();
    r.archived = true;
    assert_eq!(row_note(false, Some(12), &r), "Archived · 12 members · why");
}

#[test]
fn member_counts_are_asked_once_in_page_sized_requests() {
    let mut d = ChanDlg::default();
    let rows: Vec<ChanRow> = page_of(0, BROWSE_PAGE + 1).into_iter().map(chan_row).collect();
    assert_eq!(d.uncounted(&rows).iter().map(Vec::len).collect::<Vec<_>>(), [BROWSE_PAGE, 1]);
    assert!(d.uncounted(&rows).is_empty());
}

#[test]
fn browse_rows_keep_public_safe_unique_channels_clean_and_capped() {
    let mut evil = chan("e1", "x", "O");
    evil.display_name = "Zeta\u{202E}\nchan".into();
    evil.purpose = format!("line one\n  line two {}", "p".repeat(500));
    let list = vec![chan("b1", "beta", "O"), chan("p1", "secret", "P"), chan("a1", "Alpha", "O"), chan("b1", "beta", "O"), chan("bad id/..", "x", "O"), chan("d1", "dm", "D"), evil];
    let mut rows = vec![];
    add_browse_rows(&mut rows, list);
    assert_eq!(rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["b1", "a1", "e1"], "the server's order is kept");
    assert_eq!(rows[2].title, "Zetachan");
    assert!(rows[2].purpose.starts_with("line one line two p") && rows[2].purpose.chars().count() == 121);
    add_browse_rows(&mut rows, vec![chan("a1", "Alpha", "O"), chan("c1", "gamma", "O")]); // a later page: a repeat is not listed twice
    assert_eq!(rows.len(), 4);
    let many: Vec<Channel> = (0..BROWSE_MAX + 10).map(|n| chan(&format!("m{n}"), "m", "O")).collect();
    add_browse_rows(&mut rows, many);
    assert_eq!(rows.len(), BROWSE_MAX);
    add_browse_rows(&mut rows, vec![chan("z9", "z", "O")]);
    assert_eq!(rows.len(), BROWSE_MAX, "the cap holds on later pages");
}

fn page_of(from: usize, n: usize) -> Vec<Channel> {
    (from..from + n).map(|i| chan(&format!("p{i}"), &format!("c{i}"), "O")).collect()
}

#[test]
fn browse_pages_load_on_demand_and_stale_answers_are_dropped() {
    let ctx = egui::Context::default();
    let mut app = crate::demo::app(&ctx, "main");
    run(&mut app, &ctx, 1280.0, 3);
    app.open_chans();
    let team = app.team_id().unwrap().to_string();
    let ask = |app: &App| { let d = app.chan.dlg.as_ref().unwrap(); (d.seq, d.page, d.asked.1.clone()) };
    app.chan.dlg.as_mut().unwrap().asked = (team.clone(), String::new());
    let seq = next_seq();
    let d = app.chan.dlg.as_mut().unwrap();
    (d.seq, d.loading) = (seq, true);
    app.on_browse(team.clone(), String::new(), 0, seq, Ok(page_of(0, BROWSE_PAGE)));
    let d = app.chan.dlg.as_ref().unwrap();
    assert!(d.more && !d.loading && d.page == 1);
    // the same page again, a page of another request and a page out of turn change nothing
    app.on_browse(team.clone(), String::new(), 0, seq, Ok(page_of(1000, 5)));
    app.on_browse(team.clone(), String::new(), 1, seq + 1, Ok(page_of(1000, 5)));
    app.on_browse(team.clone(), String::new(), 2, seq, Ok(page_of(1000, 5)));
    assert_eq!(app.chan.dlg.as_ref().unwrap().list.as_ref().unwrap().as_ref().unwrap().len(), BROWSE_PAGE);
    // a failed later page keeps the rows and can be asked again; a short page ends the list
    app.on_browse(team.clone(), String::new(), 1, seq, Err("boom".into()));
    let d = app.chan.dlg.as_ref().unwrap();
    assert!(d.more && d.more_err == "boom" && d.page == 1 && d.list.as_ref().unwrap().is_ok());
    app.on_browse(team.clone(), String::new(), 1, seq, Ok(page_of(BROWSE_PAGE, 7)));
    let d = app.chan.dlg.as_ref().unwrap();
    assert!(!d.more && d.page == 2 && d.list.as_ref().unwrap().as_ref().unwrap().len() == BROWSE_PAGE + 7);
    // a new filter is a new request: the old answers no longer fit
    app.chan.dlg.as_mut().unwrap().query = "ab".into();
    app.chan.dlg.as_mut().unwrap().changed_at = -10.0;
    run(&mut app, &ctx, 1280.0, 3);
    let (seq2, page, term) = ask(&app);
    assert!(seq2 != seq && page == 0 && term == "ab");
    app.on_browse(team.clone(), String::new(), 2, seq, Ok(page_of(0, 3)));
    assert!(app.chan.dlg.as_ref().unwrap().list.is_none());
    app.on_browse(team, "ab".into(), 0, seq2, Ok(vec![chan("z1", "Zed", "O"), chan("a1", "alpha", "O")]));
    let d = app.chan.dlg.as_ref().unwrap();
    assert!(!d.more, "a search has no more pages");
    assert_eq!(d.list.as_ref().unwrap().as_ref().unwrap().iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["a1", "z1"]);
}

#[test]
fn the_next_page_is_asked_for_near_the_end_of_the_rows() {
    assert!(near_end(0, 0), "an empty list asks");
    assert!(near_end(10, 40) && near_end(39, 40) && near_end(5, 20), "few rows: always near the end");
    assert!(!near_end(10, 500) && near_end(470, 500), "many rows: only near the end");
}

#[test]
fn a_page_that_adds_nothing_ends_the_list() {
    let ctx = egui::Context::default();
    let mut app = crate::demo::app(&ctx, "main");
    run(&mut app, &ctx, 1280.0, 3);
    app.open_chans();
    let team = app.team_id().unwrap().to_string();
    let seq = next_seq();
    let d = app.chan.dlg.as_mut().unwrap();
    (d.asked, d.seq, d.loading) = ((team.clone(), String::new()), seq, true);
    app.on_browse(team.clone(), String::new(), 0, seq, Ok(page_of(0, BROWSE_PAGE)));
    assert!(app.chan.dlg.as_ref().unwrap().more);
    app.on_browse(team, String::new(), 1, seq, Ok(page_of(0, BROWSE_PAGE))); // a full page of repeats (a proxy that ignores `page`)
    let d = app.chan.dlg.as_ref().unwrap();
    assert!(!d.more && d.list.as_ref().unwrap().as_ref().unwrap().len() == BROWSE_PAGE);
}

#[test]
fn after_leaving_prefer_town_square_then_public_then_private() {
    let cs = vec![chan("1", "zz", "O"), chan("2", "town-square", "O"), chan("3", "aa", "P"), chan("4", "dm", "D")];
    assert_eq!(next_after_leave(&cs, "1").as_deref(), Some("2"));
    assert_eq!(next_after_leave(&cs, "2").as_deref(), Some("1"));
    assert_eq!(next_after_leave(&cs[2..], "3").as_deref(), Some("4"));
    assert_eq!(next_after_leave(&cs[2..3], "3"), None);
    assert_eq!(next_after_leave(&[], "x"), None);
}

/// The real window, `frames` frames, at `width` x 800; returns what `icons::SEEN` recorded in the last one.
fn run(app: &mut App, ctx: &egui::Context, width: f32, frames: usize) -> Vec<(String, egui::Rect)> {
    for _ in 0..frames {
        crate::icons::SEEN.with(|s| s.borrow_mut().clear());
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        std::thread::sleep(Duration::from_millis(25)); // a window rises in 0.16 s: let it settle before its place is compared
        let time = Some(START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64());
        let input = egui::RawInput { time, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 800.0))), ..Default::default() };
        ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
        app.demo_tick(ctx);
    }
    crate::icons::SEEN.with(|s| s.borrow().clone())
}

#[test]
fn the_header_plus_clears_the_team_name_and_about_even_for_a_long_team_name() {
    for name in ["Team America", "A very long team name that has to be cut off before the plus button, however long it is"] {
        let ctx = egui::Context::default();
        let mut app = crate::demo::app(&ctx, "main");
        run(&mut app, &ctx, 1280.0, 3);
        assert!(app.logged_in);
        app.teams[app.team].display_name = name.into();
        let seen = run(&mut app, &ctx, 1280.0, 3);
        let get = |n: &str| seen.iter().find(|(l, _)| l == n).map(|(_, r)| *r).unwrap_or_else(|| panic!("{n} was not drawn"));
        let (plus, team) = (get("Create or browse"), get("team name"));
        let (side, about_left) = (64.0, 64.0 + 260.0 - 62.0);
        assert_eq!((plus.width(), plus.height()), (28.0, 28.0));
        assert!(team.right() <= plus.left() - 3.0, "{name}: the team name {team:?} runs into the plus {plus:?}");
        assert!(plus.right() <= about_left - 3.0, "{name}: the plus {plus:?} touches About (at {about_left})");
        assert!(plus.left() >= side && plus.top() >= 0.0 && plus.bottom() <= crate::sidebar::SIDEBAR_HEAD, "{plus:?} leaves the header");
    }
}

#[test]
fn the_create_window_keeps_its_size_whatever_it_shows() {
    let ctx = egui::Context::default();
    let mut app = crate::demo::app(&ctx, "main");
    run(&mut app, &ctx, 1280.0, 3);
    let close = |seen: Vec<(String, egui::Rect)>| seen.iter().find(|(l, _)| l == "Close").map(|(_, r)| *r).expect("a close button");
    app.open_chans_create();
    let empty = close(run(&mut app, &ctx, 1280.0, 12));
    {
        let d = app.chan.dlg.as_mut().unwrap();
        d.name = "x".into(); // too short: an error line appears
        d.url_edit = true;
    }
    let with_error = close(run(&mut app, &ctx, 1280.0, 12));
    app.chan.dlg.as_mut().unwrap().name = "Design review".into();
    app.chan.dlg.as_mut().unwrap().error = TAKEN.into();
    let taken = close(run(&mut app, &ctx, 1280.0, 12));
    app.chan.dlg.as_mut().unwrap().mode = Mode::Browse;
    app.chan.dlg.as_mut().unwrap().show_archived = true;
    let browse = close(run(&mut app, &ctx, 1280.0, 12));
    assert!(empty == with_error && empty == taken && empty == browse, "the window moved: {empty:?} {with_error:?} {taken:?} {browse:?}");
}

#[test]
fn enter_in_either_name_box_creates_the_channel() {
    for web_name in [false, true] {
        let ctx = egui::Context::default();
        let mut app = crate::demo::app(&ctx, "main");
        let send = |app: &mut App, ctx: &egui::Context, events| {
            let time = Some(ctx.input(|i| i.time)); // `run` has a real clock: egui panics if it goes back
            let input = egui::RawInput { events, time, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), ..Default::default() };
            ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
        };
        run(&mut app, &ctx, 1280.0, 3);
        app.open_chans_create();
        app.chan.dlg.as_mut().unwrap().url_edit = web_name;
        run(&mut app, &ctx, 1280.0, 3);
        app.chan.dlg.as_mut().unwrap().name = "Design review".into();
        let seen = run(&mut app, &ctx, 1280.0, 3);
        if web_name {
            let at = seen.iter().find(|(l, _)| l == "field Web name").unwrap().1.center();
            let click = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for e in [egui::Event::PointerMoved(at), click(true), click(false)] {
                send(&mut app, &ctx, vec![e]);
            }
            run(&mut app, &ctx, 1280.0, 2);
        }
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        let key = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        send(&mut app, &ctx, vec![key(true), key(false)]);
        assert!(rx.try_iter().any(|c| matches!(c, Cmd::CreateChannel { .. })), "web name box: {web_name}");
        if web_name {
            // Enter that cannot create yet leaves the keyboard where it was
            app.chan.dlg.as_mut().unwrap().busy = false;
            app.chan.dlg.as_mut().unwrap().name.clear();
            let before = ctx.memory(|m| m.focused());
            send(&mut app, &ctx, vec![key(true), key(false)]);
            send(&mut app, &ctx, vec![]);
            assert!(before.is_some() && ctx.memory(|m| m.focused()) == before);
        }
    }
}

#[test]
fn choosing_a_plus_line_opens_its_window() {
    let ctx = egui::Context::default();
    let mut app = crate::demo::app(&ctx, "main");
    run(&mut app, &ctx, 1280.0, 3);
    app.plus_apply(Plus::NewChannel);
    assert!(app.chan.dlg.as_ref().is_some_and(|d| d.mode == Mode::Create && d.focus));
    app.chan.dlg = None;
    app.plus_apply(Plus::Browse);
    assert!(app.chan.dlg.as_ref().is_some_and(|d| d.mode == Mode::Browse));
    app.chan.dlg = None;
    app.plus_apply(Plus::DirectMessage);
    assert!(app.dm.is_some());
    app.plus_apply(Plus::Invite);
    // (the invite dialog itself needs a team and is covered by the teamdlg tests: here the entry only has to run)
}

fn lost_app() -> (App, Vec<Channel>) {
    let mut app = crate::demo::app(&egui::Context::default(), "main");
    let all = vec![chan("A", "alpha", "O"), chan("B", "town-square", "O")];
    app.chan.server = all.iter().map(|c| c.id.clone()).collect();
    *app.channels = all.clone();
    app.current = Some("A".into());
    (app, all)
}

#[test]
fn a_channel_that_vanishes_moves_me_on_and_is_forgotten() {
    let (mut app, all) = lost_app();
    app.draft = "half typed".into();
    app.unread.insert("A".into(), (3, 1));
    app.drafts.others.insert("A".into(), "old".into());
    app.on_channels(vec![all[1].clone()]);
    assert_eq!(app.current.as_deref(), Some("B"));
    assert!(!app.unread.contains_key("A") && !app.drafts.others.contains_key("A") && app.draft.is_empty());
    assert!(app.status.contains("removed, archived or deleted") && app.status.contains("dropped"), "{}", app.status);
}

#[test]
fn losing_the_only_channel_empties_the_view() {
    let (mut app, all) = lost_app();
    app.channels.truncate(1);
    app.chan.server = ["A".to_string()].into();
    app.posts.push(serde_json::from_value(serde_json::json!({"id": "p1", "channel_id": "A", "user_id": "u", "message": "hi"})).unwrap());
    app.draft = "x".into();
    app.on_channels(vec![]);
    assert!(app.current.is_none() && app.posts.is_empty() && app.draft.is_empty());
    let _ = all;
}

#[test]
fn a_channel_opened_here_survives_an_older_list() {
    let (mut app, all) = lost_app();
    let x = chan("X", "fresh", "O");
    app.channels.push(x.clone()); // what a join, create or direct message does
    app.open_channel("X".into());
    app.on_channels(all); // asked before the join: no X
    assert_eq!(app.current.as_deref(), Some("X"));
    assert!(app.channels.iter().any(|c| c.id == "X"));
    app.on_channels(vec![chan("A", "alpha", "O"), x]); // now the server knows it
    app.on_channels(vec![chan("A", "alpha", "O")]); // and later it is gone
    assert_eq!(app.current.as_deref(), Some("A"));
}

#[test]
fn channel_events_for_other_users_or_teams_do_not_refetch() {
    assert!(stale_for(None, None, "me", Some("t1")));
    assert!(stale_for(Some("me"), Some("t1"), "me", Some("t1")));
    assert!(!stale_for(Some("other"), None, "me", Some("t1")));
    assert!(!stale_for(Some("me"), Some("t2"), "me", Some("t1")));
}

#[test]
fn my_private_rows_are_made_again_for_a_new_list_not_for_a_message() {
    let ctx = egui::Context::default();
    let mut app = crate::demo::app(&ctx, "main");
    *app.channels = vec![chan("p1", "old", "P")];
    app.teams = crate::demo::teams();
    app.open_chans();
    let rows = |app: &mut App| {
        ctx.run_ui(Default::default(), |ui| app.chans_ui(ui)).textures_delta.clear();
        let d = app.chan.dlg.as_mut().unwrap();
        let names: Vec<String> = d.mine.iter().map(|r| r.title.clone()).collect();
        d.mine.clear(); // so the next frame shows whether it made them again
        names
    };
    assert_eq!(rows(&mut app), ["old"]);
    app.channels[0].last_post_at = 3; // a message
    assert!(rows(&mut app).is_empty(), "made again for a message");
    app.on_channels(vec![chan("p1", "new", "P")]);
    assert_eq!(rows(&mut app), ["new"]);
}
