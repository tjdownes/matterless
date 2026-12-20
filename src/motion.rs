// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Subtle, consistent motion. Everything here collapses to "instant, no repaint" when the user turns on "Reduce motion".
//! A repaint is requested only while a transition is running (egui's `animate_*` do the same), so an idle app never repaints.

use eframe::egui::{self, Id};
use std::cell::Cell;

/// Open, close and fold.
pub const BASE: f32 = 0.16;
/// Screen changes.
pub const SLOW: f32 = 0.24;
/// Switching channel or thread: the content fades in.
pub const SWITCH: f32 = 0.14;

thread_local! {
    static REDUCED: Cell<bool> = const { Cell::new(false) };
}

/// Mirrors `Settings::reduce_motion` for the drawing code (like `settings::set_still`).
pub fn set_reduced(on: bool) {
    REDUCED.set(on);
}

pub fn reduced() -> bool {
    REDUCED.get()
}

/// A duration in seconds: 0 under reduced motion.
pub fn dur(secs: f32) -> f32 {
    if reduced() { 0.0 } else { secs }
}

/// Points egui's own animations (area fade-in of dialogs and menus, hover fades, panel slides) at the same clock.
pub fn apply_style(ctx: &egui::Context) {
    let t = dur(BASE);
    if (ctx.global_style().animation_time - t).abs() > f32::EPSILON {
        ctx.global_style_mut(|s| s.animation_time = t);
    }
}

pub fn ease_out_cubic(t: f32) -> f32 {
    egui::emath::easing::cubic_out(t.clamp(0.0, 1.0))
}

/// 0 -> 1 (eased) when `visible` turns on, back when it turns off. The first call returns the target at once (no animation on first show).
pub fn fade(ctx: &egui::Context, id: Id, visible: bool, secs: f32) -> f32 {
    ctx.animate_bool_with_time_and_easing(id, visible, dur(secs), egui::emath::easing::cubic_out)
}

/// 0 -> 1 (eased) for `secs` each time `key` changes under `id`; 1 when it has not changed or on the first call (repaints are requested only while t < 1).
/// Costs one small temp entry per id (ids are fixed names, so it is bounded).
pub fn enter(ctx: &egui::Context, id: Id, key: u64, secs: f32) -> f32 {
    enter_with(ctx, id, key, secs, false)
}

/// `enter`, but with `first` the very first call (no stored state: a panel opening) animates too.
pub fn enter_with(ctx: &egui::Context, id: Id, key: u64, secs: f32, first: bool) -> f32 {
    let now = ctx.input(|i| i.time);
    let (_, start) = ctx.data_mut(|d| {
        let e = d.get_temp_mut_or_insert_with::<(u64, f64)>(id, || (key, if first { now } else { f64::NEG_INFINITY }));
        if e.0 != key {
            *e = (key, now);
        }
        *e
    });
    let secs = dur(secs);
    if secs <= 0.0 {
        return 1.0;
    }
    let t = ((now - start) / secs as f64).clamp(0.0, 1.0) as f32;
    if t < 1.0 {
        ctx.request_repaint();
    }
    ease_out_cubic(t)
}

/// Forget the state of `enter` under `id` (a panel closed), so opening it again animates again.
pub fn reset(ctx: &egui::Context, id: Id) {
    ctx.data_mut(|d| d.remove::<(u64, f64)>(id));
}

/// 0 -> 1 (eased) each time something starts being shown: a call after a pass that skipped it (it was closed) restarts it.
/// For dialogs, which have no "opened" event of their own. One temp entry per id.
pub fn appear(ctx: &egui::Context, id: Id, secs: f32) -> f32 {
    let (pass, now) = (ctx.cumulative_pass_nr(), ctx.input(|i| i.time));
    let start = ctx.data_mut(|d| {
        let e = d.get_temp_mut_or_insert_with::<(u64, f64)>(id, || (pass, now));
        if pass > e.0 + 1 {
            e.1 = now;
        }
        e.0 = pass;
        e.1
    });
    let secs = dur(secs);
    if secs <= 0.0 {
        return 1.0;
    }
    let t = ((now - start) / secs as f64).clamp(0.0, 1.0) as f32;
    if t < 1.0 {
        ctx.request_repaint();
    }
    ease_out_cubic(t)
}

/// `egui::Modal` that fades its backdrop in and rises 8 px while it appears (closing is instant).
pub fn modal(ctx: &egui::Context, id: Id) -> egui::Modal {
    let t = appear(ctx, id.with("m_appear"), BASE);
    let area = egui::Modal::default_area(id).anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, (1.0 - t) * 8.0));
    let mut m = egui::Modal::new(id).area(area);
    m.backdrop_color = egui::Color32::from_black_alpha((100.0 * t) as u8);
    m
}

/// Height-animated group: `open` is 0..=1. At 1 it is drawn normally (and its height remembered under `id`); below 1 it is clipped to
/// that remembered height times `open` and faded; at 0 the caller skips it. With no remembered height yet it just appears.
pub fn collapse(ui: &mut egui::Ui, id: Id, open: f32, content: impl FnOnce(&mut egui::Ui)) {
    let stored = ui.ctx().data(|d| d.get_temp::<f32>(id));
    let full = match stored {
        Some(h) if open < 1.0 => h,
        _ => {
            let top = ui.cursor().min.y;
            content(ui);
            let h = ui.cursor().min.y - top;
            if stored != Some(h) {
                ui.ctx().data_mut(|d| d.insert_temp(id, h));
            }
            return;
        }
    };
    let h = full * open;
    let rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), h));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), f32::MAX / 4.0))));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child.multiply_opacity(open);
    content(&mut child);
    ui.allocate_space(rect.size());
}

/// Notices when exactly one post arrives at the bottom of the open channel (a live message or my own send), so only that row fades in.
/// Batches (a first load, newer pages, older pages that change nothing at the tail) and channel switches never count.
#[derive(Default)]
pub struct Fresh {
    chan: String,
    tail: Option<String>,
    post: Option<(String, f64)>,
}

impl Fresh {
    /// Call once per frame with the channel, the last post id and the one before it.
    pub fn see(&mut self, chan: &str, last: Option<&str>, before_last: Option<&str>, now: f64) {
        if chan != self.chan {
            *self = Fresh { chan: chan.to_string(), tail: last.map(str::to_string), post: None };
        } else if last != self.tail.as_deref() {
            if self.tail.is_some() && before_last == self.tail.as_deref() && let Some(l) = last {
                self.post = Some((l.to_string(), now));
            }
            self.tail = last.map(str::to_string);
        }
    }

    /// The opacity for post `id` this frame (1 for every other post); asks for a repaint while it fades.
    pub fn alpha(&mut self, ctx: &egui::Context, id: &str, now: f64) -> f32 {
        let secs = dur(BASE) as f64;
        match &self.post {
            Some((p, at)) if p == id && secs > 0.0 && now - at < secs => {
                ctx.request_repaint();
                ease_out_cubic(((now - at) / secs) as f32)
            }
            _ => 1.0,
        }
    }
}

/// Hover fade 0..1 for lists of many widgets: only the row under the pointer and the one it just left own an animation, every other row
/// costs one lookup and no state. `group` names the list (rows of different lists do not compete).
pub fn hover(ctx: &egui::Context, group: &'static str, id: Id, hovered: bool) -> f32 {
    let key = Id::NULL.with(("m_hover", group));
    let (cur, prev) = ctx.data(|d| d.get_temp::<(Option<Id>, Option<Id>)>(key)).unwrap_or_default();
    let (cur, prev) = if hovered && cur != Some(id) {
        // egui returns the target on the first call of an id, so a first call with `false` makes the state start at 0
        ctx.animate_bool_with_time(id.with("m_hover"), false, dur(0.10));
        (Some(id), cur)
    } else if !hovered && cur == Some(id) {
        (None, Some(id))
    } else {
        (cur, prev)
    };
    if ctx.data(|d| d.get_temp::<(Option<Id>, Option<Id>)>(key)) != Some((cur, prev)) {
        ctx.data_mut(|d| d.insert_temp(key, (cur, prev)));
    }
    if cur == Some(id) || prev == Some(id) {
        ctx.animate_bool_with_time_and_easing(id.with("m_hover"), cur == Some(id), dur(0.10), egui::emath::easing::cubic_out)
    } else {
        0.0
    }
}

/// A stable key for `enter` from anything hashable (a channel id, a thread root).
pub fn key(v: &impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

/// `a` to `b` by `t`.
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn run(ctx: &egui::Context, time: f64, mut f: impl FnMut(&egui::Context)) -> Duration {
        let raw = egui::RawInput { time: Some(time), ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| f(ui.ctx()));
        out.textures_delta.clear();
        out.viewport_output.values().map(|v| v.repaint_delay).min().unwrap_or(Duration::MAX)
    }

    #[test]
    fn easing_endpoints_and_monotonic() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        let mut last = 0.0;
        for i in 1..=100 {
            let v = ease_out_cubic(i as f32 / 100.0);
            assert!(v >= last);
            last = v;
        }
    }

    #[test]
    fn durations_are_zero_when_reduced() {
        set_reduced(true);
        assert_eq!(dur(SLOW), 0.0);
        set_reduced(false);
        assert_eq!(dur(SLOW), SLOW);
    }

    #[test]
    fn reduced_motion_is_instant_and_never_repaints() {
        set_reduced(true);
        let ctx = egui::Context::default();
        let id = Id::NULL.with("t");
        for n in 0..3 {
            run(&ctx, n as f64 * 0.01, |c| {
                fade(c, id, false, BASE);
            });
        }
        let d = run(&ctx, 0.1, |c| {
            assert_eq!(fade(c, id, true, BASE), 1.0);
            assert_eq!(enter(c, id.with(1), 1, SWITCH), 1.0);
            assert_eq!(enter(c, id.with(1), 2, SWITCH), 1.0);
        });
        assert_eq!(d, Duration::MAX);
        set_reduced(false);
    }

    #[test]
    fn first_open_animates_and_reset_rearms() {
        set_reduced(false);
        let ctx = egui::Context::default();
        let id = Id::NULL.with("t3");
        run(&ctx, 0.0, |c| assert!(enter_with(c, id, 7, SWITCH, true) < 1.0));
        run(&ctx, 1.0, |c| assert_eq!(enter_with(c, id, 7, SWITCH, true), 1.0));
        reset(&ctx, id);
        run(&ctx, 2.0, |c| assert!(enter_with(c, id, 7, SWITCH, true) < 1.0));
    }

    #[test]
    fn appear_restarts_after_a_gap_and_idles() {
        set_reduced(false);
        let ctx = egui::Context::default();
        let id = Id::NULL.with("t4");
        let mut first = 2.0;
        for n in 0..3 {
            run(&ctx, n as f64 * 0.01, |c| first = appear(c, id, BASE));
        }
        assert!(first < 1.0);
        let mut d = Duration::ZERO;
        for n in 1..20 {
            d = run(&ctx, n as f64 * 0.05, |c| assert!(appear(c, id, BASE) >= 0.0));
        }
        assert_eq!(d, Duration::MAX);
        for n in 0..3 {
            run(&ctx, 5.0 + n as f64 * 0.01, |_| {}); // closed for a few frames
        }
        run(&ctx, 6.0, |c| assert!(appear(c, id, BASE) < 1.0));
    }

    #[test]
    fn collapse_takes_a_share_of_its_remembered_height() {
        let ctx = egui::Context::default();
        let id = Id::NULL.with("t5");
        let mut used = Vec::new();
        for open in [1.0, 0.5, 0.0f32] {
            let raw = egui::RawInput::default();
            let mut out = ctx.run_ui(raw, |ui| {
                let top = ui.cursor().min.y;
                if open > 0.0 {
                    collapse(ui, id, open, |ui| {
                        ui.allocate_space(egui::vec2(10.0, 100.0));
                    });
                }
                used.push(ui.cursor().min.y - top);
            });
            out.textures_delta.clear();
        }
        assert!(used[0] >= 100.0 && (used[1] - used[0] / 2.0).abs() < 6.0 /* item spacing */ && used[2] == 0.0, "{used:?}");
    }

    #[test]
    fn only_a_single_post_at_the_tail_is_fresh() {
        set_reduced(false);
        let ctx = egui::Context::default();
        let mut f = Fresh::default();
        f.see("c", Some("a"), None, 0.0);
        f.see("c", Some("b"), Some("a"), 1.0);
        assert!(f.alpha(&ctx, "b", 1.0) < 0.01 && f.alpha(&ctx, "a", 1.0) == 1.0 && f.alpha(&ctx, "b", 2.0) == 1.0);
        f.see("c", Some("e"), Some("d"), 3.0); // a batch
        assert_eq!(f.alpha(&ctx, "e", 3.0), 1.0);
        f.see("other", Some("x"), Some("w"), 4.0); // another channel
        f.see("other", Some("y"), Some("x"), 5.0);
        assert!(f.alpha(&ctx, "y", 5.0) < 0.01);
        f.see("c", Some("e"), Some("d"), 6.0);
        assert_eq!(f.alpha(&ctx, "e", 6.0), 1.0);
        set_reduced(true);
        f.see("c", Some("f"), Some("e"), 7.0);
        assert_eq!(f.alpha(&ctx, "f", 7.0), 1.0);
        set_reduced(false);
    }

    #[test]
    fn hover_fades_in_and_out_and_other_rows_stay_zero() {
        set_reduced(false);
        let ctx = egui::Context::default();
        let (a, b) = (Id::NULL.with("a"), Id::NULL.with("b"));
        let mut last = (0.0, 0.0);
        for n in 0..12 {
            run(&ctx, n as f64 * 0.02, |c| last = (hover(c, "g", a, true), hover(c, "g", b, false)));
        }
        assert_eq!(last, (1.0, 0.0));
        let mut mid = 1.0;
        for n in 12..14 {
            run(&ctx, n as f64 * 0.02, |c| {
                hover(c, "g", a, false);
                mid = hover(c, "g", b, true);
            });
        }
        assert!(mid > 0.0 && mid < 1.0);
        let mut d = Duration::ZERO;
        for n in 14..40 {
            d = run(&ctx, n as f64 * 0.02, |c| {
                assert!(hover(c, "g", a, false) >= 0.0);
                hover(c, "g", b, true);
            });
        }
        assert_eq!(d, Duration::MAX);
        set_reduced(true);
        run(&ctx, 2.0, |c| assert_eq!(hover(c, "g", Id::NULL.with("z"), true), 1.0));
        set_reduced(false);
    }

    #[test]
    fn animates_then_goes_idle() {
        set_reduced(false);
        let ctx = egui::Context::default();
        let id = Id::NULL.with("t2");
        for n in 0..3 {
            run(&ctx, n as f64 * 0.01, |c| {
                assert_eq!(fade(c, id, false, BASE), 0.0);
                assert_eq!(enter(c, id.with(1), 1, SWITCH), 1.0, "first call does not animate");
            });
        }
        // a change starts a transition that asks for repaints
        let d = run(&ctx, 0.05, |c| {
            assert!(fade(c, id, true, BASE) < 1.0);
            assert!(enter(c, id.with(1), 2, SWITCH) < 1.0);
        });
        assert!(d < Duration::MAX);
        // once settled, no repaint is requested
        let mut d = Duration::ZERO;
        for n in 2..30 {
            d = run(&ctx, n as f64 * 0.05, |c| {
                fade(c, id, true, BASE);
                enter(c, id.with(1), 2, SWITCH);
            });
        }
        assert_eq!(d, Duration::MAX);
    }
}
