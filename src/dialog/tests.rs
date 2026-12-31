// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

use super::*;

#[test]
fn a_dialog_fades_only_an_edge_with_more_behind_it() {
    let ctx = egui::Context::default();
    let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 800.0)));
    let fades = |id: &'static str, rows: usize| {
        let mut shapes = vec![];
        for n in 0..4 {
            let time = Some(f64::from(n) + if id == "long" { 10.0 } else { 0.0 }); // the card has arrived
            let mut out = ctx.run_ui(egui::RawInput { screen_rect, time, ..Default::default() }, |ui| {
                Dialog::new(id, "T").show(ui, |ui, d| d.body(ui, |ui, _| (0..rows).for_each(|i| drop(ui.label(format!("row {i}"))))));
            });
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        // the fade is the only untextured mesh with the panel's colour at one edge
        shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Mesh(m) if m.texture_id == Default::default() && m.vertices.iter().any(|v| v.color.a() > 200))).count()
    };
    assert_eq!((fades("short", 3), fades("long", 200)), (0, 1), "nothing above yet, more below");
}

#[test]
fn a_growing_dialog_grows_with_its_list_to_its_height_and_never_gets_lower_while_open() {
    let ctx = egui::Context::default();
    let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 800.0)));
    let run = |rows: Option<usize>| {
        let mut h = 0.0;
        for _ in 0..4 {
            let mut out = ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| {
                let Some(rows) = rows else { return };
                h = Dialog::new("g", "Grows").size(Size::Medium).height(500.0).grow(true).actions().show(ui, |ui, d| {
                    d.body(ui, |ui, _| {
                        let list = egui::ScrollArea::vertical().max_height(crate::kit::list_height(ui, 0.0)).auto_shrink([false, true]);
                        list.show(ui, |ui| (0..rows).for_each(|i| drop(ui.label(format!("row {i}")))));
                    });
                    d.footer(ui, |ui| { crate::kit::primary(ui, "Go", true); });
                })
                .rect
                .height();
            });
            out.textures_delta.clear();
        }
        h
    };
    let (loading, loaded, full, filtered) = (run(Some(1)), run(Some(8)), run(Some(80)), run(Some(1)));
    assert!(loading < loaded && loaded < full, "{loading} {loaded} {full}");
    assert!((full - 500.0).abs() < 4.0, "its height is the most: {full}");
    assert_eq!(filtered, full, "it never gets lower while it is open");
    run(None);
    run(None);
    assert_eq!(run(Some(1)), loading, "opened again, it is as low as its content");
}

#[test]
fn a_small_window_shrinks_a_dialog_but_never_below_the_minimum() {
    assert_eq!(fit(Size::Large.dims(), vec2(1400.0, 900.0)), vec2(720.0, 560.0));
    assert_eq!(fit(Size::Xl.dims(), vec2(800.0, 600.0)), vec2(760.0, 560.0));
    assert_eq!(fit(Size::Large.dims(), vec2(100.0, 100.0)), vec2(420.0, MIN_H));
    assert_eq!(fit(Size::Large.dims(), vec2(900.0, 360.0)).y, 320.0, "a window smaller than the old minimum still gets a dialog that fits");
    assert_eq!(fit(Size::Small.dims(), vec2(1400.0, 900.0)).y, 0.0, "a content-high dialog stays content-high");
}

/// Draws a dialog twice in a real context; returns (frame rect, close button rect, footer bottom).
fn draw(screen: Vec2, size: Size, height: Option<f32>, lines: usize) -> (egui::Rect, egui::Rect, f32) {
    let ctx = egui::Context::default();
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)), ..Default::default() };
    let (mut rect, mut foot) = (egui::Rect::NOTHING, 0.0);
    for _ in 0..3 {
        icons::SEEN.with(|s| s.borrow_mut().clear());
        let mut out = ctx.run_ui(input.clone(), |ui| {
            let mut d = Dialog::new("t", "Title").subtitle("sub").size(size).actions();
            if let Some(h) = height {
                d = d.height(h);
            }
            rect = d
                .show(ui, |ui, dlg| {
                    dlg.body(ui, |ui, area| {
                        let rows = |ui: &mut egui::Ui| (0..lines).for_each(|i| drop(ui.label(format!("line {i}"))));
                        if size == Size::Large || height.is_some() { { egui::ScrollArea::vertical().max_height(area.y).show(ui, rows); } } else { rows(ui) }
                    });
                    dlg.footer(ui, |ui| foot = ui.max_rect().bottom());
                })
                .rect;
        });
        out.textures_delta.clear();
    }
    let close = icons::SEEN.with(|s| s.borrow().iter().find(|(n, _)| n == "Close").map(|(_, r)| *r)).expect("a close button");
    (rect, close, foot)
}

#[test]
fn a_fixed_dialog_is_the_same_size_whatever_its_content_and_keeps_its_footer_inside() {
    for screen in [vec2(1400.0, 900.0), vec2(500.0, 400.0)] {
        let (few, _, f1) = draw(screen, Size::Large, None, 2);
        let (many, _, f2) = draw(screen, Size::Large, None, 200);
        assert_eq!(few.size(), many.size(), "never resizes with its content on {screen:?}");
        assert!(many.width() <= screen.x && many.height() <= screen.y, "fits the window {screen:?}: {:?}", many.size());
        assert!((f1 - few.bottom()).abs() < 1.5 && (f2 - many.bottom()).abs() < 1.5, "footer is pinned to the bottom edge ({f1} {f2} {})", many.bottom());
    }
    assert_eq!(draw(vec2(1400.0, 900.0), Size::Large, None, 2).0.size(), vec2(720.0, 560.0));
}

#[test]
fn a_content_high_dialog_grows_to_the_window_then_scrolls_with_the_footer_still_visible() {
    let screen = vec2(900.0, 500.0);
    let (few, _, _) = draw(screen, Size::Small, None, 2);
    let (many, _, foot) = draw(screen, Size::Small, None, 300);
    assert!(few.height() < many.height());
    assert!(many.height() <= screen.y, "never taller than the window: {}", many.height());
    assert!(foot <= many.bottom() + 1.0 && foot >= many.bottom() - 60.0, "footer inside the frame");
    assert_eq!(few.width(), 420.0);
}

#[test]
fn the_close_button_sits_in_the_top_right_corner() {
    let (rect, close, _) = draw(vec2(1400.0, 900.0), Size::Medium, Some(400.0), 3);
    assert_eq!(rect.height(), 400.0, "a fixed height is exact");
    assert!(close.right() <= rect.right() - 8.0 && close.right() >= rect.right() - 20.0, "{close:?} in {rect:?}");
    assert!(close.top() >= rect.top() && close.bottom() <= rect.top() + 64.0);
    assert!(close.width() >= 28.0 && close.height() >= 28.0, "a 28 pt hit area");
}

#[test]
fn the_bottom_padding_of_a_body_with_its_own_scroll_area_is_kept() {
    let ctx = egui::Context::default();
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1100.0, 1000.0))), ..Default::default() };
    let (mut rect, mut last) = (egui::Rect::NOTHING, egui::Rect::NOTHING);
    for _ in 0..4 {
        let mut out = ctx.run_ui(input.clone(), |ui| {
            rect = Dialog::new("t", "T")
                .show(ui, |ui, dlg| {
                    dlg.body(ui, |ui, _| {
                        egui::ScrollArea::vertical().max_height(100.0).auto_shrink([false, false]).show(ui, |ui| (0..50).for_each(|i| drop(ui.label(format!("{i}")))));
                        last = ui.label("end").rect;
                    })
                })
                .rect;
        });
        out.textures_delta.clear();
    }
    assert!(rect.bottom() - last.bottom() >= 15.0, "16 pt below the last widget: {}", rect.bottom() - last.bottom());
}

#[test]
fn the_footer_stays_on_screen_at_the_smallest_window_height() {
    // a fixed dialog on a window as high as the minimum, then one smaller: the dialog never starts above 0 and its footer is inside the screen
    for h in [320.0, 400.0] {
        let screen = vec2(900.0, h);
        let (rect, _, foot) = draw(screen, Size::Large, None, 200);
        assert!(rect.height() <= h.max(MIN.y), "{h}: {:?}", rect.size());
        assert!(foot <= rect.bottom() + 1.0, "footer inside its dialog at {h}");
    }
    let (rect, _, foot) = draw(vec2(900.0, 500.0), Size::Small, None, 500);
    assert!(rect.height() <= 500.0 - SCREEN_GAP + 1.0 && foot <= rect.bottom() + 1.0, "content-high dialog: window minus margin, footer pinned");
}

#[test]
fn a_banner_after_a_full_list_stays_clear_of_the_footer() {
    let ctx = egui::Context::default();
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 700.0))), ..Default::default() };
    let (mut banner, mut foot) = (egui::Rect::NOTHING, egui::Rect::NOTHING);
    for _ in 0..4 {
        let mut out = ctx.run_ui(input.clone(), |ui| {
            Dialog::new("t", "T").size(Size::Large).actions().show(ui, |ui, dlg| {
                dlg.body(ui, |ui, _| {
                    egui::ScrollArea::vertical().max_height(crate::kit::list_height(ui, crate::kit::BANNER_H)).show(ui, |ui| (0..200).for_each(|i| drop(ui.label(format!("row {i}")))));
                    banner = ui.scope(|ui| crate::kit::banner(ui, crate::kit::Tone::Error, "failed")).response.rect;
                });
                dlg.footer(ui, |ui| foot = ui.max_rect());
            });
        });
        out.textures_delta.clear();
    }
    assert!(banner.bottom() <= foot.top(), "banner {banner:?} above footer {foot:?}");
}

#[test]
fn accesskit_sees_the_dialog_role() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))), ..Default::default() };
    let mut found = false;
    for _ in 0..3 {
        let mut out = ctx.run_ui(input.clone(), |ui| {
            Dialog::new("t", "Title here").show(ui, |ui, d| d.body(ui, |ui, _| drop(ui.label("x"))));
        });
        out.textures_delta.clear();
        if let Some(u) = out.platform_output.accesskit_update {
            found |= u.nodes.iter().any(|(_, n)| n.role() == egui::accesskit::Role::Dialog && n.label() == Some("Title here"));
        }
    }
    assert!(found, "a node with the Dialog role and the title as its name");
    let named = |_| {
        let mut out = ctx.run_ui(input.clone(), |ui| { Dialog::new("f", "Form").floating(true).show(ui, |ui, d| d.body(ui, |ui, _| drop(ui.label("x")))); });
        out.textures_delta.clear();
        out.platform_output.accesskit_update.is_some_and(|u| u.nodes.iter().any(|(_, n)| n.role() == egui::accesskit::Role::Dialog && n.label() == Some("Form")))
    };
    assert!((0..3).any(named), "a form held open for typing has its name too");
}

fn run(ctx: &egui::Context, events: Vec<egui::Event>, f: impl FnMut(&mut egui::Ui)) {
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 700.0))), events, ..Default::default() };
    let mut out = ctx.run_ui(input, f);
    out.textures_delta.clear();
}

#[test]
fn opening_a_dialog_takes_the_focus_from_the_message_box_so_typing_lands_in_it() {
    let ctx = egui::Context::default();
    let (mut composer, mut query) = (String::new(), String::new());
    let composer_id = egui::Id::NULL.with("composer");
    let draw = |ui: &mut egui::Ui, composer: &mut String, query: &mut String, open: bool| {
        let r = ui.add(egui::TextEdit::multiline(composer).id(composer_id));
        if !open {
            r.request_focus();
            return;
        }
        Dialog::new("switcher", "Find").show(ui, |ui, dlg| {
            let first = dlg.first_frame;
            dlg.body(ui, |ui, _| {
                let r = crate::kit::search_field(ui, ui.make_persistent_id("q"), query, "find", 512);
                crate::kit::focus_open(ui, &r, first);
            });
        });
    };
    for _ in 0..3 {
        run(&ctx, vec![], |ui| draw(ui, &mut composer, &mut query, false));
    }
    run(&ctx, vec![], |ui| draw(ui, &mut composer, &mut query, true)); // opens: surrenders the composer's focus
    run(&ctx, vec![egui::Event::Text("a".into())], |ui| draw(ui, &mut composer, &mut query, true));
    assert_eq!((query.as_str(), composer.as_str()), ("a", ""), "the keystroke went to the dialog, not behind it");
}

#[test]
fn widget_ids_inside_a_body_are_the_same_in_every_opening() {
    let ctx = egui::Context::default();
    let mut ids = vec![];
    for round in 0..2 {
        for _ in 0..3 {
            run(&ctx, vec![], |ui| {
                Dialog::new("t", "T").show(ui, |ui, d| d.body(ui, |ui, _| {
                    let id = ui.label("x").id;
                    if ids.len() == round {
                        ids.push(id);
                    }
                }));
            });
        }
        for _ in 0..3 {
            run(&ctx, vec![], |_| {}); // closed for a few frames
        }
    }
    assert_eq!(ids[0], ids[1]);
}

#[test]
fn closing_a_dirty_dialog_asks_before_discarding() {
    let ctx = egui::Context::default();
    let esc = || vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];
    let mut closed = vec![];
    for (n, events) in [vec![], vec![], esc(), vec![]].into_iter().enumerate() {
        run(&ctx, events, |ui| {
            let o = Dialog::new("t", "T").dirty(true).show(ui, |ui, d| d.body(ui, |ui, _| drop(ui.label("x"))));
            closed.push((n, o.close));
        });
    }
    assert!(closed.iter().all(|(_, c)| !c), "Esc on edits asks first, it does not close: {closed:?}");
    let ask = ctx.data(|d| d.get_temp::<bool>(egui::Id::NULL.with(("discard-ask", "t"))));
    assert_eq!(ask, Some(true));
    let mut clean = vec![];
    run(&ctx, esc(), |ui| clean.push(Dialog::new("u", "U").show(ui, |ui, d| d.body(ui, |ui, _| drop(ui.label("x")))).close));
    run(&ctx, esc(), |ui| clean.push(Dialog::new("u", "U").show(ui, |ui, d| d.body(ui, |ui, _| drop(ui.label("x")))).close));
    assert!(clean.contains(&true), "a clean dialog closes at once");
}

fn key(key: egui::Key) -> Vec<egui::Event> {
    vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]
}

/// The accessible name of the focused widget.
fn focused_name(ctx: &egui::Context, events: Vec<egui::Event>, f: &mut impl FnMut(&mut egui::Ui)) -> String {
    ctx.enable_accesskit();
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 700.0))), events, ..Default::default() };
    let mut out = ctx.run_ui(input, f);
    out.textures_delta.clear();
    let u = out.platform_output.accesskit_update.expect("accesskit is on");
    u.nodes.iter().find(|(id, _)| *id == u.focus).and_then(|(_, n)| n.label().map(str::to_string)).unwrap_or_default()
}

/// A button behind a dialog that holds the focus as it opens; returns (name focused after opening, names Tab visits, presses).
fn open_over_a_focused_button(danger: bool, no_default: bool) -> (String, std::collections::BTreeSet<String>, [u32; 2]) {
    let ctx = egui::Context::default();
    let (mut open, mut presses) = (false, [0u32; 2]);
    let mut frame = |events: Vec<egui::Event>, open: bool| {
        focused_name(&ctx, events, &mut |ui| {
            let r = ui.button("behind");
            if !open {
                r.request_focus();
                return;
            }
            let mut d = Dialog::new("t", "T").actions();
            if no_default {
                d = d.no_default();
            }
            d.show(ui, |ui, dlg| {
                dlg.body(ui, |ui, _| drop(ui.label("x")));
                dlg.footer(ui, |ui| {
                    let go = if danger { crate::kit::danger(ui, "Go", true) } else { crate::kit::primary(ui, "Go", true) };
                    presses[0] += u32::from(go);
                    presses[1] += u32::from(crate::kit::secondary(ui, "Cancel", true));
                });
            });
        })
    };
    frame(vec![], open);
    open = true;
    frame(vec![], open);
    let first = frame(vec![], open);
    frame(key(egui::Key::Enter), open);
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..8 {
        frame(key(egui::Key::Tab), open);
        seen.insert(frame(vec![], open));
    }
    (first, seen, presses)
}

#[test]
fn a_dialog_focuses_only_a_safe_default_and_keeps_tab_inside() {
    let inside: std::collections::BTreeSet<String> = ["Cancel", "Close", "Go"].map(str::to_string).into();
    for (danger, no_default, first, presses) in [(false, false, "Go", [1, 0]), (true, false, "", [0, 0]), (false, true, "", [0, 0])] {
        assert_eq!(open_over_a_focused_button(danger, no_default), (first.to_string(), inside.clone(), presses), "danger {danger}, no_default {no_default}");
    }
}

/// A live title is said again whenever it turns live: it is so from the opening on, or never, however often Tab goes round.
#[test]
fn a_title_is_live_for_the_whole_opening_only_when_the_dialog_focuses_nothing() {
    for (danger, boxed, expect) in [(true, false, true), (false, false, false), (true, true, false)] {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut text = String::new();
        for n in 0..14 { // (egui only measures the window in frame 0: it is not in the tree yet)
            let events = if n > 2 && n % 2 == 1 { key(egui::Key::Tab) } else { vec![] };
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                Dialog::new("t", "Sure?").actions().show(ui, |ui, dlg| {
                    dlg.body(ui, |ui, _| {
                        if boxed {
                            let r = crate::kit::Field::new("Name", &mut text).show(ui);
                            crate::kit::focus_open(ui, &r, dlg.first_frame);
                        }
                    });
                    dlg.footer(ui, |ui| _ = if danger { crate::kit::danger(ui, "Go", true) } else { crate::kit::primary(ui, "Go", true) });
                });
            });
            out.textures_delta.clear();
            let nodes = out.platform_output.accesskit_update.expect("accesskit is on").nodes;
            let live = nodes.iter().any(|(_, n)| n.live() == Some(egui::accesskit::Live::Polite));
            assert_eq!(live, expect && n > 0, "danger {danger}, a box {boxed}, frame {n}");
        }
    }
}

#[test]
fn enter_in_a_one_line_box_presses_the_primary_button_once() {
    for (ready, expect) in [(true, 1), (false, 0)] {
        let ctx = egui::Context::default();
        let (mut text, mut sent) = (String::new(), 0);
        let mut frame = |events| {
            run(&ctx, events, |ui| {
                Dialog::new("t", "T").actions().show(ui, |ui, dlg| {
                    dlg.body(ui, |ui, _| {
                        let r = crate::kit::Field::new("Name", &mut text).show(ui);
                        crate::kit::focus_open(ui, &r, dlg.first_frame);
                    });
                    dlg.footer(ui, |ui| sent += u32::from(crate::kit::primary(ui, "Save", ready)));
                });
            })
        };
        frame(vec![]);
        frame(vec![]);
        frame(key(egui::Key::Enter));
        frame(vec![]);
        assert_eq!(sent, expect, "ready {ready}");
    }
}

#[test]
fn tab_and_a_screen_reader_go_through_the_footer_from_left_to_right() {
    let ctx = egui::Context::default();
    let mut text = String::new();
    let mut children = vec![];
    let mut frame = |tab: Option<bool>| {
        ctx.enable_accesskit();
        let modifiers = if tab == Some(true) { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
        let events = tab.map(|_| egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers }).into_iter().collect();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 700.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            Dialog::new("t", "T").actions().show(ui, |ui, dlg| {
                dlg.body(ui, |ui, _| {
                    let r = crate::kit::Field::new("Name", &mut text).show(ui);
                    crate::kit::focus_open(ui, &r, dlg.first_frame);
                });
                dlg.footer(ui, |ui| {
                    crate::kit::primary(ui, "Save", true);
                    crate::kit::secondary(ui, "Off", false);
                    crate::kit::secondary(ui, "Other", true);
                    crate::kit::secondary(ui, "Cancel", true);
                });
            });
        });
        out.textures_delta.clear();
        let u = out.platform_output.accesskit_update.expect("accesskit is on");
        let node = |id| u.nodes.iter().find(|(i, _)| *i == id).map(|(_, n)| n);
        let name = |id| node(id).map(|n| if n.role() == egui::accesskit::Role::TextInput { "Name" } else { n.label().unwrap_or_default() }.to_string()).unwrap_or_default();
        children = u.nodes.iter().map(|(_, n)| n.children().iter().map(|c| name(*c)).collect::<Vec<_>>()).find(|c| c.contains(&"Save".to_string())).unwrap_or_default();
        name(u.focus)
    };
    (0..3).for_each(|_| drop(frame(None)));
    let mut walk = |shift| -> Vec<String> {
        (0..6)
            .map(|_| {
                frame(Some(shift));
                frame(None)
            })
            .collect()
    };
    assert_eq!(walk(false), ["Cancel", "Other", "Save", "Close", "Name", "Cancel"]);
    assert_eq!(walk(true), ["Name", "Close", "Save", "Other", "Cancel", "Name"]);
    assert_eq!(children, ["Cancel", "Other", "Off", "Save"]);
}

/// `kit::confirm`: Enter answers only a question that destroys nothing, nothing answers while it is busy, and Esc is Cancel.
#[test]
fn a_confirm_dialog_is_answered_only_on_purpose() {
    use egui::Key::{Enter, Escape, Space, Tab};
    let yes = Some(true);
    for (destroys, ready, keys, want) in [
        (false, true, vec![Enter], yes),
        (true, true, vec![Enter], None),
        (true, true, vec![Space], None),
        (true, true, vec![Tab, Tab, Tab, Enter], yes), // Close, Cancel, then the action
        (true, true, vec![Tab, Tab, Enter], Some(false)),
        (true, false, vec![Tab, Tab, Tab, Enter], Some(false)), // busy: the action is no Tab stop, so this is Close again
        (false, false, vec![Enter], None),
        (false, false, vec![Escape], Some(false)),
        (true, true, vec![Escape], Some(false)),
    ] {
        let (ctx, mut answers) = (egui::Context::default(), vec![]);
        let mut frame = |events| {
            run(&ctx, events, |ui| {
                let answer = crate::kit::confirm(ui, Dialog::new("t", "Sure?"), "Go", destroys, |ui| {
                    ui.label("x");
                    ready
                });
                answers.extend(answer);
            })
        };
        (0..3).for_each(|_| frame(vec![]));
        for k in &keys {
            frame(key(*k));
            frame(vec![]);
        }
        assert_eq!(answers, want.into_iter().collect::<Vec<_>>(), "destroys {destroys}, ready {ready}, {keys:?}");
    }
}

#[test]
fn enter_in_a_box_never_presses_a_destructive_button() {
    let ctx = egui::Context::default();
    let (mut text, mut sent) = (String::new(), 0);
    let mut frame = |events| {
        run(&ctx, events, |ui| {
            Dialog::new("t", "T").actions().show(ui, |ui, dlg| {
                dlg.body(ui, |ui, _| {
                    let r = crate::kit::Field::new("Type dev to confirm", &mut text).show(ui);
                    crate::kit::focus_open(ui, &r, dlg.first_frame);
                });
                dlg.footer(ui, |ui| sent += u32::from(crate::kit::danger(ui, "Archive", true)));
            });
        })
    };
    for events in [vec![], vec![], key(egui::Key::Enter), vec![], key(egui::Key::Enter), vec![]] {
        frame(events);
    }
    assert_eq!(sent, 0);
}

#[test]
fn buttons_in_a_list_row_are_named_after_the_row() {
    let ctx = egui::Context::default();
    let mut names = vec![];
    for _ in 0..3 {
        ctx.enable_accesskit();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            crate::kit::list_row(ui, "Ann Lee", 44.0, false, false, |ui, row| row.actions(ui, |ui| { crate::kit::secondary(ui, "Remove", true); }));
            crate::kit::secondary(ui, "Remove", true);
        });
        out.textures_delta.clear();
        if let Some(u) = out.platform_output.accesskit_update {
            names = u.nodes.iter().filter(|(_, n)| n.role() == egui::accesskit::Role::Button).filter_map(|(_, n)| n.label().map(str::to_string)).collect();
            names.sort();
        }
    }
    assert_eq!(names, ["Ann Lee", "Remove", "Remove, Ann Lee"]);
}

#[test]
fn a_held_key_does_not_press_the_focused_button() {
    for k in [egui::Key::Enter, egui::Key::Space] {
        let ctx = egui::Context::default();
        let mut sent = 0;
        let mut frame = |events| {
            run(&ctx, events, |ui| {
                Dialog::new("t", "T").actions().show(ui, |ui, dlg| {
                    dlg.body(ui, |ui, _| drop(ui.label("x")));
                    dlg.footer(ui, |ui| sent += u32::from(crate::kit::primary(ui, "Go", true)));
                });
            })
        };
        // pressed and never released: what follows is the system's key repeat
        frame(key(k));
        for _ in 0..3 {
            frame(key(k));
        }
        assert_eq!(sent, 0, "{k:?}");
    }
}

#[test]
fn one_enter_in_a_box_answers_one_dialog_only() {
    let ctx = egui::Context::default();
    let (mut text, mut sent) = (String::new(), [0u32; 2]);
    let mut frame = |events: Vec<egui::Event>| {
        let second = !events.is_empty(); // the other dialog opens in the very frame of the Enter
        run(&ctx, events, |ui| {
            Dialog::new("a", "A").actions().show(ui, |ui, dlg| {
                dlg.body(ui, |ui, _| {
                    let r = crate::kit::Field::new("Name", &mut text).show(ui);
                    crate::kit::focus_open(ui, &r, dlg.first_frame);
                });
                dlg.footer(ui, |ui| sent[0] += u32::from(crate::kit::primary(ui, "Save", true)));
            });
            if second {
                Dialog::new("b", "B").actions().show(ui, |ui, dlg| {
                    dlg.body(ui, |ui, _| drop(ui.label("x")));
                    dlg.footer(ui, |ui| sent[1] += u32::from(crate::kit::primary(ui, "Go", true)));
                });
            }
        })
    };
    frame(vec![]);
    frame(vec![]);
    frame(key(egui::Key::Enter));
    assert_eq!(sent, [1, 0]);
}

/// A question over a dialog gives the focus back to the button that opened it, and a new opening does not start on the old one.
#[test]
fn the_focus_returns_to_the_dialog_under_the_one_that_closed() {
    let ctx = egui::Context::default();
    let mut ids = [egui::Id::NULL; 2];
    let mut frame = |events, under: bool, over: bool| {
        run(&ctx, events, |ui| {
            if under {
                Dialog::new("a", "A").actions().show(ui, |ui, dlg| {
                    dlg.body(ui, |ui, _| ids = [ui.button("one").id, ui.button("two").id]);
                });
            }
            if over {
                Dialog::new("b", "B").actions().show(ui, |ui, dlg| dlg.footer(ui, |ui| { crate::kit::primary(ui, "Go", true); }));
            }
        });
        (ids, ctx.memory(|m| m.focused()))
    };
    (0..3).for_each(|_| { frame(vec![], true, false); });
    let two = (0..5).find_map(|_| Some(frame(key(egui::Key::Tab), true, false)).filter(|(ids, f)| *f == Some(ids[1]))).expect("Tab reaches it").1;
    (0..3).for_each(|_| { frame(vec![], true, true); });
    assert_ne!(frame(key(egui::Key::Tab), true, true).1, two, "the question has the keyboard");
    (0..4).for_each(|_| { frame(vec![], true, false); });
    assert_eq!(frame(vec![], true, false).1, two);
    (0..3).for_each(|_| { frame(vec![], false, false); });
    assert_eq!((0..4).map(|_| frame(vec![], true, false).1).last(), Some(None), "a new opening");
}
