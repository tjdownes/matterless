// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

use super::*;

fn row(id: &str, name: &str, thumb: bool) -> Row {
    Row { id: id.into(), post: "p-1".into(), raw_name: name.into(), name: name.into(), size: 10, user_id: "u-1".into(), create_at: 1_700_000_000_000, thumb, video: false }
}

#[test]
fn the_kind_comes_from_the_name_and_decides_what_a_click_does() {
    let kinds = [("a.PNG", Kind::Picture), ("a.mov", Kind::Video), ("a.opus", Kind::Sound), ("a.docx", Kind::Document), ("a.zip", Kind::Other), ("a.png.exe", Kind::Other), ("noext", Kind::Other)];
    for (name, kind) in kinds {
        assert_eq!(kind_of(&row("f", name, false)), kind, "{name}");
    }
    assert_eq!(kind_of(&row("f", "scan", true)), Kind::Picture, "the server made a picture of it");
    let what = |name: &str, thumb: bool, burn: bool| primary(&row("f", name, thumb), true, burn);
    assert_eq!(what("a.png", true, false), Primary::View);
    assert_eq!(what("a.pdf", false, false), Primary::View);
    assert_eq!(what("a.mp3", false, false), Primary::Play);
    assert_eq!(primary(&row("f", "a.mp3", false), false, false), Primary::Menu, "no player: the system's, from the menu");
    // no click hands a file to another program (a script or a page is read as text here, never run), and a burn-on-read file offers nothing at all
    for name in ["a.docx", "a.xlsx", "a.pptx", "a.mp4", "a.exe", "a.docm", "photo.jpg.command", "a.zip", "a.doc", "\u{202e}gpj.exe"] {
        assert_eq!(what(name, false, false), Primary::Menu, "{name}");
    }
    for name in ["a.html", "a.svg", "a.sh", "a.js"] {
        assert!(!can_open(name) && what(name, false, false) == Primary::View, "{name}");
    }
    assert_eq!((what("a.png", true, true), what("a.docx", false, true)), (Primary::Menu, Primary::Menu));
    // a video is played when the server calls it one, it is not too large and the player runs
    let film = Row { video: true, ..row("f", "a.mp4", false) };
    assert_eq!((primary(&film, true, false), primary(&film, false, false), primary(&film, true, true)), (Primary::Play, Primary::Menu, Primary::Menu));
    assert_eq!(primary(&Row { size: i64::MAX, ..film }, true, false), Primary::Menu);
}

#[test]
fn the_filter_narrows_and_the_sort_orders() {
    let mut rows = vec![row("a", "Zebra.png", true), row("b", "apple.PDF", false), row("c", "mango.mp4", false), row("d", "zebra notes.txt", false)];
    (rows[1].size, rows[2].size, rows[3].user_id) = (500, 900, "u-2".into());
    let ids = |f: &Filter| arrange(&rows, f).into_iter().map(|i| rows[i].id.as_str()).collect::<String>();
    let f = Filter::default();
    assert_eq!(ids(&f), "abcd", "newest first is the rows' own order");
    assert_eq!(ids(&Filter { query: " ZEBRA ".into(), ..f.clone() }), "ad");
    // (the words as the server takes them: any order, operators and quotes as text)
    assert_eq!(ids(&Filter { query: "\"notes\" zebra".into(), ..f.clone() }), "d");
    assert_eq!(ids(&Filter { query: "-apple *".into(), ..f.clone() }), "b");
    assert_eq!(ids(&Filter { kind: Some(Kind::Document), ..f.clone() }), "bd");
    assert_eq!(ids(&Filter { person: "u-2".into(), ..f.clone() }), "d");
    assert_eq!(ids(&Filter { query: "zebra".into(), kind: Some(Kind::Picture), person: "u-2".into(), ..f.clone() }), "");
    assert_eq!(ids(&Filter { sort: Sort::Name, ..f.clone() }), "bcda");
    assert_eq!(ids(&Filter { sort: Sort::Size, ..f }), "cbad");
}

#[test]
fn the_arrow_keys_stay_inside_the_list() {
    use egui::Key::*;
    // 7 items, 3 to a line: 0 1 2 / 3 4 5 / 6
    let go = |at, key| step(at, 7, 3, key);
    assert_eq!((go(0, ArrowLeft), go(0, ArrowUp), go(6, ArrowRight), go(6, ArrowDown)), (0, 0, 6, 6));
    assert_eq!((go(1, ArrowRight), go(1, ArrowDown), go(4, ArrowUp), go(2, ArrowRight)), (2, 4, 1, 3));
    assert_eq!((go(4, ArrowDown), go(5, ArrowDown), go(3, Home), go(3, End), go(3, Enter)), (6, 6, 0, 6, 3));
    assert_eq!((step(0, 0, 3, End), step(0, 1, 0, ArrowDown), step(2, 5, 1, ArrowDown), step(2, 5, 1, ArrowUp)), (0, 0, 3, 1));
}

#[test]
fn dates_are_short_and_a_picture_fills_its_box_unstretched() {
    let t = when(1_766_664_000_000).unwrap(); // 25 Dec 2025, noon UTC
    assert!(short_date(&t, t.year()).starts_with("Dec 2") && !short_date(&t, t.year()).contains("2025"));
    assert!(short_date(&t, t.year() + 1).ends_with(", 2025"));
    assert_eq!((count(1), count(2)), ("1 file".into(), "2 files".into()));
    let part = cover(vec2(400.0, 100.0), 1.0); // a wide picture in a square: the middle quarter of its width
    assert!((part.width() - 0.25).abs() < 1e-6 && part.height() == 1.0 && part.center() == egui::pos2(0.5, 0.5));
    assert!((cover(vec2(100.0, 400.0), 1.0).height() - 0.25).abs() < 1e-6);
    assert!((cover(vec2(0.0, 0.0), 1.5).height() - 1.0 / 1.5).abs() < 1e-6);
}

/// The window with `rows`, and one frame of it: the labelled places of what a screen reader finds.
fn open(ctx: &egui::Context, rows: Vec<Row>) -> App {
    ctx.enable_accesskit();
    let mut app = demo::app(ctx, "main");
    (app.me, *app.channels, app.teams) = (Some(demo::me()), demo::channels(), demo::teams());
    app.current = Some(app.channels[0].id.clone());
    app.open_files();
    app.demo_files(rows);
    (0..3).for_each(|_| drop(frame(ctx, &mut app, vec![], Default::default()))); // (the window opens, the tree starts)
    app.pics.want_files.borrow_mut().clear();
    app
}

fn frame(ctx: &egui::Context, app: &mut App, events: Vec<egui::Event>, modifiers: egui::Modifiers) -> Vec<(String, egui::Pos2)> {
    frame_at(vec2(1280.0, 800.0), ctx, app, events, modifiers).into_iter().map(|(l, r)| (l, r.center())).collect()
}

fn frame_at(window: egui::Vec2, ctx: &egui::Context, app: &mut App, mut events: Vec<egui::Event>, modifiers: egui::Modifiers) -> Vec<(String, egui::Rect)> {
    events.insert(0, egui::Event::ModifiersChanged(modifiers));
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, window)), events, ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| app.files_ui(ui));
    out.textures_delta.clear();
    let nodes = out.platform_output.accesskit_update.map(|u| u.nodes).unwrap_or_default();
    // (a control's name is its label, a text's words are its value: both, each on its own)
    let texts = nodes.iter().flat_map(|(_, n)| [n.label(), n.value()].into_iter().flatten().filter_map(|t| Some((t.to_string(), n.bounds()?))).collect::<Vec<_>>());
    texts.map(|(l, b)| (l, egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32)))).collect()
}

fn click(ctx: &egui::Context, app: &mut App, label: &str, modifiers: egui::Modifiers) {
    press(ctx, app, label, egui::PointerButton::Primary, modifiers);
}

fn press(ctx: &egui::Context, app: &mut App, label: &str, button: egui::PointerButton, modifiers: egui::Modifiers) {
    let seen = frame(ctx, app, vec![], modifiers);
    let pos = seen.iter().find(|(l, _)| l.starts_with(label)).unwrap_or_else(|| panic!("{label} is not drawn")).1;
    let button = |pressed| egui::Event::PointerButton { pos, button, pressed, modifiers };
    for events in [vec![egui::Event::PointerMoved(pos)], vec![button(true)], vec![button(false)], vec![]] {
        frame(ctx, app, events, modifiers);
    }
}

#[test]
fn a_click_previews_what_can_be_previewed_and_never_starts_a_program() {
    let ctx = egui::Context::default();
    let mut app = open(&ctx, vec![row("f-1", "report.pdf", false), row("f-2", "setup.exe", false), row("f-3", "tool.dmg", false), row("f-4", "plan.docx", false)]);
    let (tx, sent) = std::sync::mpsc::channel();
    app.tx = tx;
    // (a document for another program: its click shows the menu, and Open is a line of it)
    for (name, open) in [("setup.exe,", false), ("tool.dmg,", false), ("plan.docx,", true)] {
        click(&ctx, &mut app, name, Default::default());
        let menu = frame(&ctx, &mut app, vec![], Default::default());
        let has = |what: &str| menu.iter().any(|(l, _)| l == what);
        assert!(has("Save") && has("Save as…") && has("Go to message") && has("Open") == open && !has("Preview"), "{name}: {menu:?}");
        frame(&ctx, &mut app, vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }], Default::default());
    }
    assert!(app.media.viewer.is_none() && app.fl.busy.is_empty() && !sent.try_iter().any(|c| matches!(c, Cmd::SaveFile { .. })));
    app.open_files();
    app.demo_files(vec![row("f-0", "notes.txt", false), row("f-1", "report.pdf", false)]);
    let seen = frame(&ctx, &mut app, vec![], Default::default());
    assert!(seen.iter().any(|(l, _)| l.starts_with("report.pdf, document,") && l.ends_with(", 2 of 2")), "each file says its place: {seen:?}");
    click(&ctx, &mut app, "report.pdf,", Default::default());
    assert_eq!(app.media.viewer.as_ref().map(|f| f.id.as_str()), Some("f-1"));
    // under the viewer nothing of the window has the keyboard: what is typed does not land in the search box
    frame(&ctx, &mut app, vec![egui::Event::Text("x".into())], Default::default());
    frame(&ctx, &mut app, vec![], Default::default());
    assert!(ctx.memory(|m| m.focused()).is_none() && app.fl.dlg.as_ref().unwrap().look.filter.query.is_empty());
    // nor under any other window that opens over this one (a link's question)
    app.media.viewer = None;
    for n in 0..4 {
        let events = if n == 2 { vec![egui::Event::Text("x".into())] } else { vec![] };
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            app.files_ui(ui);
            crate::dialog::Dialog::new("over-files", "Join?").show(ui, |ui, parts| parts.body(ui, |ui, _| drop(ui.label("A question"))));
        });
        out.textures_delta.clear();
    }
    assert!(ctx.memory(|m| m.focused()).is_none_or(|id| id != egui::Id::unique("files-search")) && app.fl.dlg.as_ref().unwrap().look.filter.query.is_empty());
    (0..3).for_each(|_| drop(frame(&ctx, &mut app, vec![], Default::default())));
    // nor under the player, which is a window over this one too
    (app.media.viewer, app.media.player) = (None, Some(crate::player::Player::new(&preview::row_info(&row("f-9", "song.mp3", false)))));
    (0..3).for_each(|_| drop(frame(&ctx, &mut app, vec![], Default::default())));
    frame(&ctx, &mut app, vec![egui::Event::Text("x".into())], Default::default());
    frame(&ctx, &mut app, vec![], Default::default());
    assert!(ctx.memory(|m| m.focused()).is_none() && app.fl.dlg.as_ref().unwrap().look.filter.query.is_empty());
}

fn key(key: egui::Key) -> Vec<egui::Event> {
    vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]
}

fn focused(ctx: &egui::Context) -> Option<egui::Id> {
    ctx.memory(|m| m.focused())
}

fn item(id: &str) -> Option<egui::Id> {
    Some(egui::Id::unique(("files-item", id)))
}

/// The keyboard on this file, as an arrow key would put it there.
fn focus(ctx: &egui::Context, app: &mut App, id: &str) {
    app.fl.dlg.as_mut().unwrap().look.focus = Some(id.into());
    (0..3).for_each(|_| drop(frame(ctx, app, vec![], Default::default())));
    assert_eq!(focused(ctx), item(id));
}

#[test]
fn the_keys_belong_to_an_open_menu_and_esc_gives_them_back_to_its_file() {
    let ctx = egui::Context::default();
    let mut app = open(&ctx, vec![row("f-1", "report.pdf", false), row("f-2", "setup.exe", false), row("f-3", "tool.dmg", false), row("f-4", "plan.docx", false)]);
    let (tx, sent) = std::sync::mpsc::channel();
    app.tx = tx;
    let saves = || sent.try_iter().filter_map(|c| if let Cmd::SaveFile { saving, .. } = c { Some((saving.id.clone(), saving.open)) } else { None }).collect::<Vec<_>>();
    for list in [false, true] {
        app.demo_files_look(list, &[]);
        // Enter and Space on a document for another program show its menu: nothing is opened without the labelled choice
        for k in [egui::Key::Enter, egui::Key::Space] {
            focus(&ctx, &mut app, "f-4");
            frame(&ctx, &mut app, key(k), Default::default());
            let menu = frame(&ctx, &mut app, vec![], Default::default());
            assert!(menu.iter().any(|(l, _)| l == "Open") && saves().is_empty() && app.media.viewer.is_none(), "{k:?}, list {list}: {menu:?}");
            // Esc closes the menu, and the keyboard is on its file again, not in the search box
            frame(&ctx, &mut app, key(egui::Key::Escape), Default::default());
            (0..3).for_each(|_| drop(frame(&ctx, &mut app, vec![], Default::default())));
            assert_eq!(focused(&ctx), item("f-4"), "{k:?}, list {list}");
        }
        // the arrow keys move in the menu, not among the files behind it: Enter then acts on the file whose menu it is
        focus(&ctx, &mut app, "f-2");
        frame(&ctx, &mut app, key(egui::Key::Enter), Default::default());
        frame(&ctx, &mut app, vec![], Default::default());
        frame(&ctx, &mut app, key(egui::Key::ArrowDown), Default::default());
        frame(&ctx, &mut app, vec![], Default::default());
        assert!(![item("f-1"), item("f-3"), item("f-4")].contains(&focused(&ctx)), "list {list}");
        frame(&ctx, &mut app, key(egui::Key::Enter), Default::default());
        frame(&ctx, &mut app, vec![], Default::default());
        assert_eq!(saves(), [("f-2".to_string(), false)], "list {list}");
        let done = app.fl.busy[0].clone();
        app.on_saved(&done, app.fl.life, Err(String::new()));
    }
}

#[test]
fn a_menu_opened_with_the_mouse_has_the_keys_too() {
    let ctx = egui::Context::default();
    let mut app = open(&ctx, vec![row("f-1", "report.pdf", false), row("f-2", "setup.exe", false), row("f-3", "tool.dmg", false)]);
    let (tx, sent) = std::sync::mpsc::channel();
    app.tx = tx;
    app.demo_files_look(true, &[]);
    let right = egui::PointerButton::Secondary;
    // Down and Enter in the menu save the file whose menu it is (its first line), whatever had the keyboard before
    let saved_by_keys = |app: &mut App, what: &str| {
        for k in [None, Some(egui::Key::ArrowDown), None, Some(egui::Key::Enter), None] {
            frame(&ctx, app, k.map_or_else(Vec::new, key), Default::default());
        }
        let saves: Vec<String> = sent.try_iter().filter_map(|c| if let Cmd::SaveFile { saving, .. } = c { Some(saving.id.clone()) } else { None }).collect();
        assert!(app.media.viewer.is_none() && app.fl.dlg.as_ref().unwrap().look.filter.query.is_empty(), "{what}");
        if let Some(done) = app.fl.busy.first().cloned() {
            app.on_saved(&done, app.fl.life, Err(String::new()));
        }
        (0..3).for_each(|_| drop(frame(&ctx, app, vec![], Default::default())));
        saves
    };
    focus(&ctx, &mut app, "f-2");
    press(&ctx, &mut app, "setup.exe,", right, Default::default());
    assert_eq!(saved_by_keys(&mut app, "its own file"), ["f-2"], "a right click on the file that has the keyboard");
    focus(&ctx, &mut app, "f-1");
    press(&ctx, &mut app, "tool.dmg,", right, Default::default());
    assert_eq!(saved_by_keys(&mut app, "another file"), ["f-3"], "a right click on another file");
    focus(&ctx, &mut app, "f-1");
    press(&ctx, &mut app, "Actions for setup.exe", egui::PointerButton::Primary, Default::default());
    assert_eq!(saved_by_keys(&mut app, "⋯"), ["f-2"], "a click on ⋯");
    // a line picked with Enter leaves the keyboard on its file, not in the search box
    assert!([item("f-2"), item("f-2").map(|i| i.with("more"))].contains(&focused(&ctx)), "{:?}", focused(&ctx));
}

#[test]
fn the_file_has_the_keyboard_again_when_the_player_closes() {
    let ctx = egui::Context::default();
    let mut app = open(&ctx, vec![row("f-0", "notes.txt", false), row("f-1", "song.mp3", false)]);
    (app.tx, app.pics.video_ok) = (std::sync::mpsc::channel().0, true);
    focus(&ctx, &mut app, "f-0");
    click(&ctx, &mut app, "song.mp3,", Default::default());
    assert!(app.media.player.is_some());
    let both = |app: &mut App| {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            app.show_player(ui);
            app.files_ui(ui);
        });
        out.textures_delta.clear();
    };
    (0..5).for_each(|_| both(&mut app));
    assert!(![item("f-0"), item("f-1")].contains(&focused(&ctx)));
    app.media.player = None;
    (0..8).for_each(|_| both(&mut app));
    assert_eq!(focused(&ctx), item("f-1"));
}

#[test]
fn the_file_has_the_keyboard_again_when_the_viewer_closes() {
    let ctx = egui::Context::default();
    let mut app = open(&ctx, vec![row("f-0", "notes.txt", false), row("f-1", "more.txt", false)]);
    app.tx = std::sync::mpsc::channel().0;
    click(&ctx, &mut app, "more.txt,", Default::default());
    assert!(app.media.viewer.is_some());
    // (as the app draws them: the viewer, then the window under it)
    let both = |app: &mut App| {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            app.show_viewer(ui);
            app.files_ui(ui);
        });
        out.textures_delta.clear();
    };
    (0..5).for_each(|_| both(&mut app));
    assert_ne!(focused(&ctx), item("f-1"));
    app.media.viewer = None;
    (0..8).for_each(|_| both(&mut app));
    assert_eq!(focused(&ctx), item("f-1"));
    // the same when Preview was picked with the mouse from the menu of "⋯" (which had the focus then)
    focus(&ctx, &mut app, "f-1");
    click(&ctx, &mut app, "Actions for notes.txt", Default::default());
    click(&ctx, &mut app, "Preview", Default::default());
    assert_eq!(app.media.viewer.as_ref().map(|f| f.id.as_str()), Some("f-0"));
    (0..5).for_each(|_| both(&mut app));
    app.media.viewer = None;
    (0..8).for_each(|_| both(&mut app));
    assert_eq!(focused(&ctx), item("f-0"));
    // Enter or Space straight after a right click only closes the menu: the file behind it is not previewed
    for k in [egui::Key::Enter, egui::Key::Space] {
        press(&ctx, &mut app, "notes.txt,", egui::PointerButton::Secondary, Default::default());
        assert!(frame(&ctx, &mut app, vec![], Default::default()).iter().any(|(l, _)| l == "Save as…"));
        frame(&ctx, &mut app, key(k), Default::default());
        let seen = frame(&ctx, &mut app, vec![], Default::default());
        assert!(app.media.viewer.is_none() && !seen.iter().any(|(l, _)| l == "Save as…"), "{k:?}: {seen:?}");
        (0..2).for_each(|_| drop(frame(&ctx, &mut app, vec![], Default::default())));
        assert_eq!(focused(&ctx), item("f-0"), "{k:?}");
    }
    frame(&ctx, &mut app, key(egui::Key::Enter), Default::default());
    assert!(app.media.viewer.is_some(), "with no menu, Enter previews as before");
}

#[test]
fn a_file_that_is_being_opened_is_still_tried_and_counted_by_save_all() {
    let ctx = egui::Context::default();
    let mut app = open(&ctx, vec![]);
    let (tx, sent) = std::sync::mpsc::channel();
    app.tx = tx;
    let started = || sent.try_iter().filter_map(|c| if let Cmd::SaveFile { saving, life, .. } = c { Some((saving, life)) } else { None }).collect::<Vec<_>>();
    let files = |ids: &[&str]| ids.iter().map(|id| (id.to_string(), "plan.docx".to_string())).collect::<Vec<_>>();
    app.file_action("f-0", "plan.docx", true);
    assert!(started().len() == 1 && app.fl.busy[0].open);
    // (it cannot be saved while it is on its way to the open folder: said, not passed over in silence)
    app.save_all(files(&["f-0"]));
    assert_eq!(app.fl.note.as_ref().unwrap().text(), "Saved 0 of 1 file to Downloads; the others failed or were cancelled");
    app.save_all(files(&["f-0", "f-1"]));
    let going = started();
    assert_eq!(going.len(), 1);
    app.on_saved(&going[0].0, going[0].1, Ok((PathBuf::from("/x"), true)));
    assert_eq!(app.fl.note.as_ref().unwrap().text(), "Saved 1 of 2 files to Downloads; the others failed or were cancelled");
    app.clean_open_dir();
}

#[test]
fn what_a_save_all_refuses_or_a_second_one_does_not_wipe_what_a_single_save_said() {
    let ctx = egui::Context::default();
    let mut app = open(&ctx, vec![]);
    let (tx, sent) = std::sync::mpsc::channel();
    app.tx = tx;
    app.burn.files.borrow_mut().insert("f-6".into());
    let started = || sent.try_iter().filter_map(|c| if let Cmd::SaveFile { saving, life, .. } = c { Some((saving, life)) } else { None }).collect::<Vec<_>>();
    let files = |ids: &[&str]| ids.iter().map(|id| (id.to_string(), "a.txt".to_string())).collect::<Vec<_>>();
    app.save_all(files(&["f-0", "f-1", "f-2", "f-3"]));
    let mut going = started();
    app.file_action("s-1", "one.txt", false);
    let single = started().remove(0);
    app.on_saved(&single.0, single.1, Ok((PathBuf::from("/x/one.txt"), false)));
    let warned = "Saved to /x/one.txt (could not mark it as downloaded: do not open it unless you trust it)";
    // a second "Save N files" while the first runs: a burn-on-read file, and one that is on its way already
    app.save_all(files(&["f-6", "f-0"]));
    assert_eq!(app.fl.note.as_ref().unwrap().text(), warned);
    // (what runs or waits already is not taken a second time: no second copy in Downloads)
    assert_eq!(app.fl.queue.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["f-3", "f-6"]);
    app.save_all(files(&["f-3", "f-1", "f-6"]));
    assert_eq!(app.fl.queue.len(), 2);
    while let Some((saving, life)) = going.pop() {
        app.on_saved(&saving, life, Ok((PathBuf::from("/x"), true)));
        if !app.fl.queue.is_empty() || app.fl.busy.iter().any(|s| s.batch) {
            assert_eq!(app.fl.note.as_ref().unwrap().text(), warned, "after {}", saving.id);
        }
        going.extend(started());
    }
    assert_eq!(app.fl.note.as_ref().unwrap().text(), format!("{warned}  ·  Saved 4 of 5 files to Downloads; the others failed or were cancelled"));
    // the line wraps (a long path, the warning, the batch's line): the list makes room, and its buttons stay inside the window
    app.note(format!("Saved to /{} (could not mark it as downloaded: do not open it unless you trust it)  ·  {warned}", "folder with a long name/".repeat(12)), Some(PathBuf::from("/x")));
    app.demo_files((0..40).map(|n| row(&format!("f-{n}"), "a.txt", false)).collect());
    (0..3).for_each(|_| drop(frame(&ctx, &mut app, vec![], Default::default())));
    let seen = frame(&ctx, &mut app, vec![], Default::default());
    let y = seen.iter().find(|(l, _)| l == "Dismiss").expect("the note's button").1.y;
    assert!(y < 770.0, "Dismiss at {y}: the window ends at 780");
}

#[test]
fn a_filter_with_few_matches_stops_fetching_after_a_few_pages_and_then_asks() {
    let ctx = egui::Context::default();
    let mut app = open(&ctx, (0..PER_PAGE).map(|n| row(&format!("f-{n}"), &format!("photo {n}.png"), true)).collect());
    let (tx, sent) = std::sync::mpsc::channel();
    app.tx = tx;
    let look = |app: &mut App, kind: Kind| {
        let l = &mut app.fl.dlg.as_mut().unwrap().look;
        (l.filter.kind, l.stale) = (Some(kind), true);
    };
    look(&mut app, Kind::Video);
    // the server answers each page with files that do not match
    let answer = |app: &mut App, ctx: &egui::Context| {
        let (mut pages, mut said) = (0, None);
        for _ in 0..12 {
            let seen = frame(ctx, app, vec![], Default::default());
            for c in sent.try_iter() {
                let Cmd::ChannelFiles { channel, page, seq, .. } = c else { continue };
                pages += 1;
                assert!(seen.iter().any(|(l, _)| l.contains("Looking through older files")), "{seen:?}");
                // (a screen reader hears the count when loading has settled, not for every page)
                let counts: HashSet<&str> = seen.iter().filter(|(l, _)| l.ends_with(" files")).map(|(l, _)| l.as_str()).collect();
                assert_eq!(counts.len(), 1, "one count, as label or as value: {counts:?}");
                let count = counts.into_iter().next().map(str::to_string);
                assert_eq!(*said.get_or_insert(count.clone()), count);
                let rows = (0..PER_PAGE).map(|n| row(&format!("g-{page}-{n}"), "other.png", true)).collect();
                app.on_channel_files(channel, page, seq, Ok(Page { rows, sent: PER_PAGE }));
            }
        }
        pages
    };
    assert_eq!(answer(&mut app, &ctx), usize::from(AUTO_PAGES));
    let seen = frame(&ctx, &mut app, vec![], Default::default());
    let has = |what: &str| seen.iter().any(|(l, _)| l.contains(what));
    assert!(has("Load more") && has("No files match among those loaded so far") && !has("Looking through"), "{seen:?}");
    assert!(has(&format!("0 of {} files", PER_PAGE * 4)), "{seen:?}");
    // another kind, picked in the toolbar, starts the count again
    click(&ctx, &mut app, "Audio", Default::default());
    assert_eq!(answer(&mut app, &ctx), usize::from(AUTO_PAGES));
    click(&ctx, &mut app, "Load more", Default::default());
    assert_eq!(answer(&mut app, &ctx), usize::from(AUTO_PAGES) + 1, "asked for: that page and a few more");
    // clearing the filters starts it again
    let pages = app.fl.dlg.as_ref().unwrap().page;
    click(&ctx, &mut app, "Clear filters", Default::default());
    assert_eq!(app.fl.dlg.as_ref().unwrap().auto, 0);
    look(&mut app, Kind::Sound);
    assert!(answer(&mut app, &ctx) > 0 && app.fl.dlg.as_ref().unwrap().page > pages);
}

#[test]
fn a_typed_name_is_asked_of_the_server_once_and_its_files_join_the_list() {
    let ctx = egui::Context::default();
    let mut app = open(&ctx, (0..PER_PAGE).map(|n| row(&format!("f-{n}"), &format!("photo {n}.png"), true)).collect());
    let (tx, sent) = std::sync::mpsc::channel();
    app.tx = tx;
    let run = |app: &mut App| (0..40).map(|_| frame(&ctx, app, vec![], Default::default())).last().unwrap();
    let asked = || sent.try_iter().filter_map(|c| match c { Cmd::ChannelFiles { channel, words, page, seq, .. } => Some((channel, words, page, seq)), _ => None }).collect::<Vec<_>>();
    click(&ctx, &mut app, "Search file names", Default::default());
    frame(&ctx, &mut app, vec![egui::Event::Text("plan".into())], Default::default());
    assert!(asked().is_empty(), "not while it is still being typed");
    let seen = run(&mut app);
    let calls = asked();
    assert_eq!(calls.iter().map(|c| (c.1.as_str(), c.2)).collect::<Vec<_>>(), [("plan", 0)], "one search, and no walk through the pages");
    assert!(seen.iter().any(|(l, _)| l.contains("Searching")), "{seen:?}");
    // an old file, a file held already and a burned one: the first joins the list
    app.burn.gone_files.insert("gone".into());
    let rows = vec![row("old", "plan.pdf", false), row("f-1", "plan.pdf", false), row("gone", "plan.pdf", false)];
    app.on_files_found(calls[0].0.clone(), calls[0].3, Ok(Page { sent: 3, rows }));
    let seen = run(&mut app);
    assert!(seen.iter().any(|(l, _)| l.contains(&format!("1 of {} files", PER_PAGE + 1))), "{seen:?}");
    assert!(asked().is_empty(), "and not asked again");
    // the server's first matches are not all: older pages can still be loaded, and what only the search brought goes with the words
    click(&ctx, &mut app, "Load more", Default::default());
    let more = asked();
    assert_eq!(more.iter().map(|c| (c.1.as_str(), c.2)).collect::<Vec<_>>(), [("", 1)]);
    app.on_channel_files(more[0].0.clone(), 1, more[0].3, Ok(Page { sent: PER_PAGE, rows: vec![] })); // (there is more)
    let held = |app: &App| app.fl.dlg.as_ref().unwrap().rows.iter().any(|r| r.id == "old");
    app.fl.dlg.as_mut().unwrap().look.filter.query.clear();
    app.fl.dlg.as_mut().unwrap().look.stale = true;
    run(&mut app);
    assert!(!held(&app) && app.fl.dlg.as_ref().unwrap().rows.len() == PER_PAGE);
    // the same words are then asked again
    click(&ctx, &mut app, "Search file names", Default::default());
    frame(&ctx, &mut app, vec![egui::Event::Text("plan".into())], Default::default());
    run(&mut app);
    let calls = asked();
    assert_eq!(calls.iter().map(|c| c.1.as_str()).collect::<Vec<_>>(), ["plan"]);
    app.on_files_found(calls[0].0.clone(), calls[0].3, Ok(Page { sent: 1, rows: vec![row("old", "plan.pdf", false)] }));
    assert!(held(&app));
    // an answer for a window since closed is dropped; a search that fails says so and walks the pages as before
    app.on_files_found(calls[0].0.clone(), calls[0].3 + 1, Ok(Page { sent: 1, rows: vec![row("x", "plan.txt", false)] }));
    frame(&ctx, &mut app, vec![egui::Event::Text("x".into())], Default::default());
    run(&mut app);
    let calls = asked();
    assert_eq!(calls[0].1, "planx");
    app.on_files_found(calls[0].0.clone(), calls[0].3, Err("no".into()));
    let seen = run(&mut app);
    assert!(seen.iter().any(|(l, _)| l.contains("the server search failed")) && seen.iter().any(|(l, _)| l == "Load more"), "{seen:?}");
    click(&ctx, &mut app, "Retry search", Default::default());
    assert_eq!(asked().iter().map(|c| c.1.as_str()).collect::<Vec<_>>(), ["planx"]);
}

#[test]
fn a_failed_check_of_the_messages_can_be_asked_again() {
    let ctx = egui::Context::default();
    let mut app = open(&ctx, vec![row("f-1", "a.png", true)]);
    app.caps.burn = false;
    let (tx, sent) = std::sync::mpsc::channel();
    app.tx = tx;
    let asked = || sent.try_iter().filter_map(|c| match c { Cmd::PostKinds { ids, seq } => Some((ids, seq)), _ => None }).collect::<Vec<_>>();
    assert!(!app.is_burn_file("f-1"), "not offered: nothing locked");
    // offered while the window is open: what is listed is locked and asked about, once
    app.on_burn_offered(true, 600);
    let calls = asked();
    assert_eq!((calls.len(), app.is_burn_file("f-1")), (1, true));
    let seen = frame(&ctx, &mut app, vec![], Default::default());
    assert!(!seen.iter().any(|(l, _)| l == "Check again"), "not while it is asked");
    app.on_post_kinds(calls[0].1, &calls[0].0, Err("no".into()));
    click(&ctx, &mut app, "Check again", Default::default());
    assert_eq!(asked(), calls);
}

#[test]
fn five_thousand_files_draw_and_ask_only_for_what_is_in_view_and_the_keys_reach_the_last() {
    let ctx = egui::Context::default();
    let rows = (0..5000).map(|n| row(&format!("f-{n}"), &format!("photo {n}.png"), true)).collect();
    let mut app = open(&ctx, rows);
    let seen = frame(&ctx, &mut app, vec![], Default::default());
    let drawn = seen.iter().filter(|(l, _)| l.starts_with("photo ")).count();
    assert!((5..=40).contains(&drawn), "{drawn} tiles drawn");
    let asked = app.pics.want_files.borrow().len();
    assert!(asked > 0 && asked <= drawn, "{asked} pictures asked for: only for the tiles in sight");
    app.fl.dlg.as_mut().unwrap().look.focus = Some("f-0".into());
    (0..3).for_each(|_| drop(frame(&ctx, &mut app, vec![], Default::default())));
    assert_eq!(focused(&ctx), item("f-0"));
    frame(&ctx, &mut app, key(egui::Key::Tab), Default::default());
    assert_eq!(focused(&ctx), item("f-0").map(|i| i.with("more")), "Tab goes from a file to its menu");
    let back = egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::SHIFT };
    frame(&ctx, &mut app, vec![back], egui::Modifiers::SHIFT);
    (0..2).for_each(|_| drop(frame(&ctx, &mut app, vec![], Default::default())));
    assert_eq!(focused(&ctx), item("f-0"));
    frame(&ctx, &mut app, key(egui::Key::End), Default::default());
    (0..4).for_each(|_| drop(frame(&ctx, &mut app, vec![], Default::default())));
    assert_eq!(focused(&ctx), item("f-4999"), "a line that was not drawn");
    frame(&ctx, &mut app, key(egui::Key::ArrowLeft), Default::default());
    (0..4).for_each(|_| drop(frame(&ctx, &mut app, vec![], Default::default())));
    assert_eq!(focused(&ctx), item("f-4998"));
}

#[test]
fn selected_files_are_saved_a_few_at_a_time_with_one_line_at_the_end() {
    let ctx = egui::Context::default();
    let mut app = open(&ctx, (0..7).map(|n| row(&format!("f-{n}"), &format!("doc {n}.txt"), false)).collect());
    let (tx, sent) = std::sync::mpsc::channel();
    app.tx = tx;
    app.burn.files.borrow_mut().insert("f-6".into()); // never saved, however it is asked for
    click(&ctx, &mut app, "doc 0.txt,", egui::Modifiers::COMMAND);
    assert!(app.media.viewer.is_none(), "selecting does not preview");
    let picked = |app: &App| app.fl.dlg.as_ref().unwrap().look.picked.len();
    // the keyboard goes on from the file that was clicked: Cmd/Ctrl+A selects all that can be
    let a = egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
    frame(&ctx, &mut app, vec![a], egui::Modifiers::COMMAND);
    assert_eq!(picked(&app), 6);
    // what a filter hides is selected no longer: "Save N files" saves what is in sight
    let look = |app: &mut App, q: &str| {
        let l = &mut app.fl.dlg.as_mut().unwrap().look;
        (l.filter.query, l.stale) = (q.into(), true);
    };
    look(&mut app, "doc 0");
    frame(&ctx, &mut app, vec![], Default::default());
    assert_eq!(picked(&app), 1);
    look(&mut app, "");
    frame(&ctx, &mut app, vec![], Default::default());
    click(&ctx, &mut app, "doc 5.txt,", egui::Modifiers::SHIFT);
    click(&ctx, &mut app, "doc 6.txt,", Default::default()); // with a selection, a click selects
    assert_eq!(picked(&app), 6);
    click(&ctx, &mut app, "Save 6 files", Default::default());
    let started = || sent.try_iter().filter_map(|c| if let Cmd::SaveFile { saving, life, .. } = c { Some((saving, life)) } else { None }).collect::<Vec<_>>();
    let mut going = started();
    // (one place stays free: a single Save or Open still starts while they run)
    assert_eq!((going.len(), app.fl.queue.len(), picked(&app)), (MAX_BUSY - 1, 3, 0));
    app.file_action("s-9", "one.txt", false);
    let single = started().remove(0);
    app.on_saved(&single.0, single.1, Ok((PathBuf::from("/x/one.txt"), false)));
    let warned = "Saved to /x/one.txt (could not mark it as downloaded: do not open it unless you trust it)";
    assert_eq!(app.fl.note.as_ref().unwrap().text(), warned, "the next file of the batch does not wipe what a single save said");
    let mut n = 0;
    while let Some((saving, life)) = going.pop() {
        n += 1;
        assert!(saving.batch && app.fl.note.as_ref().unwrap().text() == warned);
        app.on_saved(&saving, life, if n == 2 { Err("no".into()) } else { Ok((PathBuf::from("/x"), true)) });
        going.extend(started());
    }
    assert_eq!(n, 6);
    assert_eq!(app.fl.note.as_ref().unwrap().text(), format!("{warned}  ·  Saved 5 of 6 files to Downloads; the others failed or were cancelled (first failure: doc 3.txt: no)"));
    assert!(app.fl.batch.is_none() && app.fl.busy.is_empty());
    // asked for while single saves fill every place: it starts when one of them ends
    (0..MAX_BUSY).for_each(|n| app.file_action(&format!("s-{n}"), "a.txt", false));
    let singles = started();
    app.save_all((0..6).map(|n| (format!("f-{n}"), "a.txt".into())).collect());
    assert_eq!((started().len(), app.fl.queue.len()), (0, 6));
    app.on_saved(&singles[0].0, singles[0].1, Err("no".into()));
    let going = started();
    assert_eq!((going.len(), app.fl.queue.len()), (1, 5));
    assert_eq!(app.fl.note.as_ref().unwrap().text(), "Could not save a.txt: no", "a failure is said while the batch goes on");
    // "Cancel all" drops what waits and ends what runs, and the line counts them all
    app.note_clicks((false, false, true));
    assert!(app.fl.queue.is_empty() && going[0].0.cancel.is_on() && !singles[1].0.cancel.is_on());
    app.on_saved(&going[0].0, going[0].1, Err("cancelled".into()));
    assert_eq!(app.fl.note.as_ref().unwrap().text(), "Could not save a.txt: no  ·  Saved 0 of 6 files to Downloads; the others failed or were cancelled");
}

#[test]
fn sizes_a_server_made_up_do_not_overflow_the_sum() {
    let ctx = egui::Context::default();
    let mut app = open(&ctx, ["f-1", "f-2"].map(|id| Row { size: i64::MAX, ..row(id, "a.txt", false) }).into());
    app.demo_files_look(false, &["f-1", "f-2"]);
    let seen = frame(&ctx, &mut app, vec![], Default::default());
    let want = format!("2 selected ({})", media::human_size(i64::MAX));
    assert!(seen.iter().any(|(l, _)| l.contains(&want)), "{seen:?}");
}

#[test]
fn a_shift_click_without_a_selection_starts_one_and_never_uses_an_old_start() {
    let ctx = egui::Context::default();
    let mut app = open(&ctx, (0..6).map(|n| row(&format!("f-{n}"), &format!("doc {n}.txt"), false)).collect());
    app.tx = std::sync::mpsc::channel().0;
    let picked = |app: &App| {
        let mut ids: Vec<String> = app.fl.dlg.as_ref().unwrap().look.picked.iter().cloned().collect();
        ids.sort();
        ids.join(" ")
    };
    // after a selection that no click began (Cmd+A, what a "Save all" could not save) Shift+click adds, and is where the next range starts
    app.demo_files_look(false, &["f-0", "f-2"]);
    click(&ctx, &mut app, "doc 2.txt,", egui::Modifiers::SHIFT);
    assert_eq!(picked(&app), "f-0 f-2");
    click(&ctx, &mut app, "doc 4.txt,", egui::Modifiers::SHIFT);
    assert_eq!(picked(&app), "f-0 f-2 f-3 f-4");
    click(&ctx, &mut app, "Clear selection", Default::default());
    // a start that a filter hides counts no longer: the next Shift+click is the new one
    let d = app.fl.dlg.as_mut().unwrap();
    (d.rows[0].name, d.look.stale) = ("old.txt".into(), true);
    click(&ctx, &mut app, "doc 1.txt,", egui::Modifiers::COMMAND);
    click(&ctx, &mut app, "old.txt,", egui::Modifiers::COMMAND);
    let l = &mut app.fl.dlg.as_mut().unwrap().look;
    (l.filter.query, l.stale) = ("doc".into(), true);
    click(&ctx, &mut app, "doc 3.txt,", egui::Modifiers::SHIFT);
    assert_eq!(picked(&app), "f-1 f-3");
    click(&ctx, &mut app, "doc 5.txt,", egui::Modifiers::SHIFT);
    assert_eq!(picked(&app), "f-1 f-3 f-4 f-5");
    click(&ctx, &mut app, "Clear selection", Default::default());
    for clear in ["Clear selection", "Save 3 files", "doc 1.txt,"] {
        click(&ctx, &mut app, "doc 1.txt,", egui::Modifiers::SHIFT);
        assert!(app.media.viewer.is_none() && picked(&app) == "f-1", "{clear}: {}", picked(&app));
        if clear != "doc 1.txt," {
            click(&ctx, &mut app, "doc 3.txt,", egui::Modifiers::SHIFT);
            assert_eq!(picked(&app), "f-1 f-2 f-3", "{clear}");
        }
        click(&ctx, &mut app, clear, Default::default()); // (the last: a click on the only selected file)
        assert_eq!(picked(&app), "", "{clear}");
        click(&ctx, &mut app, "doc 5.txt,", egui::Modifiers::SHIFT);
        assert_eq!(picked(&app), "f-5", "{clear}");
        click(&ctx, &mut app, "Clear selection", Default::default());
    }
}

#[test]
fn an_open_menu_stays_when_failed_files_are_selected_again() {
    let ctx = egui::Context::default();
    let mut app = open(&ctx, vec![row("f-1", "tool.dmg", false), row("f-2", "b.txt", false)]);
    app.tx = std::sync::mpsc::channel().0;
    click(&ctx, &mut app, "tool.dmg,", Default::default());
    pick_again(app.fl.dlg.as_mut().unwrap(), &HashSet::from(["f-2".to_string()]));
    (0..3).for_each(|_| drop(frame(&ctx, &mut app, vec![], Default::default())));
    assert!(frame(&ctx, &mut app, vec![], Default::default()).iter().any(|(l, _)| l == "Save as…"));
    assert_eq!(app.fl.dlg.as_ref().unwrap().look.picked, HashSet::from(["f-2".to_string()]));
}

#[test]
fn the_sum_of_a_save_all_says_what_failed_and_stays_when_a_single_save_ends_later() {
    let ctx = egui::Context::default();
    let mut app = open(&ctx, vec![row("f-0", "a.txt", false), row("f-1", "b.txt", false), row("f-2", "c.txt", false)]);
    let (tx, sent) = std::sync::mpsc::channel();
    app.tx = tx;
    let started = || sent.try_iter().filter_map(|c| if let Cmd::SaveFile { saving, life, .. } = c { Some((saving, life)) } else { None }).collect::<Vec<_>>();
    let said = |app: &App| app.fl.note.as_ref().unwrap().text();
    app.file_action("s-1", "one.txt", false);
    let single = started().remove(0);
    app.save_all(vec![("f-0".into(), "a.txt".into()), ("f-1".into(), "b\u{202e}\n.txt".into()), ("f-2".into(), "c.txt".into())]);
    let going = started();
    app.on_saved(&going[0].0, going[0].1, Ok((PathBuf::from("/x/a.txt"), false)));
    app.on_saved(&going[1].0, going[1].1, Err(format!("disk\nfull {}", "x".repeat(900))));
    app.on_saved(&going[2].0, going[2].1, Err("another reason".into()));
    let sum = said(&app);
    assert!(sum.starts_with("Saved 1 of 3 files to Downloads; the others failed or were cancelled (first failure: b") && sum.contains(".txt: diskfull x"), "{sum}");
    assert!(sum.contains("(1 could not be marked as downloaded") && !sum.contains(['\n', '\u{202e}']) && sum.chars().count() < 600 && !sum.contains("another reason"), "{sum}");
    // they are selected again, to try once more
    assert_eq!(app.fl.dlg.as_ref().unwrap().look.picked, HashSet::from(["f-1".to_string(), "f-2".to_string()]));
    // what is said later stands beside it, each in the place of the one before
    app.on_saved(&single.0, single.1, Ok((PathBuf::from("/x/one.txt"), true)));
    assert_eq!(said(&app), format!("Saved to /x/one.txt  ·  {sum}"));
    app.on_public_link(app.fl.life, app.fl.link_seq, Err("no".into()));
    assert_eq!(said(&app), format!("Could not get a public link: no  ·  {sum}"));
    // the next save, or Dismiss, ends it
    app.file_action("s-2", "two.txt", false);
    assert!(app.fl.note.is_none());
    let two = started().remove(0);
    app.on_saved(&two.0, two.1, Err("no".into()));
    assert_eq!(said(&app), "Could not save two.txt: no");
    app.note_clicks((false, true, false));
    assert!(app.fl.note.is_none());
}

#[test]
fn a_long_name_keeps_its_extension_everywhere() {
    let name = format!("{}.zip", "n".repeat(126));
    let page = |name: &str| parse_page(&serde_json::json!({"order": ["f-1"], "file_infos": {"f-1": {"name": name}}}), "ch").rows;
    let rows = page(&name);
    assert_eq!((rows[0].name.as_str(), rows[0].raw_name.as_str()), (name.as_str(), name.as_str()), "the tooltip shows the whole name");
    assert_eq!(arrange(&rows, &Filter { query: ".zip".into(), ..Default::default() }), [0]);
    assert!(is_risky(&page(&name.replace(".zip", ".exe"))[0].raw_name));
    let ctx = egui::Context::default();
    let mut app = open(&ctx, vec![]);
    app.tx = std::sync::mpsc::channel().0;
    app.file_action("f-1", &name, false);
    assert!(app.fl.busy[0].name.ends_with(".zip") && app.fl.busy[0].name.chars().count() == NAME_CHARS);
    // also with the widest letters where the cut leaves them
    let wide = [format!("{}{}.zip", "W".repeat(60), "i".repeat(236)), format!("{}{}.zip", "i".repeat(236), "W".repeat(60))];
    ctx.set_fonts(crate::font_definitions());
    // and with hundreds of marks that have no width between wide letters (`elided`: `text` is the whole text, also when its end is not drawn)
    for (ends, width) in [4, 6, 11].into_iter().flat_map(|n| [100.0, 136.0, 200.0].map(|w| (n, w))) {
        let marks = format!("{0}{1}{0}.zip", "W".repeat(ends), "\u{301}".repeat(280));
        let mut lines = Vec::new();
        ctx.run_ui(Default::default(), |ui| lines.push(name_line(ui, &marks, width))).textures_delta.clear();
        assert!(!lines[0].elided && lines[0].text().ends_with(".zip") && lines[0].size().x <= width, "{ends}, {width}: {}", lines[0].text());
    }
    for (name, width) in wide.iter().chain([&name]).flat_map(|n| [100.0, 144.0, 200.0, 500.0].map(|w| (n, w))) {
        let mut lines = Vec::new();
        ctx.run_ui(Default::default(), |ui| lines.push(name_line(ui, name, width))).textures_delta.clear();
        let line = &lines[0];
        assert!(!line.elided && line.text().ends_with(".zip") && line.text().contains('…') && line.size().x <= width && line.size().x > width * 0.5, "{width}: {} of {}", line.size().x, line.text());
    }
}

#[test]
fn at_the_smallest_window_the_lines_of_many_saves_keep_their_buttons_in_it() {
    let ctx = egui::Context::default();
    let mut app = open(&ctx, (0..40).map(|n| row(&format!("f-{n}"), "a.txt", false)).collect());
    app.tx = std::sync::mpsc::channel().0;
    app.save_all((0..9).map(|n| (format!("f-{n}"), "a.txt".into())).collect());
    app.file_action("s-1", "one.txt", false);
    app.note(format!("Saved to /{} (could not mark it as downloaded: do not open it unless you trust it)", "folder with a long name/".repeat(12)), Some(PathBuf::from("/x")));
    let window = osprefs::MIN_WINDOW;
    let mut seen = Vec::new();
    (0..4).for_each(|_| seen = frame_at(window, &ctx, &mut app, vec![], Default::default()));
    assert_eq!(app.fl.busy.len(), MAX_BUSY);
    let place = |seen: &[(String, egui::Rect)], what: &str| seen.iter().find(|(l, _)| l == what).expect(what).1;
    let last = window.y - 20.0 - crate::kit::sp::S4; // (the window ends 20 above that of the app, and has a margin)
    for what in ["Cancel all", "Dismiss"] {
        assert!(place(&seen, what).bottom() <= last, "{what} at {:?}", place(&seen, what));
    }
    // in the usual window too, with files selected (their buttons are taller than the text), whatever number of lines the result has
    for (lines, picked) in (1..12).flat_map(|n| [(n, &[][..]), (n, &["f-1"][..])]) {
        app.demo_files_look(false, picked);
        app.note("a long reason ".repeat(lines * 12), Some(PathBuf::from("/x")));
        let size = vec2(1280.0, 800.0);
        let mut seen = Vec::new();
        (0..4).for_each(|_| seen = frame_at(size, &ctx, &mut app, vec![], Default::default()));
        assert!(place(&seen, "Dismiss").bottom() <= size.y - 20.0 - crate::kit::sp::S4, "{lines} {picked:?}: {:?}", place(&seen, "Dismiss"));
    }
    app.demo_files_look(false, &[]);
    // a text longer than there is room for scrolls
    app.note("a long reason ".repeat(120), None);
    (0..4).for_each(|_| seen = frame_at(window, &ctx, &mut app, vec![], Default::default()));
    let over = place(&seen, "Cancel all");
    assert!(over.bottom() <= last && place(&seen, "Dismiss").bottom() > last);
    let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -2000.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: Default::default() };
    frame_at(window, &ctx, &mut app, vec![egui::Event::PointerMoved(over.center()), wheel.clone()], Default::default());
    (0..60).for_each(|_| seen = frame_at(window, &ctx, &mut app, vec![], Default::default()));
    assert!(place(&seen, "Dismiss").bottom() <= last, "{:?}", place(&seen, "Dismiss"));
    // Extra large text and a search with no match: its words scroll, and leave the save lines room to be scrolled to the last button
    let z = 1.3;
    ctx.set_zoom_factor(z);
    app.note("Saved".into(), None);
    let l = &mut app.fl.dlg.as_mut().unwrap().look;
    (l.filter.query, l.stale) = ("nothing like it".into(), true);
    (0..4).for_each(|_| seen = frame_at(window / z, &ctx, &mut app, vec![], Default::default()));
    let last = (window.y - 20.0) / z - crate::kit::sp::S4;
    let over = place(&seen, "Cancel");
    assert!(over.bottom() <= last, "{over:?}");
    frame_at(window / z, &ctx, &mut app, vec![egui::Event::PointerMoved(over.center()), wheel], Default::default());
    (0..60).for_each(|_| seen = frame_at(window / z, &ctx, &mut app, vec![], Default::default()));
    assert!(place(&seen, "Dismiss").bottom() <= last, "{:?}", place(&seen, "Dismiss"));
}
