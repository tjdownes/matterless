// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Measured row heights for the long scrolling lists (the channel and the thread panel), and the cull that uses them.
//!
//! A row is laid out (expensive: markdown, wrapping) only when it is near the visible area; every other row is replaced by a gap of its
//! last known height. A change of the list width does **not** drop the heights: they stay as estimates, and each row re-measures itself
//! when it comes near the view. The `Anchor` hides the shift. shortcut: an estimate is the height at the old width, not scaled, so the
//! scroll bar length is approximate until rows are visited; scale by the width ratio if that ever shows.

use eframe::egui;
use std::collections::HashMap;

/// How far outside the visible area rows are still laid out, in points (so a fast scroll does not show gaps).
pub const MARGIN: f32 = 400.0;
/// The same while the width is changing (a window drag): only what is nearly visible is measured.
pub const MARGIN_RESIZING: f32 = 120.0;

#[derive(Default)]
pub struct Heights {
    map: HashMap<String, f32>,
    width: f32,
    /// Every row is laid out (a screen reader needs them in its tree).
    all: bool,
    /// Rows laid out (not culled) since the last `begin`; the regression test and the benchmark read it.
    pub laid: usize,
    /// Rows laid out since the start, over every pass of every frame (the cold-frame test counts the first frame's work).
    pub total: usize,
}

impl Heights {
    /// Start of a frame at this list width. Returns true when the width moved (estimates may be stale, so use the small margin).
    pub fn begin(&mut self, width: f32, keep_all: bool) -> bool {
        self.laid = 0;
        self.all = keep_all;
        let moved = (width - self.width).abs() > 1.0;
        self.width = width;
        moved
    }

    /// `Some(height)` when the row at `top` is far enough outside `clip` to be replaced by a gap: its measured height, or `est()` when
    /// it was never measured (so the first frame of a channel does not lay out every row).
    pub fn gap(&self, id: &str, top: f32, clip: egui::Rect, margin: f32, est: impl FnOnce() -> f32) -> Option<f32> {
        let h = self.map.get(id).copied().unwrap_or_else(est);
        (!self.all && (top + h < clip.top() - margin || top > clip.bottom() + margin)).then_some(h)
    }

    #[cfg(test)]
    pub fn get(&self, id: &str) -> Option<f32> {
        self.map.get(id).copied()
    }

    pub fn insert(&mut self, id: String, h: f32) {
        self.laid += 1;
        self.total += 1;
        self.map.insert(id, h);
    }

    pub fn remove(&mut self, id: &str) {
        self.map.remove(id);
    }

    /// Nothing measured yet: a channel or thread just opened.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.width = 0.0;
    }
}

/// A row's height before anyone measured it, in points, from its text and attachments. It leans low on purpose: the window of rows laid out
/// from the bottom of a cold list is chosen by these numbers, and real rows that are taller than their estimate only cover more.
pub fn estimate(p: &crate::api::Post, width: f32) -> f32 {
    let per_line = (width / 7.0).max(20.0) as usize; // characters per wrapped line (a glyph is 7 points or more)
    let lines = p.message.split('\n').map(|l| l.len().div_ceil(per_line).max(1)).sum::<usize>().min(100);
    30.0 + 17.0 * lines as f32 + 40.0 * p.metadata.files.len() as f32
}

/// The window a cold list that sticks to the bottom lays out: the last `clip.height()` points of the estimated content, so the newest
/// rows come first. `top` is where the first row starts.
pub fn bottom_window<'a>(clip: egui::Rect, top: f32, posts: impl Iterator<Item = &'a crate::api::Post>, width: f32) -> egui::Rect {
    let total: f32 = posts.map(|p| estimate(p, width)).sum();
    egui::Rect::from_min_size(egui::pos2(clip.left(), top + total - clip.height()), clip.size())
}

/// Keeps the first visible row where it is when rows above it change height (a stale estimate was replaced by a measurement).
#[derive(Default)]
pub struct Anchor {
    /// The row and its distance from the top of the list content, as of the last frame.
    at: Option<(String, f32)>,
    /// The scroll offset to apply at the start of the next frame.
    pub fix: Option<f32>,
}

impl Anchor {
    /// Called for every row in order with its distance `y` from the top of the content: notes where the anchor row is now.
    /// Returns the shift of the anchor row since last frame, when this row is it.
    pub fn shift(&self, id: &str, y: f32) -> Option<f32> {
        self.at.as_ref().filter(|(a, _)| a == id).map(|(_, y0)| y - y0)
    }

    pub fn set(&mut self, id: &str, y: f32) {
        self.at = Some((id.to_string(), y));
    }

    pub fn reset(&mut self) {
        self.at = None;
        self.fix = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gap_only_outside_margin_and_only_when_measured() {
        let clip = egui::Rect::from_min_max(egui::pos2(0.0, 1000.0), egui::pos2(100.0, 1600.0));
        let mut h = Heights::default();
        assert_eq!(h.gap("a", 0.0, clip, MARGIN, || 50.0), Some(50.0), "unmeasured rows far from the view are an estimate");
        assert_eq!(h.gap("a", 900.0, clip, MARGIN, || 50.0), None, "unmeasured rows near the view are laid out");
        h.insert("a".into(), 50.0);
        assert_eq!(h.gap("a", 0.0, clip, MARGIN, || 99.0), Some(50.0));
        assert_eq!(h.gap("a", 700.0, clip, MARGIN, || 99.0), None, "within the margin above the view");
        assert_eq!(h.gap("a", 2100.0, clip, MARGIN, || 99.0), Some(50.0));
        assert_eq!(h.gap("a", 2100.0, clip, 600.0, || 99.0), None);
    }

    #[test]
    fn nothing_is_a_gap_when_all_rows_are_kept() {
        let clip = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(100.0, 100.0));
        let mut h = Heights::default();
        h.begin(800.0, true);
        h.insert("a".into(), 50.0);
        assert_eq!(h.gap("a", 5000.0, clip, MARGIN, || 99.0), None);
    }

    #[test]
    fn width_change_keeps_heights() {
        let mut h = Heights::default();
        assert!(h.begin(800.0, false));
        h.insert("a".into(), 50.0);
        assert!(!h.begin(800.5, false));
        assert!(h.begin(700.0, false));
        assert_eq!(h.get("a"), Some(50.0));
        assert_eq!(h.laid, 0, "the counter restarts each frame");
    }

    #[test]
    fn anchor_reports_the_shift() {
        let mut a = Anchor::default();
        a.set("x", 100.0);
        assert_eq!(a.shift("x", 130.0), Some(30.0));
        assert_eq!(a.shift("y", 130.0), None);
    }
}
