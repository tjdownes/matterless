// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Headless frame-cost benchmark (the `perf_*` tests are ignored: they are measurements, not checks) plus one cheap regression test. It
//! builds the whole `App` with synthetic state, runs `main_ui` through an egui `Context` with no window and prints milliseconds per
//! frame. It never contacts a server (the server address stays empty). See `docs/audits/README.md` for how to run it.

use super::*;
use std::time::Instant;
fn id(prefix: &str, n: usize) -> String {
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
fn app_with(ctx: &egui::Context, posts: usize) -> App {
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
        app.presence.insert(id("u", n), [Presence::Online, Presence::Away, Presence::Dnd, Presence::Offline][n % 4]);
    }
    for n in (0..800).step_by(9) {
        app.unread.insert(if n < 300 { id("c", n) } else { id("d", n - 300) }, (3, (n % 4 == 0) as i64));
    }
    for n in 0..300 {
        let t = texture(ctx, &format!("av{n}"), 64);
        app.avatars.insert(id("u", n), PicState::Ready(t));
    }
    let ch = id("c", 1);
    app.current = Some(ch.clone());
    app.history_known = true;
    app.posts = (0..posts).map(|i| serde_json::from_value(post_json(i, &ch, 50, "", false)).unwrap()).collect();
    app.post_cap = usize::MAX;
    app
}

fn input(t: f64, width: f32) -> egui::RawInput {
    let mut i = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(width, 800.0))), time: Some(t), ..Default::default() };
    i.focused = true;
    i
}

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
    app.thread = Some(Thread { root, channel: ch, posts, draft: String::new(), attachments: vec![], error: String::new(), cap: THREAD_CAP, cut: false, newest_missing: false });
}


fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

/// Frames at a steady 1280 px width, after warm-up.
fn steady(ctx: &egui::Context, app: &mut App, t: &mut f64, n: usize) -> f64 {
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
    assert!(app.row_heights.laid < 400, "after the first pass rows far from the view are skipped, laid {}", app.row_heights.laid);
    for w in [1250.0, 1210.0, 1300.0] {
        t += 0.016;
        frame(&ctx, &mut app, t, w);
        assert!(app.row_heights.laid > 0, "the list was not drawn at all");
        assert!(app.row_heights.laid <= 60, "width {w}: {} of 400 rows laid out", app.row_heights.laid);
    }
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
    let laid = app.thread_heights.laid;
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
