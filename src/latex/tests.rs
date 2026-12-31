// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

use super::*;

fn key(source: &str) -> Request {
    Request { source: source.into(), display: true, em: 34, color: [220, 220, 225, 255] }
}

fn idle(ctx: &egui::Context) -> bool {
    let s = shared(ctx);
    let s = lock(&s);
    !s.busy && s.waiting.is_empty()
}

fn is_bad(source: &str) -> bool {
    lock(&BAD.1).contains(&BAD.0.hash_one(source))
}

#[test]
fn a_fraction_hangs_out_of_the_line_and_a_matrix_makes_it_taller() {
    assert_eq!(hang(10.0, 0.0, 18.0), (0.0, 0.0));
    assert_eq!(hang(22.0, 2.5, 18.0), (1.5, 2.5));
    assert_eq!(hang(80.0, 30.0, 18.0), (MAX_HANG, MAX_HANG));
    assert_eq!(hang_of("ml-emoji://7/20/22/0.25/0.125"), Some((0.25, 0.125)));
    for other in ["ml-emoji://7/20/20", "ml-emoji://7/20/20/1", "ml-emoji://7/20/20/NaN/0", "ml-emoji://7/20/20/0/2", "https://x.example/1/2/3/0.1/0.1"] {
        assert_eq!(hang_of(other), None, "{other}");
    }
}

/// The words around a fraction are on one line, and so is what comes after it.
#[test]
fn a_fraction_does_not_move_the_words_around_it() {
    let ctx = ctx_with(true, true);
    ctx.enable_accesskit();
    let _ = egui_commonmark_backend::misc::HANG.set(hang_of);
    ctx.add_texture_loader(Arc::new(custom_emoji::Loader));
    let (text, spots) = prepare(&ctx, r"before $\frac{1}{2}$ after", &Default::default());
    let mut cache = egui_commonmark::CommonMarkCache::default();
    let mut show = |ui: &mut egui::Ui| {
        let t = markdown::pictured(&text, &spots, |n| uri(ui, n));
        egui_commonmark::CommonMarkViewer::new().show(ui, &mut cache, &t);
    };
    settle(&ctx, &mut show);
    let mut out = ctx.run_ui(Default::default(), &mut show);
    out.textures_delta.clear();
    let nodes = out.platform_output.accesskit_update.unwrap().nodes;
    let bottom = |name: &str| nodes.iter().find(|(_, n)| n.label().or(n.value()).is_some_and(|l| l.trim() == name)).and_then(|(_, n)| n.bounds()).unwrap_or_else(|| panic!("{name}")).y1;
    assert!((bottom("before") - bottom("after")).abs() < 0.1, "{} {}", bottom("before"), bottom("after"));
}

/// An edited message: the scroll bar that is pressed must not become shorter than its handle (egui panics).
#[test]
fn a_wide_block_that_becomes_tiny_under_a_pressed_scroll_bar_does_no_harm() {
    let ctx = ctx_with(true, true);
    let wide = "a+".repeat(30) + "a";
    for tex in [&wide, "."] {
        settle(&ctx, |ui| {
            block(ui, "latex", tex, 300.0);
        });
    }
    let frame = |tex: &str, events| {
        let input = egui::RawInput { events, ..Default::default() };
        ctx.run_ui(input, |ui| assert!(block(ui, "latex", tex, 300.0), "{tex}")).textures_delta.clear();
    };
    for y in 10..60 {
        let pos = egui::pos2(150.0, y as f32);
        let press = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        (0..3).for_each(|_| frame(&wide, vec![egui::Event::PointerMoved(pos)]));
        frame(".", vec![press(true)]);
        frame(".", vec![press(false)]);
    }
}

#[test]
fn the_list_of_bad_formulas_is_bounded() {
    let mut bad = HashSet::new();
    (0..=BAD_MAX as u64).for_each(|h| note_bad(&mut bad, h));
    assert_eq!(bad, HashSet::from([BAD_MAX as u64]));
}

fn pid(ctx: &egui::Context) -> Option<u32> {
    lock(&shared(ctx)).helper.as_ref()?.pid()
}

/// The helper without its own limits (`latex-helper/tests/limits.rs` has what then ends it; a debug build has the switch).
#[cfg(debug_assertions)]
#[test]
fn what_ends_the_helper_costs_one_formula_and_nothing_in_the_app() {
    alone("bombs");
}

#[cfg(debug_assertions)]
#[test]
#[ignore = "run by what_ends_the_helper_costs_one_formula_and_nothing_in_the_app"]
fn bombs() {
    let ctx = ctx_with(true, true);
    fn unlimited() -> Option<Command> {
        let mut c = command()?;
        c.arg("--no-limits");
        Some(c)
    }
    lock(&shared(&ctx)).helper = Some(Arc::new(Helper::new(unlimited, MAX_TIME, MAX_REPLY)));
    // 26 GB, no end, no end
    let bombs = [r"\begin{alignat}{99999999}x\end{alignat}".to_string(), format!(r"\kern{}em", "9".repeat(3900)), format!(r"\def\a{{{}}}\kern{}em", "9".repeat(1000), r"\a".repeat(90))];
    let before = memory();
    let (mut slowest, mut drawn) = (Duration::ZERO, false);
    settle(&ctx, |ui| {
        let begun = Instant::now();
        for b in &bombs {
            assert!(picture(ui, b, true).is_none());
        }
        drawn = picture(ui, "y^7", true).is_some();
        slowest = slowest.max(begun.elapsed());
    });
    assert!(drawn && bombs.iter().all(|b| is_bad(b)) && !is_bad("y^7"));
    assert!(slowest < Duration::from_millis(100), "the UI waited {slowest:?}");
    assert!(memory() < before + 120, "{before} MB, then {} MB", memory());
    println!("{before} MB, then {} MB", memory());
    // not begun again, also after another sign-in
    forget(&ctx);
    enable(&ctx, true, true);
    frame(&ctx, |ui| picture(ui, &bombs[0], true));
    assert!(lock(&shared(&ctx)).kept.is_empty() && pid(&ctx).is_none());
}

/// What a busy machine does to the helper: it gets no processor time for a while.
#[cfg(unix)]
#[test]
fn a_formula_that_waits_for_the_processor_is_drawn() {
    let ctx = ctx_with(true, true);
    settle(&ctx, |ui| drop(picture(ui, "y^5", true)));
    let id = pid(&ctx).unwrap();
    let signal = |s: &str| assert!(Command::new("/bin/kill").args([s, &id.to_string()]).status().unwrap().success());
    signal("-STOP");
    frame(&ctx, |ui| drop(picture(ui, "y^6", true)));
    std::thread::sleep(Duration::from_secs(1));
    assert!(!idle(&ctx));
    signal("-CONT");
    let mut drawn = false;
    settle(&ctx, |ui| drawn = picture(ui, "y^6", true).is_some());
    assert!(drawn && pid(&ctx) == Some(id) && !is_bad("y^6"));
}

/// Runs an ignored test in a process of its own, where no other test takes memory.
fn alone(name: &str) {
    let o = Command::new(std::env::current_exe().unwrap()).args(["--exact", "--ignored", "--nocapture", &format!("latex::tests::{name}")]).output().unwrap();
    let said = String::from_utf8_lossy(&o.stdout) + String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success() && said.contains("1 passed"), "{said}");
}

#[cfg(unix)]
#[test]
fn large_pictures_leave_no_memory_behind() {
    alone("memory_of_large_pictures");
}

#[test]
#[ignore = "run by large_pictures_leave_no_memory_behind"]
fn memory_of_large_pictures() {
    let ctx = ctx_with(true, true);
    settle(&ctx, |ui| drop(picture(ui, "x", true)));
    let (before, mut drawn, mut most) = (memory(), 0, 0);
    for n in 0..200 {
        let mut last = false;
        settle(&ctx, |ui| last = picture(ui, &format!(r"\rule{{{n}sp}}{{0pt}}\rule{{78em}}{{78em}}"), true).is_some());
        drawn += usize::from(last);
        most = most.max(memory());
    }
    println!("{drawn} drawn, {before} MB before, {most} MB at most, {} MB after", memory());
    assert!(drawn == 200 && most < before + 120, "(32 MB are kept, the rest is on its way)");
}

/// Resident memory of this process in MB (0 on Windows).
fn memory() -> u64 {
    let o = Command::new("/bin/ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output();
    o.ok().and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u64>().ok()).unwrap_or(0) / 1024
}

/// RaTeX's own bug (`\href` around something of negative width): it does not even end the helper.
#[test]
fn a_panic_in_the_layout_leaves_the_source_and_the_next_formula_is_drawn() {
    let ctx = ctx_with(true, true);
    let mut drawn = (true, false);
    settle(&ctx, |ui| drawn = (picture(ui, r"\href{a}{y\kern-9em}", true).is_some(), picture(ui, "y^7", true).is_some()));
    assert_eq!(drawn, (false, true));
    assert!(!is_bad(r"\href{a}{y\kern-9em}"));
}

#[test]
fn without_a_helper_formulas_stay_source_and_are_asked_for_again_later() {
    let ctx = ctx_with(true, true);
    lock(&shared(&ctx)).helper = Some(Arc::new(Helper::new(|| None, MAX_TIME, MAX_REPLY)));
    let mut both = |ui: &mut egui::Ui| (picture(ui, "y^8", true).is_some(), picture(ui, "y^9", true).is_some());
    settle(&ctx, |ui| { both(ui); });
    assert!(lock(&shared(&ctx)).paused.is_some() && !is_bad("y^8"));
    assert!(trouble(&ctx).is_some());
    frame(&ctx, &mut both);
    assert!(idle(&ctx) && lock(&shared(&ctx)).kept.is_empty(), "nothing is asked while it pauses");
    let s = shared(&ctx);
    lock(&s).helper = None;
    lock(&s).paused = Some(Instant::now() - helper::WINDOW);
    let mut drawn = (false, false);
    settle(&ctx, |ui| drawn = both(ui));
    assert_eq!(drawn, (true, true));
}

#[cfg(unix)]
#[test]
fn a_helper_ended_by_its_sandbox_is_reported_and_the_formula_not_blamed() {
    let ctx = ctx_with(true, true);
    let command = || {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", r"printf '\000\000\000\000'; kill -SYS $$"]);
        Some(c)
    };
    lock(&shared(&ctx)).helper = Some(Arc::new(Helper::new(command, MAX_TIME, MAX_REPLY)));
    settle(&ctx, |ui| assert!(picture(ui, "y^6", true).is_none()));
    assert!(!is_bad("y^6") && trouble(&ctx).unwrap().contains("report"));
    assert!(lock(&shared(&ctx)).paused.is_none(), "others are still drawn");
}

#[cfg(unix)]
#[test]
fn the_helper_ends_with_the_sign_in_the_switch_and_the_app() {
    for how in ["sign-out", "another server", "switch", "quit"] {
        let (ctx, mut app, mut draw) = app(true);
        let until = Instant::now() + Duration::from_secs(60);
        while pid(&ctx).is_none() || !idle(&ctx) {
            assert!(Instant::now() < until);
            draw(&mut app, vec![]);
            std::thread::sleep(Duration::from_millis(2));
        }
        let id = pid(&ctx).unwrap();
        let old = shared(&ctx); // (as the drawing thread holds it)
        match how {
            "another server" => app.switch_server(crate::servers::Act::Add),
            "sign-out" => app.sign_out_keeping(true, crate::proto::Cmd::Abandon),
            "switch" => {
                app.settings.show_latex = Some(false);
                draw(&mut app, vec![]);
            }
            _ => eframe::App::on_exit(&mut app),
        }
        assert!(lock(&old).helper.is_none() && pid(&ctx).is_none() && helper::gone(id), "{how}");
    }
}

#[test]
fn a_deleted_message_leaves_no_formula_and_those_on_screen_do_not_flicker() {
    let ctx = ctx_with(true, true);
    settle(&ctx, |ui| { picture(ui, "secret", true); picture(ui, "stays", true); });
    lock(&shared(&ctx)).busy = true; // (nothing takes what waits)
    lock(&shared(&ctx)).waiting.push_back(key("secret, not drawn yet"));
    // deletions in every frame
    for n in 0..10 {
        scrub(&ctx);
        assert!(frame(&ctx, |ui| picture(ui, "stays", true)).is_some(), "{n}");
    }
    assert_eq!(lock(&shared(&ctx)).kept.keys().map(|k| k.source.clone()).collect::<Vec<_>>(), ["stays"]);
    assert!(lock(&shared(&ctx)).waiting.is_empty());
    // nothing is on screen while the window is hidden; without a deletion all stay
    tick(&ctx, true);
    assert!(lock(&shared(&ctx)).kept.is_empty());
    lock(&shared(&ctx)).kept.insert(key("x"), (Slot::Failed, 0));
    tick(&ctx, true);
    assert_eq!(lock(&shared(&ctx)).kept.len(), 1);
}

/// The app with the messages of the demo's scene for formulas, and what draws a frame of it: the events go in, the place of the switch
/// in the settings (if they are open) comes out.
#[allow(clippy::type_complexity)]
fn app(show: bool) -> (egui::Context, crate::App, impl FnMut(&mut crate::App, Vec<egui::Event>) -> Option<egui::Pos2>) {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut app = crate::demo::app(&ctx, "latex");
    app.settings.show_latex = Some(show);
    let (c, mut time) = (ctx.clone(), 0.0);
    let draw = move |app: &mut crate::App, events: Vec<egui::Event>| {
        time += 0.1;
        let input = egui::RawInput { events, time: Some(time), screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))), ..Default::default() };
        let mut out = c.run_ui(input, |ui| app.main_ui(ui));
        out.textures_delta.clear();
        let nodes = out.platform_output.accesskit_update.unwrap().nodes;
        nodes.iter().find(|(_, n)| n.label() == Some("Show LaTeX formulas (experimental)")).and_then(|(_, n)| n.bounds()).map(|b| egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
    };
    (ctx, app, draw)
}

#[test]
fn switched_off_nothing_here_runs() {
    for show in [false, true] {
        let (ctx, mut app, mut draw) = app(show);
        (app.draft, app.boxes.preview) = ("so $z^2$ is\n\n```latex\n\\frac{1}{2}\n```\n".into(), [true; 2]);
        let before = CALLS.get();
        for _ in 0..40 {
            draw(&mut app, vec![]);
        }
        assert!(app.posts.iter().any(|p| p.message.contains("```latex")) && lock(&shared(&ctx)).blocks, "the messages are there, and the server allows it");
        assert_eq!(CALLS.get() > before, show);
        let s = shared(&ctx);
        let s = lock(&s);
        assert_eq!(s.kept.is_empty(), !show); // (only what is kept is ever given to a thread)
        assert!(show || (s.waiting.is_empty() && s.helper.is_none()));
    }
}

#[test]
fn the_app_drops_formulas_in_its_frames_while_hidden_and_when_the_switch_is_clicked() {
    let (ctx, mut app, mut draw) = app(true);
    // (ends when every formula on screen is drawn: until then the memory set aside for them can push out the secret)
    let mut frames = |app: &mut crate::App, events: Vec<Vec<egui::Event>>| {
        for e in events {
            draw(app, e);
        }
        let (mut still, mut at, until) = (0, None, Instant::now() + Duration::from_secs(60));
        while still < 5 {
            assert!(Instant::now() < until, "still drawing");
            at = draw(app, vec![]);
            still = if idle(&ctx) { still + 1 } else { 0 };
            std::thread::sleep(Duration::from_millis(2));
        }
        at
    };
    frames(&mut app, vec![vec![]; 10]);
    // its frames
    keep_secret(&ctx);
    frames(&mut app, vec![]);
    assert!(has_secret(&ctx));
    scrub(&ctx);
    frames(&mut app, vec![]);
    assert!(!has_secret(&ctx));
    // hidden
    keep_secret(&ctx);
    scrub(&ctx);
    app.hidden_tick(&ctx);
    assert!(!has_secret(&ctx));
    // a refetch, of the channel and of a thread, when something was held
    let posts = app.posts.clone();
    assert!(scrubbed_by(&ctx, || app.on_posts(posts.clone())));
    app.posts.clear();
    assert!(!scrubbed_by(&ctx, || app.on_posts(posts.clone())));
    app.open_thread(posts[0].id.clone());
    let fetch = || crate::api::ThreadFetch { posts: posts[..1].to_vec(), ..Default::default() };
    let cap = app.thread.as_ref().unwrap().cap;
    app.on_thread_posts(posts[0].id.clone(), cap, fetch());
    assert!(scrubbed_by(&ctx, || app.on_thread_posts(posts[0].id.clone(), cap, fetch())));
    // what was deleted while offline
    assert!(scrubbed_by(&ctx, || app.on_deleted(0, vec![("unknown".into(), String::new())])));
    // the switch
    app.settings_open = Some(settings::Tab::default());
    let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -400.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: Default::default() };
    let scroll = vec![vec![egui::Event::PointerMoved(egui::pos2(700.0, 500.0))], vec![], vec![wheel]]; // it is below the first screenful
    let pos = frames(&mut app, scroll).expect("the switch");
    keep_secret(&ctx);
    let click = |pressed| vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }];
    frames(&mut app, vec![vec![egui::Event::PointerMoved(pos)], vec![]]);
    assert!(has_secret(&ctx) && app.settings.latex_on());
    frames(&mut app, vec![click(true)]);
    assert!(has_secret(&ctx) && app.settings.latex_on());
    frames(&mut app, vec![click(false)]);
    assert!(!app.settings.latex_on() && !has_secret(&ctx));
}

/// How soon the next frame is asked for after one in which nothing is drawn.
fn next_frame(ctx: &egui::Context) -> Duration {
    let mut out = ctx.run_ui(Default::default(), |ui| tick(ui.ctx(), false));
    out.textures_delta.clear();
    out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
}

#[test]
fn a_frame_is_asked_for_while_something_is_to_be_dropped() {
    let ctx = ctx_with(true, true);
    for _ in 0..5 {
        next_frame(&ctx);
    }
    assert!(next_frame(&ctx) > Duration::from_secs(3600), "idle");
    lock(&shared(&ctx)).scrub = Some(ctx.cumulative_frame_nr()); // (without the repaint that `scrub` itself asks for)
    assert_eq!(next_frame(&ctx), Duration::ZERO);
    for _ in 0..5 {
        next_frame(&ctx);
    }
    assert!(lock(&shared(&ctx)).scrub.is_none() && next_frame(&ctx) > Duration::from_secs(3600));
}

#[test]
fn formulas_are_on_until_the_user_switches_them_off() {
    let ctx = ctx_with(true, true);
    assert!(inline_on(&ctx));
    settings::set_view(&settings::Settings { show_latex: Some(false), ..Default::default() });
    assert!(!inline_on(&ctx) && is_plain(&ctx, "$x$") && !frame(&ctx, |ui| block(ui, "latex", "x", 400.0)));
    assert!(lock(&shared(&ctx)).kept.is_empty());
}

fn ctx_with(blocks: bool, inline: bool) -> egui::Context {
    let ctx = egui::Context::default();
    crate::theme(&ctx);
    settings::set_view(&Default::default());
    enable(&ctx, blocks, inline);
    ctx
}

fn frame<R>(ctx: &egui::Context, mut f: impl FnMut(&mut egui::Ui) -> R) -> R {
    let mut r = None;
    ctx.run_ui(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0))), ..Default::default() }, |ui| {
        tick(ui.ctx(), false);
        r = Some(f(ui));
    }).textures_delta.clear();
    r.unwrap()
}

/// Frames until nothing waits.
fn settle(ctx: &egui::Context, mut f: impl FnMut(&mut egui::Ui)) {
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        frame(ctx, &mut f);
        if idle(ctx) {
            return frame(ctx, &mut f);
        }
        assert!(Instant::now() < until, "still drawing");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn only_latex_blocks_are_drawn_and_only_when_the_server_says_so() {
    for (lang, on, drawn) in [("latex", true, true), ("TeX", true, true), ("latex", false, false), ("text", true, false), ("texcode", true, false)] {
        let ctx = ctx_with(on, on);
        let mut last = false;
        settle(&ctx, |ui| last = block(ui, lang, "x^2\n", 400.0));
        assert_eq!(last, drawn, "{lang} {on}");
    }
    let ctx = ctx_with(true, true);
    let mut last = true;
    settle(&ctx, |ui| last = block(ui, "latex", r"\frac{1", 400.0));
    assert!(!last, "an error is shown as code");
}

#[test]
fn a_formula_is_drawn_once_and_the_cache_is_bounded() {
    let ctx = ctx_with(true, true);
    settle(&ctx, |ui| drop(picture(ui, "x", true)));
    let first = frame(&ctx, |ui| picture(ui, "x", true)).unwrap().0.id();
    assert_eq!(frame(&ctx, |ui| picture(ui, "x", true)).unwrap().0.id(), first);
    // more on one screen than are kept: those there stay, the rest is source
    let many = |ui: &mut egui::Ui| -> usize { (0..MAX_KEPT + 40).filter(|n| picture(ui, &format!("x+{n}"), true).is_some()).count() };
    for _ in 0..MAX_KEPT {
        settle(&ctx, |ui| assert!(many(ui) <= MAX_KEPT));
        assert!(lock(&shared(&ctx)).kept.len() <= MAX_KEPT);
        if frame(&ctx, many) == MAX_KEPT {
            break;
        }
    }
    assert_eq!((frame(&ctx, many), idle(&ctx)), (MAX_KEPT, true));
    // off screen they make room
    for _ in 0..3 {
        frame(&ctx, |_| ());
    }
    settle(&ctx, |ui| drop(picture(ui, "y", true)));
    assert_eq!(lock(&shared(&ctx)).kept.len(), 1);
    forget(&ctx);
    assert!(!inline_on(&ctx) && lock(&shared(&ctx)).kept.is_empty());
}

#[test]
fn kept_pictures_never_pass_the_memory_limit() {
    let ctx = ctx_with(true, true);
    // more than fit on one screen, each about 1.8 million pixels
    let big = |ui: &mut egui::Ui| (0..12).filter(|n| picture(ui, &format!(r"\rule{{{n}pt}}{{0pt}}\rule{{78em}}{{78em}}"), true).is_some()).count();
    for _ in 0..12 {
        settle(&ctx, |ui| {
            big(ui);
            let s = shared(ui.ctx());
            let s = lock(&s);
            let held: usize = s.kept.values().map(|(s, _)| match s { Slot::Ready(t, _) => t.resolution().iter().product(), Slot::Waiting => MAX_PIXELS, Slot::Failed => 0 }).sum();
            assert!(held <= MAX_KEPT_PIXELS, "{held}");
        });
    }
    assert_eq!(frame(&ctx, big), 4);
    // a source that is too long is not even kept, nor a message with too many formulas prepared
    let ctx = ctx_with(true, true);
    settle(&ctx, |ui| drop(picture(ui, &format!("{:1$}", "x", MAX_SOURCE + 1), true)));
    assert_eq!(lock(&shared(&ctx)).kept.len(), 0);
    settle(&ctx, |ui| drop(picture(ui, &format!("{:1$}", "x", MAX_SOURCE), true)));
    assert_eq!(lock(&shared(&ctx)).kept.len(), 1);
    let inline = |n: usize| prepare(&ctx, &"$x$ ".repeat(n), &Default::default()).1.len();
    assert_eq!((inline(MAX_INLINE), inline(MAX_INLINE + 1)), (MAX_INLINE, 0));
}

fn found(text: &str) -> Vec<&str> {
    dollars(text).into_iter().map(|r| &text[r]).collect()
}

#[test]
fn dollars_follow_the_web_apps_rule() {
    assert_eq!(found("so $x^2$, and $a_1 * b_2$."), ["$x^2$", "$a_1 * b_2$"]);
    for none in ["$5 and $10", "US$5 or 6$", "$$", "$a\nb$", "`$x$`", "```\n$x$\n```", r"\$x$", "https://x.example/?a=$b&c=$ d", "[a $x$](https://x.example)", "$x$y", "one $"] {
        assert!(found(none).is_empty(), "{none:?}: {:?}", found(none));
    }
    assert_eq!(found("$5 and $x$"), ["$x$"]);
    assert_eq!(found("$$x$$"), ["$x$"]);
    assert_eq!(found("$a `b` c$"), ["$a `b` c$"]);
}

#[test]
fn inline_formulas_keep_their_source_through_the_markdown_steps() {
    let known = markdown::Known { users: std::rc::Rc::new(["bob".to_string()].into()), ..Default::default() };
    let on = ctx_with(true, true);
    let text = "hi @bob :smile: $a_1 * b_2 :smile: @bob ![x](y) `q` $ and\n**$\\#1$** `$no$`";
    let (out, spots) = prepare(&on, text, &known);
    assert_eq!(spots.iter().map(|s| s.1.as_str()).collect::<Vec<_>>(), ["$a_1 * b_2 :smile: @bob ![x](y) `q` $", "$\\#1$"]);
    // drawn: a picture whose alt text is the source; the user's own code stays code
    let shown = markdown::pictured(&out, &spots, |_| Some("ml-emoji://1/2/3".into()));
    let (mut alts, mut alt, mut codes) = (vec![], None, vec![]);
    for e in Parser::new_ext(&shown, markdown::opts()) {
        use pulldown_cmark::{Tag, TagEnd};
        match e {
            Event::Start(Tag::Image { dest_url, .. }) => { assert_eq!(&*dest_url, "ml-emoji://1/2/3"); alt = Some(String::new()) }
            Event::End(TagEnd::Image) => alts.extend(alt.take()),
            Event::Text(t) => { if let Some(a) = alt.as_mut() { a.push_str(&t) } }
            Event::Code(c) => codes.push(c.to_string()),
            _ => {}
        }
    }
    assert_eq!(alts, spots.iter().map(|s| s.1.clone()).collect::<Vec<_>>());
    assert_eq!(codes, ["$no$"]);
    // off, or none there: exactly as without this module
    let off = ctx_with(true, false);
    assert_eq!(prepare(&off, text, &known), (markdown::prepare(text, &known), vec![]));
    assert_eq!(prepare(&on, "$5 **x**", &known), (markdown::prepare("$5 **x**", &known), vec![]));
    assert!(is_plain(&off, "$x$") && !is_plain(&on, "$x$") && is_plain(&on, "x"));
    // a table splits the formula: nothing is guessed
    let table = "| a | b |\n|---|---|\n| $x | y$ |";
    assert_eq!(prepare(&on, table, &known), (markdown::prepare(table, &known), vec![]));
}

#[test]
fn a_message_of_formulas_draws_and_names_them_by_their_source() {
    let ctx = ctx_with(true, true);
    ctx.enable_accesskit();
    let (text, spots) = prepare(&ctx, "so $x^5$ is\n\n```latex\n\\frac{1}{2}\n```\n", &Default::default());
    let mut cache = egui_commonmark::CommonMarkCache::default();
    let mut show = |ui: &mut egui::Ui| {
        let t = markdown::pictured(&text, &spots, |n| uri(ui, n));
        egui_commonmark::CommonMarkViewer::new().show(ui, &mut cache, &t);
    };
    settle(&ctx, &mut show);
    let mut out = ctx.run_ui(Default::default(), &mut show);
    out.textures_delta.clear();
    let nodes = out.platform_output.accesskit_update.unwrap().nodes;
    for name in ["$x^5$", "\\frac{1}{2}", "Copy code"] {
        assert!(nodes.iter().any(|(_, n)| n.label() == Some(name)), "{name}");
    }
}

#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_latex() {
    for (name, s) in [("small", "x^2".to_string()), ("typical", r"\int_0^\infty e^{-x^2}\,dx = \frac{-b \pm \sqrt{b^2-4ac}}{2a}".into()), ("largest", r"\rule{41em}{41em}".into())] {
        let h = Helper::new(command, MAX_TIME, MAX_REPLY);
        let ask = || {
            let t = Instant::now();
            let Answer::Reply(r) = h.ask(key(&s).encode()) else { panic!("{name}") };
            (std::hint::black_box(image(&r)).expect(name).0.resolution(), t.elapsed().as_secs_f64() * 1e3)
        };
        let (size, first) = ask();
        let mut t: Vec<f64> = (0..1001).map(|_| ask().1).collect();
        t.sort_by(f64::total_cmp);
        println!("{name:<8} {size:?}: first (with the start of the helper) {first:.2} ms, then median {:.3} ms, 99% {:.3} ms, max {:.3} ms", t[500], t[990], t[1000]);
    }
}
