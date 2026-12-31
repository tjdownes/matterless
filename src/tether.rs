// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The "Tether" look of a dialog (spec 080): the thing being acted on stays lit while the rest dims, and a line ties it to the card.
//! A dialog names its target by a stable id (`key`); the row that draws that thing calls `mark`; a target that was not marked in this
//! pass (scrolled away, deleted, hidden) simply leaves the card in the middle of the window.

use eframe::egui::{self, Color32, CornerRadius, Id, LayerId, Order, Painter, Pos2, Rect, Stroke, StrokeKind, Vec2, pos2, vec2};

/// Space between the target and the card, where the line runs.
const GAP: f32 = 36.0;
/// Room kept free at the window's edge.
const EDGE: f32 = 12.0;
/// The line meets the card no closer to its corners than this.
const INSET: f32 = 24.0;
pub const RADIUS: u8 = 20;
const SHARP: u8 = 4;
const HOLE_RADIUS: f32 = 8.0;

/// The id of a thing a dialog may be tied to: `key("post", post_id)`.
pub fn key(kind: &str, id: &str) -> Id {
    Id::NULL.with(("tether", kind, id))
}

// (one slot per target, so two tied dialogs do not take each other's; `wanted_id` alone says whether any dialog asks)
#[derive(Clone, Copy)]
struct Wanted {
    key: Id,
    pass: u64,
}

#[derive(Clone, Copy)]
struct Seen {
    pass: u64,
    rect: Rect,
    layer: LayerId,
}

fn wanted_id() -> Id {
    Id::NULL.with("tether-wanted")
}

fn seen_id(key: Id) -> Id {
    key.with("tether-seen")
}

/// Called by whatever draws `(kind, id)`, with where it drew it. Costs one lookup while no dialog asks for a target.
pub fn mark(ui: &egui::Ui, kind: &str, id: &str, rect: Rect) {
    let pass = ui.ctx().cumulative_pass_nr();
    if ui.ctx().data(|d| d.get_temp::<u64>(wanted_id())).is_none_or(|asked| asked + 1 < pass) {
        return;
    }
    let key = key(kind, id);
    if ui.ctx().data(|d| d.get_temp::<u64>(key)).is_none_or(|asked| asked + 1 < pass) {
        return;
    }
    // only what is really in view: a sliver at the edge of a list is no target
    let shown = rect.intersect(ui.clip_rect());
    if shown.height() >= rect.height().min(20.0) && shown.width() >= rect.width().min(20.0) {
        let seen = Seen { pass, rect: shown, layer: ui.layer_id() };
        ui.ctx().data_mut(|d| d.insert_temp(seen_id(key), seen));
    }
}

/// The dialog on layer `own` asks for `key`: where it was drawn in this pass, if it was and no other window is over it.
pub fn want(ctx: &egui::Context, key: Id, own: LayerId) -> Option<Rect> {
    let pass = ctx.cumulative_pass_nr();
    let asked = own.id.with("tether-asked"); // (per dialog: two tied windows must not take turns at running frames again)
    let new = ctx.data_mut(|d| {
        let new = d.get_temp::<Wanted>(asked).is_none_or(|w| w.key != key || w.pass + 1 < pass);
        d.insert_temp(asked, Wanted { key, pass });
        d.insert_temp(wanted_id(), pass);
        d.insert_temp(key, pass);
        new
    });
    if new {
        ctx.request_discard("tether target"); // the rows are drawn before the dialog: run the frame again so they can answer
    }
    let s = ctx.data(|d| d.get_temp::<Seen>(seen_id(key))).filter(|s| s.pass == pass)?;
    (!covered(ctx, s.rect.center(), own, s.layer)).then_some(s.rect)
}

/// A window other than `own` stands over `at`, above the target's layer. (`Memory::layer_id_at` cannot say: below the top modal it
/// answers with the modal.)
// shortcut: only the middle of the target is tried; a window over one end of it leaves it lit
fn covered(ctx: &egui::Context, at: Pos2, own: LayerId, target: LayerId) -> bool {
    ctx.memory(|m| {
        let over = |l: LayerId| l != own && !matches!(l.order, Order::Background | Order::Tooltip) && m.areas().is_visible(&l) && m.area_rect(l.id).is_some_and(|r| r.contains(at));
        // back to front: what was under the target's layer is forgotten on reaching it
        m.layer_ids().fold(false, |hit, l| l != target && (hit || over(l)))
    })
}

/// Where the card goes, the line's two ends (target, card) and which corner points at the target.
#[derive(Debug, Clone, Copy)]
pub struct Place {
    pub card: Rect,
    pub from: Pos2,
    pub to: Pos2,
    pub corner: CornerRadius,
}

/// Every corner round except the one that points at the target (`nw` for a centred card).
pub fn corner(east: bool, south: bool) -> CornerRadius {
    let mut c = CornerRadius::same(RADIUS);
    *match (east, south) {
        (false, false) => &mut c.nw,
        (true, false) => &mut c.ne,
        (false, true) => &mut c.sw,
        (true, true) => &mut c.se,
    } = SHARP;
    c
}

/// A point in both `[a0, a1]` and `[b0, b1]` as near `want` as possible.
fn overlap(a0: f32, a1: f32, b0: f32, b1: f32, want: f32) -> Option<f32> {
    let (lo, hi) = (a0.max(b0), a1.min(b1));
    (lo <= hi).then(|| want.clamp(lo, hi))
}

/// The straight line from `target` to a `card` that stands clear of it on one side; None if it does not, or not within reach.
pub fn link(target: Rect, card: Rect) -> Option<Place> {
    let gap = |d: f32| (GAP / 2.0..=GAP * 3.0).contains(&d);
    let under = card.top() >= target.bottom();
    if under || card.bottom() <= target.top() {
        let lx = overlap(target.left() + 8.0, target.right() - 8.0, card.left() + INSET, card.right() - INSET, target.left() + 52.0)?;
        let (from, to) = if under { (target.bottom(), card.top()) } else { (target.top(), card.bottom()) };
        return gap((to - from).abs()).then(|| Place { card, from: pos2(lx, from), to: pos2(lx, to), corner: corner(lx > card.center().x, !under) });
    }
    let east = card.left() >= target.right();
    if !east && card.right() > target.left() {
        return None;
    }
    let ly = overlap(target.top() + 4.0, target.bottom() - 4.0, card.top() + INSET, card.bottom() - INSET, target.center().y)?;
    let (from, to) = if east { (target.right(), card.left()) } else { (target.left(), card.right()) };
    gap((to - from).abs()).then(|| Place { card, from: pos2(from, ly), to: pos2(to, ly), corner: corner(!east, ly > card.center().y) })
}

/// A side of `target` where a card of `size` fits in `screen` without covering it; None: centre the card and draw no line.
/// `was` is where the card stood: it stays there while the line still reaches, so it does not move under the pointer as messages come in.
pub fn place(target: Rect, size: Vec2, screen: Rect, was: Option<Rect>) -> Option<Place> {
    let room = screen.shrink(EDGE);
    if size.x > room.width() || size.y > room.height() || !screen.contains_rect(target) {
        return None;
    }
    if let Some(p) = was.filter(|w| w.size() == size && room.contains_rect(*w)).and_then(|w| link(target, w)) {
        return Some(p);
    }
    let x = (target.left() + 64.0).clamp(room.left(), room.right() - size.x);
    let y = (target.center().y - 44.0).clamp(room.top(), room.bottom() - size.y);
    let at = |x: f32, y: f32| Rect::from_min_size(pos2(x, y), size);
    let below = at(x, target.bottom() + GAP);
    let above = at(x, target.top() - GAP - size.y);
    let right = at(target.right() + GAP, y);
    let left = at(target.left() - GAP - size.x, y);
    // a narrow thing (a sidebar row, a rail tile) is read sideways, a message from top to bottom
    let order = if target.width() < screen.width() * 0.4 { [right, left, below, above] } else { [below, above, right, left] };
    // a small thing in a corner (the gear): above or below it, starting level with it, so the line still reaches
    let near = (target.center().x - INSET - 8.0).clamp(room.left(), room.right() - size.x);
    let corners = [at(near, target.top() - GAP - size.y), at(near, target.bottom() + GAP)];
    order.into_iter().chain(corners).filter(|c| room.contains_rect(*c)).find_map(|c| link(target, c))
}

/// How black the veil is (of 255): black on a light theme needs less.
pub const fn veil(dark: bool) -> u8 {
    if dark { 170 } else { 90 }
}

/// The veil over everything but `hole`.
pub fn dim(p: &Painter, screen: Rect, hole: Option<Rect>, color: Color32) {
    let Some(h) = hole else {
        p.rect_filled(screen, 0.0, color);
        return;
    };
    for r in [
        Rect::from_min_max(screen.min, pos2(screen.right(), h.top())),
        Rect::from_min_max(pos2(screen.left(), h.bottom()), screen.max),
        Rect::from_min_max(pos2(screen.left(), h.top()), pos2(h.left(), h.bottom())),
        Rect::from_min_max(pos2(h.right(), h.top()), pos2(screen.right(), h.bottom())),
    ] {
        p.rect_filled(r, 0.0, color);
    }
}

/// A soft halo outside `rect` (it never tints what is inside).
pub fn glow(p: &Painter, rect: Rect, corner: CornerRadius, color: Color32, strength: f32) {
    for (width, alpha) in [(14.0, 0.05), (8.0, 0.09), (4.0, 0.16)] {
        p.rect_stroke(rect, corner, Stroke::new(width, color.gamma_multiply(alpha * strength)), StrokeKind::Outside);
    }
}

/// The lit ring round the target and the line from it to the card, grown by `t` (0 to 1). Both lie on a `casing` of the panel colour:
/// the colour has its 3:1 against that in every theme, which it has not against the veil of a light one.
pub fn lead(p: &Painter, hole: Rect, at: &Place, color: Color32, casing: Color32, t: f32) {
    let (c, under) = (color.gamma_multiply(t), casing.gamma_multiply(t));
    let r = CornerRadius::same(HOLE_RADIUS as u8);
    glow(p, hole, r, color, 2.0 * t);
    p.rect_stroke(hole, r, Stroke::new(4.0, under), StrokeKind::Outside);
    p.rect_stroke(hole, r, Stroke::new(2.0, c), StrokeKind::Outside);
    let end = at.from + (at.to - at.from) * t;
    for (width, dot, color) in [(6.0, 6.0, under), (2.0, 4.0, c)] {
        p.line_segment([at.from, end], Stroke::new(width, color));
        p.circle_filled(at.from, dot, color);
        p.circle_filled(end, dot, color);
    }
}

/// How far the card still has to travel while it opens: out of the target's side, or up into the middle.
pub fn slide(at: Option<&Place>, t: f32) -> Vec2 {
    let dir = at.map_or(vec2(0.0, -1.0), |a| (a.to - a.from).normalized());
    -dir * 14.0 * (1.0 - t)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARD: Vec2 = vec2(420.0, 200.0);

    fn screen(w: f32, h: f32) -> Rect {
        Rect::from_min_size(Pos2::ZERO, vec2(w, h))
    }

    /// The card is on the screen, clear of the target, and the line runs from one to the other.
    fn sound(target: Rect, s: Rect, p: Place) {
        assert!(s.contains_rect(p.card), "on screen: {p:?}");
        assert!(!p.card.intersects(target), "never over the target: {p:?}");
        assert!(target.expand(0.1).contains(p.from) && p.card.expand(0.1).contains(p.to), "{p:?}");
        assert!(p.from.x == p.to.x || p.from.y == p.to.y, "a straight line: {p:?}");
    }

    #[test]
    fn a_message_gets_the_card_below_it_or_else_above() {
        let s = screen(1280.0, 800.0);
        let high = Rect::from_min_size(pos2(330.0, 120.0), vec2(900.0, 48.0));
        let p = place(high, CARD, s, None).unwrap();
        sound(high, s, p);
        assert!(p.card.top() > high.bottom());
        assert_eq!(p.corner.nw, SHARP);
        let low = Rect::from_min_size(pos2(330.0, 700.0), vec2(900.0, 48.0));
        let p = place(low, CARD, s, None).unwrap();
        sound(low, s, p);
        assert!(p.card.bottom() < low.top());
        assert_eq!(p.corner.sw, SHARP);
    }

    #[test]
    fn a_narrow_target_gets_the_card_beside_it() {
        let s = screen(1280.0, 800.0);
        for row in [Rect::from_min_size(pos2(70.0, 300.0), vec2(230.0, 32.0)), Rect::from_min_size(pos2(70.0, 760.0), vec2(230.0, 32.0))] {
            let p = place(row, CARD, s, None).unwrap();
            sound(row, s, p);
            assert!(p.card.left() > row.right(), "{p:?}");
        }
        let right = Rect::from_min_size(pos2(1100.0, 300.0), vec2(120.0, 40.0));
        let p = place(right, CARD, s, None).unwrap();
        sound(right, s, p);
        assert!(p.card.right() < right.left());
    }

    #[test]
    fn the_card_stays_put_while_the_line_still_reaches() {
        let s = screen(1280.0, 800.0);
        let row = Rect::from_min_size(pos2(330.0, 400.0), vec2(900.0, 48.0));
        let first = place(row, CARD, s, None).unwrap();
        let moved = row.translate(vec2(0.0, -40.0)); // a new message pushed it up
        let next = place(moved, CARD, s, Some(first.card)).unwrap();
        assert_eq!(next.card, first.card);
        sound(moved, s, next);
        let far = row.translate(vec2(0.0, -300.0));
        let next = place(far, CARD, s, Some(first.card)).unwrap();
        assert_ne!(next.card, first.card);
        sound(far, s, next);
    }

    #[test]
    fn a_destructive_card_stays_where_it_is_while_its_target_moves() {
        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(screen(1280.0, 800.0)), ..Default::default() };
        let find = |what: &str| crate::icons::SEEN.with(|s| s.borrow().iter().rev().find(|(n, _)| n == what).map(|(_, r)| *r));
        let draw = |y: f32| {
            for _ in 0..30 {
                crate::icons::SEEN.with(|s| s.borrow_mut().clear());
                ctx.run_ui(input.clone(), |ui| {
                    mark(ui, "post", "p", Rect::from_min_size(pos2(330.0, y), vec2(900.0, 48.0)));
                    crate::dialog::Dialog::new("q", "Delete?").height(200.0).destroys().target(key("post", "p")).show(ui, |ui, d| d.body(ui, |_, _| {}));
                })
                .textures_delta
                .clear();
            }
            (find("card q").unwrap(), find("lit q"))
        };
        let (first, lit) = draw(600.0);
        assert!(lit.is_some_and(|l| first.bottom() < l.top()), "{first:?} {lit:?}");
        // moved a little (the line still reaches), far up, and under the card: the card never moves, and the line goes when it cannot be drawn
        for (y, tied) in [(640.0, true), (80.0, false), (first.center().y, false)] {
            let (card, lit) = draw(y);
            assert_eq!(card, first, "target at {y}");
            assert_eq!(lit.is_some(), tied, "target at {y}");
        }
    }

    #[test]
    fn a_small_thing_in_a_corner_gets_the_card_above_it() {
        let s = screen(1280.0, 800.0);
        let gear = Rect::from_min_size(pos2(252.0, 763.0), vec2(34.0, 34.0));
        let p = place(gear, vec2(820.0, 560.0), s, None).unwrap();
        sound(gear, s, p);
        assert!(p.card.bottom() < gear.top());
        assert_eq!(p.corner.sw, SHARP);
    }

    #[test]
    fn no_room_means_no_line() {
        let s = screen(640.0, 440.0);
        assert!(place(Rect::from_min_size(pos2(230.0, 200.0), vec2(400.0, 48.0)), CARD, s, None).is_none(), "neither above, below nor beside");
        assert!(place(Rect::from_min_size(pos2(230.0, -20.0), vec2(400.0, 48.0)), CARD, s, None).is_none(), "a target off screen");
        assert!(place(Rect::from_min_size(pos2(70.0, 200.0), vec2(100.0, 32.0)), vec2(700.0, 200.0), s, None).is_none(), "a card wider than the window");
        // every position of a small window: placed or not, never wrong
        for x in (0..600).step_by(37) {
            for y in (0..400).step_by(29) {
                let t = Rect::from_min_size(pos2(x as f32, y as f32), vec2(40.0, 40.0));
                if let Some(p) = place(t, CARD, s, None) {
                    sound(t, s, p);
                }
            }
        }
    }

    #[test]
    fn a_target_under_another_window_is_not_lit() {
        for (row_at, lit) in [(pos2(640.0, 400.0), false), (pos2(100.0, 100.0), true)] {
            let ctx = egui::Context::default();
            let input = egui::RawInput { screen_rect: Some(screen(1280.0, 800.0)), ..Default::default() };
            for _ in 0..6 {
                crate::icons::SEEN.with(|s| s.borrow_mut().clear());
                ctx.run_ui(input.clone(), |ui| {
                    mark(ui, "post", "p", Rect::from_min_size(row_at - vec2(10.0, 10.0), vec2(20.0, 20.0)));
                    crate::dialog::Dialog::new("under", "Under").height(400.0).show(ui, |ui, d| d.body(ui, |_, _| {}));
                    crate::dialog::Dialog::new("top", "Top").height(200.0).target(key("post", "p")).show(ui, |ui, d| d.body(ui, |_, _| {}));
                })
                .textures_delta
                .clear();
            }
            assert_eq!(crate::icons::SEEN.with(|s| s.borrow().iter().any(|(n, _)| n == "lit top")), lit, "row at {row_at:?}");
        }
    }

    /// The whole app: the confirm is tied to the last message, never over it, and the lit message cannot be clicked.
    #[test]
    fn a_delete_question_is_tied_to_its_message_which_stays_out_of_reach() {
        let ctx = egui::Context::default();
        let mut app = crate::demo::app(&ctx, "main");
        for _ in 0..8 {
            crate::demo::frame(&mut app, vec![]);
        }
        let id = app.posts.iter().rev().find(|p| !p.is_system() && !p.message.is_empty()).map(|p| p.id.clone()).unwrap();
        app.edit.confirm = Some((id.clone(), None));
        let find = |what: &str| crate::icons::SEEN.with(|s| s.borrow().iter().rev().find(|(n, _)| n == what).map(|(_, r)| *r));
        let draw = |app: &mut crate::App, events| {
            crate::icons::SEEN.with(|s| s.borrow_mut().clear());
            crate::demo::frame(app, events);
        };
        for _ in 0..30 {
            draw(&mut app, vec![]);
        }
        let (card, lit) = (find("card confirm_delete").unwrap(), find("lit confirm_delete").expect("tied"));
        assert!(!card.intersects(lit), "{card:?} over {lit:?}");
        assert_eq!(ctx.memory(|m| m.focused()), None, "a destructive question focuses nothing");
        // a click on the lit message is a click outside the dialog: the question closes, the message is not touched
        let at = lit.center();
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        draw(&mut app, vec![egui::Event::PointerMoved(at), button(true)]);
        draw(&mut app, vec![button(false)]);
        assert!(app.edit.confirm.is_none() && app.thread.is_none());
        // a target that goes away (another client deleted it) leaves the card in the middle
        app.edit.confirm = Some(("gone".into(), None));
        for _ in 0..5 {
            draw(&mut app, vec![]);
        }
        assert!(find("lit confirm_delete").is_none() && find("card confirm_delete").is_some());
    }

    #[test]
    fn two_tied_dialogs_each_keep_their_target() {
        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(screen(1280.0, 800.0)), ..Default::default() };
        for _ in 0..8 {
            crate::icons::SEEN.with(|s| s.borrow_mut().clear());
            ctx.run_ui(input.clone(), |ui| {
                mark(ui, "post", "a", Rect::from_min_size(pos2(40.0, 40.0), vec2(100.0, 30.0)));
                mark(ui, "gear", "", Rect::from_min_size(pos2(40.0, 740.0), vec2(30.0, 30.0)));
                for (id, on) in [("first", key("post", "a")), ("second", key("gear", ""))] {
                    crate::dialog::Dialog::new(id, id).height(100.0).target(on).show(ui, |ui, d| d.body(ui, |_, _| {}));
                }
            })
            .textures_delta
            .clear();
        }
        let lit = |what: &str| crate::icons::SEEN.with(|s| s.borrow().iter().any(|(n, _)| n == what));
        assert!(lit("lit first") && lit("lit second"), "{} {}", lit("lit first"), lit("lit second"));
    }

    /// A thread's first message is drawn in both lists: the one that was asked in stays lit.
    #[test]
    fn a_delete_asked_in_the_thread_panel_lights_the_copy_there() {
        let ctx = egui::Context::default();
        let mut app = crate::demo::app(&ctx, "main");
        for _ in 0..8 {
            crate::demo::frame(&mut app, vec![]);
        }
        // the newest message, so that the channel list shows it too
        let root = app.posts.iter().rev().find(|p| !p.is_system() && !p.message.is_empty()).cloned().unwrap();
        app.open_thread(root.id.clone());
        app.thread.as_mut().unwrap().posts = vec![root.clone()];
        for _ in 0..30 {
            crate::demo::frame(&mut app, vec![]);
        }
        let mut fa = crate::FrameActs::default();
        fa.actions.push(crate::post_view::PostAction { delete: Some(root.id), in_thread: true, ..Default::default() });
        app.apply_post_actions(&mut fa);
        for _ in 0..30 {
            crate::icons::SEEN.with(|s| s.borrow_mut().clear());
            crate::demo::frame(&mut app, vec![]);
        }
        let lit = crate::icons::SEEN.with(|s| s.borrow().iter().rev().find(|(n, _)| n == "lit confirm_delete").map(|(_, r)| *r)).expect("tied");
        assert!(lit.left() >= ctx.content_rect().right() - 381.0 - 12.0, "{lit:?} in {:?}", ctx.content_rect());
    }
}
