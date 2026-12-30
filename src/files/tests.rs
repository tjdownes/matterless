// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

use super::*;

fn tmp() -> PathBuf {
    let d = std::env::temp_dir().join(format!("matterless-test-{}-{:?}", std::process::id(), std::thread::current().id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

#[test]
fn the_windows_stream_is_the_file_name_plus_zone_identifier() {
    assert_eq!(zone_stream_path(Path::new(r"C:\Users\me\Downloads\a.docx")), std::ffi::OsString::from(r"C:\Users\me\Downloads\a.docx:Zone.Identifier"));
    assert_eq!(ZONE_TRANSFER, "[ZoneTransfer]\r\nZoneId=3\r\n");
}

#[cfg(unix)]
#[test]
fn only_a_clean_exit_counts_as_the_flag_being_set() {
    use std::os::unix::process::ExitStatusExt;
    assert!(flag_set(Ok(std::process::ExitStatus::from_raw(0))));
    assert!(!flag_set(Ok(std::process::ExitStatus::from_raw(1 << 8))));
    assert!(!flag_set(Err(io::Error::other("no such program"))));
}

#[cfg(target_os = "macos")]
#[test]
fn a_file_that_must_open_is_flagged_before_it_has_its_name() {
    let d = std::env::temp_dir().join(format!("matterless-q-test-{}", std::process::id()));
    let (p, flagged) = save_with(&d, true, "q.txt", true, &Cancel::default(), |f| f.write_all(b"x")).unwrap();
    assert!(flagged);
    let out = std::process::Command::new("/usr/bin/xattr").arg("-p").arg("com.apple.quarantine").arg(&p).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("0081;"));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn the_quarantine_value_has_the_macos_format() {
    assert_eq!(quarantine_value(0x6586_1234), "0081;65861234;Matterless;");
    assert_eq!(quarantine_value(255), "0081;ff;Matterless;");
}

#[test]
fn hostile_names_become_one_plain_name() {
    assert_eq!(safe_name("../../etc/passwd"), "passwd");
    assert_eq!(safe_name("C:\\x"), "x");
    assert_eq!(safe_name("C:\\Windows\\System32\\evil.dll"), "evil.dll");
    assert_eq!(safe_name("..\\..\\x.txt"), "x.txt");
    assert_eq!(safe_name("a/b/"), "file"); // nothing after the last separator
    assert_eq!(safe_name("\u{202E}fdp.exe"), "fdp.exe"); // the reordering mark is gone, the real extension shows
    assert_eq!(safe_name("a\u{0}b\nc\u{7}.txt"), "abc.txt");
    assert_eq!(safe_name(".bashrc"), "bashrc");
    assert_eq!(safe_name("...hidden.txt"), "hidden.txt");
    assert_eq!(safe_name(".."), "file");
    assert_eq!(safe_name("."), "file");
    assert_eq!(safe_name(""), "file");
    assert_eq!(safe_name("   "), "file");
    assert_eq!(safe_name("name. . "), "name");
    assert_eq!(safe_name("a:b*c?.txt"), "a_b_c_.txt");
    assert_eq!(safe_name("report.pdf"), "report.pdf");
    assert_eq!(safe_name("archive.tar.gz"), "archive.tar.gz");
    for n in ["CON", "con.txt", "NUL.tar.gz", "LPT1", "Com9.log", "aux "] {
        assert!(safe_name(n).starts_with('_'), "{n}");
    }
    assert_eq!(safe_name("CONSOLE.txt"), "CONSOLE.txt");
}

#[test]
fn long_and_unicode_names_are_bounded_by_characters_and_bytes() {
    let long = format!("{}.pdf", "a".repeat(300));
    let s = safe_name(&long);
    assert_eq!(s.chars().count(), NAME_CHARS);
    assert!(s.ends_with(".pdf"));
    let wide = format!("{}.png", "日".repeat(300)); // 3 bytes each
    let s = safe_name(&wide);
    assert!(s.len() <= NAME_BYTES && s.ends_with(".png") && s.chars().count() <= NAME_CHARS, "{} bytes", s.len());
    let emoji = safe_name(&"😀".repeat(300));
    assert!(emoji.len() <= NAME_BYTES);
    // a very long "extension" is not an extension: it is cut like the rest
    assert!(safe_name(&format!("x.{}", "b".repeat(400))).chars().count() <= NAME_CHARS);
    // composed and decomposed spellings stay as written (the file system decides), a fullwidth slash is an ordinary letter
    assert_eq!(safe_name("e\u{301}.txt"), "e\u{301}.txt");
    assert_eq!(safe_name("\u{e9}.txt"), "\u{e9}.txt");
    assert_eq!(safe_name("a\u{FF0F}b.txt"), "a\u{FF0F}b.txt");
    // the result is its own fixed point
    for n in ["../../etc/passwd", "\u{202E}fdp.exe", long.as_str(), "CON", ".x"] {
        assert_eq!(safe_name(&safe_name(n)), safe_name(n));
    }
}

#[test]
fn the_window_offers_no_save_for_a_burn_file_loaded_or_only_recorded() {
    let ctx = egui::Context::default();
    let mut app = demo::app(&ctx, "main");
    let frame = |app: &mut App| {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| app.files_ui(ui));
        out.textures_delta.clear();
        out.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "burn-on-read")).count()
    };
    (app.me, *app.channels, app.teams) = (Some(demo::me()), demo::channels(), demo::teams());
    app.current = Some(app.channels[0].id.clone());
    app.open_files();
    app.demo_files(["f-1", "f-2", "f-3"].map(|id| Row { id: id.into(), post: String::new(), raw_name: "a.png".into(), name: "a.png".into(), size: 1, user_id: String::new(), create_at: 1, thumb: false, video: false }).into());
    assert_eq!((frame(&mut app), frame(&mut app)), (0, 0));
    app.posts = vec![serde_json::from_value(json!({"id": "p", "user_id": "u", "channel_id": "c", "message": "x", "type": "burn_on_read", "metadata": {"files": [{"id": "f-1", "name": "a.png"}]}})).unwrap()];
    assert_eq!(frame(&mut app), 1);
    app.burn.files.borrow_mut().insert("f-2".into());
    assert_eq!(frame(&mut app), 2);
    app.posts.clear();
    assert_eq!(frame(&mut app), 1);
}

/// Its row would ask for the picture again, and so let an answer from before the burn back in.
#[test]
fn a_burned_file_leaves_the_window_and_is_not_asked_for_again() {
    let ctx = egui::Context::default();
    let mut app = demo::app(&ctx, "main");
    let frame = |app: &mut App| demo::frame(app, vec![]);
    frame(&mut app); // the demo's sign-in
    let (tx, sent) = std::sync::mpsc::channel();
    app.tx = tx;
    let asked = |id: &str| sent.try_iter().filter(|c| matches!(c, Cmd::Media(Key::Tile(x)) if x == id)).count();
    let rows = || ["f-1", "f-2"].map(|id| Row { id: id.into(), post: String::new(), raw_name: "a.png".into(), name: "a.png".into(), size: 1, user_id: String::new(), create_at: 1, thumb: true, video: false }).to_vec();
    app.open_files();
    app.demo_files(rows());
    (0..3).for_each(|_| frame(&mut app));
    assert_eq!(asked("f-1"), 1);
    let post = serde_json::from_value(json!({"id": "p", "user_id": "u", "channel_id": "c", "message": "x", "type": "burn_on_read", "metadata": {"files": [{"id": "f-1", "name": "a.png"}]}})).unwrap();
    app.posts.push(post);
    app.drop_post("p".into(), String::new());
    for listed_again in [false, true] {
        if listed_again {
            app.fl.dlg.as_mut().unwrap().loading = true; // a page that was on its way
            app.demo_files(rows());
        }
        assert_eq!(app.fl.dlg.as_ref().unwrap().rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["f-2"]);
        app.pics.want_files.borrow_mut().push(("f-1".into(), Want::Tile)); // whatever else may list it
        (0..3).for_each(|_| frame(&mut app));
        assert_eq!(asked("f-1"), 0);
        app.on_picture(Key::Tile("f-1".into()), Ok(media::Rgba { width: 1, height: 1, data: vec![9; 4] }));
        assert!(!app.pics.tiles.contains_key(&Key::Tile("f-1".into())) && app.pics.tiles.contains_key(&Key::Tile("f-2".into())));
    }
}

#[test]
fn tiles_are_asked_for_a_few_at_a_time_and_kept_apart_from_the_pictures() {
    let ctx = egui::Context::default();
    let mut app = demo::app(&ctx, "main");
    let frame = |app: &mut App| demo::frame(app, vec![]);
    frame(&mut app);
    let (tx, sent) = std::sync::mpsc::channel();
    app.tx = tx;
    let asked = || sent.try_iter().filter_map(|c| match c { Cmd::Media(k @ (Key::Tile(_) | Key::Thumb(_))) => Some(k), _ => None }).collect::<Vec<_>>();
    let rows = (0..12).map(|i| Row { id: format!("f-{i}"), post: String::new(), raw_name: "a.png".into(), name: "a.png".into(), size: 1, user_id: String::new(), create_at: 100 - i, thumb: true, video: false }).collect();
    app.open_files();
    app.demo_files(rows);
    (0..4).for_each(|_| frame(&mut app));
    let first = asked();
    assert_eq!(first.len(), pics::TILES_IN_FLIGHT, "no more until one arrives");
    assert!(first.iter().all(|k| matches!(k, Key::Tile(_))));
    app.on_picture(first[0].clone(), Ok(media::Rgba { width: 1, height: 1, data: vec![9; 4] }));
    (0..2).for_each(|_| frame(&mut app));
    assert_eq!(asked().len(), 1);
    assert!(matches!(app.pics.tiles[&first[0]].0, PicState::Ready(_)) && !app.pics.files.contains_key("f-0"));
    app.demo_files_look(true, &[]);
    app.pics.tiles.clear();
    app.pics.want_files.borrow_mut().clear(); // (what the grid's last frame said)
    (0..3).for_each(|_| frame(&mut app));
    let list = asked();
    assert!(list.iter().any(|k| matches!(k, Key::Thumb(_))), "the list's small pictures are the server's thumbnails: {list:?}");
    // the least recently drawn go when there are too many, and all of them with the window
    let t = ctx.load_texture("t", egui::ColorImage::new([1, 1], vec![egui::Color32::BLACK]), Default::default());
    for i in 0..pics::MAX_TILES + 5 {
        app.pics.tiles.insert(Key::Tile(format!("old{i}")), (PicState::Ready(t.clone()), 0));
    }
    app.frame += 10;
    app.evict_pictures();
    assert_eq!(app.pics.tiles.values().filter(|t| matches!(t.0, PicState::Ready(_))).count(), pics::MAX_TILES);
    app.fl.close();
    frame(&mut app);
    assert!(!app.pics.tiles.is_empty() && app.pics.tiles.values().all(|t| matches!(t.0, PicState::Loading)), "only those on their way");
}

/// A listed file whose message is not held stays locked until the server has said what the message is.
#[test]
fn a_file_is_locked_until_its_message_is_known_not_to_burn() {
    let ctx = egui::Context::default();
    let mut app = demo::app(&ctx, "main");
    demo::frame(&mut app, vec![]);
    app.caps.burn = true;
    let (tx, sent) = std::sync::mpsc::channel();
    app.tx = tx;
    let rows = ["burns", "plain", "unanswered"].map(|p| Row { id: format!("f-{p}"), post: p.into(), raw_name: "a.png".into(), name: "a.png".into(), size: 1, user_id: String::new(), create_at: 1, thumb: true, video: false }).to_vec();
    app.open_files();
    app.demo_files(rows);
    let mut asked: Vec<String> = sent.try_iter().find_map(|c| match c { Cmd::PostKinds { ids, .. } => Some(ids), _ => None }).unwrap();
    asked.sort();
    assert_eq!(asked, ["burns", "plain", "unanswered"]);
    (0..3).for_each(|_| demo::frame(&mut app, vec![]));
    assert!(app.pics.tiles.is_empty(), "no picture of a locked file");
    app.file_action("f-plain", "a.png", false);
    assert!(app.fl.busy.is_empty() && app.is_burn_file("f-plain"));
    let post = |id: &str, kind: &str| serde_json::from_value::<Post>(json!({"id": id, "user_id": "u", "channel_id": "c", "message": "", "type": kind})).unwrap();
    let all = asked;
    app.on_post_kinds(app.fl.seq, &all, Err("no".into()));
    app.on_post_kinds(app.fl.seq + 1, &all, Ok(vec![post("plain", "")]));
    assert!(app.is_burn_file("f-plain"), "an error or an old window's answer unlocks nothing");
    app.on_post_kinds(app.fl.seq, &all, Ok(vec![post("burns", "burn_on_read"), post("plain", "")]));
    assert_eq!(["f-burns", "f-plain", "f-unanswered"].map(|f| app.is_burn_file(f)), [true, false, true]);
    app.fl.close();
    demo::frame(&mut app, vec![]);
    assert_eq!(["f-burns", "f-unanswered"].map(|f| app.is_burn_file(f)), [true, false], "what is known to burn stays");
}

/// The message was never loaded here: only the row knows whose file it is.
#[test]
fn a_file_leaves_the_window_with_a_message_that_was_never_loaded() {
    // not held at all, or held sealed: an unopened burn-on-read message has no file list
    for sealed in [false, true] {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        demo::frame(&mut app, vec![]);
        if sealed {
            let mut p = Post { id: "gone".into(), kind: "burn_on_read".into(), ..app.posts[0].clone() };
            p.metadata.files = vec![FileInfo { id: "f-1".into(), ..Default::default() }];
            priority::seal_if_burn(&mut p, app.my_id(), &app.burn.burns);
            assert!(p.metadata.files.is_empty());
            app.posts.push(p);
        }
        let rows = || [("f-1", "gone"), ("f-2", "kept"), ("f-3", "")].map(|(id, post)| Row { id: id.into(), post: post.into(), raw_name: "a.png".into(), name: "a.png".into(), size: 1, user_id: String::new(), create_at: 1, thumb: true, video: false }).to_vec();
        app.open_files();
        app.demo_files(rows());
        for id in ["f-1", "f-2"] {
            app.pics.files.insert(id.into(), PicState::Loading);
        }
        app.media.viewer = Some(FileInfo { id: "f-1".into(), ..Default::default() });
        app.drop_post("gone".into(), String::new());
        let listed = |app: &App| app.fl.dlg.as_ref().unwrap().rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>();
        assert_eq!(listed(&app), ["f-2", "f-3"]);
        assert!(app.media.viewer.is_none() && !app.pics.files.contains_key("f-1") && app.pics.files.contains_key("f-2"));
        app.fl.dlg.as_mut().unwrap().loading = true; // a page that was on its way
        app.demo_files(rows());
        assert_eq!(listed(&app), ["f-2", "f-3"]);
    }
}

#[test]
fn a_taken_name_gets_a_number_before_the_extension() {
    assert_eq!(candidate("a.txt", 0), "a.txt");
    assert_eq!(candidate("a.txt", 1), "a (1).txt");
    assert_eq!(candidate("a.tar.gz", 2), "a.tar (2).gz");
    assert_eq!(candidate("noext", 3), "noext (3)");
}

#[test]
fn nothing_dangerous_is_ever_opened() {
    for e in DANGEROUS {
        for n in [format!("x.{e}"), format!("X.{}", e.to_uppercase()), format!("x.pdf.{e}"), format!("\u{202E}x.{e}"), format!("../x.{e}"), format!("dir\\x.{e}")] {
            assert!(!can_open(&n), "{n}");
            assert!(is_risky(&n), "{n}");
        }
    }
    for n in ["a.app", "run.command", "x.sh", "x.bat", "x.exe", "x.dmg", "x.pkg", "x.jar", "x.scpt", "x.workflow", "x.terminal", "x.svg", "x.html", "x.docm"] {
        assert!(!can_open(n), "{n}");
    }
    // unknown, hidden and extension-less names are not opened either
    for n in ["", "noext", ".pdf", "x.", "x.unknown", "x.pdf ", "README"] {
        assert!(!can_open(n) || n == "x.pdf ", "{n}");
    }
    assert!(!OPENABLE.iter().any(|e| DANGEROUS.contains(e)));
    // the allow-list wins nothing from a sender's claimed type: only the name is looked at
    for e in OPENABLE {
        assert!(can_open(&format!("x.{e}")) && can_open(&format!("X.{}", e.to_uppercase())), "{e}");
    }
    assert!(!is_risky("photo.png") && !is_risky("notes.txt"));
}

#[test]
fn content_must_fit_the_extension_before_open() {
    assert!(content_fits("a.docx", b"PK\x03\x04rest") && content_fits("a.XLSX", b"PK\x03\x04") && content_fits("a.pptx", b"PK\x03\x04"));
    assert!(!content_fits("a.docx", b"\xd0\xcf\x11\xe0old binary word") && !content_fits("a.xlsx", b"#!/bin/sh\n") && !content_fits("a.pptx", b""));
    assert!(content_fits("a.pdf", b"%PDF-1.7\n") && content_fits("a.pdf", b"junk\n%PDF-1.4") && !content_fits("a.pdf", b"<html>"));
    assert!(!content_fits("a.pdf", &[vec![b'x'; 1100], b"%PDF-".to_vec()].concat()), "only the first KB is searched");
    assert!(content_fits("a.png", b"anything") && content_fits("a.txt", b""));
    // end to end: a file named .docx that is not a ZIP is refused before any program is started
    let d = tmp();
    std::fs::create_dir_all(&d).unwrap();
    let f = d.join("fake.docx");
    std::fs::write(&f, "#!/bin/sh\necho hi\n").unwrap();
    assert!(open_with_system(&f).unwrap_err().to_string().contains("does not match"));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn open_refuses_a_dangerous_path_before_running_anything() {
    assert!(open_with_system(Path::new("/tmp/x.command")).is_err());
    assert!(open_with_system(Path::new("relative.pdf")).is_err());
    assert!(open_with_system(Path::new("/tmp/Evil.App")).is_err());
}

#[test]
fn saving_never_overwrites_and_leaves_no_temp_file() {
    let d = tmp();
    let a = save_file(&d, true, "../../r.txt", |f| f.write_all(b"one")).unwrap();
    let b = save_file(&d, true, "r.txt", |f| f.write_all(b"two")).unwrap();
    let c = save_file(&d, true, "r.txt", |f| f.write_all(b"three")).unwrap();
    assert_eq!((a.file_name().unwrap(), b.file_name().unwrap(), c.file_name().unwrap()), ("r.txt".as_ref(), "r (1).txt".as_ref(), "r (2).txt".as_ref()));
    assert_eq!((std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap()), (b"one".to_vec(), b"two".to_vec()));
    assert!(a.starts_with(&d));
    // a failed download leaves nothing, not even a placeholder
    assert!(save_file(&d, true, "bad.txt", |_| Err(io::Error::other("cut off"))).is_err());
    let mut names: Vec<String> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, ["r (1).txt", "r (2).txt", "r.txt"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for p in [&a, &b, &c] {
            assert_eq!(std::fs::metadata(p).unwrap().permissions().mode() & 0o7777, 0o644);
        }
    }
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn cancel_ends_a_save_at_once_and_leaves_nothing() {
    let d = tmp();
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("old.bin"), "old").unwrap();
    for save_as in [false, true] {
        let (url, there) = crate::api::tests::stuck(b"HTTP/1.1 200 OK\r\nContent-Length: 999\r\n\r\nsome");
        let (c, s) = (Client::from_token(&url, "t").unwrap(), Arc::new(Saving { id: "abc".into(), name: "a.bin".into(), ..Default::default() }));
        let (dir, theirs) = (d.clone(), s.clone());
        let work = thread::spawn(move || if save_as { save_to(&dir.join("old.bin"), &theirs.cancel, |f| theirs.fill(&c, f)) } else { download_in(&c, &theirs, &dir) });
        let _open = there.recv().unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while s.status().1.is_none() {
            assert!(std::time::Instant::now() < until && !work.is_finished());
            thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(s.status(), ("Saving a.bin: 4 B of 999 B".into(), Some(4.0 / 999.0)));
        let begun = std::time::Instant::now();
        s.cancel.cancel();
        assert_eq!(work.join().unwrap().unwrap_err().to_string(), "cancelled");
        // far below the 60 s of a silent server; 5 s as in `api`, for a slow CI machine (Windows took over 1 s once)
        assert!(begun.elapsed() < std::time::Duration::from_secs(5));
    }
    let names: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!((names, std::fs::read(d.join("old.bin")).unwrap()), (vec!["old.bin".into()], b"old".to_vec()));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_cancel_after_the_last_byte_still_saves_nothing() {
    let d = tmp();
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("old.bin"), "old").unwrap();
    let late = |cancel: &Cancel, f: &mut std::fs::File| {
        f.write_all(b"new")?;
        cancel.cancel(); // while the file is marked as downloaded
        Ok(())
    };
    let (a, b) = (Cancel::default(), Cancel::default());
    assert!(save_with(&d, false, "new.bin", false, &a, |f| late(&a, f)).is_err());
    assert!(save_to(&d.join("old.bin"), &b, |f| late(&b, f)).is_err());
    let names: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!((names, std::fs::read(d.join("old.bin")).unwrap()), (vec!["old.bin".into()], b"old".to_vec()));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn leaving_ends_the_saves_and_an_open_save_dialog_draws_no_frames() {
    let ctx = egui::Context::default();
    let mut app = demo::app(&ctx, "main");
    let (tx, _sent) = std::sync::mpsc::channel();
    app.tx = tx;
    for ask in [true, false] {
        app.fl.busy.clear();
        app.file_start("a1", "a.txt", false, ask, false);
        let saving = app.fl.busy[0].clone();
        let next = || {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                note_row(&app.fl, ui);
            });
            out.textures_delta.clear();
            out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        for _ in 0..5 {
            next();
        }
        assert_eq!(next() > std::time::Duration::from_secs(1), ask);
        app.clean_open_dir();
        assert!(saving.cancel.is_on());
    }
}

fn download_in(c: &Client, s: &Saving, dir: &Path) -> io::Result<(PathBuf, bool)> {
    save_with(dir, false, "a.bin", s.open, &s.cancel, |f| s.fill(c, f))
}

#[test]
fn the_size_a_server_claims_is_not_trusted() {
    let said = |done: u64, total: u64| Saving { name: "x".into(), seen: Progress { done: done.into(), total: total.into() }, ..Default::default() }.status();
    assert_eq!(said(0, 5000), ("Saving x…".into(), None)); // (also while the save dialog is open)
    assert_eq!(said(2048, 0), ("Saving x: 2 KB".into(), None));
    assert_eq!(said(2048, 1024), ("Saving x: 2 KB".into(), None));
    assert_eq!(said(1024, 2048), ("Saving x: 1 KB of 2 KB".into(), Some(0.5)));
    assert_eq!(said(u64::MAX, u64::MAX).1, Some(1.0));
}

#[test]
fn a_save_has_a_line_until_its_answer_and_its_cancel_button_reaches_the_thread() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut app = demo::app(&ctx, "main");
    let (tx, sent) = std::sync::mpsc::channel();
    app.tx = tx;
    app.file_action("a1", "a.txt", false);
    app.file_action("a1", "a.txt", false); // already on its way
    let Some((saving, life)) = sent.try_iter().find_map(|c| if let Cmd::SaveFile { saving, life, .. } = c { Some((saving, life)) } else { None }) else { panic!("not asked for") };
    assert!(app.fl.busy.len() == 1 && app.fl.note.as_ref().unwrap().text().contains("already"));
    let frame = |app: &App, events| {
        let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
            note_row(&app.fl, ui);
        });
        out.textures_delta.clear();
        let nodes = out.platform_output.accesskit_update.unwrap().nodes;
        nodes.iter().find(|(_, n)| n.label() == Some("Cancel")).and_then(|(_, n)| n.bounds()).map(|b| egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
    };
    let pos = frame(&app, vec![]).unwrap();
    let click = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    frame(&app, vec![egui::Event::PointerMoved(pos)]);
    frame(&app, vec![click(true)]);
    frame(&app, vec![click(false)]);
    assert!(saving.cancel.is_on());
    let other = Arc::new(Saving::default());
    let mut fl = State { busy: vec![other.clone()], ..Default::default() };
    fl.reset();
    assert!(other.cancel.is_on() && fl.busy.is_empty(), "a sign-out ends it");
    app.switch_server(crate::servers::Act::Add);
    assert!(app.status.contains("being saved"), "{}", app.status);
    app.on_saved(&Arc::default(), life, Err("not mine".into()));
    app.on_saved(&saving, life + 1, Err("another session".into()));
    assert_eq!(app.fl.busy.len(), 1);
    app.on_saved(&saving, life, Err("cancelled".into()));
    assert!(app.fl.busy.is_empty() && app.fl.note.as_ref().unwrap().text() == "Cancelled: a.txt was not saved.");
    assert!(frame(&app, vec![]).is_none());
}

#[cfg(unix)]
#[test]
fn a_planted_link_is_not_followed() {
    let d = tmp();
    std::fs::create_dir_all(&d).unwrap();
    let victim = d.join("victim");
    std::fs::write(&victim, "keep").unwrap();
    std::os::unix::fs::symlink(&victim, d.join("x.txt")).unwrap();
    let p = save_file(&d, true, "x.txt", |f| f.write_all(b"new")).unwrap();
    assert_eq!(p.file_name().unwrap(), "x (1).txt");
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
    std::fs::remove_dir_all(&d).unwrap();
}

#[cfg(unix)]
#[test]
fn the_open_folder_is_private_and_new() {
    use std::os::unix::fs::PermissionsExt;
    let d = make_open_dir().unwrap();
    assert_eq!(std::fs::metadata(&d).unwrap().permissions().mode() & 0o777, 0o700);
    assert!(std::fs::DirBuilder::new().create(&d).is_err());
    std::fs::remove_dir_all(&d).unwrap();
}

/// (the file viewer, spec 078's follow-up `mtl-uyp2`)
#[test]
fn the_viewer_keeps_the_buttons_of_many_saves_in_the_smallest_window() {
    let window = osprefs::MIN_WINDOW;
    for name in ["long.txt", "shot.png", "report.pdf"] {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = demo::app(&ctx, "main");
        demo::frame(&mut app, vec![]);
        app.tx = std::sync::mpsc::channel().0;
        app.media.viewer = Some(FileInfo { id: "v".into(), name: name.into(), size: 10, mime_type: "image/png".into(), has_preview_image: name == "shot.png", ..Default::default() });
        if name == "shot.png" {
            let t = ctx.load_texture("t", egui::ColorImage::new([40, 400], vec![egui::Color32::BLACK; 16_000]), Default::default());
            app.pics.files.insert("v".into(), PicState::Ready(t));
        }
        app.save_all((0..9).map(|n| (format!("f-{n}"), "a.txt".into())).collect());
        app.file_action("s-1", "one.txt", false);
        app.note(format!("Saved to /{}", "folder with a long name/".repeat(12)), Some(PathBuf::from("/x")));
        let mut seen = Vec::new();
        for _ in 0..4 {
            app.on_file_text("v".into(), app.fl.life, Ok(vec!["line".to_string(); 500])); // (taken once the viewer has asked)
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, window)), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| app.show_viewer(ui));
            out.textures_delta.clear();
            let nodes = out.platform_output.accesskit_update.map(|u| u.nodes).unwrap_or_default();
            seen = nodes.iter().filter_map(|(_, n)| Some((n.label()?.to_string(), n.bounds()?))).collect();
        }
        assert_eq!(app.fl.busy.len(), MAX_BUSY, "{name}");
        for what in ["Cancel all", "Dismiss", "Save as…"] {
            let at = seen.iter().find(|(l, _)| l == what).unwrap_or_else(|| panic!("{name}: no {what}: {seen:?}")).1;
            assert!(at.y0 >= 0.0 && at.y1 <= f64::from(window.y), "{name}: {what} at {at:?}");
        }
    }
}

#[test]
fn typed_words_cannot_change_what_is_searched() {
    assert_eq!(search_words("  Q4 report.pdf "), "Q4* report.pdf*");
    assert_eq!(search_words("in:secret -from:bob \"a b\" *"), "in* secret* from* bob* a* b*");
    assert_eq!(search_words(&"a ".repeat(50)).split(' ').count(), 10);
    assert_eq!(search_body("c", "town-square", 0, "plan")["terms"], "in:town-square plan*");
    assert_eq!(search_body("c", "Bad Name", 0, "plan")["terms"], "plan*");
}

#[test]
fn the_request_asks_for_one_channel_and_a_safe_in_term() {
    let b = search_body("chan1", "town-square", 2, "");
    assert_eq!((b["terms"].as_str(), b["channel_ids"][0].as_str(), b["page"].as_u64(), b["per_page"].as_u64()), (Some("in:town-square"), Some("chan1"), Some(2), Some(50)));
    assert_eq!(b["is_or_search"], false);
    // a name with other characters (a term could carry operators) is not put into the terms
    for n in ["", "a b", "x from:bob", "Upper", "q\"r", "a".repeat(65).as_str()] {
        assert_eq!(search_body("c", n, 0, "")["terms"], "", "{n}");
    }
}

#[test]
fn the_answer_is_read_newest_first_bounded_and_hostile_proof() {
    let v = json!({
        "order": ["a", "b", "c", "bad id!", "a", "d", "zzz"],
        "file_infos": {
            "a": {"id": "a", "name": "old.pdf", "size": 10, "user_id": "u1", "post_id": "p1", "create_at": 100, "mime_type": "application/pdf", "channel_id": "ch"},
            "b": {"id": "b", "name": "\u{202E}fdp.exe", "size": -5, "user_id": "u 2", "create_at": 300, "has_preview_image": true, "mime_type": "image/png"},
            "c": {"id": "c", "name": "../../x\n\u{0}", "create_at": 200, "channel_id": "other"},
            "bad id!": {"name": "no"},
            "d": {"id": "d", "name": "n".repeat(1000), "create_at": 50, "size": "big"}
        }
    });
    let p = parse_page(&v, "ch");
    assert_eq!(p.sent, 7);
    let ids: Vec<&str> = p.rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["b", "a", "d"]); // "c" is another channel, "bad id!" unusable, the second "a" a duplicate, "zzz" has no info
    assert_eq!((p.rows[0].size, p.rows[0].user_id.as_str(), p.rows[0].thumb, p.rows[0].name.as_str()), (0, "", true, "fdp.exe"));
    assert!(p.rows[2].name.chars().count() <= RAW_CHARS + 1 && p.rows[2].raw_name.chars().count() == 300);
    assert_eq!((p.rows[2].size, p.rows[1].post.as_str(), p.rows[0].post.as_str()), (0, "p1", ""));
    // not an object, wrong types, no order (the keys are used)
    assert!(parse_page(&json!("x"), "ch").rows.is_empty());
    assert!(parse_page(&json!({"order": 5, "file_infos": []}), "ch").rows.is_empty());
    assert_eq!(parse_page(&json!({"file_infos": {"k": {"name": "n"}}}), "ch").rows.len(), 1);
    // a huge answer is cut
    let many: serde_json::Map<String, serde_json::Value> = (0..400).map(|i| (format!("f{i}"), json!({"name": "n", "create_at": i}))).collect();
    let order: Vec<String> = many.keys().cloned().collect();
    assert!(parse_page(&json!({"order": order, "file_infos": many}), "ch").rows.len() <= PER_PAGE * 2);
}

#[test]
fn a_server_that_does_not_page_is_not_asked_again_and_the_window_says_what_is_missing() {
    let mut app = demo::app(&egui::Context::default(), "main");
    for (sent, more, cut) in [(49, false, false), (50, true, false), (51, false, false), (100, false, true)] {
        app.fl.dlg = Some(Dlg { channel: "ch".into(), loading: true, ..Default::default() });
        app.on_channel_files("ch".into(), 0, app.fl.seq, Ok(Page { rows: Vec::new(), sent }));
        let d = app.fl.dlg.as_ref().unwrap();
        assert_eq!((d.more, d.cut), (more, cut), "{sent}");
    }
}

#[test]
fn the_private_folder_is_never_recreated_by_a_late_save() {
    let d = tmp();
    assert!(save_file(&d, false, "x.txt", |f| f.write_all(b"x")).is_err());
    assert!(!d.exists(), "a missing folder must stay missing");
    std::fs::create_dir_all(&d).unwrap();
    assert!(save_file(&d, false, "x.txt", |f| f.write_all(b"x")).is_ok());
    // "Save as": the chosen name is replaced only by a whole download
    let chosen = d.join("chosen.txt");
    std::fs::write(&chosen, b"old").unwrap();
    assert!(save_to(&chosen, &Cancel::default(), |_| Err(io::Error::other("cut off"))).is_err());
    assert_eq!(std::fs::read(&chosen).unwrap(), b"old");
    assert_eq!(save_to(&chosen, &Cancel::default(), |f| f.write_all(b"new")).unwrap().0, chosen);
    assert_eq!(std::fs::read(&chosen).unwrap(), b"new");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&chosen, std::fs::Permissions::from_mode(0o600)).unwrap();
        save_to(&chosen, &Cancel::default(), |f| f.write_all(b"newer")).unwrap();
        assert_eq!(std::fs::metadata(&chosen).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert!(std::fs::read_dir(&d).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".part")));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn names_made_at_the_same_moment_differ_and_the_sweep_knows_them() {
    let make = || (0..500).map(|_| part_name()).collect::<Vec<_>>();
    let names: Vec<String> = std::thread::scope(|s| [s.spawn(make), s.spawn(make), s.spawn(make)].into_iter().flat_map(|t| t.join().unwrap()).collect());
    assert!(names.iter().all(|n| part_file_name(n)), "{}", names[0]);
    assert_eq!(names.iter().collect::<HashSet<_>>().len(), names.len());
    assert!(open_folder_name(&format!("matterless-open-{}", unique())));
}

#[test]
fn console_device_names_are_reserved_too() {
    for n in ["CONIN$", "conout$.txt", "CLOCK$"] {
        assert!(safe_name(n).starts_with('_'), "{n}");
    }
}

#[test]
fn legacy_and_macro_capable_formats_are_save_only() {
    for e in ["doc", "xls", "ppt", "odt", "ods", "odp", "rtf", "csv", "pages", "numbers", "docm"] {
        assert!(!can_open(&format!("x.{e}")), "{e}");
    }
    for e in ["docx", "xlsx", "pptx", "pdf", "png", "txt", "mp4", "mp3"] {
        assert!(can_open(&format!("x.{e}")), "{e}");
    }
}

#[test]
fn the_sweep_removes_only_our_old_entries_and_never_follows_links() {
    let d = tmp();
    std::fs::create_dir_all(&d).unwrap();
    let old_dir = d.join("matterless-open-12-345");
    std::fs::create_dir_all(old_dir.join("in")).unwrap();
    std::fs::write(old_dir.join("in/f.txt"), "x").unwrap();
    let other = d.join("matterless-open-notes"); // not our pattern
    let other2 = d.join("matterless-open-1-2-3");
    let file_named_like_dir = d.join("matterless-open-9-9"); // a file where a folder is expected
    std::fs::create_dir_all(&other).unwrap();
    std::fs::create_dir_all(&other2).unwrap();
    std::fs::write(&file_named_like_dir, "x").unwrap();
    let outside = d.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("keep"), "x").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, d.join("matterless-open-7-7")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    // too young: nothing goes
    assert_eq!(sweep(&d, true, std::time::Duration::from_secs(3600), None), 0);
    assert!(old_dir.exists());
    assert_eq!(sweep(&d, true, std::time::Duration::ZERO, None), 1);
    assert!(!old_dir.exists() && other.exists() && other2.exists() && file_named_like_dir.exists() && outside.join("keep").exists());
    #[cfg(unix)]
    assert!(d.join("matterless-open-7-7").exists());
    // someone else's (a uid that is not ours): left alone
    let theirs = d.join("matterless-open-1-1");
    std::fs::create_dir_all(&theirs).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let me = std::fs::metadata(&d).unwrap().uid();
        assert_eq!(sweep(&d, true, std::time::Duration::ZERO, Some(me.wrapping_add(1))), 0);
        assert!(theirs.exists());
    }
    // part files
    let part = d.join(".matterless-12-345.part");
    std::fs::write(&part, "x").unwrap();
    std::fs::write(d.join(".matterless-x.part"), "x").unwrap();
    std::fs::write(d.join("matterless-12-345.part"), "x").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(sweep(&d, false, std::time::Duration::ZERO, None), 1);
    assert!(!part.exists() && d.join(".matterless-x.part").exists() && d.join("matterless-12-345.part").exists());
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn every_message_of_a_long_list_is_asked_about_once() {
    let ctx = egui::Context::default();
    let mut app = demo::app(&ctx, "main");
    demo::frame(&mut app, vec![]);
    let (tx, sent) = std::sync::mpsc::channel();
    app.tx = tx;
    app.caps.burn = false;
    let rows = (0..450).map(|n| Row { id: format!("f-{n}"), post: format!("unheld-{n}"), raw_name: "a.txt".into(), name: "a.txt".into(), size: 1, user_id: String::new(), create_at: 1, thumb: false, video: false }).collect();
    app.open_files();
    app.demo_files(rows);
    let asked = || sent.try_iter().filter_map(|c| match c { Cmd::PostKinds { ids, seq } => Some((ids, seq)), _ => None }).collect::<Vec<_>>();
    assert!(asked().is_empty(), "burn on read is not offered yet");
    app.on_burn_offered(true, 600);
    let calls = asked();
    assert_eq!(calls.iter().map(|c| c.0.len()).collect::<Vec<_>>(), [200, 200, 50]);
    assert_eq!(calls.iter().flat_map(|c| &c.0).collect::<std::collections::HashSet<_>>().len(), 450);
    calls.iter().for_each(|(ids, seq)| app.on_post_kinds(*seq, ids, Ok(vec![])));
    assert!(asked().is_empty(), "what the server leaves out is not asked for again by itself");
    assert!(app.is_burn_file("f-449"));
}
