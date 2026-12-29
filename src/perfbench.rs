// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Headless frame-cost benchmark (the `perf_*` tests are ignored: they are measurements, not checks) plus one cheap regression test. It
//! builds the whole `App` with synthetic state, runs `main_ui` through an egui `Context` with no window and prints milliseconds per
//! frame. It never contacts a server (the server address stays empty). See `docs/audits/README.md` for how to run it.

use super::*;
use std::time::Instant;
pub(crate) fn id(prefix: &str, n: usize) -> String {
    format!("{prefix}{n:0>25}")[..26].to_string()
}

const CODE: &str = "```rust\nfn main() {\n    let v: Vec<u32> = (0..10).collect();\n    for x in &v {\n        println!(\"{x}\");\n    }\n    let s = v.iter().map(|x| x * 2).sum::<u32>();\n    assert_eq!(s, 90);\n}\n```";
const TABLE: &str = "| name | a | b | c |\n|---|---|---|---|\n| one | 1 | 2 | 3 |\n| two | 4 | 5 | 6 |\n| three | 7 | 8 | 9 |\n| four | 10 | 11 | 12 |";
const LONG: &str = "This is a longer message with **bold**, _italic_ and `inline code` in it. It goes on for a while so that it wraps over several lines in a normal window, because real chat messages do that, and the layout of wrapped text is the expensive part of drawing a row. Another sentence follows to make sure of it.";

fn post_json(i: usize, ch: &str, users: usize, root: &str, thread_reply: bool) -> serde_json::Value {
    let msg = match i % 10 {
        0 => "ok sounds good".to_string(),
        1 => LONG.to_string(),
        2 => format!("look at this\n{CODE}"),
        3 => format!("numbers:\n\n{TABLE}"),
        4 => "@user3 can you check ~town-square ? see https://example.com/a/b/c and :tada: :+1: thanks".to_string(),
        5 => "\u{1F389} launch day! \u{1F600}\u{1F600}".to_string(),
        6 => "- first item\n- second item with [a link](https://example.com)\n- third\n- fourth\n- fifth\n- sixth".to_string(),
        7 => "screenshot".to_string(),
        8 => "the report".to_string(),
        _ => "reacting to this".to_string(),
    };
    // every message is different, so egui's galley cache cannot answer rows from other rows
    let msg = if matches!(i % 10, 2 | 3 | 6) { format!("Message {i}:\n\n{msg}") } else { format!("{msg} #{i}") };
    let files = match i % 10 {
        7 => serde_json::json!([{"id": id("f", i), "name": "shot.png", "size": 250000, "mime_type": "image/png", "width": 1024, "height": 768, "has_preview_image": true}]),
        8 => serde_json::json!([{"id": id("f", i), "name": "report.pdf", "size": 1200000, "mime_type": "application/pdf"}]),
        _ => serde_json::json!([]),
    };
    let names = ["+1", "tada", "smile"];
    let reactions = if i % 10 == 9 { (0..3).map(|k| serde_json::json!({"user_id": id("u", k), "post_id": id("p", i), "emoji_name": names[k]})).collect::<Vec<_>>() } else { vec![] };
    serde_json::json!({
        "id": id(if thread_reply { "r" } else { "p" }, i), "user_id": id("u", i % users.max(1) % 50), "channel_id": ch, "message": msg,
        "create_at": 1_700_000_000_000i64 + i as i64 * 40_000, "root_id": root, "reply_count": 0,
        "metadata": {"files": files, "reactions": reactions}
    })
}

fn texture(ctx: &egui::Context, name: &str, px: usize) -> egui::TextureHandle {
    let pixels: Vec<Color32> = (0..px * px).map(|k| Color32::from_rgb((k % 251) as u8, (k / 7 % 251) as u8, (k / 13 % 251) as u8)).collect();
    ctx.load_texture(name, egui::ColorImage::new([px, px], pixels), egui::TextureOptions::LINEAR)
}

/// 300 channels + 500 DMs, 800 names, presence for the DMs, 300 avatar textures.
pub(crate) fn app_with(ctx: &egui::Context, posts: usize) -> App {
    let mut app = App::new(ctx.clone(), Default::default(), None);
    let me = id("m", 0);
    app.logged_in = true;
    app.boot = boot::Boot::new(false); // no splash
    app.me = serde_json::from_value(serde_json::json!({"id": me, "username": "me"})).ok();
    app.teams = vec![serde_json::from_value(serde_json::json!({"id": id("t", 1), "name": "team", "display_name": "The Team"})).unwrap()];
    for n in 0..800 {
        app.names.insert(id("u", n), format!("user{n}"));
    }
    app.names.insert(me.clone(), "me".into());
    for n in 0..300 {
        let kind = if n % 3 == 0 { "P" } else { "O" };
        app.channels.push(serde_json::from_value(serde_json::json!({"id": id("c", n), "display_name": format!("Channel {n}"), "name": format!("ch{n}"), "type": kind})).unwrap());
    }
    for n in 0..500 {
        app.channels.push(serde_json::from_value(serde_json::json!({"id": id("d", n), "display_name": "", "name": format!("{}__{me}", id("u", n)), "type": "D"})).unwrap());
        app.who.presence.insert(id("u", n), [Presence::Online, Presence::Away, Presence::Dnd, Presence::Offline][n % 4]);
    }
    for n in (0..800).step_by(9) {
        app.unread.insert(if n < 300 { id("c", n) } else { id("d", n - 300) }, (3, (n % 4 == 0) as i64));
    }
    for n in 0..300 {
        let t = texture(ctx, &format!("av{n}"), 64);
        app.pics.avatars.insert(id("u", n), PicState::Ready(t));
    }
    let ch = id("c", 1);
    app.current = Some(ch.clone());
    app.list.known = true;
    app.posts = (0..posts).map(|i| serde_json::from_value(post_json(i, &ch, 50, "", false)).unwrap()).collect();
    app.list.cap = usize::MAX;
    app
}

fn input(t: f64, width: f32) -> egui::RawInput {
    let mut i = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(width, 800.0))), time: Some(t), ..Default::default() };
    i.focused = FOCUSED.load(std::sync::atomic::Ordering::Relaxed);
    i
}

/// Whether the headless window has the keyboard focus (a focused text box blinks its cursor, which asks for a repaint twice a second).
static FOCUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// One frame at this window width: layout (`main_ui`) plus tessellation, in milliseconds.
fn frame(ctx: &egui::Context, app: &mut App, t: f64, width: f32) -> f64 {
    let t0 = Instant::now();
    let mut out = ctx.run_ui(input(t, width), |ui| app.main_ui(ui));
    out.textures_delta.clear(); // no GPU here; egui panics in debug builds if the deltas are dropped unapplied
    let _ = ctx.tessellate(out.shapes, out.pixels_per_point);
    t0.elapsed().as_secs_f64() * 1e3
}

fn thread_panel(app: &mut App, replies: usize) {
    let ch = id("c", 1);
    let root = app.posts[0].id.clone();
    let posts = (0..replies).map(|i| serde_json::from_value(post_json(i, &ch, 50, &root, true)).unwrap()).collect();
    app.thread = Some(Thread { root, channel: ch, posts, draft: String::new(), attachments: vec![], error: String::new(), cap: THREAD_CAP, cut: false, newest_missing: false, filling: None });
}


pub(crate) fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

/// Frames at a steady 1280 px width, after warm-up.
pub(crate) fn steady(ctx: &egui::Context, app: &mut App, t: &mut f64, n: usize) -> f64 {
    for _ in 0..6 {
        *t += 0.016;
        frame(ctx, app, *t, 1280.0);
    }
    median((0..n).map(|_| { *t += 0.016; frame(ctx, app, *t, 1280.0) }).collect())
}

#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_resize() {
    // dragging the window edge: the width changes every frame
    for posts in [500usize, 2000, 10_000] {
        let ctx = egui::Context::default();
        let mut app = app_with(&ctx, posts);
        let mut t = 1.0;
        let cold = frame(&ctx, &mut app, t, 1280.0);
        let ms: Vec<f64> = (0..30).map(|k| { t += 0.016; frame(&ctx, &mut app, t, 1200.0 + k as f32 * 3.0) }).collect();
        println!("window drag with {posts} posts: cold first frame {cold:.1} ms; drag frames median {:.2} ms, max {:.2} ms; steady {:.2} ms", median(ms.clone()), ms.iter().cloned().fold(0.0, f64::max), steady(&ctx, &mut app, &mut t, 20));
    }
}

#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_thread() {
    for replies in [200usize, 1000, 3000] {
        let ctx = egui::Context::default();
        let mut app = app_with(&ctx, 500);
        let mut t = 1.0;
        let base = steady(&ctx, &mut app, &mut t, 20);
        thread_panel(&mut app, replies);
        let cold = frame(&ctx, &mut app, t, 1280.0);
        let with = steady(&ctx, &mut app, &mut t, 20);
        println!("thread of {replies} replies: first frame {cold:.1} ms; steady {with:.2} ms (500 posts alone {base:.2} ms), thread adds {:.2} ms", with - base);
    }
}

/// A steady frame with a screen reader connected (the accessibility tree is on), and one while typing.
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_screen_reader() {
    for (posts, replies) in [(100usize, 0usize), (500, 0), (1000, 0), (1999, 0), (3000, 0), (100, 990), (100, 3000)] {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = app_with(&ctx, posts);
        if replies > 0 {
            thread_panel(&mut app, replies);
        }
        let mut t = 1.0;
        let still = steady(&ctx, &mut app, &mut t, 60);
        let typing: Vec<f64> = (0..30).map(|_| { t += 0.016; app.draft.push('a'); frame(&ctx, &mut app, t, 1280.0) }).collect();
        println!("screen reader on, {posts} posts, {replies} replies: steady {still:.2} ms; typing {}", stats(&typing));
    }
}

#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_sidebar() {
    let ctx = egui::Context::default();
    let mut app = app_with(&ctx, 0);
    app.current = None;
    for n in 300..3000 {
        app.channels.push(serde_json::from_value(serde_json::json!({"id": id("x", n), "display_name": format!("Extra {n}"), "name": format!("ex{n}"), "type": "O"})).unwrap());
    }
    let mut t = 1.0;
    println!("sidebar only, 3500 channels: steady {:.2} ms/frame", steady(&ctx, &mut app, &mut t, 60));
    server_categories(&mut app);
    println!("sidebar only, 3500 channels in server categories: steady {:.2} ms/frame", steady(&ctx, &mut app, &mut t, 60));
}

/// The server's four basic categories (every channel falls into Channels or Direct messages).
fn server_categories(app: &mut App) {
    let cat = |id: &str, kind: &str, name: &str| serde_json::json!({"id": id, "type": kind, "display_name": name, "sorting": "", "channel_ids": []});
    *app.cats.list = categories::parse(&serde_json::json!([cat("catfav", "favorites", "Favorites"), cat("catchan", "channels", "Channels"), cat("catdm", "direct_messages", "Direct Messages")]));
}

/// Drawing the sidebar again with nothing changed sorts nothing, with the app's own grouping and with the server's categories.
#[test]
fn idle_frames_reuse_the_sidebar_rows() {
    let ctx = egui::Context::default();
    let mut app = app_with(&ctx, 0);
    let mut t = 1.0;
    for categories in [false, true] {
        if categories {
            server_categories(&mut app);
        }
        for _ in 0..3 {
            t += 0.016;
            frame(&ctx, &mut app, t, 1280.0);
        }
        let built = app.row_cache.borrow().built;
        for _ in 0..5 {
            t += 0.016;
            frame(&ctx, &mut app, t, 1280.0);
        }
        assert_eq!(app.row_cache.borrow().built, built, "categories: {categories}");
    }
}

/// A width change must not lay every loaded row out again: only rows near the view are measured, and the rest keep their old height.
#[test]
fn resize_lays_out_only_nearby_rows() {
    let ctx = egui::Context::default();
    let mut app = app_with(&ctx, 400);
    let mut t = 1.0;
    for _ in 0..3 {
        t += 0.016;
        frame(&ctx, &mut app, t, 1280.0);
    }
    assert!(app.list.heights.laid < 400, "after the first pass rows far from the view are skipped, laid {}", app.list.heights.laid);
    for w in [1250.0, 1210.0, 1300.0] {
        t += 0.016;
        frame(&ctx, &mut app, t, w);
        assert!(app.list.heights.laid > 0, "the list was not drawn at all");
        assert!(app.list.heights.laid <= 60, "width {w}: {} of 400 rows laid out", app.list.heights.laid);
    }
}

/// The first frame of a channel (no row measured yet) lays out the newest rows only, not every loaded one, and the view is at the bottom.
#[test]
fn cold_channel_lays_out_only_the_newest_rows() {
    for posts in [500usize, 3000] {
        let ctx = egui::Context::default();
        let mut app = app_with(&ctx, posts);
        frame(&ctx, &mut app, 1.0, 1280.0);
        assert!(app.list.heights.total <= 70, "{posts} posts: {} rows laid out in the first frame", app.list.heights.total);
        for k in 1..4 {
            frame(&ctx, &mut app, 1.0 + 0.016 * k as f64, 1280.0);
        }
        let last = app.posts.last().unwrap().id.clone();
        assert!(app.list.heights.get(&last).is_some(), "the newest post is on screen");
        let (rect, off, h): (egui::Rect, f32, f32) = ctx.data(|d| d.get_temp(egui::Id::NULL.with("t_list"))).expect("the list was drawn");
        assert!(off + rect.height() >= h - 8.0, "{posts} posts: the list ends at the bottom ({off} + {} of {h})", rect.height());
    }
}

/// A channel that opens with unread messages still scrolls to the "New messages" line when its row was never measured (cold list).
#[test]
fn cold_channel_still_jumps_to_the_unread_line() {
    let ctx = egui::Context::default();
    let mut app = app_with(&ctx, 500);
    // posts 0..300 are of every kind (long text, code, tables, pictures, files): the rows above the line are far from their estimates
    app.unread_state.line = Some(unread::Line { boundary: 1_700_000_000_000 + 299 * 40_000, mine: true });
    app.unread_state.scroll = true;
    for k in 0..40 {
        frame(&ctx, &mut app, 1.0 + 0.016 * k as f64, 1280.0);
    }
    assert!(!app.unread_state.scroll, "the line was drawn");
    let (rect, off, h): (egui::Rect, f32, f32) = ctx.data(|d| d.get_temp(egui::Id::NULL.with("t_list"))).expect("the list was drawn");
    assert!(off + rect.height() < h - 1000.0, "the view went to the line, not the bottom ({off} + {} of {h})", rect.height());
    let line: f32 = ctx.data(|d| d.get_temp(egui::Id::NULL.with("t_line"))).expect("the line was drawn");
    assert!((0.0..=5.0).contains(&(line - rect.top())), "the line ends at the top of the list, where egui puts it (4 points below; is {})", line - rect.top());
}

/// Scrolling up through rows nobody measured must not make the visible rows jump: the estimate of a row that comes into the margin is replaced by its
/// real height above the view, and the view is kept where it was in the same frame. Measured as how far a visible row moves on screen from one
/// frame to the next, against the steady movement of the wheel.
/// Wheels up through 500 mixed posts whose estimates are `scale` times what the code guesses (after the channel opened); returns (p95, max) of the
/// jolt, and asserts the view is always covered by rows with no blank band.
fn scroll_up(scale: f32) -> (f32, f32) {
    let ctx = egui::Context::default();
    let mut app = app_with(&ctx, 500);
    type Rows = (Vec<(String, f32)>, egui::Rect, f32); // each row's screen y, the list's rect, the scroll offset
    let rows = |ctx: &egui::Context| -> Rows {
        let (rect, off, _): (egui::Rect, f32, f32) = ctx.data(|d| d.get_temp(egui::Id::NULL.with("t_list"))).expect("the list was drawn");
        (ctx.data(|d| d.get_temp(egui::Id::NULL.with("t_rows"))).unwrap_or_default(), rect, off)
    };
    let mut t = 1.0;
    for _ in 0..30 {
        t += 0.016;
        frame(&ctx, &mut app, t, 1280.0);
    }
    rowcache::TEST_SCALE.with(|c| c.set(scale));
    let mut before: Option<Rows> = None;
    let (mut jolts, mut moved, mut hitch, mut skipped) = (vec![], 0.0f32, [false; 2], 0);
    for _ in 0..400 {
        t += 0.016;
        let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, 45.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: Default::default() };
        let passes = ctx.cumulative_pass_nr();
        frame_ev(&ctx, &mut app, t, 1280.0, vec![egui::Event::PointerMoved(egui::pos2(700.0, 400.0)), wheel]);
        let now = rows(&ctx);
        // no blank band: a row spans the top of the view and the rows in view follow each other without a hole
        let (r, rect, _) = &now;
        let h = |id: &str| app.list.heights.get(id).unwrap_or(0.0);
        assert!(r.iter().any(|(id, y)| *y <= rect.top() + 1.0 && y + h(id) >= rect.top()), "scale {scale}: nothing is drawn at the top of the view");
        for w in r.windows(2).filter(|w| w[0].1 >= rect.top() - 50.0 && w[1].1 <= rect.bottom()) {
            let hole = w[1].1 - (w[0].1 + h(&w[0].0));
            assert!(hole.abs() <= 1.5, "scale {scale}: {hole} points between two rows in view");
        }
        let two_passes = ctx.cumulative_pass_nr() - passes > 1;
        hitch = [two_passes, hitch[0]];
        if let Some((prev, rect, off)) = &before {
            moved += off - now.2; // the offset only grows smaller
            let visible = |y: f32| y >= rect.top() && y <= rect.bottom() - 60.0;
            let common = now.0.iter().find(|(id, y)| visible(*y) && prev.iter().any(|(i, y0)| i == id && visible(*y0)));
            if let Some((id, y)) = common {
                let y0 = prev.iter().find(|(i, _)| i == id).unwrap().1;
                if hitch[0] || hitch[1] { skipped += 1 } else { jolts.push(y - y0) } // how far the row moved on screen
            }
        }
        before = Some(now);
    }
    // The wheel moves every row by the same amount each frame (the middle value); a jolt is the difference from it. The first frames are the
    // wheel speeding up. egui runs a second pass in the frame where a table is laid out for the first time and applies that frame's wheel step in
    // both: the row moves two steps, then none (a hitch the app already had at the first frame of a channel). Those two frames are left out.
    let moves = &jolts[12..];
    let mut sorted = moves.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let steady = sorted[sorted.len() / 2];
    let mut jolts: Vec<f32> = moves.iter().map(|m| (m - steady).abs()).collect();
    jolts.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let (p95, max) = (jolts[jolts.len() * 95 / 100], *jolts.last().unwrap());
    println!("estimates x{scale}: scrolled up {moved:.0} points in {} frames ({skipped} two-pass frames left out): jolt of a visible row p50 {:.2} p95 {p95:.2} max {max:.2} points", moves.len(), jolts[jolts.len() / 2]);
    assert!(moved > 5000.0, "the list scrolled ({moved})");
    (p95, max)
}

#[test]
fn scrolling_up_through_unmeasured_rows_does_not_jolt() {
    for scale in [1.0, 3.0, 0.5] {
        let (p95, max) = scroll_up(scale);
        assert!(p95 < 2.0 && max < 8.0, "estimates x{scale}: p95 {p95}, max {max}");
    }
}

/// An empty channel (or one still loading) draws nothing and asks for no repaint: the idle rule.
#[test]
fn an_empty_channel_does_not_repaint() {
    let ctx = egui::Context::default();
    let mut app = app_with(&ctx, 0);
    let mut t = 1.0;
    for _ in 0..8 {
        t += 0.016;
        frame_ev(&ctx, &mut app, t, 1280.0, vec![]);
    }
    // Let every scheduled wake-up (all under a few seconds) come due and run before asserting.
    for _ in 0..12 {
        t += 0.5;
        frame_ev(&ctx, &mut app, t, 1280.0, vec![]);
    }
    let (_, delay) = frame_ev(&ctx, &mut app, t + 0.5, 1280.0, vec![]);
    assert_eq!(delay, Duration::MAX, "repaint delay in an empty channel: {delay:?}");
}

/// The messages in the accessibility tree after a frame with these events: node, name and place, in the order of the list.
fn articles(ctx: &egui::Context, app: &mut App, t: &mut f64, events: Vec<egui::Event>) -> Vec<(egui::accesskit::NodeId, String, egui::accesskit::Rect)> {
    *t += 0.016;
    let mut out = ctx.run_ui(egui::RawInput { events, ..input(*t, 1280.0) }, |ui| app.main_ui(ui));
    out.textures_delta.clear();
    let mut all: Vec<_> = out.platform_output.accesskit_update.expect("accesskit is on").nodes.into_iter().filter(|(_, n)| n.role() == egui::Role::Article).map(|(id, n)| (id, n.label().unwrap_or_default().to_string(), n.bounds().unwrap())).collect();
    all.sort_by(|a, b| a.2.y0.total_cmp(&b.2.y0));
    all
}

fn ask_node(action: egui::accesskit::Action, target_node: egui::accesskit::NodeId) -> Vec<egui::Event> {
    vec![egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest { action, target_tree: egui::accesskit::TreeId::ROOT, target_node, data: None })]
}

/// With a screen reader every message is in the tree by name, only those near the view are laid out, and asking for the oldest one (or giving
/// it the focus) brings it into view as the same node, in the channel and in a thread.
#[test]
fn a_screen_reader_reaches_every_message_without_laying_them_all_out() {
    use egui::accesskit::Action;
    for (thread, action) in [(false, Action::ScrollIntoView), (false, Action::Focus), (true, Action::ScrollIntoView), (true, Action::Focus)] {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = app_with(&ctx, if thread { 1 } else { 400 });
        if thread {
            thread_panel(&mut app, 400);
            app.posts.clear();
        }
        let laid = |app: &App| if thread { app.panel.heights.laid } else { app.list.heights.laid };
        let mut t = 1.0;
        for _ in 0..4 {
            articles(&ctx, &mut app, &mut t, vec![]);
        }
        let all = articles(&ctx, &mut app, &mut t, vec![]);
        assert_eq!(all.len(), 400);
        assert!(laid(&app) > 0 && laid(&app) <= 60, "{} rows laid out", laid(&app));
        let (oldest, name, place) = all[0].clone();
        assert!(name.starts_with("Message from user0: ok sounds good #0.") && place.y1 < 0.0, "{name} {place:?}");
        articles(&ctx, &mut app, &mut t, ask_node(action, oldest));
        for _ in 0..4 {
            articles(&ctx, &mut app, &mut t, vec![]);
        }
        let now = articles(&ctx, &mut app, &mut t, vec![]);
        assert_eq!((now.len(), now[0].0, &now[0].1), (400, oldest, &name), "the same node, drawn or not");
        assert!(now[0].2.y0 >= 0.0 && now[0].2.y1 <= 800.0, "in view: {:?}", now[0].2);
        assert!(laid(&app) <= 60, "{} rows laid out", laid(&app));
        // the middle one: its place is only an estimate
        articles(&ctx, &mut app, &mut t, ask_node(action, now[200].0));
        for _ in 0..4 {
            articles(&ctx, &mut app, &mut t, vec![]);
        }
        let mid = articles(&ctx, &mut app, &mut t, vec![])[200].2;
        assert!(mid.y0 < 800.0 && mid.y1 > 0.0, "thread {thread}, {action:?}: in view: {mid:?}");
    }
}

/// A system notice is one node with one id, in and out of view.
#[test]
fn a_notice_stays_the_same_node_when_it_is_drawn() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut app = app_with(&ctx, 200);
    app.posts[3].kind = "system_join_channel".into();
    app.posts[3].message = "Ann joined the channel.".into();
    let mut t = 1.0;
    let mut notice = |app: &mut App, events: Vec<egui::Event>| {
        t += 0.016;
        let mut out = ctx.run_ui(egui::RawInput { events, ..input(t, 1280.0) }, |ui| app.main_ui(ui));
        out.textures_delta.clear();
        let nodes = out.platform_output.accesskit_update.expect("accesskit is on").nodes;
        let mut found: Vec<_> = nodes.into_iter().filter(|(_, n)| n.role() != egui::Role::TextRun && [n.label(), n.value()].contains(&Some("Ann joined the channel."))).map(|(id, n)| (id, n.role(), n.bounds().unwrap())).collect();
        assert_eq!(found.len(), 1, "one node");
        found.remove(0)
    };
    for _ in 0..4 {
        notice(&mut app, vec![]);
    }
    let before = notice(&mut app, vec![]);
    assert!(before.2.y1 < 0.0 && app.list.heights.get(&app.posts[3].id).is_none(), "not drawn yet");
    notice(&mut app, ask_node(egui::accesskit::Action::ScrollIntoView, before.0));
    for _ in 0..4 {
        notice(&mut app, vec![]);
    }
    let after = notice(&mut app, vec![]);
    assert!(app.list.heights.get(&app.posts[3].id).is_some() && after.2.y0 >= 0.0 && after.2.y1 <= 800.0, "drawn, in view: {:?}", after.2);
    assert_eq!((before.0, before.1), (after.0, after.1));
}

/// A row above the view, drawn already or not, that gets the focus (or is asked for) is put in place at once: neither the rows measured
/// around it nor the scroll anchor move it again.
#[test]
fn a_row_brought_into_view_stays_put() {
    for action in [egui::accesskit::Action::ScrollIntoView, egui::accesskit::Action::Focus] {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = app_with(&ctx, 400);
        let mut t = 1.0;
        for _ in 0..6 {
            articles(&ctx, &mut app, &mut t, vec![]);
        }
        for step in 0..12 {
            let all = articles(&ctx, &mut app, &mut t, vec![]);
            let near = all.iter().position(|a| a.2.y1 > -390.0).expect("a drawn row above the view");
            let id = all[near.saturating_sub([0, 0, 15, 1][step % 4])].0;
            articles(&ctx, &mut app, &mut t, ask_node(action, id));
            let ys: Vec<f64> = (0..6).map(|_| articles(&ctx, &mut app, &mut t, vec![]).iter().find(|a| a.0 == id).unwrap().2.y0).collect();
            // (ys[0]: egui scrolls one frame later)
            assert!(ys[1..].iter().all(|y| (y - ys[5]).abs() < 6.0 && (0.0..800.0).contains(y)), "{action:?}, step {step}: {ys:?}");
        }
    }
}

/// "Load earlier messages" brings the last older ones: what is on screen stays where it is, although rows and then the channel's
/// introduction (in place of the button) appear above it.
#[test]
fn older_messages_and_the_introduction_do_not_move_what_is_read() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut app = app_with(&ctx, 200);
    app.list.more = true;
    let older = app.posts.drain(..40).collect::<Vec<_>>();
    let mut t = 1.0;
    for _ in 0..4 {
        articles(&ctx, &mut app, &mut t, vec![]);
    }
    let first = articles(&ctx, &mut app, &mut t, vec![])[0].0;
    articles(&ctx, &mut app, &mut t, ask_node(egui::accesskit::Action::ScrollIntoView, first));
    let y = |app: &mut App, t: &mut f64| articles(&ctx, app, t, vec![]).iter().find(|a| a.0 == first).unwrap().2.y0;
    let before = (0..8).map(|_| y(&mut app, &mut t)).last().unwrap();
    assert!((0.0..800.0).contains(&before), "{before}");
    app.on_older(older); // less than a page: this is where the channel begins
    assert!(!app.list.more);
    let after: Vec<f64> = (0..8).map(|_| y(&mut app, &mut t)).collect();
    // (it was the oldest message: the day divider above it, 40 high, goes to an older one)
    // shortcut: a picture above, taller than estimated, may push it down in the first frame; the next one puts it back
    assert!(after[1..].iter().all(|y| (y - before).abs() <= 41.0), "{before} {after:?}");
}

/// A list too long to be named in full: each step to the oldest message in the tree brings in older ones.
#[test]
fn a_screen_reader_walks_up_a_very_long_channel() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut app = app_with(&ctx, a11y::KEEP_ALL_ROWS + 100);
    let mut t = 1.0;
    for _ in 0..4 {
        articles(&ctx, &mut app, &mut t, vec![]);
    }
    let top = |all: &[(egui::accesskit::NodeId, String, egui::accesskit::Rect)], app: &App| app.posts.iter().position(|p| all[0].1.contains(&format!(": {}. Tab", clean_to(&p.message, 160)))).expect("a post");
    let mut all = articles(&ctx, &mut app, &mut t, vec![]);
    assert!(all.len() <= 60, "{} messages in the tree", all.len());
    for action in [egui::accesskit::Action::ScrollIntoView, egui::accesskit::Action::Focus].into_iter().cycle().take(6) {
        let before = top(&all, &app);
        articles(&ctx, &mut app, &mut t, ask_node(action, all[0].0));
        articles(&ctx, &mut app, &mut t, vec![]);
        all = articles(&ctx, &mut app, &mut t, vec![]);
        assert!(top(&all, &app) < before, "{action:?}: still at message {before}");
    }
}

/// A thread opens at its newest reply and lays out only those first.
#[test]
fn cold_thread_lays_out_only_the_newest_replies() {
    let ctx = egui::Context::default();
    let mut app = app_with(&ctx, 20);
    frame(&ctx, &mut app, 0.9, 1280.0);
    thread_panel(&mut app, 1000);
    let before = app.panel.heights.total;
    frame(&ctx, &mut app, 1.0, 1280.0);
    assert!(app.panel.heights.total - before <= 70, "{} replies laid out in the first frame", app.panel.heights.total - before);
}

/// The thread panel lays out only replies near the view, however many are loaded.
#[test]
fn thread_lays_out_only_nearby_replies() {
    let ctx = egui::Context::default();
    let mut app = app_with(&ctx, 20);
    thread_panel(&mut app, 600);
    let mut t = 1.0;
    for _ in 0..4 {
        t += 0.016;
        frame(&ctx, &mut app, t, 1280.0);
    }
    let laid = app.panel.heights.laid;
    assert!(laid > 0 && laid <= 60, "{laid} of 600 replies laid out");
}

/// The sidebar paints only the rows near the view: shapes in the frame do not grow with the number of channels.
#[test]
fn sidebar_paints_only_nearby_rows() {
    let shapes = |extra: usize| {
        let ctx = egui::Context::default();
        let mut app = app_with(&ctx, 0);
        app.current = None;
        for n in 0..extra {
            app.channels.push(serde_json::from_value(serde_json::json!({"id": id("x", n), "display_name": format!("Extra {n}"), "name": format!("ex{n}"), "type": "O"})).unwrap());
        }
        let mut t = 1.0;
        let mut count = 0;
        for _ in 0..3 {
            t += 0.016;
            let mut out = ctx.run_ui(input(t, 1280.0), |ui| app.main_ui(ui));
            out.textures_delta.clear();
            count = out.shapes.len();
        }
        count
    };
    let (small, big) = (shapes(0), shapes(3000));
    assert!(big < small + 40, "{small} shapes with 800 channels, {big} with 3800");
}

// ---------------------------------------------------------------------------------------------------------------------------------
// Second audit (2026-12-21): scenes, dialogs, composer, motion, burn/priority, events, memory, startup. All `#[ignore]`d measurements.
// ---------------------------------------------------------------------------------------------------------------------------------

use std::time::Duration;

/// A frame with input events; returns (milliseconds, the shortest repaint delay egui reported).
fn frame_ev(ctx: &egui::Context, app: &mut App, t: f64, width: f32, events: Vec<egui::Event>) -> (f64, Duration) {
    let t0 = Instant::now();
    let mut i = input(t, width);
    i.events = events;
    let mut out = ctx.run_ui(i, |ui| app.main_ui(ui));
    out.textures_delta.clear();
    let delay = out.viewport_output.values().map(|v| v.repaint_delay).min().unwrap_or(Duration::MAX);
    SHAPES.store(out.shapes.len(), std::sync::atomic::Ordering::Relaxed);
    let _ = ctx.tessellate(out.shapes, out.pixels_per_point);
    (t0.elapsed().as_secs_f64() * 1e3, delay)
}

/// Shapes the last `frame_ev` painted (proof that a dialog really drew).
static SHAPES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn stats(v: &[f64]) -> String {
    format!("median {:.2} max {:.2}", median(v.to_vec()), v.iter().cloned().fold(0.0, f64::max))
}

/// Resident set size of this process in MB (macOS `ps`; no unsafe code needed).
fn rss_mb() -> f64 {
    let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().parse::<f64>().unwrap_or(0.0) / 1024.0
}

pub(crate) fn many_channels(app: &mut App, from: usize, to: usize) {
    for n in from..to {
        app.channels.push(serde_json::from_value(serde_json::json!({"id": id("x", n), "display_name": format!("Extra {n}"), "name": format!("ex{n}"), "type": "O"})).unwrap());
    }
}

/// Every demo scene, headless for 3 simulated seconds at 60 Hz, once with the window focused and once without: cost of the frames that
/// open it, steady cost, and the repaint egui asks for after 2.2 s. Unfocused, nothing may ask (except `ALLOWED_BUSY`); focused, a text box
/// may blink its cursor (a wake-up twice a second) but must not ask for continuous frames (median delay under 50 ms).
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_scenes_idle() {
    const ALLOWED_BUSY: [(&str, &str); 4] = [("splash", "the boot splash animates until the sign-in answers"), ("priority2", "a burn-on-read countdown ticks once a second"), ("card", "the profile card's local time and last online are redrawn every 30 s"), ("cardadd", "the same card")];
    let mut bad = vec![];
    for scene in demo::SCENES {
        let mut line = format!("scene {scene:<12}");
        for focused in [true, false] {
            FOCUSED.store(focused, std::sync::atomic::Ordering::Relaxed);
            let ctx = egui::Context::default();
            let mut app = demo::app(&ctx, scene);
            let (mut t, mut first, mut open, mut steady_ms, mut delays) = (0.0f64, 0.0, 0.0f64, vec![], vec![]);
            for k in 0..180 {
                t += 1.0 / 60.0;
                let (ms, d) = frame_ev(&ctx, &mut app, t, 1280.0, vec![]);
                app.demo_tick(&ctx);
                if k == 0 {
                    first = ms;
                }
                if (7..13).contains(&k) {
                    open = open.max(ms);
                }
                if k >= 132 {
                    steady_ms.push(ms);
                    delays.push(d);
                }
            }
            delays.sort();
            let (min, med) = (delays[0], delays[delays.len() / 2]);
            let verdict = if min >= Duration::from_secs(3600) { "none".to_string() } else if med < Duration::from_millis(50) { format!("CONTINUOUS (median delay {med:?})") } else { format!("wake-ups only (median delay {med:?})") };
            if focused {
                line += &format!(" first {first:5.1} ms, opening {open:4.1} ms, steady {:.2} ms; focused: {verdict}", median(steady_ms));
            } else {
                line += &format!("; unfocused: {verdict}");
            }
            let allowed = ALLOWED_BUSY.iter().any(|(s, _)| *s == scene);
            if !allowed && ((focused && verdict.starts_with("CONT")) || (!focused && min < Duration::from_secs(3600))) {
                bad.push(format!("{scene} (focused={focused})"));
            }
        }
        println!("{line}");
    }
    FOCUSED.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(bad.is_empty(), "scenes that keep asking for repaints when idle: {bad:?}");
}

/// Large dialogs on top of a 500-post channel with 800 sidebar rows: first frame after opening, first frame with the data, steady frames.
fn dialog(name: &str, setup: impl FnOnce(&mut App), answer: impl Fn(&mut App, Cmd)) {
    let ctx = egui::Context::default();
    let mut app = app_with(&ctx, 500);
    let mut t = 1.0;
    let base = steady(&ctx, &mut app, &mut t, 20);
    let (tx, rx) = std::sync::mpsc::channel();
    app.tx = tx;
    setup(&mut app);
    t += 0.016;
    let open = frame_ev(&ctx, &mut app, t, 1280.0, vec![]).0;
    let mut cmds = 0;
    for _ in 0..4 {
        t += 0.3; // past the typing pause of the search boxes
        frame_ev(&ctx, &mut app, t, 1280.0, vec![]);
        while let Ok(c) = rx.try_recv() {
            cmds += 1;
            answer(&mut app, c);
        }
    }
    t += 0.016;
    let with_data = frame_ev(&ctx, &mut app, t, 1280.0, vec![]).0;
    let ms: Vec<f64> = (0..40).map(|_| { t += 0.016; frame_ev(&ctx, &mut app, t, 1280.0, vec![]).0 }).collect();
    let len = ctx.data(|d| d.len());
    println!("dialog {name:<28} base {base:.2} | opening frame {open:6.1} | first frame with data {with_data:6.1} | steady {} | commands sent {cmds} | egui temp entries {len} | shapes {}", stats(&ms), SHAPES.load(std::sync::atomic::Ordering::Relaxed));
}

#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_dialogs() {
    let none = |_: &mut App, _: Cmd| {};
    dialog("none (baseline)", |_| {}, none);
    dialog("settings", |a| a.settings_open = Some(settings::Tab::default()), none);
    dialog(
        "admin console",
        |a| {
            a.settings.show_admin_preview = true;
            a.on_admin_access(Ok(admin::Access::from_roles(&["system_admin".to_string()], &serde_json::json!([]))));
            a.open_admin();
        },
        none,
    );
    dialog(
        "saved, 500 posts",
        |a| {
            a.open_saved();
            let team = a.team_id().unwrap().to_string();
            let ch = id("c", 1);
            for page in 0..5u32 {
                let posts = (0..100).map(|i| serde_json::from_value(post_json(i + page as usize * 100, &ch, 50, "", false)).unwrap()).collect();
                a.on_saved_list(team.clone(), page, Ok(posts));
            }
        },
        none,
    );
    dialog(
        "browse channels, 5000 rows",
        |a| a.open_chans(),
        |a, c| {
            if let Cmd::BrowseChannels { team, term, page, seq } = c {
                let list = (0..200).map(|n| n + page as usize * 200).map(|n| serde_json::from_value(serde_json::json!({"id": id("b", n), "display_name": format!("Browse {n}"), "name": format!("br{n}"), "type": "O", "purpose": format!("About {n}")})).unwrap()).collect();
                a.on_browse(team, term, page, seq, Ok(list));
            }
        },
    );
    dialog(
        "dm window, 50 results",
        |a| a.open_dm_with("us".into()),
        |a, c| {
            if let Cmd::DmSearch { seq, .. } = c {
                let list = (0..50).map(|n| serde_json::from_value(serde_json::json!({"id": id("u", 100 + n), "username": format!("person{n}"), "first_name": "Person", "last_name": format!("N{n}")})).unwrap()).collect();
                a.on_dm_people(seq, Ok(list));
            }
        },
    );
    dialog(
        "switcher, 3500 channels",
        |a| {
            many_channels(a, 300, 3000);
            a.switcher = Some(Switcher::default());
        },
        none,
    );
    dialog(
        "switcher, query 'e'",
        |a| {
            many_channels(a, 300, 3000);
            a.switcher = Some(Switcher { query: "e".into(), ..Default::default() });
        },
        none,
    );
    dialog("emoji picker", |a| a.picker = Some((PickFor::Box { thread: false }, String::new(), true)), none);
    dialog(
        "details, 500 members offered",
        |a| {
            a.open_details();
            let users = (0..500).map(|n| serde_json::from_value(serde_json::json!({"id": id("u", n), "username": format!("user{n}"), "first_name": "U", "last_name": format!("{n}")})).unwrap()).collect();
            a.demo_details(users);
        },
        none,
    );
}

fn card(n: u64, up: attach::Up, thumb: Option<egui::TextureHandle>) -> attach::Att {
    attach::Att { path: format!("/nonexistent/file{n}.png").into(), name: format!("file{n}.png"), size: 250_000, uid: 9000 + n, channel: id("c", 1), up, since: Some(Instant::now()), attempt: 1, thumb }
}

/// Composer with 5 attachment cards (3 done, 2 uploading) and the formatting bar toggled; motion on and off.
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_composer() {
    for reduce in [false, true] {
        for cards in [0usize, 5] {
            let ctx = egui::Context::default();
            let mut app = app_with(&ctx, 500);
            app.settings.reduce_motion = reduce;
            app.settings.format_bar = false;
            if cards > 0 {
                for n in 0..5u64 {
                    let up = if n < 3 { attach::Up::Done(format!("fid{n}")) } else { attach::Up::Uploading };
                    let thumb = (n % 2 == 0).then(|| texture(&ctx, &format!("th{n}"), 64));
                    app.attach.open.push(card(n, up, thumb));
                }
            }
            let mut t = 1.0;
            let base = steady(&ctx, &mut app, &mut t, 20);
            let (_, d) = frame_ev(&ctx, &mut app, t + 0.016, 1280.0, vec![]);
            t += 0.016;
            app.settings.format_bar = true;
            let tog: Vec<f64> = (0..30).map(|_| { t += 1.0 / 60.0; frame_ev(&ctx, &mut app, t, 1280.0, vec![]).0 }).collect();
            let (_, after) = frame_ev(&ctx, &mut app, t + 1.0, 1280.0, vec![]);
            println!("composer reduce_motion={reduce} cards={cards}: steady {base:.2} ms; repaint delay while cards idle {d:?}; format bar toggle 30 frames {}; repaint delay 1 s after {after:?}", stats(&tog));
        }
    }
}

/// Every accessibility label and value in a frame (the header of the list is outside the clip when the list sits at the bottom).
fn labels(ctx: &egui::Context, app: &mut App, t: f64) -> String {
    let mut out = ctx.run_ui(input(t, 1280.0), |ui| app.main_ui(ui));
    out.textures_delta.clear();
    let update = out.platform_output.accesskit_update.expect("accesskit is on");
    update.nodes.iter().flat_map(|(_, n)| [n.label(), n.value()]).flatten().collect::<Vec<_>>().join("\n")
}

/// "Load earlier messages" is offered up to `HISTORY_MAX` posts; after that a note says to reopen the channel (no unbounded history).
#[test]
fn load_earlier_stops_at_the_history_cap() {
    for (posts, offered) in [(HISTORY_MAX - 1, true), (HISTORY_MAX, false)] {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = app_with(&ctx, posts);
        app.list.more = true;
        let text = labels(&ctx, &mut app, 1.0);
        assert_eq!(text.contains("Load earlier messages"), offered, "{posts} posts");
        assert_eq!(text.contains("Older messages are loaded"), !offered, "{posts} posts");
    }
}

/// A running upload animates at about 15 frames a second, not at the display rate (egui::Spinner repaints every frame).
#[test]
fn an_uploading_card_repaints_at_most_every_60_ms() {
    let ctx = egui::Context::default();
    let mut app = app_with(&ctx, 500);
    app.settings.format_bar = false;
    app.attach.open.push(card(0, attach::Up::Uploading, None));
    let mut t = 1.0;
    for _ in 0..30 {
        t += 0.016;
        frame_ev(&ctx, &mut app, t, 1280.0, vec![]);
    }
    let (_, delay) = frame_ev(&ctx, &mut app, t + 0.016, 1280.0, vec![]);
    assert!(delay >= Duration::from_millis(60), "repaint delay while uploading: {delay:?}");
}

/// Transitions: per frame cost with motion on or off while a dialog opens, a channel switches and the thread panel opens; temp-state sizes.
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_motion() {
    for reduce in [false, true] {
        let ctx = egui::Context::default();
        let mut app = app_with(&ctx, 500);
        app.settings.reduce_motion = reduce;
        let mut t = 1.0;
        let base = steady(&ctx, &mut app, &mut t, 30);
        let n0 = ctx.data(|d| d.len());
        // hover sweep over the sidebar rows and the message list
        let mut sweep = vec![];
        for k in 0..120 {
            t += 1.0 / 60.0;
            let p = if k < 60 { egui::pos2(150.0, 80.0 + k as f32 * 11.0) } else { egui::pos2(700.0, 60.0 + (k - 60) as f32 * 11.0) };
            sweep.push(frame_ev(&ctx, &mut app, t, 1280.0, vec![egui::Event::PointerMoved(p)]).0);
        }
        let n1 = ctx.data(|d| d.len());
        // channel switch (the content fades in): 20 frames
        app.open_channel(id("c", 2));
        app.posts = (0..500).map(|i| serde_json::from_value(post_json(i, &id("c", 2), 50, "", false)).unwrap()).collect();
        app.list.known = true;
        let sw: Vec<f64> = (0..20).map(|_| { t += 1.0 / 60.0; frame_ev(&ctx, &mut app, t, 1280.0, vec![]).0 }).collect();
        // thread panel opens (slides/fades)
        thread_panel(&mut app, 200);
        let th: Vec<f64> = (0..20).map(|_| { t += 1.0 / 60.0; frame_ev(&ctx, &mut app, t, 1280.0, vec![]).0 }).collect();
        // a live post arrives (fresh row fade)
        let mut live = vec![];
        for k in 0..10 {
            t += 1.0 / 60.0;
            if k == 2 {
                app.events.send(Evt::PostedLive(serde_json::from_value(post_json(900, &id("c", 2), 50, "", false)).unwrap(), "O".into()));
            }
            live.push(frame_ev(&ctx, &mut app, t, 1280.0, vec![]).0);
        }
        let n2 = ctx.data(|d| d.len());
        println!("motion reduce={reduce}: steady {base:.2} | hover sweep {} | channel switch 20 frames {} | thread open 20 frames {} | live post 10 frames {} | egui temp entries idle {n0}, after hover sweep {n1}, at the end {n2}", stats(&sweep), stats(&sw), stats(&th), stats(&live));
    }
}

/// Sidebar with 500 DMs whose avatars are not loaded yet: requests per frame, then presence polling over 5 simulated minutes.
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_sidebar_dms() {
    let ctx = egui::Context::default();
    let mut app = app_with(&ctx, 0);
    app.current = None;
    app.pics.avatars.clear();
    let (tx, rx) = std::sync::mpsc::channel();
    app.tx = tx;
    let mut t = 1.0;
    let mut per_frame = vec![];
    let mut ms = vec![];
    for _ in 0..30 {
        t += 1.0 / 60.0;
        ms.push(frame_ev(&ctx, &mut app, t, 1280.0, vec![]).0);
        per_frame.push(rx.try_iter().count());
    }
    println!("sidebar 500 DMs, no avatars loaded: frame {}; commands per frame (first 30 frames) {per_frame:?}; avatars wanted now {}", stats(&ms), app.pics.avatars.len());
    // five simulated minutes at 1 frame/s
    let mut cmds = 0;
    let mut statuses = 0;
    for _ in 0..300 {
        t += 1.0;
        frame_ev(&ctx, &mut app, t, 1280.0, vec![]);
        for c in rx.try_iter() {
            cmds += 1;
            statuses += matches!(c, Cmd::Statuses(_)) as usize;
        }
    }
    println!("sidebar idle 300 s: {cmds} commands, of which presence polls {statuses}");
    // scrolled: avatar requests per scroll step
    let mut asked = 0;
    for k in 0..40 {
        t += 1.0 / 60.0;
        frame_ev(&ctx, &mut app, t, 1280.0, vec![egui::Event::PointerMoved(egui::pos2(150.0, 300.0)), egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -120.0 - k as f32), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: Default::default() }]);
        asked += rx.try_iter().count();
    }
    println!("sidebar scrolled through 40 steps: {asked} commands, wanted avatars {}", app.pics.avatars.len());
}

/// 1000 posts that all carry a priority label, acknowledgements and (a quarter) burn-on-read; 250 timers; the sweep itself.
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_priority_burn() {
    let ctx = egui::Context::default();
    let mut app = app_with(&ctx, 0);
    let ch = id("c", 1);
    let me = app.my_id().to_string();
    let mut posts = vec![];
    for i in 0..1000 {
        let mut v = post_json(i, &ch, 50, "", false);
        let acks: Vec<_> = (0..(i % 20)).map(|k| serde_json::json!({"user_id": id("u", k), "post_id": id("p", i), "acknowledged_at": 1_700_000_000_000i64})).collect();
        v["metadata"]["priority"] = serde_json::json!({"priority": if i % 2 == 0 { "urgent" } else { "important" }, "requested_ack": true, "persistent_notifications": i % 3 == 0});
        v["metadata"]["acknowledgements"] = serde_json::json!(acks);
        if i % 4 == 0 {
            v["type"] = "burn_on_read".into();
            v["metadata"]["expire_at"] = 1_700_000_900_000i64.into();
        }
        posts.push(serde_json::from_value::<api::Post>(v).unwrap());
    }
    for (n, p) in posts.iter().enumerate() {
        if n % 8 == 0 {
            app.burn.burns.insert(p.id.clone(), priority::Deadline::after_ms(600_000));
        }
    }
    for p in &mut posts {
        priority::seal_if_burn(p, &me, &app.burn.burns);
    }
    app.posts = posts;
    app.list.known = true;
    let mut t = 1.0;
    let base = steady(&ctx, &mut app, &mut t, 30);
    let t0 = Instant::now();
    for _ in 0..1000 {
        app.sweep_burns(&ctx);
    }
    let sweep = t0.elapsed().as_secs_f64() * 1e3 / 1000.0;
    let (_, d) = frame_ev(&ctx, &mut app, t + 0.016, 1280.0, vec![]);
    println!("1000 priority/ack posts, 250 burn-on-read, {} timers: steady frame {base:.2} ms; sweep_burns {sweep:.4} ms per call; repaint delay {d:?}", app.burn.burns.len());
    app.posts.clear();
    let mut plain = app_with(&ctx, 1000);
    let mut t2 = 1.0;
    println!("same, 1000 plain posts: {:.2} ms", steady(&ctx, &mut plain, &mut t2, 30));
}

/// Saved window: typing a filter over 500 posts.
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_saved_filter() {
    let ctx = egui::Context::default();
    let mut app = app_with(&ctx, 20);
    app.open_saved();
    let team = app.team_id().unwrap().to_string();
    let ch = id("c", 1);
    for page in 0..5u32 {
        let posts = (0..100).map(|i| serde_json::from_value(post_json(i + page as usize * 100, &ch, 50, "", false)).unwrap()).collect();
        app.on_saved_list(team.clone(), page, Ok(posts));
    }
    let mut t = 1.0;
    let calm = steady(&ctx, &mut app, &mut t, 20);
    let mut typed = vec![];
    for c in "message report".chars() {
        t += 0.016;
        typed.push(frame_ev(&ctx, &mut app, t, 1280.0, vec![egui::Event::Text(c.to_string())]).0);
    }
    println!("saved, 500 posts: steady {calm:.2} ms; 14 frames that each type one letter: {} (first {:.2})", stats(&typed), typed[0]);
}

/// 10 000 posted events through the same queue the WebSocket thread uses, drained in one go per 4000.
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_events() {
    let ctx = egui::Context::default();
    let mut app = app_with(&ctx, 500);
    app.alerts = false; // no desktop notifications from a test
    app.list.cap = MAX_POSTS; // the app's own cap while a channel is simply open (the other benchmarks lift it)
    let mut t = 1.0;
    steady(&ctx, &mut app, &mut t, 10);
    let before = rss_mb();
    let mut drain = Duration::ZERO;
    let mut n = 0usize;
    for batch in 0..10 {
        for k in 0..1000 {
            n += 1;
            // half the events go to the open channel, half to the other 799 channels (unread counters)
            let ch = if k % 2 == 0 { id("c", 1) } else if k % 4 == 1 { id("c", (n % 299) + 1) } else { id("d", n % 500) };
            let mut v = post_json(1000 + n, &ch, 50, "", false);
            v["id"] = format!("{:0>26}", format!("live{n}")).into();
            app.events.send(Evt::PostedLive(serde_json::from_value(v).unwrap(), "O".into()));
        }
        let t0 = Instant::now();
        app.drain();
        drain += t0.elapsed();
        t += 0.016;
        let (ms, _) = frame_ev(&ctx, &mut app, t, 1280.0, vec![]);
        if batch == 0 || batch == 9 {
            println!("after {n} events: frame {ms:.2} ms, posts held {}", app.posts.len());
        }
    }
    // a busy channel: one event per frame, 600 frames
    let mut one = vec![];
    for k in 0..600usize {
        let mut v = post_json(20_000 + k, &id("c", 1), 50, "", false);
        v["id"] = format!("{:0>26}", format!("busy{k}")).into();
        app.events.send(Evt::PostedLive(serde_json::from_value(v).unwrap(), "O".into()));
        t += 0.016;
        one.push(frame_ev(&ctx, &mut app, t, 1280.0, vec![]).0);
    }
    println!("busy channel, one new message per frame for 600 frames: {} ms/frame", stats(&one));
    println!("10000 PostedLive events: drain {:.1} ms total = {:.1} microseconds per event; posts held {}; rss {before:.0} -> {:.0} MB", drain.as_secs_f64() * 1e3, drain.as_secs_f64() * 1e6 / n as f64, app.posts.len(), rss_mb());
}

/// Process size at each step of the large demo: 10 000 posts, 800 + 2700 channels, 500 DMs, 300 avatars.
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_memory() {
    let start = rss_mb();
    let ctx = egui::Context::default();
    let mut app = app_with(&ctx, 10_000);
    many_channels(&mut app, 300, 3000);
    let built = rss_mb();
    let mut t = 1.0;
    let cold = frame_ev(&ctx, &mut app, t, 1280.0, vec![]).0;
    let first = rss_mb();
    for _ in 0..60 {
        t += 0.016;
        frame_ev(&ctx, &mut app, t, 1280.0, vec![]);
    }
    println!("rss: start {start:.0} MB, data built {built:.0}, after cold frame ({cold:.0} ms) {first:.0}, after 60 frames {:.0}", rss_mb());
    app.posts.truncate(500);
    app.list.heights = Default::default();
    for _ in 0..30 {
        t += 0.016;
        frame_ev(&ctx, &mut app, t, 1280.0, vec![]);
    }
    println!("rss after cutting back to 500 posts: {:.0} MB (the allocator may keep freed blocks)", rss_mb());
}

/// Start-up: App::new, the first login frame, the splash, and the first frame of the signed-in window.
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_startup() {
    for run in 0..4 {
        let ctx = egui::Context::default();
        let t0 = Instant::now();
        let mut app = App::new(ctx.clone(), Default::default(), None);
        let new = t0.elapsed().as_secs_f64() * 1e3;
        let login = frame_ev(&ctx, &mut app, 0.1, 1280.0, vec![]).0;
        app.boot = boot::Boot::new(true);
        let splash: Vec<f64> = (0..20).map(|k| frame_ev(&ctx, &mut app, 0.2 + k as f64 / 60.0, 1280.0, vec![]).0).collect();
        // the demo's own signed-in session (a realistic first main frame: 12 people, 20 channels, 35 posts)
        let t1 = Instant::now();
        let mut demo = demo::app(&ctx, "main");
        let demo_new = t1.elapsed().as_secs_f64() * 1e3;
        let main_first = frame_ev(&ctx, &mut demo, 1.0, 1280.0, vec![]).0;
        let main_second = frame_ev(&ctx, &mut demo, 1.016, 1280.0, vec![]).0;
        // the big signed-in window (800 sidebar rows, 500 posts) from a cold App
        let ctx2 = egui::Context::default();
        let mut big = app_with(&ctx2, 500);
        let big_first = frame_ev(&ctx2, &mut big, 1.0, 1280.0, vec![]).0;
        println!("run {run}: App::new {new:.1} ms, first login frame {login:.1} ms, splash frames {}, demo App::new {demo_new:.1} ms, demo first main frame {main_first:.1} then {main_second:.1} ms, large first main frame {big_first:.1} ms", stats(&splash));
    }
}

/// Commands the app sends for one channel switch (counted from its own queue; nothing reaches a server) and while it then sits idle.
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_switch_requests() {
    let ctx = egui::Context::default();
    let mut app = app_with(&ctx, 500);
    let mut t = 1.0;
    steady(&ctx, &mut app, &mut t, 10);
    let (tx, rx) = std::sync::mpsc::channel();
    app.tx = tx;
    app.open_channel(id("c", 2));
    let mut by_frame = vec![];
    for _ in 0..30 {
        t += 1.0 / 60.0;
        frame_ev(&ctx, &mut app, t, 1280.0, vec![]);
        by_frame.push(rx.try_iter().count());
    }
    println!("channel switch: commands per frame over 30 frames {by_frame:?}");
    let mut idle = 0;
    for _ in 0..600 {
        t += 1.0;
        frame_ev(&ctx, &mut app, t, 1280.0, vec![]);
        idle += rx.try_iter().count();
    }
    println!("then 10 simulated minutes idle (1 frame a second): {idle} commands");
}

/// How many rows the first frame of a freshly opened channel lays out (rows with no remembered height are never culled).
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_cold_rows() {
    for posts in [500usize, 2000] {
        let ctx = egui::Context::default();
        let mut app = app_with(&ctx, posts);
        let ms = frame(&ctx, &mut app, 1.0, 1280.0);
        let first = app.list.heights.total;
        let ms2 = frame(&ctx, &mut app, 1.016, 1280.0);
        println!("cold channel of {posts} posts: first frame {ms:.1} ms laid out {first} rows; second {ms2:.1} ms laid out {}", app.list.heights.laid);
    }
}

/// egui never trims its memory, so no per-post state may be kept: 500 posts of every shape but tables (code blocks, attachments, reactions), all
/// drawn (the window is very tall), over 3 channels, must leave a bounded number of temp entries behind.
#[test]
fn drawing_posts_leaves_no_per_post_state_in_egui_memory() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut app = app_with(&ctx, 0);
    let mut counts = vec![];
    for n in 1..4usize {
        app.open_channel(id("c", n));
        app.posts = (0..560).filter(|i| i % 10 != 3).map(|i| serde_json::from_value(post_json(i + n * 1000, &id("c", n), 50, "", false)).unwrap()).collect(); // no tables: egui's own grid state is one small entry each
        app.list.known = true;
        for k in 0..6 {
            let mut tall = input(1.0 + (n * 10 + k) as f64 * 0.016, 1280.0);
            tall.screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 100_000.0)));
            ctx.run_ui(tall, |ui| app.main_ui(ui)).textures_delta.clear();
        }
        assert!(app.list.heights.laid >= 450, "all posts were drawn ({})", app.list.heights.laid);
        counts.push(ctx.data(|d| d.len() - d.count::<egui::scroll_area::State>() - d.count::<egui::text_edit::TextEditState>())); // shortcut: a code block's scroll area and text box keep one small egui entry each per block viewed (types private to egui widgets, not ours to trim); revisit if it shows in RSS
    }
    assert!(counts[2] <= counts[0] + 30 && counts[2] < 150, "egui temp entries after channel 1, 2, 3: {counts:?} (was 700 more per channel)");
}

/// egui keeps per-widget "temp" state in one map that it never trims: does it grow with every channel visited?
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_state_growth() {
    let ctx = egui::Context::default();
    let mut app = app_with(&ctx, 500);
    let mut t = 1.0;
    steady(&ctx, &mut app, &mut t, 10);
    let mut line = format!("egui temp entries: start {}", ctx.data(|d| d.len()));
    for n in 2..202usize {
        app.open_channel(id("c", n));
        app.posts = (0..500).map(|i| serde_json::from_value(post_json(i + n * 1000, &id("c", n), 50, "", false)).unwrap()).collect();
        for _ in 0..6 {
            t += 0.016;
            frame_ev(&ctx, &mut app, t, 1280.0, vec![]);
        }
        if [2, 3, 11, 41, 101, 201].contains(&n) {
            line += &format!(" | after {} channels {} (rss {:.0} MB)", n - 1, ctx.data(|d| d.len()), rss_mb());
        }
    }
    println!("{line}");
}

/// Which post shape leaves the most egui state behind (500 posts of one shape each, a second channel visited after the first).
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_state_by_shape() {
    let names = ["plain", "long paragraph", "code block", "table", "mention+link+emoji codes", "unicode emoji", "bullet list", "image attachment", "pdf attachment", "reactions"];
    for (k, shape) in names.iter().enumerate() {
        let ctx = egui::Context::default();
        let mut app = app_with(&ctx, 0);
        let mut t = 1.0;
        let mut counts = vec![];
        for n in 1..4usize {
            app.open_channel(id("c", n));
            app.posts = (0..500).map(|i| serde_json::from_value(post_json(i * 10 + k + n * 10_000, &id("c", n), 50, "", false)).unwrap()).collect();
            app.list.known = true;
            for _ in 0..6 {
                t += 0.016;
                frame_ev(&ctx, &mut app, t, 1280.0, vec![]);
            }
            counts.push(ctx.data(|d| d.len()));
        }
        if k == 0 {
            println!("types after 3 plain channels: f32 {}, bool {}, u64 {}, f64 {}, (u64,f64) {}, (u64,String) {}, String {}, usize {}, egui::Vec2 {}, egui::Rect {}", ctx.data(|d| d.count::<f32>()), ctx.data(|d| d.count::<bool>()), ctx.data(|d| d.count::<u64>()), ctx.data(|d| d.count::<f64>()), ctx.data(|d| d.count::<(u64, f64)>()), ctx.data(|d| d.count::<(u64, String)>()), ctx.data(|d| d.count::<String>()), ctx.data(|d| d.count::<usize>()), ctx.data(|d| d.count::<egui::Vec2>()), ctx.data(|d| d.count::<egui::Rect>()));
        }
        println!("shape {:<26} temp entries after channel 1, 2, 3: {counts:?}", shape);
    }
}

/// Draft sync (audit 5): the draft work of one frame (`sync_drafts` + `draft_sync_tick`) with many server drafts, the writes queued by
/// one tick, and the Threads window with a full list.
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_drafts() {
    let ctx = egui::Context::default();
    let fresh = || {
        let mut app = app_with(&ctx, 10);
        for n in 300..3000 {
            app.channels.push(serde_json::from_value(serde_json::json!({"id": id("c", n), "display_name": format!("Channel {n}"), "name": format!("ch{n}"), "type": "O"})).unwrap());
        }
        (app.login.stay, app.server) = (true, "https://x.test".into());
        (app.caps.sync_drafts, app.dsync.prefs_known) = (true, true);
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        app.draft_sync_tick();
        rx.try_iter().count();
        (app, rx)
    };
    let step = |app: &mut App| {
        app.now += 0.016;
        let t0 = Instant::now();
        app.sync_drafts();
        app.draft_sync_tick();
        t0.elapsed().as_secs_f64() * 1e3
    };
    for (n, len) in [(10, 200), (50, 2_000), (500, 2_000), (500, 4_000), (500, 16_000), (100, 262_000)] {
        let (mut app, _rx) = fresh();
        let team = app.team_id().unwrap().to_string();
        let list = (0..n).map(|k| draftsync::ServerDraft { channel: id("c", k + 2), root: String::new(), copy: draftsync::Remote { text: "x".repeat(len), ..Default::default() }, ..Default::default() }).collect();
        let t0 = Instant::now();
        app.on_drafts_fetched(team, Ok(list));
        step(&mut app);
        let apply = t0.elapsed().as_secs_f64() * 1e3;
        let taken = app.drafts.others.len();
        let idle = median((0..50).map(|_| step(&mut app)).collect());
        let key = median((0..50).map(|_| { app.draft.push('a'); step(&mut app) }).collect());
        let pause = median((0..50).map(|_| step(&mut app)).collect());
        println!("{n} x {len} (taken {taken}): apply {apply:.2} ms, idle {idle:.3}, keystroke {key:.3}, pause {pause:.3} ms");
    }
    for n in [50, 200, 500] {
        let (mut app, rx) = fresh();
        for k in 0..n {
            app.drafts.others.insert(id("c", k + 2), "offline".into());
        }
        app.on_drafts_fetched(app.team_id().unwrap().to_string(), Ok(vec![]));
        step(&mut app);
        app.now += 3.0;
        step(&mut app);
        println!("{n} unsent drafts: {} writes queued by one tick", rx.try_iter().filter(|c| matches!(c, Cmd::DraftSave { .. })).count());
    }
    for (rows, channels) in [(25, 800), (200, 800), (200, 3500)] {
        let mut app = app_with(&ctx, 10);
        for n in 800..channels {
            app.channels.push(serde_json::from_value(serde_json::json!({"id": id("c", n), "display_name": format!("Channel {n}"), "name": format!("ch{n}"), "type": "O"})).unwrap());
        }
        let list = (0..rows).map(|i| threads::Row { id: id("p", i), channel: app.channels[app.channels.len() - 1 - i % 100].id.clone(), author: id("u", i), text: LONG.into(), replies: 3, last_reply_at: 1_700_000_000_000, unread: (i % 3) as i64, mentions: 0 }).collect();
        app.threads.open = true;
        app.demo_threads(threads::Page { rows: list, ..Default::default() });
        let mut t = 1.0;
        println!("threads window, {rows} rows, {channels} channels: {:.2} ms/frame", steady(&ctx, &mut app, &mut t, 100));
    }
}

/// The per-frame costs of the lists (audit backlog): the message list with replies in it, the names check, the Scheduled list, the Files and
/// Threads windows, thread drafts, and the frame after a burned message.
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_lists() {
    let ctx = egui::Context::default();
    let mut t = 1.0;
    let plain = |posts| app_with(&ctx, posts);
    // every third post answers the one before it: with its root loaded it lives in the thread
    let replies = |app: &mut App| {
        for i in (1..app.posts.len()).filter(|i| i % 3 == 2) {
            app.posts[i].root_id = app.posts[i - 1].id.clone();
        }
    };
    for posts in [500usize, 3000, 10_000] {
        for with_replies in [false, true] {
            let mut app = plain(posts);
            if with_replies {
                replies(&mut app);
            }
            let ms = steady(&ctx, &mut app, &mut t, 200);
            let one = median((0..200).map(|_| { let t0 = Instant::now(); std::hint::black_box(channel_posts(&app.posts, None)); t0.elapsed().as_secs_f64() * 1e3 }).collect());
            println!("message list, {posts} posts, replies {with_replies}: {ms:.3} ms/frame, channel_posts {one:.4} ms");
        }
    }
    for channels in [800usize, 3500] {
        let mut app = plain(10);
        many_channels(&mut app, 800, channels);
        for n in 800..5000 {
            app.names.insert(id("u", n), format!("user{n}"));
        }
        app.refresh_known();
        let one = median((0..200).map(|_| { let t0 = Instant::now(); app.refresh_known(); t0.elapsed().as_secs_f64() * 1e3 }).collect());
        println!("refresh_known, 5000 names, {channels} channels, nothing changed: {one:.4} ms");
    }
    for n in [0usize, 200] {
        let mut app = plain(500);
        many_channels(&mut app, 800, 3500);
        let last: Vec<String> = app.channels.iter().rev().take(100).map(|c| c.id.clone()).collect();
        if n > 0 {
            scheduled::tests::fill(&mut app, n, &last);
        }
        println!("Scheduled list, {n} rows: {:.3} ms/frame", steady(&ctx, &mut app, &mut t, 200));
    }
    for posts in [500usize, 3000] {
        let mut app = plain(posts);
        println!("Files window closed, {posts} posts: {:.3} ms/frame", steady(&ctx, &mut app, &mut t, 200));
        app.open_files();
        app.demo_files((0..5000).map(|n| files::Row { id: id("f", n), post: String::new(), raw_name: format!("report {n}.pdf"), name: format!("report {n}.pdf"), size: 12_345, user_id: id("u", n), create_at: 1_700_000_000_000, thumb: false, video: false }).collect());
        println!("Files window, 5000 rows, {posts} posts: {:.3} ms/frame", steady(&ctx, &mut app, &mut t, 200));
    }
    for channels in [800usize, 3500] {
        let mut app = plain(10);
        many_channels(&mut app, 800, channels);
        let end = app.channels.len();
        let rows = (0..200).map(|i| threads::Row { id: id("p", i), channel: app.channels[end - 1 - i % 100].id.clone(), author: id("u", i), text: LONG.into(), replies: 3, last_reply_at: 1_700_000_000_000, unread: 1, mentions: 0 }).collect();
        app.threads.open = true;
        app.demo_threads(threads::Page { rows, ..Default::default() });
        println!("Threads window, 200 unread rows, {channels} channels: {:.3} ms/frame", steady(&ctx, &mut app, &mut t, 200));
    }
    for n in [0usize, 50, 500] {
        let mut app = plain(10);
        (app.login.stay, app.server) = (true, "https://x.test".into());
        for k in 0..n {
            app.panel.drafts.insert(id("r", k), "x".repeat(2000));
        }
        app.sync_drafts();
        let one = median((0..200).map(|_| { let t0 = Instant::now(); app.sync_drafts(); t0.elapsed().as_secs_f64() * 1e3 }).collect());
        println!("sync_drafts, {n} thread drafts, nothing changed: {one:.4} ms");
    }
    // a burned message among heavy ones: what the next frame costs
    let mut app = plain(500);
    let after: Vec<f64> = (0..60).map(|k| {
        steady(&ctx, &mut app, &mut t, 1);
        let mut p = app.posts[0].clone();
        (p.id, p.kind) = (format!("burn{k}"), "burn_on_read".into());
        app.scrub_burn(&p);
        t += 0.016;
        frame(&ctx, &mut app, t, 1280.0)
    }).collect();
    println!("frame after a burn: {}; steady {:.3} ms", stats(&after), steady(&ctx, &mut app, &mut t, 60));
}

// Ninth audit (2026-12-25): work that came with the features since the eighth.

/// The first member list and the list of all my channels after a reconnect (what arrived meanwhile, `notifprefs`), and the commands sent.
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_reconnect() {
    for (channels, away) in [(800usize, 0usize), (3500, 0), (3500, 5000), (5000, 5000)] {
        let ctx = egui::Context::default();
        let mut app = app_with(&ctx, 500);
        app.alerts = false; // no desktop notifications from a test
        many_channels(&mut app, 800, channels);
        for n in 1..200 {
            app.teams.push(serde_json::from_value(serde_json::json!({"id": id("t", n + 1), "name": format!("team{n}"), "display_name": format!("Team {n}")})).unwrap());
        }
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        let list = || -> HashMap<String, notifprefs::Away> {
            let (cs, ms) = (0..away).map(|n| {
                let c: Channel = serde_json::from_value(serde_json::json!({"id": id("a", n), "team_id": id("t", 2), "display_name": format!("Away {n}"), "name": format!("aw{n}"), "type": "O", "total_msg_count": 9})).unwrap();
                let m: Member = serde_json::from_value(serde_json::json!({"channel_id": id("a", n), "msg_count": 3, "mention_count": 1})).unwrap();
                (c, m)
            }).unzip();
            notifprefs::Away::join(cs, ms)
        };
        app.ask_away();
        app.on_away(1, Some(list()));
        rx.try_iter().count();
        app.on_resync();
        let cmds = rx.try_iter().count();
        let ms: Vec<Member> = app.channels.iter().map(|c| serde_json::from_value(serde_json::json!({"channel_id": c.id, "msg_count": 0, "mention_count": 1})).unwrap()).collect();
        let t0 = Instant::now();
        app.on_members(ms, Instant::now());
        let members = t0.elapsed().as_secs_f64() * 1e3;
        let all = list();
        let t0 = Instant::now();
        app.on_away(2, Some(all));
        println!("reconnect, {channels} channels, {away} in other teams, 200 teams: {cmds} commands, on_members {members:.2} ms, on_away {:.2} ms", t0.elapsed().as_secs_f64() * 1e3);
    }
}

/// The search window with all the results it can hold, and typing in it.
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_search() {
    for rows in [60usize, searchq::MAX_RESULTS] {
        let ctx = egui::Context::default();
        let mut app = app_with(&ctx, 500);
        many_channels(&mut app, 800, 3500);
        let asked = (id("t", 1), "message".to_string(), false);
        app.find.open = Some(PostSearch { query: "message".into(), asked: asked.clone(), marks: searchq::terms("message"), ..Default::default() });
        let posts = (0..rows).map(|i| serde_json::from_value(post_json(i, &id("c", i % 300), 50, "", false)).unwrap()).collect();
        app.on_search_results(asked.0, asked.1, false, 0, Ok((posts, false)));
        let mut t = 1.0;
        let calm = steady(&ctx, &mut app, &mut t, 60);
        let typed: Vec<f64> = " in:channel 12".chars().map(|c| { t += 0.016; frame_ev(&ctx, &mut app, t, 1280.0, vec![egui::Event::Text(c.to_string())]).0 }).collect();
        println!("search window, {rows} results: steady {calm:.2} ms; typing {}", stats(&typed));
    }
}

/// An integration's menu of people or channels, open: it lists what the app holds, in every frame.
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_form_menu() {
    for (source, what) in [(forms::Source::Users, "people"), (forms::Source::Channels, "channels")] {
        for n in [800usize, 5000] {
            let ctx = egui::Context::default();
            let mut app = app_with(&ctx, 0);
            many_channels(&mut app, 800, n);
            (800..n).for_each(|k| drop(app.names.insert(id("u", k), format!("user{k}"))));
            let mut t = 1.0;
            let mut draw = |events: Vec<egui::Event>| {
                t += 0.016;
                let mut i = input(t, 1280.0);
                i.events = events;
                let t0 = Instant::now();
                let mut out = ctx.run_ui(i, |ui| _ = forms_ui::Menu { salt: egui::Id::NULL.with("m"), hint: "Choose", chosen: &[], multi: false, source: &source, known: &[] }.show(ui, (&app.names, &app.channels), "x"));
                out.textures_delta.clear();
                (t0.elapsed().as_secs_f64() * 1e3, out.shapes.len())
            };
            draw(vec![]);
            let at = egui::pos2(60.0, 12.0);
            let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            draw(vec![egui::Event::PointerMoved(at)]);
            draw(vec![button(true)]);
            draw(vec![button(false)]);
            let runs: Vec<_> = (0..60).map(|_| draw(vec![])).collect();
            assert!(runs[59].1 > 10, "the menu is open");
            println!("open menu, {n} {what}: {} ms/frame", stats(&runs.iter().map(|r| r.0).collect::<Vec<_>>()));
        }
    }
}

/// The first frame of a channel whose messages all name a channel I am not in (`post_view::markdown_body` adds the names of each to the known ones).
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_named_channels() {
    for named in [false, true] {
        let ctx = egui::Context::default();
        let mut app = app_with(&ctx, 0);
        many_channels(&mut app, 800, 3500);
        (800..5000).for_each(|k| drop(app.names.insert(id("u", k), format!("user{k}"))));
        app.posts = (0..500).map(|i| {
            let mut v = post_json(0, &id("c", 1), 50, "", false);
            (v["id"], v["message"]) = (id("p", i).into(), format!("see ~elsewhere for number {i}").into());
            if named {
                v["props"] = serde_json::json!({"channel_mentions": {"elsewhere": {"display_name": "Elsewhere", "team_name": "team"}}});
            }
            serde_json::from_value(v).unwrap()
        }).collect();
        let mut t = 1.0;
        let cold = frame(&ctx, &mut app, t, 1280.0);
        let calm = steady(&ctx, &mut app, &mut t, 20);
        app.names.insert(id("u", 9999), "someone".into()); // a name arrived: every message in view is prepared again
        t += 0.016;
        println!("500 messages that name a channel, of mine: {}: first frame {cold:.1} ms, steady {calm:.2}, after a new name {:.1} ms, prepared {}", !named, frame(&ctx, &mut app, t, 1280.0), app.prepared.borrow().len());
    }
}

// Tenth audit (2026-12-26): what came with the features since the ninth.

/// Many tables with centred and right-aligned columns in view (`AlignedCells` in vendor/egui_commonmark), some with cells that wrap: the
/// first frame, scrolling, steady frames, and how often egui drew each frame (2 = drawn twice).
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_aligned_tables() {
    let table = |cols: usize, rows: usize, sep: &str, cell: &dyn Fn(usize, usize) -> String| {
        let line = |r: usize| format!("|{}\n", (0..cols).map(|c| format!(" {} |", cell(r, c))).collect::<String>());
        format!("{}|{}\n{}", line(0), format!("{sep}|").repeat(cols), (1..rows).map(line).collect::<String>())
    };
    let short = |r: usize, c: usize| format!("{}", (r * 7919 + c * 104_729) % 100_003);
    let long = |r: usize, c: usize| if (r + c).is_multiple_of(2) { LONG.to_string() } else { "7".into() };
    for (what, cols, rows, cell) in [("4 x 6", 4usize, 6usize, &short as &dyn Fn(usize, usize) -> String), ("20 x 15", 20, 15, &short), ("3 x 6, cells that wrap", 3, 6, &long)] {
        for sep in ["---", ":-:", "--:"] {
            let ctx = egui::Context::default();
            let mut app = app_with(&ctx, 0);
            app.posts = (0..500).map(|i| {
                let mut v = post_json(0, &id("c", 1), 50, "", false);
                (v["id"], v["message"]) = (id("p", i).into(), format!("table {i}\n\n{}", table(cols, rows, sep, cell)).into());
                serde_json::from_value(v).unwrap()
            }).collect();
            let mut t = 1.0;
            let cold = frame(&ctx, &mut app, t, 1280.0);
            let calm = steady(&ctx, &mut app, &mut t, 30);
            let passes = ctx.cumulative_pass_nr();
            let still: Vec<_> = (0..20).map(|_| { t += 0.016; frame_ev(&ctx, &mut app, t, 1280.0, vec![]).1 }).collect();
            let still_passes = ctx.cumulative_pass_nr() - passes;
            let (entries, passes) = (ctx.data(|d| d.len()), ctx.cumulative_pass_nr());
            let scroll: Vec<f64> = (0..60).map(|_| {
                t += 0.016;
                frame_ev(&ctx, &mut app, t, 1280.0, vec![egui::Event::PointerMoved(egui::pos2(700.0, 400.0)), egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, 300.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: Default::default() }]).0
            }).collect();
            println!("tables {what}, {sep}: first frame {cold:.1} ms; steady {calm:.2}, passes in 20 still frames {still_passes}, shortest repaint {:?}; scrolling {}, passes in 60 frames {}; egui entries {entries} -> {}", still.iter().min().unwrap(), stats(&scroll), ctx.cumulative_pass_nr() - passes, ctx.data(|d| d.len()));
        }
    }
}

/// 500 direct messages, each with another custom emoji as its status: frame cost, pictures asked for, with and without a screen reader.
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_status_emoji() {
    for (status, reader) in [(false, false), (true, false), (false, true), (true, true)] {
        let ctx = egui::Context::default();
        if reader {
            ctx.enable_accesskit();
        }
        let mut app = app_with(&ctx, 0);
        app.current = None;
        app.channels.retain(|c| c.kind == "D");
        if status {
            app.custom.set_list(Ok((0..500).map(|n| custom_emoji::Emoji { id: id("e", n), name: format!("dog{n}"), creator_id: String::new() }).collect()));
            for n in 0..500 {
                app.on_user_props(id("u", n), custom_status::parse(&serde_json::json!({"emoji": format!("dog{n}"), "text": "away"})));
            }
        }
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        let mut t = 1.0;
        let first = frame(&ctx, &mut app, t, 1280.0);
        steady(&ctx, &mut app, &mut t, 10);
        let asked = rx.try_iter().count();
        let wanted: Vec<String> = (0..500).map(|n| id("e", n)).collect();
        wanted.iter().for_each(|e| app.custom.on_picture(e.clone(), Some(texture(&ctx, e, 32)))); // (only for those asked for)
        let calm = steady(&ctx, &mut app, &mut t, 60);
        let delay = (0..5).map(|_| { t += 0.016; frame_ev(&ctx, &mut app, t, 1280.0, vec![]).1 }).min().unwrap();
        println!("500 DMs, status emoji {status}, screen reader {reader}: first frame {first:.1} ms, steady {calm:.3} ms, commands {asked}, then {} in 71 frames, shortest repaint {delay:?}", rx.try_iter().count());
    }
}

/// The channel list and my preferences read again with nothing changed (after every reconnect, and at channel events).
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_reread() {
    for n in [800usize, 3500, 5000, 10_000] {
        let ctx = egui::Context::default();
        let mut app = app_with(&ctx, 10);
        many_channels(&mut app, 800, n);
        let (tx, _rx) = std::sync::mpsc::channel();
        app.tx = tx;
        let list = app.channels.to_vec();
        app.on_channels(list.clone());
        let ms: Vec<f64> = (0..15).map(|_| { let c = list.clone(); let t0 = Instant::now(); app.on_channels(c); t0.elapsed().as_secs_f64() * 1e3 }).collect();
        let t0 = Instant::now();
        app.note_drop();
        println!("channel list read again, {n} channels: {}; the counts kept at a drop {:.2} ms", stats(&ms), t0.elapsed().as_secs_f64() * 1e3);
    }
    for n in [500usize, 5000, 50_000] {
        let ctx = egui::Context::default();
        let mut app = app_with(&ctx, 10);
        let (tx, _rx) = std::sync::mpsc::channel();
        app.tx = tx;
        let kinds = [("direct_channel_show", "true"), ("channel_open_time", "1"), ("flagged_post", "true"), ("theme", r#"{"type":"Onyx"}"#)];
        let list: Vec<serde_json::Value> = (0..n).map(|k| serde_json::json!({"user_id": id("m", 0), "category": kinds[k % 4].0, "name": id("u", k), "value": kinds[k % 4].1})).collect();
        app.on_prefs(Ok(list.clone()));
        let ms: Vec<f64> = (0..15).map(|_| { let l = list.clone(); let t0 = Instant::now(); app.on_prefs(Ok(l)); t0.elapsed().as_secs_f64() * 1e3 }).collect();
        println!("preferences read again, {n}: {}", stats(&ms));
    }
}

/// A screen reader on in a large state; the longest channel header; 3,500 channels that the server's categories list by id.
#[test]
#[ignore = "measurement, run by hand (see docs/audits/README.md)"]
fn perf_large_reader() {
    for (reader, focus) in [(false, false), (true, false), (true, true)] {
        let ctx = egui::Context::default();
        if reader {
            ctx.enable_accesskit();
        }
        let mut app = app_with(&ctx, 10_000);
        let mut t = 1.0;
        let first = frame(&ctx, &mut app, t, 1280.0);
        if focus {
            // Tab through the window: every step brings the focused widget into view
            let key = egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
            let ms: Vec<f64> = (0..200).map(|_| { t += 0.016; frame_ev(&ctx, &mut app, t, 1280.0, vec![key.clone()]).0 }).collect();
            println!("10,000 posts, screen reader, 200 x Tab: {}", stats(&ms));
        } else {
            println!("10,000 posts, screen reader {reader}: first frame {first:.1} ms, steady {:.2} ms", steady(&ctx, &mut app, &mut t, 60));
        }
    }
    for reader in [false, true] {
        let ctx = egui::Context::default();
        if reader {
            ctx.enable_accesskit();
        }
        let mut app = app_with(&ctx, 500);
        app.settings.show_admin_preview = true;
        app.on_admin_access(Ok(admin::Access::from_roles(&["system_admin".to_string()], &serde_json::json!([]))));
        app.bench_users(50);
        let mut t = 1.0;
        let calm = steady(&ctx, &mut app, &mut t, 60);
        frame_ev(&ctx, &mut app, t + 0.016, 1280.0, vec![]);
        println!("admin console, 50 users, screen reader {reader}: steady {calm:.2} ms, shapes {}", SHAPES.load(std::sync::atomic::Ordering::Relaxed));
    }
    for long in [false, true] {
        let ctx = egui::Context::default();
        let mut app = app_with(&ctx, 10);
        if long {
            let header = "**b** [l](https://example.com/a) :tada: `c` ~town-square ".repeat(20);
            app.channels.iter_mut().find(|c| c.id == id("c", 1)).unwrap().header = header[..1020].into();
        }
        let mut t = 1.0;
        println!("channel header of 1,020 characters {long}: steady {:.3} ms", steady(&ctx, &mut app, &mut t, 100));
    }
    let ctx = egui::Context::default();
    let mut app = app_with(&ctx, 0);
    app.current = None;
    many_channels(&mut app, 300, 3000);
    let of = |k: usize| app.channels.iter().skip(k).step_by(20).map(|c| c.id.clone()).collect::<Vec<_>>();
    let cats: Vec<_> = (0..20).map(|k| serde_json::json!({"id": format!("cat{k}"), "type": if k == 0 { "favorites" } else { "custom" }, "display_name": format!("Cat {k}"), "sorting": "alpha", "channel_ids": of(k)})).collect();
    *app.cats.list = categories::parse(&cats.into());
    let mut t = 1.0;
    let first = frame(&ctx, &mut app, t, 1280.0);
    let calm = steady(&ctx, &mut app, &mut t, 60);
    let unread: Vec<f64> = (0..30).map(|k| { app.unread.insert(id("c", k), (1, 0)); app.channels_changed(); t += 0.016; frame(&ctx, &mut app, t, 1280.0) }).collect();
    println!("sidebar, 3500 channels listed in 20 categories: first {first:.1} ms, steady {calm:.2} ms, frame after a change {}", stats(&unread));
}
