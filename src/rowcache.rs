// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Measured row heights for the long scrolling lists (the channel and the thread panel), and the cull that uses them.
//!
//! A row is laid out (expensive: markdown, wrapping) only when it is near the visible area; every other row is replaced by a gap of its
//! last known height. A change of the list width does **not** drop the heights: they stay as estimates, and each row re-measures itself
//! when it comes near the view. The `Anchor` hides the shift. shortcut: an estimate is the height at the old width, not scaled, so the
//! scroll bar length is approximate until rows are visited; scale by the width ratio if that ever shows.

use eframe::egui::{self, Id, IdMap};
use std::collections::HashMap;

/// How far outside the visible area rows are still laid out, in points (so a fast scroll does not show gaps).
pub const MARGIN: f32 = 400.0;
/// The same while the width is changing (a window drag): only what is nearly visible is measured.
pub const MARGIN_RESIZING: f32 = 120.0;

/// The kind of an estimate that is really an old measurement (not learned from).
const EDITED: usize = usize::MAX;

/// (Keyed by a hash of the post id, not by the id: every row is looked up every frame.)
#[derive(Default)]
pub struct Heights {
    map: IdMap<f32>,
    width: f32,
    /// Join and leave notices are filtered out of the list these heights were measured in.
    hides_joins: bool,
    /// The zone they were measured in: it decides where a day begins.
    zone: Option<jiff::tz::TimeZone>,
    /// Rows laid out (not culled) since the last `begin`; the regression test and the benchmark read it.
    pub laid: usize,
    /// Rows laid out since the start, over every pass of every frame (the cold-frame test counts the first frame's work).
    pub total: usize,
    /// Estimates (kind, raw points, points used) of rows not measured yet. A row keeps the estimate it first got, so the space of the gaps above the view
    /// does not change from frame to frame as more is learned; cleared when the width moves.
    est: IdMap<(usize, f32, f32)>,
    /// Per row kind (bits: grouped, files, code block, table, link preview, reactions): (measured, estimated) points and the count of rows learned from, so an estimate follows what this channel's rows really are.
    learned: HashMap<usize, (f32, f32, u32)>,
}

impl Heights {
    /// Start of a frame at this list width. Returns true when the width moved (estimates may be stale, so use the small margin).
    pub fn begin(&mut self, width: f32) -> bool {
        self.laid = 0;
        let moved = (width - self.width).abs() > 1.0;
        if moved {
            self.est.clear(); // wrapping changed
        }
        self.width = width;
        moved
    }

    /// The measured height of a row, else its estimate (`raw` gives the kind and the raw estimate, scaled by what rows of that kind measured so far).
    pub fn height(&mut self, id: &str, raw: impl FnOnce() -> (usize, f32)) -> f32 {
        let id = Id::NULL.with(id);
        if let Some(h) = self.map.get(&id) {
            return *h;
        }
        if let Some(v) = self.est.get(&id) {
            return v.2;
        }
        let (kind, e) = raw();
        let (real, guess, n) = self.learned.get(&kind).copied().unwrap_or_default();
        let used = e * if n >= 3 && guess > 0.0 { (real / guess).clamp(0.5, 3.0) } else { 1.0 };
        self.est.insert(id, (kind, e, used));
        used
    }

    /// Is a row of height `h` at `top` far enough outside `clip` to be replaced by a gap?
    pub fn culled(&self, h: f32, top: f32, clip: egui::Rect, margin: f32) -> bool {
        top + h < clip.top() - margin || top > clip.bottom() + margin
    }

    /// `Some(height)` when the row at `top` is replaced by a gap: its measured height, or its estimate when it never was measured (so the
    /// first frame of a channel does not lay out every row).
    pub fn gap(&mut self, id: &str, top: f32, clip: egui::Rect, margin: f32, raw: impl FnOnce() -> (usize, f32)) -> Option<f32> {
        let h = self.height(id, raw);
        self.culled(h, top, clip, margin).then_some(h)
    }

    pub fn get(&self, id: &str) -> Option<f32> {
        self.map.get(&Id::NULL.with(id)).copied()
    }

    pub fn insert(&mut self, id: &str, h: f32) {
        let id = Id::NULL.with(id);
        self.laid += 1;
        self.total += 1;
        if let Some((kind, e, _)) = self.est.remove(&id).filter(|v| v.0 != EDITED) {
            let l = self.learned.entry(kind).or_default();
            *l = (l.0 + h, l.1 + e, l.2 + 1);
        }
        self.map.insert(id, h);
    }

    /// Forget a row's height because its content changed. The old height stays as its estimate until it is measured again, so the rows above
    /// the view that change do not make everything below jump by the difference between a guess and the old height.
    pub fn remove(&mut self, id: &str) {
        let id = Id::NULL.with(id);
        self.est.remove(&id);
        if let Some(h) = self.map.remove(&id) {
            self.est.insert(id, (EDITED, h, h));
        }
    }

    /// Nothing measured yet: a channel or thread just opened.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// The join/leave switch and the time zone change which rows follow which (day dividers, grouping): measure again, whoever changed them.
    pub fn filter(&mut self, hides_joins: bool, zone: &jiff::tz::TimeZone) {
        let moved = self.zone.as_ref() != Some(zone);
        if moved {
            self.zone = Some(zone.clone());
        }
        if std::mem::replace(&mut self.hides_joins, hides_joins) != hides_joins || moved {
            self.clear();
        }
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.est.clear();
        self.learned.clear();
        self.width = 0.0;
    }
}

/// A row's height before anyone measured it, in points, and its kind (see `Heights::learned`): from its text, attachments and whether it
/// opens a group (a row of the same author within 5 minutes has no avatar and header). It leans low on purpose: the window of rows laid
/// out from the bottom of a cold list is chosen by these numbers, and rows that are taller than their estimate only cover more.
pub fn raw(p: &crate::api::Post, prev: Option<&crate::api::Post>, width: f32) -> (usize, f32) {
    let (kind, e) = raw_guess(p, prev, width);
    #[cfg(test)]
    let e = e * TEST_SCALE.with(std::cell::Cell::get); // a test makes every estimate too high or too low
    (kind, e)
}

#[cfg(test)]
thread_local!(pub static TEST_SCALE: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) });

/// Whether `p` continues `prev`'s group (no avatar and header): same author within 5 minutes, and neither is a system notice or a webhook
/// post (that one is posted under its creator's account and may carry another name).
pub fn grouped(prev: Option<&crate::api::Post>, p: &crate::api::Post) -> bool {
    let alone = |x: &crate::api::Post| x.is_system() || x.props.bot.webhook;
    !alone(p) && prev.is_some_and(|q| !alone(q) && q.user_id == p.user_id && p.create_at.saturating_sub(q.create_at) < 300_000)
}

fn raw_guess(p: &crate::api::Post, prev: Option<&crate::api::Post>, width: f32) -> (usize, f32) {
    let grouped = grouped(prev, p);
    let per_line = (width / 7.0).max(20.0) as usize; // characters per wrapped line (a glyph is 7 points or more)
    if p.is_system() {
        let lines = p.message.chars().take(crate::post_view::NOTICE_CHARS).count().div_ceil(per_line).max(1);
        return (1 << 6, 4.0 + 17.0 * lines as f32);
    }
    let lines = p.message.split('\n').map(|l| l.chars().count().div_ceil(per_line).max(1)).sum::<usize>().min(100);
    let m = &p.metadata;
    let kind = usize::from(grouped) | usize::from(!m.files.is_empty()) << 1 | usize::from(p.message.contains("```")) << 2
        | usize::from(p.message.starts_with('|') || p.message.contains("\n|")) << 3 | usize::from(!m.embeds.is_empty() || !p.props.cards.is_empty()) << 4 | usize::from(!m.reactions.is_empty()) << 5;
    (kind, if grouped { 4.0 } else { 30.0 } + 17.0 * lines as f32 + 40.0 * m.files.len() as f32 + crate::cards::height_guess(&p.props.cards))
}

/// The window a cold list that sticks to the bottom lays out: the last `clip.height()` points of the estimated content, so the newest
/// rows come first. `top` is where the first row starts.
pub fn bottom_window<'a>(clip: egui::Rect, top: f32, posts: impl Iterator<Item = &'a crate::api::Post>, width: f32) -> egui::Rect {
    let mut prev = None;
    let total: f32 = posts.map(|p| { let e = raw(p, prev, width).1; prev = Some(p); e }).sum();
    egui::Rect::from_min_size(egui::pos2(clip.left(), top + total - clip.height()), clip.size())
}

/// Keeps the first visible row where it is when rows above it change height (a stale estimate was replaced by a measurement).
#[derive(Default)]
pub struct Anchor {
    /// The row and its distance from the top of the list content, as of the last frame.
    at: Option<(String, f32)>,
    /// A row that was brought into view on purpose in the last frame: it stays the anchor for one more.
    pub hold: Option<String>,
    /// The scroll offset to apply at the start of the next frame.
    pub fix: Option<f32>,
    /// Rows arrived above since the last frame: a correction is applied in that same frame (a second pass).
    pub arrived: bool,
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

    /// Rows are about to appear above the anchor row: it stays the anchor while they are measured, also when one of them turns out to reach
    /// into the view.
    /// `oldest` are the rows as they are before that: the first of them may gain or lose its day divider and header, so when it is the
    /// anchor the next one takes over. A reply whose thread starts in `incoming` leaves the list, so it cannot.
    pub fn keep(&mut self, oldest: &[&crate::api::Post], height: impl Fn(&str) -> Option<f32>, incoming: &[crate::api::Post]) {
        if let (Some((id, y)), Some((first, rest))) = (&mut self.at, oldest.split_first())
            && *id == first.id
        {
            let mut below = height(&first.id); // how far under the anchor `next` starts
            for next in rest {
                let Some(off) = below else { break };
                if !incoming.iter().any(|p| p.id == next.root_id) {
                    (*id, *y) = (next.id.clone(), *y + off);
                    break;
                }
                below = height(&next.id).map(|h| off + h);
            }
        }
        self.arrived = true;
        self.hold = self.at.as_ref().map(|(id, _)| id.clone());
    }

    pub fn reset(&mut self) {
        self.at = None;
        self.fix = None;
        self.hold = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_webhook_post_never_joins_a_group() {
        let post = |props: serde_json::Value| -> crate::api::Post { serde_json::from_value(serde_json::json!({"id": "p", "user_id": "u", "channel_id": "c", "message": "x", "create_at": 1, "props": props})).unwrap() };
        let (mine, hook, bot) = (post(serde_json::json!({})), post(serde_json::json!({"from_webhook": "true"})), post(serde_json::json!({"from_bot": "true"})));
        assert!(grouped(Some(&mine), &mine) && grouped(Some(&bot), &bot));
        assert!(!grouped(Some(&mine), &hook) && !grouped(Some(&hook), &mine) && !grouped(Some(&hook), &hook));
    }

    #[test]
    fn gap_only_outside_margin_and_only_when_measured() {
        let clip = egui::Rect::from_min_max(egui::pos2(0.0, 1000.0), egui::pos2(100.0, 1600.0));
        let mut h = Heights::default();
        assert_eq!(h.gap("a", 0.0, clip, MARGIN, || (0, 50.0)), Some(50.0), "unmeasured rows far from the view are an estimate");
        assert_eq!(h.gap("a", 900.0, clip, MARGIN, || (0, 50.0)), None, "unmeasured rows near the view are laid out");
        h.insert("a", 50.0);
        assert_eq!(h.gap("a", 0.0, clip, MARGIN, || (0, 99.0)), Some(50.0));
        assert_eq!(h.gap("a", 700.0, clip, MARGIN, || (0, 99.0)), None, "within the margin above the view");
        assert_eq!(h.gap("a", 2100.0, clip, MARGIN, || (0, 99.0)), Some(50.0));
        assert_eq!(h.gap("a", 2100.0, clip, 600.0, || (0, 99.0)), None);
    }

    #[test]
    fn width_change_keeps_heights() {
        let mut h = Heights::default();
        assert!(h.begin(800.0));
        h.insert("a", 50.0);
        assert!(!h.begin(800.5));
        assert!(h.begin(700.0));
        assert_eq!(h.get("a"), Some(50.0));
        assert_eq!(h.laid, 0, "the counter restarts each frame");
    }

    #[test]
    fn an_edited_row_keeps_its_old_height_until_measured() {
        let mut h = Heights::default();
        h.insert("a", 80.0);
        h.remove("a");
        assert_eq!(h.height("a", || (0, 20.0)), 80.0);
        h.insert("a", 95.0);
        assert_eq!(h.height("a", || (0, 20.0)), 95.0);
        assert!(h.learned.is_empty(), "an old measurement is not a sample of the estimate");
    }

    #[test]
    fn anchor_reports_the_shift() {
        let mut a = Anchor::default();
        a.set("x", 100.0);
        assert_eq!(a.shift("x", 130.0), Some(30.0));
        let post = |id: &str| -> crate::api::Post { serde_json::from_value(serde_json::json!({"id": id, "user_id": "u", "channel_id": "c", "message": "x", "create_at": 1})).unwrap() };
        let (x, z) = (post("x"), post("z"));
        a.keep(&[&x, &z], |_| Some(50.0), &[]);
        assert_eq!((a.shift("z", 150.0), a.hold.as_deref()), (Some(0.0), Some("z")), "the oldest row changes, the next one holds");
        let reply = crate::api::Post { root_id: "r".into(), ..post("y") };
        a.set("x", 100.0);
        a.keep(&[&x, &reply, &z], |_| Some(50.0), &[post("r")]);
        assert_eq!(a.shift("z", 200.0), Some(0.0), "a reply that is about to leave the list is passed over");
        a.set("x", 100.0);
        assert_eq!(a.shift("y", 130.0), None);
    }
}
