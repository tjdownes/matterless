// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Subtle, consistent motion. Everything here collapses to "instant, no repaint" when the user turns on "Reduce motion", here or in the
//! system (`osprefs.rs`). The app's other movement: scrolling to a row (`apply_style`), the upload's arc and bar (`composer.rs`) and the
//! splash's spinner stand still too; animated emoji and GIFs have their own switch ("Play animations"); a video plays only when asked.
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

/// Mirrors `Settings::reduce_motion` or the system's wish for the drawing code (like `settings::set_still`).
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
        ctx.global_style_mut(|s| {
            s.animation_time = t;
            s.scroll_animation = if reduced() { egui::style::ScrollAnimation::none() } else { Default::default() };
        });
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
    // every large dialog (Settings, Admin, Saved, Pinned, ...) goes through here, so they all dim the same; black on the white theme needs less
    let top = if ctx.theme() == egui::Theme::Dark { 150.0 } else { 70.0 };
    m.backdrop_color = egui::Color32::from_black_alpha((top * t) as u8);
    m
}

/// Height-animated group: `open` is 0..=1. Always drawn in a child with the same id salt (so widget ids do not move when a fold starts or ends),
/// even at 0 (then without content). The height is measured while drawing and remembered under `id`; below 1 the group is clipped to that
/// height times `open`, minus the item spacing the layout adds, and faded. With no remembered height yet it is measured invisibly for a frame.
pub fn collapse(ui: &mut egui::Ui, id: Id, open: f32, content: impl FnOnce(&mut egui::Ui)) {
    let s = ui.spacing().item_spacing.y;
    let stored = ui.ctx().data(|d| d.get_temp::<f32>(id));
    let rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), f32::MAX / 4.0));
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(rect));
    if open >= 1.0 {
        content(&mut child);
        let h = child.min_rect().height();
        if stored != Some(h) {
            ui.ctx().data_mut(|d| d.insert_temp(id, h));
        }
        ui.allocate_rect(child.min_rect(), egui::Sense::hover());
        return;
    }
    if open <= 0.0 {
        ui.skip_ahead_auto_ids(1); // the other paths allocate once
        return;
    }
    let h = match stored {
        Some(h) => {
            let clip = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), h));
            child.set_clip_rect(clip.intersect(ui.clip_rect()));
            child.multiply_opacity(open);
            content(&mut child);
            h
        }
        None => {
            child.set_invisible();
            content(&mut child);
            let h = child.min_rect().height();
            ui.ctx().data_mut(|d| d.insert_temp(id, h));
            h
        }
    };
    let total = (h + s) * open;
    if total >= s {
        ui.allocate_space(egui::vec2(rect.width(), total - s));
    } else {
        // allocate_space would add the whole spacing at once: a jump of `s` as the group ends or starts
        ui.skip_ahead_auto_ids(1);
        ui.add_space(total);
    }
}

/// Notices when exactly one post arrives at the bottom of the open channel (a live message or my own send), so only that row fades in.
/// Batches (a first load, newer pages, older pages that change nothing at the tail) and channel switches never count.
#[derive(Default)]
pub struct Fresh {
    chan: String,
    tail: Option<String>,
    posts: Vec<(String, f64)>,
}

impl Fresh {
    /// Call once per frame with the channel, the last post id and the one before it.
    pub fn see(&mut self, chan: &str, last: Option<&str>, before_last: Option<&str>, now: f64) {
        self.posts.retain(|(_, at)| now - at < BASE as f64);
        if chan != self.chan {
            *self = Fresh { chan: chan.to_string(), tail: last.map(str::to_string), posts: Vec::new() };
        } else if last != self.tail.as_deref() {
            if self.tail.is_some() && before_last == self.tail.as_deref() && let Some(l) = last {
                if self.posts.len() == 3 {
                    self.posts.remove(0);
                }
                self.posts.push((l.to_string(), now)); // a few at once: each keeps its own fade
            }
            self.tail = last.map(str::to_string);
        }
    }

    /// The opacity for post `id` this frame (1 for every other post); asks for a repaint while it fades.
    pub fn alpha(&mut self, ctx: &egui::Context, id: &str, now: f64) -> f32 {
        let secs = dur(BASE) as f64;
        match self.posts.iter().find(|(p, _)| p == id) {
            Some((_, at)) if secs > 0.0 && now - at < secs => {
                ctx.request_repaint();
                ease_out_cubic(((now - at) / secs) as f32)
            }
            _ => 1.0,
        }
    }
}

/// Hover fade 0..1 for lists of many widgets: only the row under the pointer and the last three it left own an animation, every other
/// row costs one lookup and no state. `group` names the list (rows of different lists do not compete).
pub fn hover(ctx: &egui::Context, group: &'static str, id: Id, hovered: bool) -> f32 {
    type Recent = [Option<Id>; 4]; // [0] is the hovered one
    let key = Id::NULL.with(group);
    let old: Recent = ctx.data(|d| d.get_temp::<Recent>(key)).unwrap_or_default();
    let mut new = old;
    if hovered && old[0] != Some(id) {
        // egui returns the target on the first call of an id, so a first call with `false` makes the state start at 0
        ctx.animate_bool_with_time(id.with(0u8), false, dur(FADE_HOVER));
        new = [Some(id), None, None, None];
        for (n, r) in (1..).zip(old.into_iter().flatten().filter(|r| *r != id).take(3)) {
            new[n] = Some(r);
        }
    } else if !hovered && old[0] == Some(id) {
        new = [None, Some(id), old[1], old[2]];
    }
    if new != old {
        ctx.data_mut(|d| d.insert_temp(key, new));
    }
    if new.contains(&Some(id)) {
        ctx.animate_bool_with_time_and_easing(id.with(0u8), new[0] == Some(id), dur(FADE_HOVER), egui::emath::easing::cubic_out)
    } else {
        0.0
    }
}

const FADE_HOVER: f32 = 0.10;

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
    fn reduced_motion_scrolls_at_once_too() {
        let ctx = egui::Context::default();
        for on in [true, false] {
            set_reduced(on);
            apply_style(&ctx);
            assert_eq!(ctx.global_style().scroll_animation == egui::style::ScrollAnimation::none(), on);
        }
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
        assert!(used[0] >= 100.0 && (used[1] - used[0] / 2.0).abs() < 1.0 && used[2] == 0.0, "{used:?}");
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
    fn a_few_fresh_posts_each_keep_their_fade() {
        set_reduced(false);
        let ctx = egui::Context::default();
        let mut f = Fresh::default();
        f.see("c", Some("a"), None, 0.0);
        f.see("c", Some("b"), Some("a"), 1.0);
        f.see("c", Some("c"), Some("b"), 1.02);
        assert!(f.alpha(&ctx, "b", 1.05) < 1.0 && f.alpha(&ctx, "c", 1.05) < 1.0);
        f.see("c", Some("d"), Some("c"), 1.03);
        f.see("c", Some("e"), Some("d"), 1.04);
        assert_eq!(f.alpha(&ctx, "b", 1.05), 1.0, "only the last three fade");
        assert!(f.alpha(&ctx, "e", 1.05) < 1.0);
    }

    #[test]
    fn collapse_keeps_widget_ids_and_does_not_flash_unmeasured() {
        let ctx = egui::Context::default();
        let id = Id::NULL.with("t6");
        let mut ids = Vec::new();
        let mut shown = Vec::new();
        for open in [0.5, 1.0, 0.5, 0.0f32] {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                collapse(ui, id, open, |ui| {
                    shown.push((open, ui.is_visible()));
                    ui.allocate_space(egui::vec2(10.0, 50.0));
                });
                ids.push(ui.next_auto_id());
            });
            out.textures_delta.clear();
        }
        assert_eq!(shown[0], (0.5, false), "measured invisibly the first time");
        assert!(ids.windows(2).all(|w| w[0] == w[1]), "{ids:?}");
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
