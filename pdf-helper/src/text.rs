// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The words of a page and where they stand, for search and copying. The page is gone through a second time, drawing nothing and noting
//! the characters. What a character is, is what the file says; it need not be what it looks like.

use crate::pdf_proto::{Gap, WORD_BYTES, WORDS_MAX, Word};
use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::{BfString, WritingMode};
use hayro::hayro_interpret::{BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache, InterpreterSettings, SoftMask, TransformExt, interpret_page};
use hayro::hayro_syntax::page::Page;
use hayro::kurbo::{Affine, BezPath, Point, Rect, Vec2};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::time::{Duration, Instant};

/// Whatever of a page's text was found by then is what there is.
const TIME: Duration = Duration::from_secs(2);

/// The text of `page`, as far as it could be read: a page that breaks the renderer or takes too long still has what came before.
pub fn words<'a>(page: &'a Page<'a>, cache: &InterpreterCache<'a>) -> Vec<Word> {
    let (w, h) = page.render_dimensions();
    let mut found = Collector { size: Vec2::new(w.into(), h.into()), until: Instant::now() + TIME, words: vec![], word: None, gap: Gap::Line, next: None, run: None };
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let bounds = Rect::new(0.0, 0.0, w.into(), h.into());
        let mut context = Context::new(page.initial_transform(true).to_kurbo(), bounds, cache, page.xref(), InterpreterSettings::default());
        interpret_page(page, &mut context, &mut found);
    }));
    found.end_word(Gap::Line);
    found.words
}

struct Collector {
    /// Of the page, in points. (0, 0) is its upper left corner.
    size: Vec2,
    until: Instant,
    words: Vec<Word>,
    /// The word that is being read.
    word: Option<(Rect, String)>,
    /// What comes before the next word.
    gap: Gap,
    /// Where the next character of the same word would begin, and the way the line goes, one em long.
    next: Option<(Point, Vec2)>,
    /// Where the last run of characters began: some text is drawn twice in one place (filled, then its outline).
    run: Option<Point>,
}

impl Collector {
    fn end_word(&mut self, gap: Gap) {
        let mut gap = gap;
        if let Some((r, text)) = self.word.take() {
            let part = |v: f64, all: f64| (v / all * 65535.0).clamp(0.0, 65535.0) as u16;
            let page = Rect::new(0.0, 0.0, self.size.x, self.size.y);
            if self.words.len() < WORDS_MAX && r.x0 < page.x1 && r.y0 < page.y1 && r.x1 > 0.0 && r.y1 > 0.0 {
                let at = [part(r.x0, page.x1), part(r.y0, page.y1), part(r.x1, page.x1), part(r.y1, page.y1)];
                self.words.push(Word { gap: self.gap, at, text });
            } else {
                gap = gap.max(self.gap); // (what stands beside the page is not text of the page)
            }
            self.gap = gap;
        } else {
            self.gap = self.gap.max(gap);
        }
    }

    /// `at` takes the glyph, a thousand units to the em, to the page; `step` is how far it moves the next one.
    fn glyph(&mut self, text: &str, at: Affine, step: Vec2) {
        let begin = at * Point::ZERO;
        let (end, em) = (at * step.to_point(), (at * Point::new(0.0, 1000.0) - begin).hypot());
        let bounds = at.transform_rect_bbox(Rect::new(0.0, -200.0, step.x.max(500.0 * f64::from(step.x == 0.0)), 800.0));
        if !(begin.is_finite() && end.is_finite() && bounds.is_finite() && em.is_normal()) {
            return;
        }
        if let Some((due, way)) = self.next {
            let off = begin - due;
            let (along, across) = (off.dot(way) / em / em, off.cross(way).abs() / em / em);
            if across > 0.5 || along < -0.5 || !(along + across).is_finite() {
                self.end_word(Gap::Line);
            } else if along > 0.2 {
                self.end_word(Gap::Space);
            }
        }
        let way = end - begin;
        self.next = Some((end, if way.hypot() > 0.0 { way.normalize() * em } else { Vec2::new(em, 0.0) }));
        let shown: String = text.chars().filter(|c| !c.is_control()).take(8).collect(); // (a ligature is up to four)
        if shown.trim().is_empty() {
            return self.end_word(Gap::Space);
        }
        if self.word.as_ref().is_some_and(|(_, w)| w.len() + shown.len() > WORD_BYTES) {
            self.end_word(Gap::Nothing);
        }
        let (r, word) = self.word.get_or_insert_with(|| (bounds, String::new()));
        *r = r.union(bounds);
        word.push_str(&shown);
        if shown.chars().any(|c| matches!(c, '\u{2E80}'..='\u{D7FF}' | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3FFFF}')) {
            self.end_word(Gap::Nothing); // written without spaces: each character can be selected
        }
    }

    /// Ends the reading (`words` catches it).
    fn look_at_the_clock(&self) {
        if Instant::now() > self.until {
            resume_unwind(Box::new(()));
        }
    }
}

impl Device<'_> for Collector {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, '_>, props: DrawProps<'_>, _: &DrawMode) {
        self.look_at_the_clock();
        let begin = run.glyphs().first().map(|g| props.transform * g.transform() * Point::ZERO);
        if begin == self.run || self.words.len() >= WORDS_MAX {
            return;
        }
        self.run = begin;
        for g in run.glyphs() {
            let text = match g.as_unicode() {
                Some(BfString::Char(c)) => c.to_string(),
                Some(BfString::String(s)) => s,
                None => "\u{FFFD}".into(),
            };
            let wide = match &**g {
                Glyph::Outline(o) => o.advance_width(),
                Glyph::Type3(t) => t.advance_width(),
            };
            let step = if run.writing_mode() == WritingMode::Vertical { Vec2::new(0.0, -1000.0) } else { Vec2::new(wide.unwrap_or(500.0).into(), 0.0) };
            self.glyph(&text, props.transform * g.transform(), step);
        }
    }
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'_>, _: &DrawMode) {
        self.look_at_the_clock();
    }
    fn draw_image(&mut self, _: Image<'_, '_>, _: ImageDrawProps<'_>) {
        self.look_at_the_clock();
    }
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode, _: bool, _: bool) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}
