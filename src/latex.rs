// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! LaTeX formulas in messages: `latex` and `tex` code blocks, and `$...$` in text, when the user switches them on (off by default)
//! and the server allows them (`EnableLatex`, `EnableInlineLatex`), as in the web app. RaTeX parses and lays out; `draw` paints its list into a picture with the KaTeX fonts.
//!
//! The source is hostile input. Nothing in it can reach a file or the network: RaTeX has no such command (`\input` and
//! `\includegraphics` are errors, `\href` is only its text). The parser is a vendored copy with tighter limits (`vendor/ratex-parser`):
//! nesting, macros and laid-out nodes are bounded there, before anything is laid out; the source, the picture and the painting here. What is
//! over a limit, wrong or unknown stays on screen as its source. Nothing can interrupt the parser or the layout, so these limits are what
//! keeps them short; measured worst cases are in docs/decisions.md. Each formula is drawn on a thread of its own and kept.

use crate::{custom_emoji, markdown, settings};
use eframe::egui::{self, Color32, ColorImage, TextureHandle, Vec2};
use pulldown_cmark::{Event, Parser};
use ratex_types::{Color, DisplayItem, DisplayList, MathStyle, PathCommand};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{BuildHasher, RandomState};
use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use vello_cpu::kurbo::{Affine, BezPath, Rect, Shape, Stroke};

/// Longest source, in bytes.
const MAX_SOURCE: usize = 4_000;
/// Most glyphs, lines and shapes in one formula.
const MAX_ITEMS: usize = 5_000;
/// Largest picture, in pixels: a side, and all of it (8 MB).
const MAX_SIDE: f64 = 4_096.0;
const MAX_PIXELS: usize = 2_000_000;
/// Most pixels painted for one formula, counting those painted over again, and `EDGE` for each pixel along a shape's sides: the
/// rasterizer's memory grows with the length of the edges, so a tall thin shape is not cheap.
const MAX_PAINTED: f64 = 64e6;
const EDGE: f64 = 64.0;
/// A formula not painted this long after it was begun is given up, and one that took longer is not drawn again (see `guarded`).
const MAX_TIME: Duration = Duration::from_millis(500);
/// Kept formulas and their pixels (32 MB; each one still to be drawn counts as the largest picture). Only formulas that are off screen are
/// dropped for new ones; when those on screen fill it, further ones stay source.
const MAX_KEPT: usize = 256;
const MAX_KEPT_PIXELS: usize = 8_000_000;
/// Drawing threads in the whole app. One that never comes back keeps its place: after this many, formulas stay source.
const MAX_THREADS: usize = 2;
/// Most `$...$` in one message; one with more is shown as typed.
const MAX_INLINE: usize = 64;
/// KaTeX's size against the text around it.
const SCALE: f32 = 1.21;

/// What a formula's picture depends on.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    source: String,
    /// On its own in a block, not in a line of text.
    display: bool,
    /// Pixels per em.
    em: u32,
    color: Color32,
}

enum Slot {
    Waiting,
    Failed,
    Ready(TextureHandle),
}

#[derive(Default)]
struct State {
    blocks: bool,
    inline: bool,
    /// The formulas, and the frame each was last drawn in.
    kept: HashMap<Key, (Slot, u64)>,
    waiting: VecDeque<Key>,
    /// What the drawing thread draws, and since when (the thread ends when nothing waits).
    drawing: Option<(Key, Instant)>,
    /// The frame of the last `scrub`, until it is done.
    scrub: Option<u64>,
}

impl State {
    fn full(&self) -> bool {
        let pixels = |s: &Slot| match s {
            Slot::Ready(t) => t.resolution().iter().product(),
            Slot::Waiting => MAX_PIXELS,
            Slot::Failed => 0,
        };
        self.kept.len() >= MAX_KEPT || self.kept.values().map(|(s, _)| pixels(s)).sum::<usize>() + MAX_PIXELS > MAX_KEPT_PIXELS
    }
}

type Shared = Arc<Mutex<State>>;

/// The formulas of this sign-in. They live in egui's memory, so a server switch (which clears it) forgets them.
fn shared(ctx: &egui::Context) -> Shared {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Shared>(egui::Id::NULL.with("latex")).clone())
}

fn lock<T>(s: &Mutex<T>) -> MutexGuard<'_, T> {
    s.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the server allows; true when that is a change.
pub fn enable(ctx: &egui::Context, blocks: bool, inline: bool) -> bool {
    let s = shared(ctx);
    let mut s = lock(&s);
    let was = (s.blocks, s.inline);
    (s.blocks, s.inline) = (blocks, inline);
    was != (blocks, inline)
}

pub fn inline_on(ctx: &egui::Context) -> bool {
    settings::show_latex() && lock(&shared(ctx)).inline
}

/// A message was deleted, burned or changed: formulas that are not on screen any more are dropped, by `tick`. (Those that are stay as they
/// are, so deleting messages cannot make the formulas of others flicker.)
pub fn scrub(ctx: &egui::Context) {
    lock(&shared(ctx)).scrub = Some(ctx.cumulative_frame_nr());
    ctx.request_repaint();
}

/// Every frame, before the messages are drawn, and while the window is hidden (then nothing is on screen).
pub fn tick(ctx: &egui::Context, hidden: bool) {
    let (all, now) = (shared(ctx), ctx.cumulative_frame_nr());
    let mut s = lock(&all);
    let s = &mut *s;
    if let Some(since) = s.scrub {
        s.kept.retain(|_, (_, drawn)| !hidden && *drawn + 1 >= now);
        s.waiting.retain(|k| s.kept.contains_key(k));
        // what the message showed was last drawn in the frame before, or in that one
        if hidden || now > since + 1 { s.scrub = None } else { ctx.request_repaint() }
    }
    if let Some((key, _)) = s.drawing.take_if(|(_, begun)| begun.elapsed() > MAX_TIME) {
        // it may never come back (see `BAD`): the others do not wait for it
        if let Some((slot, _)) = s.kept.get_mut(&key) {
            *slot = Slot::Failed;
        }
    }
    if !settings::show_latex() {
        s.waiting.clear(); // switched off: nothing more is started
    }
    start(s, ctx, &all);
    if s.drawing.is_some() {
        ctx.request_repaint_after(MAX_TIME);
    }
}

/// At sign-out: message text must not linger. Off until the server says otherwise.
pub fn forget(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<Shared>(egui::Id::NULL.with("latex")));
}

/// `markdown::is_plain`, but a text that may hold a `$...$` formula is not.
pub fn is_plain(ctx: &egui::Context, text: &str) -> bool {
    markdown::is_plain(text) && !(text.contains('$') && text.len() <= markdown::MAX_RICH && inline_on(ctx))
}

/// The picture of a formula and its size in points, or None: not drawn yet, or it cannot be (show the source).
fn picture(ui: &egui::Ui, source: &str, display: bool) -> Option<(TextureHandle, Vec2)> {
    #[cfg(test)]
    CALLS.set(CALLS.get() + 1);
    if !settings::show_latex() || source.len() > MAX_SOURCE || source.trim().is_empty() {
        return None; // (the callers ask the switch too; this holds whatever draws a message later)
    }
    let (ctx, ppp) = (ui.ctx(), ui.ctx().pixels_per_point());
    let em = (egui::TextStyle::Body.resolve(ui.style()).size * SCALE * ppp).round() as u32;
    let key = Key { source: source.to_string(), display, em, color: ui.visuals().text_color() };
    let (all, now) = (shared(ctx), ctx.cumulative_frame_nr());
    let mut s = lock(&all);
    if let Some((slot, drawn)) = s.kept.get_mut(&key) {
        *drawn = now;
        let Slot::Ready(t) = slot else { return None };
        return Some((t.clone(), t.resolution_vec2() / ppp));
    }
    if s.full() {
        s.kept.retain(|_, (slot, drawn)| matches!(slot, Slot::Waiting) || *drawn + 2 >= now);
    }
    if s.full() || lock(&BAD.1).contains(&BAD.0.hash_one(source)) {
        return None; // (full: asked again in the next frame)
    }
    s.kept.insert(key.clone(), (Slot::Waiting, now));
    s.waiting.push_back(key);
    start(&mut s, ctx, &all);
    None
}

static THREADS: AtomicUsize = AtomicUsize::new(0);

/// Count one more drawing thread, unless there are `MAX_THREADS` already.
fn claim_thread() -> bool {
    let free = THREADS.fetch_add(1, Relaxed) < MAX_THREADS;
    if !free {
        THREADS.fetch_sub(1, Relaxed);
    }
    free
}

/// A thread for what waits, if there is none.
fn start(s: &mut State, ctx: &egui::Context, all: &Shared) {
    if s.drawing.is_some() || s.waiting.is_empty() || !claim_thread() {
        return; // (`tick` asks again)
    }
    let Some(key) = s.waiting.pop_front() else { return };
    let begun = Instant::now();
    s.drawing = Some((key.clone(), begun));
    let (ctx, all) = (ctx.clone(), all.clone());
    // the layout is recursive: far more stack than its nesting limit needs
    if std::thread::Builder::new().name("latex".into()).stack_size(16 << 20).spawn(move || draw_waiting(&ctx, &all, key, begun)).is_err() {
        s.drawing = None;
        THREADS.fetch_sub(1, Relaxed);
    }
}

fn draw_waiting(ctx: &egui::Context, all: &Shared, mut key: Key, mut begun: Instant) {
    loop {
        let slot = guarded(&key, render).map_or(Slot::Failed, |i| Slot::Ready(ctx.load_texture("latex", i, egui::TextureOptions::LINEAR)));
        let mut s = lock(all);
        if s.drawing.as_ref().is_none_or(|d| d.1 != begun) {
            break; // given up by `tick`, and another thread may have taken over
        }
        if let Some(kept) = s.kept.get_mut(&key) {
            kept.0 = slot;
        }
        begun = Instant::now();
        s.drawing = s.waiting.pop_front().map(|k| (k, begun));
        ctx.request_repaint();
        let Some((next, _)) = &s.drawing else { break };
        key = next.clone();
    }
    THREADS.fetch_sub(1, Relaxed);
}

/// Formulas that crashed, hung or were too slow (hashes with a random key, no text), for as long as the app runs: also after another
/// sign-in, where `State` is new.
// shortcut: not kept on the disk; if a formula ever ends the whole app, the switch in Settings is the way out
static BAD: LazyLock<(RandomState, Mutex<HashSet<u64>>)> = LazyLock::new(Default::default);

/// `draw`, once if it goes wrong: a bug in the layout must not cost more than this formula.
fn guarded(key: &Key, draw: impl Fn(&Key) -> Option<ColorImage>) -> Option<ColorImage> {
    let (hash, started) = (BAD.0.hash_one(key.source.as_str()), Instant::now());
    lock(&BAD.1).insert(hash); // before the work: one that never comes back is not started again either
    let image = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| draw(key)));
    if image.is_ok() && started.elapsed() < MAX_TIME {
        lock(&BAD.1).remove(&hash);
    }
    image.ok().flatten()
}

fn render(key: &Key) -> Option<ColorImage> {
    let deadline = Instant::now() + MAX_TIME;
    draw(&lay_out(key)?, f64::from(key.em), key.display, deadline)
}

fn lay_out(key: &Key) -> Option<DisplayList> {
    let [r, g, b, a] = key.color.to_srgba_unmultiplied().map(|c| f32::from(c) / 255.0);
    let options = ratex_layout::LayoutOptions { style: if key.display { MathStyle::Display } else { MathStyle::Text }, color: Color::new(r, g, b, a), ..Default::default() };
    let laid_out = ratex_layout::layout(&ratex_parser::parse(&key.source).ok()?, &options);
    ratex_layout::validate_layout(&laid_out).ok()?; // (a dashed line of any length is one node)
    Some(ratex_layout::to_display_list(&laid_out))
}

/// Paints a laid-out formula, `em` pixels to the em. None: too big, or it needs a character the KaTeX fonts do not have.
fn draw(list: &DisplayList, em: f64, display: bool, deadline: Instant) -> Option<ColorImage> {
    let pad = (em * 0.1).ceil(); // slanted letters lean out of their box
    // A line of text is aligned at its bottom: there the picture ends as far below the baseline as the text does, with nothing added.
    // shortcut: a formula taller than the line (a fraction) sits a few points off the words beside it; the viewer has no baseline to align to
    let (depth, top) = if display { (list.depth, pad) } else { (list.depth.max(0.2), 0.0) };
    let (w, h) = ((list.width * em + 2.0 * pad).ceil(), ((list.height + depth) * em + 2.0 * top).ceil());
    let fits = |side: f64| (1.0..=MAX_SIDE).contains(&side); // (not for NaN)
    if !fits(w) || !fits(h) || (w * h) as usize > MAX_PIXELS || list.items.len() > MAX_ITEMS {
        return None;
    }
    let (w, h) = (w as u16, h as u16);
    let mut ctx = vello_cpu::RenderContext::new_with(w, h, vello_cpu::RenderSettings { num_threads: 0, ..Default::default() });
    let mut painted = 0.0;
    let mut paint = |mut path: BezPath, color: &Color, to: Affine, even_odd: bool| {
        path.apply_affine(to);
        let b = path.bounding_box();
        let shown = b.intersect(Rect::new(0.0, 0.0, w.into(), h.into()));
        painted += shown.area() + EDGE * (shown.width() + shown.height());
        if !b.is_finite() || b.width().max(b.height()) > MAX_SIDE || painted > MAX_PAINTED || Instant::now() > deadline {
            return None;
        }
        // nothing outside the picture reaches the rasterizer
        if shown.area() > 0.0 {
            ctx.set_fill_rule(if even_odd { vello_cpu::peniko::Fill::EvenOdd } else { vello_cpu::peniko::Fill::NonZero });
            ctx.set_paint(vello_cpu::color::AlphaColor::<vello_cpu::color::Srgb>::new([color.r, color.g, color.b, color.a].map(|c| c.clamp(0.0, 1.0))));
            ctx.fill_path(&path);
        }
        Some(())
    };
    let place = |x: f64, y: f64, scale: f64| Affine::translate((x * em + pad, y * em + top)) * Affine::scale(scale);
    let mut fonts = HashMap::new();
    for item in &list.items {
        match item {
            DisplayItem::GlyphPath { x, y, scale, font, char_code, color } => {
                let id = ratex_font::FontId::parse(font)?;
                let face = match fonts.entry(id) {
                    std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                    std::collections::hash_map::Entry::Vacant(e) => e.insert(Face::load(font)?),
                };
                let path = face.outline(ratex_font::katex_ttf_glyph_char(id, *char_code))?;
                paint(path, color, place(*x, *y, scale * em) * Affine::scale_non_uniform(1.0, -1.0), false)?;
            }
            DisplayItem::Line { x, y, width, thickness, color, dashed } => {
                let t = (thickness * em).max(1.0) / em;
                let line = Rect::new(0.0, -t / 2.0, *width, t / 2.0);
                // shortcut: a dashed line is drawn solid but fainter; draw the dashes if someone misses them
                let color = if *dashed { &Color { a: color.a * 0.5, ..*color } } else { color };
                paint(line.to_path(0.1), color, place(*x, *y, em), false)?;
            }
            DisplayItem::Rect { x, y, width, height, color } => paint(Rect::new(0.0, 0.0, *width, *height).to_path(0.1), color, place(*x, *y, em), false)?,
            DisplayItem::Path { x, y, commands, fill, color } => {
                if *fill {
                    // each part alone: the parts of a stretched arrow overlap and would cancel out
                    for part in commands.chunk_by(|_, next| !matches!(next, PathCommand::MoveTo { .. })) {
                        paint(bez(part), color, place(*x, *y, em), true)?;
                    }
                } else {
                    let outline = vello_cpu::kurbo::stroke(bez(commands), &Stroke::new(0.05), &Default::default(), 0.01);
                    paint(outline, color, place(*x, *y, em), false)?;
                }
            }
        }
    }
    ctx.flush();
    let mut out = vello_cpu::Pixmap::new(w, h);
    ctx.render(&mut out, &mut vello_cpu::Resources::new());
    let pixels = out.data_as_u8_slice().as_chunks().0.iter().map(|&[r, g, b, a]| Color32::from_rgba_premultiplied(r, g, b, a)).collect();
    Some(ColorImage::new([w.into(), h.into()], pixels))
}

fn bez(commands: &[PathCommand]) -> BezPath {
    let mut p = BezPath::new();
    for c in commands {
        match *c {
            PathCommand::MoveTo { x, y } => p.move_to((x, y)),
            _ if p.elements().is_empty() => {} // (kurbo panics on a path that starts otherwise)
            PathCommand::LineTo { x, y } => p.line_to((x, y)),
            PathCommand::CubicTo { x1, y1, x2, y2, x, y } => p.curve_to((x1, y1), (x2, y2), (x, y)),
            PathCommand::QuadTo { x1, y1, x, y } => p.quad_to((x1, y1), (x, y)),
            PathCommand::Close => p.close_path(),
        }
    }
    p
}

/// One of the KaTeX fonts, and the outlines used so far (1 em = 1).
struct Face {
    font: skrifa::FontRef<'static>,
    outlines: HashMap<char, BezPath>,
}

impl Face {
    fn load(name: &str) -> Option<Face> {
        let std::borrow::Cow::Borrowed(bytes) = ratex_katex_fonts::ttf_bytes(&format!("KaTeX_{name}.ttf"))? else { return None };
        Some(Face { font: skrifa::FontRef::new(bytes).ok()?, outlines: HashMap::new() })
    }

    fn outline(&mut self, c: char) -> Option<BezPath> {
        use skrifa::MetadataProvider;
        if let Some(p) = self.outlines.get(&c) {
            return Some(p.clone());
        }
        let mut pen = Pen(BezPath::new());
        let settings = skrifa::outline::DrawSettings::unhinted(skrifa::instance::Size::new(1.0), skrifa::instance::LocationRef::default());
        self.font.outline_glyphs().get(self.font.charmap().map(c)?)?.draw(settings, &mut pen).ok()?;
        self.outlines.insert(c, pen.0.clone());
        Some(pen.0)
    }
}

struct Pen(BezPath);

impl skrifa::outline::OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to((x, y));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to((x, y));
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.0.quad_to((cx, cy), (x, y));
    }
    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        self.0.curve_to((ax, ay), (bx, by), (x, y));
    }
    fn close(&mut self) {
        self.0.close_path();
    }
}

fn is_latex(lang: &str) -> bool {
    lang.eq_ignore_ascii_case("latex") || lang.eq_ignore_ascii_case("tex")
}

/// Draws a `latex` or `tex` code block as its formula, with the copy button for its source (the Markdown viewer's `BLOCK` hook). False: the
/// viewer draws the block as code.
pub fn block(ui: &mut egui::Ui, lang: &str, code: &str, width: f32) -> bool {
    if !is_latex(lang) || !settings::show_latex() || !lock(&shared(ui.ctx())).blocks {
        return false;
    }
    let source = code.trim_end();
    let Some((texture, size)) = picture(ui, source, true) else { return false };
    const MARGIN: f32 = 6.0;
    const BUTTON: f32 = 30.0;
    let look = ui.visuals();
    let frame = egui::Frame::new().inner_margin(MARGIN).fill(look.extreme_bg_color).stroke(look.widgets.noninteractive.bg_stroke).corner_radius(look.widgets.noninteractive.corner_radius);
    let id = ui.next_auto_id();
    // (a scope: the button must not count as the next thing in the line)
    ui.scope(|ui| {
        let shown = frame.show(ui, |ui| {
            let inner = (width - 2.0 * MARGIN - 2.0).max(BUTTON * 2.0);
            ui.set_width(inner);
            egui::ScrollArea::horizontal().id_salt(id).max_width(inner - BUTTON).show(ui, |ui| ui.add(egui::Image::new((texture.id(), size)).fit_to_exact_size(size).alt_text(source)));
        });
        if egui_commonmark_backend::elements::copy_button(ui, shown.response.rect, id) {
            ui.copy_text(source.to_string());
        }
    });
    true
}

/// The image address of the formula `spot` (`$...$`, from `prepare`), once drawn.
pub fn uri(ui: &egui::Ui, spot: &str) -> Option<String> {
    let source = spot.strip_prefix('$')?.strip_suffix('$')?;
    picture(ui, source, false).map(|(t, size)| custom_emoji::sized_uri(&t, size.x, size.y))
}

/// `source` as the alt text of an image: every character that could mean something in Markdown is escaped.
pub fn escaped(source: &str) -> String {
    source.chars().flat_map(|c| c.is_ascii_punctuation().then_some('\\').into_iter().chain([c])).collect()
}

/// A message ready for the viewer, and the `$...$` in it that are formulas (they read as inline code until they are replaced, see
/// `markdown::pictured`).
pub type Prepared = (String, Vec<(Range<usize>, String)>);

/// `markdown::prepare`, with the `$...$` of `text` found when the server has them on.
pub fn prepare(ctx: &egui::Context, text: &str, known: &markdown::Known) -> Prepared {
    let formulas = if text.contains('$') && inline_on(ctx) { with_formulas(text, known) } else { None };
    formulas.unwrap_or_else(|| (markdown::prepare(text, known), vec![]))
}

/// Each `$...$` becomes inline code before the other steps, so none of them touches what is inside. None: there is none, or the text would
/// not parse the way it was read (all of it is then shown as typed).
fn with_formulas(text: &str, known: &markdown::Known) -> Option<Prepared> {
    #[cfg(test)]
    CALLS.set(CALLS.get() + 1);
    let text = crate::text::clean(text).replace("\r\n", "\n").replace('\r', "\n");
    let found = dollars(&text);
    if found.is_empty() || found.len() > MAX_INLINE {
        return None;
    }
    let (mut coded, mut pos, mut mine) = (String::with_capacity(text.len() + found.len() * 2), 0, vec![]);
    for r in found {
        coded.push_str(&text[pos..r.start]);
        let longest = text[r.clone()].split(|c| c != '`').map(str::len).max().unwrap_or(0);
        let (fence, start) = ("`".repeat(longest + 1), coded.len());
        coded.extend([&fence, &text[r.clone()], &fence]);
        mine.push(start..coded.len());
        pos = r.end;
    }
    coded.push_str(&text[pos..]);
    let codes = |t: &str| -> Vec<(Range<usize>, String)> { Parser::new_ext(t, markdown::opts()).into_offset_iter().filter_map(|(e, r)| if let Event::Code(c) = e { Some((r, c.into_string())) } else { None }).collect() };
    let before = codes(&coded);
    let out = markdown::prepare(&coded, known);
    let after = codes(&out);
    let is_mine = |r: &Range<usize>| mine.binary_search_by_key(&r.start, |m| m.start).is_ok_and(|i| mine[i] == *r);
    let same = before.len() == after.len() && before.iter().zip(&after).all(|(b, a)| b.1 == a.1) && before.iter().filter(|(r, _)| is_mine(r)).count() == mine.len();
    same.then(|| (out, before.iter().zip(after).filter(|(b, _)| is_mine(&b.0)).map(|(_, a)| a).collect()))
}

/// The `$...$` of `text` by the web app's rule (its `marked`: `^\$([^\$\n]+)\$(?!\w)`, not right after a letter, digit or `_`), so prices are
/// left alone. Not in code, links, HTML or web addresses, nor after a backslash.
fn dollars(text: &str) -> Vec<Range<usize>> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let skip = markdown::protected(text);
    let mut chunk = (0, usize::MAX);
    let mut plain = |i: usize| {
        if i >= chunk.0 {
            chunk = markdown::address_chunk(text, i);
        }
        // (sorted, but nested ones overlap)
        i < chunk.1 && !skip.iter().take_while(|r| r.start <= i).any(|r| r.contains(&i))
    };
    let signs: Vec<(usize, bool)> = text.match_indices('$').map(|(i, _)| (i, plain(i))).collect();
    let (mut found, mut n) = (vec![], 0);
    while let [(open, a), (close, b), ..] = signs[n..] {
        let before = text[..open].chars().next_back();
        let math = a && b && !before.is_some_and(|c| word(c) || c == '\\') && close > open + 1 && !text[open..close].contains('\n') && !text[close + 1..].starts_with(word);
        if math {
            found.push(open..close + 1);
        }
        n += if math { 2 } else { 1 };
    }
    found
}

// For the tests here and elsewhere: the calls of the two functions that everything else here is reached through.
#[cfg(test)]
thread_local! {
    pub static CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Keeps a formula that is not on screen.
#[cfg(test)]
pub fn keep_secret(ctx: &egui::Context) {
    lock(&shared(ctx)).kept.insert(Key { source: "secret".into(), display: true, em: 1, color: Color32::RED }, (Slot::Failed, 0));
}

#[cfg(test)]
pub fn has_secret(ctx: &egui::Context) -> bool {
    lock(&shared(ctx)).kept.keys().any(|k| k.source == "secret")
}

/// Whether `act` has the formulas that are not on screen dropped.
#[cfg(test)]
pub fn scrubbed_by(ctx: &egui::Context, act: impl FnOnce()) -> bool {
    keep_secret(ctx);
    tick(ctx, true);
    keep_secret(ctx);
    act();
    tick(ctx, true);
    !has_secret(ctx)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DARK: Color32 = Color32::from_rgb(220, 220, 225);

    fn key(source: &str) -> Key {
        Key { source: source.into(), display: true, em: 34, color: DARK }
    }

    fn inked(i: &ColorImage) -> usize {
        i.pixels().iter().filter(|p| p.a() > 0).count()
    }

    /// Formulas that nest, expand, repeat or grow as far as they can.
    fn hostile() -> Vec<(&'static str, String)> {
        let fill = |piece: &str| piece.repeat(MAX_SOURCE / piece.len());
        let nest = |open: &str, close: &str, n: usize| format!("{}x{}", open.repeat(n), close.repeat(n));
        vec![
            ("letters", fill("x")),
            ("boxes", fill(r"\boxed{x}")),
            ("fractions", fill(r"\frac{a}{b}")),
            ("roots", fill(r"\sqrt x")),
            ("table", format!(r"\begin{{matrix}}{}\end{{matrix}}", fill(r"&\\").get(..3000).unwrap())),
            ("grid", format!(r"\begin{{matrix}}{}\end{{matrix}}", (r"\cong&".repeat(12) + r"\\").repeat(52))),
            ("frames", format!(r"\begin{{matrix}}{}\end{{matrix}}", (r"\boxed{\hat x}&".repeat(8) + r"\\").repeat(29))),
            ("colours", format!("{}{}", r"\colorbox{red}{\rule{30em}{30em}}\kern-31em".repeat(80), "x")),
            ("wide arrows", r"\xrightarrow{\rule{90em}{1em}}\\".repeat(40)),
            ("dashes", dashes()),
            ("bold", format!("{}{}{}", r"\pmb{".repeat(15), "x".repeat(500), "}".repeat(15))),
            ("doubling", format!(r"\def\a{{xx}}{}\z", ('b'..='z').map(|c| format!(r"\def\{c}{{\{p}\{p}}}", p = (c as u8 - 1) as char)).collect::<String>())),
            ("loop", r"\def\a{\a\a}\a".into()),
            ("deep groups", nest("{", "}", 1900)),
            ("deep fractions", nest(r"\frac{", "}{y}", 390)),
            ("deep roots", nest(r"\sqrt{", "}", 500)),
            ("deep left", nest(r"\left(", r"\right)", 250)),
            ("deep powers", nest("x^{", "}", 900)),
            ("open groups", fill("{")),
            ("huge rule", r"\rule{99999em}{99999em}".into()),
            ("endless number", format!(r"\rule{{{}em}}{{1em}}", "9".repeat(400))),
            ("far away", r"\raisebox{1e9em}{x}\hspace{-99999em}x\kern{99999999em}".into()),
            ("not a number", r"\color[rgb]{nan,inf,-1}x".into()),
            // the number of columns drove a loop: 26 GB, or the end of the app
            ("columns", r"\begin{alignat}{99999999}x\end{alignat}".into()),
            ("more columns", r"\begin{alignat}{9999999999}x\end{alignat}".into()),
            ("columns that overflow", r"\begin{alignat}{9223372036854775808}x\end{alignat}".into()),
            ("columns *", r"\begin{alignat*}{3000000}x\end{alignat*}".into()),
            ("columns, unclosed", r"\begin{alignat}{3000000}x".into()),
            ("columns, name from a macro", r"\def\q{gnat}\begin{ali\q}{3000000}x\end{alignat}".into()),
            ("columns, begin renamed", r"\let\b\begin\b{alignat}{3000000}x\end{alignat}".into()),
            ("columns, digits from macros", r"\def\n{000}\begin{alignat}{3\n\n}x\end{alignat}".into()),
            ("columns, in a macro", r"\def\b#1{\begin{#1}}\b{alignedat}{3000000}x\end{alignedat}".into()),
            ("columns, often", r"\begin{alignat}{100}x\end{alignat}".repeat(110)),
            // long paths: 1.3 GB
            ("braces", many(r"\overbrace x", 269, 80)),
            ("braces below", many(r"\underbrace x", 200, 80)),
            ("long arrows", many(r"\xrightarrow x", 200, 80)),
            ("long arrows 2", many(r"\xtofrom x", 200, 80)),
            ("arrows above", many(r"\overleftrightarrow x", 142, 3)),
            ("arrows below", many(r"\underleftrightarrow x", 60, 3)),
            ("wide hats", many(r"\widehat{xx}", 200, 30)),
            ("bold copies", many(r"\pmb x", 300, 30)),
            // more than 10 s, or without an end
            ("digits", format!(r"\kern{}em", "9".repeat(3900))),
            ("digits from macros", format!(r"\def\a{{{}}}\kern{}em", "9".repeat(1000), r"\a".repeat(90))),
            ("diagrams in diagrams", nested(25, r"\begin{CD}A@>\@>>B\end{CD}")),
            ("fewer diagrams", nested(14, r"\begin{CD}A@>\@>>B\end{CD}")),
            ("diagrams, vertical", nested(25, r"\begin{CD}A\\@V\@V\@V\\B\end{CD}")),
            ("middle", r"\left(\middle|".repeat(31) + "x" + &r"\right)".repeat(31)),
            ("ligatures", format!(r"\def\a{{{}}}\text{{{}}}", "-".repeat(2000), r"\a".repeat(40))),
            ("small raised letters", format!(r"\def\a{{{}}}x{}", "\u{b2}".repeat(1000), r"\a".repeat(30))),
            ("long arguments", format!(r"\def\a#1{{\b{{#1x}}}}\def\b#1{{\a{{#1x}}}}\a{{{}}}", "x".repeat(3000))),
            ("layers", format!(r"\color{{#ff000080}}\def\b{{\rule{{40em}}{{40em}}\kern-40em}}{}", r"\b".repeat(430))),
            // tall and thin: no area, but 947 MB in the rasterizer
            ("tall bars", nest_in(r"\pmb{", "}", 10, r"\left|\rule{0em}{58em}\middle|\!\!\!\right|")),
            ("tall bars, drawn", nest_in(r"\pmb{", "}", 10, r"\left|\rule{0em}{50em}\middle|\!\!\!\right|")),
            ("tall brackets", nest_in(r"\pmb{", "}", 11, r"\left[\rule{0em}{110em}\right]")),
            ("thin rules", nest_in(r"\pmb{", "}", 9, &r"\rule{.1em}{58em}\!".repeat(3))),
            // copied or written out again for every level: up to 526 ms and 151 MB
            ("middles", inside(r"\left(\middle|", r"\right)", 30)),
            ("middles in groups", inside(r"\left({\middle|}", r"\right)", 30)),
            ("middles in fractions", inside(r"\left(\frac{\middle|}{}", r"\right)", 30)),
            ("long links", format!(r"\def\u{{\href{{\verb|{}|}}{{}}}}\def\v{{{}}}{}", "x".repeat(900), r"\u".repeat(20), nest_in(r"\left(\middle|", r"\right)", 30, &r"\v".repeat(13)))),
            ("texts in texts", inside(r"\text{", "}", 30)),
            ("styles in styles", inside(r"\htmlStyle{font-weight:bold}{", "}", 30)),
            ("proofs in proofs", inside(r"\begin{prooftree}\AxiomC{", r"\end{prooftree}", 30).replace(r"\end", r"}\end")),
            ("empty arrays", empty_arrays(r"\text{", "}", 29, 32)),
            ("empty arrays, slow", empty_arrays(r"{\textcolor{red}{", r"\over x}}", 15, 34)),
            ("tall braces", nest_in(r"\pmb{", "}", 6, r"\left\{\begin{matrix}\\[45em]\\\end{matrix}\middle\{\!\!\!\right\}")),
            ("bars in bold", format!(r"\def\b{{{}}}\pmb{{{}}}", r"\Bigg\|".repeat(240), r"\b ".repeat(16))),
            ("accents on accents", format!(r"\def\b{{{}}}{}", format!("a{}", "\u{301}".repeat(30)).repeat(28), r"\b ".repeat(300))),
            ("overs", format!(r"\def\b{{{}}}{}", "a\u{301}\u{301}\u{301}\u{301}".repeat(160), nest_in("{", r"\over x}", 30, &r"\b ".repeat(56)))),
        ]
    }

    fn nest_in(open: &str, close: &str, n: usize, body: &str) -> String {
        format!("{}{body}{}", open.repeat(n), close.repeat(n))
    }

    /// 200 columns for 35 bytes, `10 * m` times inside n levels.
    fn empty_arrays(open: &str, close: &str, n: usize, m: usize) -> String {
        format!(r"\def\b{{{}}}{}", r"\begin{alignat*}{100}\end{alignat*}".repeat(10), nest_in(open, close, n, &r"\b ".repeat(m)))
    }

    /// 7000 letters inside n levels.
    fn inside(open: &str, close: &str, n: usize) -> String {
        format!(r"\def\b{{{}}}{}", "y".repeat(1000), nest_in(open, close, n, &r"\b ".repeat(7)))
    }

    /// Dashed rules of about a million dashes.
    fn dashes() -> String {
        format!(r"\begin{{array}}{{{}}}{}\\[900em]y\end{{array}}", ":c".repeat(400), "&".repeat(399))
    }

    /// `piece` n times in a macro that is used m times.
    fn many(piece: &str, n: usize, m: usize) -> String {
        format!(r"\def\b{{[{}]}}{}", piece.repeat(n), r"\b ".repeat(m))
    }

    /// Each of n macros is `body` with the next one in the places marked `\@`.
    fn nested(n: usize, body: &str) -> String {
        ('a'..='y').skip(25 - n).map(|c| format!(r"\def\{c}{{{}}}", body.replace(r"\@", &format!(r"\{}", (c as u8 + 1) as char)))).collect::<String>() + &format!(r"\def\z{{x}}\{}", (b'z' - n as u8) as char)
    }

    #[test]
    fn formulas_are_drawn() {
        for s in [r"E = mc^2", r"\frac{-b \pm \sqrt{b^2-4ac}}{2a}", r"\int_0^\infty e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2}", r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}", r"\left\{\begin{aligned} x &= 1 \\ y &= 2 \end{aligned}\right.", r"\overbrace{a+b}^{n} \xrightarrow{f} \hat{x} \in \mathbb{R}", r"\text{if } \mathcal{L} \mathfrak{g}"] {
            let i = render(&key(s)).unwrap_or_else(|| panic!("{s}"));
            assert!(inked(&i) > 50, "{s}");
        }
        // the text colour, and the formula's own
        let has = |s: &str, c: Color32| render(&key(s)).unwrap().pixels().contains(&c);
        assert!(has(r"\rule{1em}{1em}", DARK) && has(r"\color{red}\rule{1em}{1em}", Color32::from_rgb(255, 0, 0)));
    }

    #[test]
    fn nothing_is_loaded_or_opened_and_what_is_unknown_stays_source() {
        for s in [r"\input{/etc/passwd}", r"\include{x}", r"\includegraphics{https://evil.example/x.png}", r"\openin1=x", r"\write18{ls}", r"\frac{1", r"\nosuchcommand", "}", r"\text{漢字}"] {
            assert!(render(&key(s)).is_none(), "{s}");
        }
        // a link is only its text, in the colour of a link: a picture, nothing to click
        assert!(inked(&render(&key(r"\href{https://evil.example}{x}")).unwrap()) > 0);
    }

    #[test]
    fn hostile_formulas_end_soon_without_a_panic() {
        // (on a thread like the real one: a deep recursion would end the whole process)
        std::thread::Builder::new().stack_size(16 << 20).spawn(|| {
            for (name, s) in hostile() {
                assert!(s.len() <= MAX_SOURCE, "{name}: {}", s.len());
                let t = Instant::now();
                if let Some(i) = render(&key(&s)) {
                    assert!(i.pixels().len() <= MAX_PIXELS && i.resolution().iter().all(|n| *n as f64 <= MAX_SIDE), "{name}");
                }
                assert!(t.elapsed() < Duration::from_secs(5), "{name}: {:?}", t.elapsed()); // (a debug build on a busy machine)
            }
            // pieces in random order
            let pieces = [r"\frac", "{", "}", "x", "^", "_", "&", r"\\", r"\left(", r"\right)", r"\begin{matrix}", r"\end{matrix}", r"\sqrt", "[", "]", r"\def\a", r"\a", "#1", r"\color{red}", r"\hat", r"\text{é", r"\xrightarrow", r"\rule{1em}{-3em}", r"\kern-9em", "%", "$", "~", "\u{301}", "😀"];
            let mut seed = 7u64;
            let mut next = || {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (seed >> 33) as usize
            };
            for _ in 0..3000 {
                let s: String = (0..next() % 14).map(|_| pieces[next() % pieces.len()]).collect();
                render(&key(&s));
            }
        }).unwrap().join().unwrap();
    }

    /// `n` squares of `side` ems on top of each other, in a picture of 1 em.
    fn squares(n: usize, side: f64) -> DisplayList {
        let color = Color { r: 1.0, g: 0.0, b: 0.0, a: 0.5 };
        DisplayList { items: vec![DisplayItem::Rect { x: 0.0, y: 0.0, width: side, height: side, color }; n], width: 1.0, height: 1.0, depth: 0.0 }
    }

    #[test]
    fn each_drawing_limit_holds() {
        let later = || Instant::now() + Duration::from_secs(60);
        assert!(draw(&squares(MAX_ITEMS, 0.1), 34.0, true, later()).is_some());
        assert!(draw(&squares(MAX_ITEMS + 1, 0.1), 34.0, true, later()).is_none(), "shapes");
        assert!(draw(&squares(10, 1.0), 1000.0, true, later()).is_some());
        assert!(draw(&squares(70, 1.0), 1000.0, true, later()).is_none(), "painted pixels");
        let shapes = |n: usize, width: f64, height: f64| {
            let mut l = squares(n, 1.0);
            l.items.iter_mut().for_each(|i| if let DisplayItem::Rect { width: w, height: h, .. } = i { (*w, *h) = (width, height) });
            DisplayList { height: 100.0, ..l }
        };
        assert!(draw(&shapes(200, 0.01, 100.0), 34.0, true, later()).is_some());
        assert!(draw(&shapes(400, 0.01, 100.0), 34.0, true, later()).is_none(), "length of the edges");
        assert!(draw(&shapes(1, 1.0, 121.0), 34.0, true, later()).is_none(), "one shape");
        assert!(draw(&squares(1, 1.0), 34.0, true, Instant::now() - Duration::from_millis(1)).is_none(), "time");
        // little for the parser: refused before its list is made
        assert!(ratex_parser::parse(&dashes()).is_ok() && lay_out(&key(&dashes())).is_none());
        // the parser's own: one more than allowed of each
        for (fits, over) in [(r"\begin{alignat}{100}x\end{alignat}".to_string(), r"\begin{alignat}{101}x\end{alignat}".to_string()), (format!(r"\kern{}1em", "0".repeat(61)), format!(r"\kern{}1em", "0".repeat(64)))] {
            assert!(ratex_parser::parse(&fits).is_ok() && ratex_parser::parse(&over).is_err(), "{over}");
        }
        assert!(ratex_parser::parse(&many("x ", 500, 9)).is_ok());
        assert!(ratex_parser::parse("a\u{301}\u{301}\u{301}\u{301}").is_ok() && ratex_parser::parse("a\u{301}\u{301}\u{301}\u{301}\u{301}").is_err());
        // (empty arrays have no columns, whatever they ask for)
        assert!(ratex_parser::parse(&empty_arrays("{", "}", 1, 10)).is_ok());
        // (ordinary nesting passes)
        assert!(ratex_parser::parse(&nest_in(r"\left(a\middle|\frac{b}{", r"}\right)", 7, "x+y")).is_ok());
        let name = "Z".repeat(1200);
        let long_link = |n: usize| format!(r"\def\u{{\href{{\verb|{}|}}{{}}}}{}", "x".repeat(2000), r"\u ".repeat(n));
        assert!(ratex_parser::parse(&long_link(100)).is_ok());
        for (what, over) in [
            ("text of macros", format!(r"\let\{name}\relax\def\b{{\{name}}}{}", r"\b ".repeat(450))),
            ("wide accents", many(r"\widehat x", 100, 3)),
            ("wide accents below", many(r"\utilde x", 100, 3)),
            ("long links", long_link(140)),
            ("long styles", format!(r"\def\u{{\htmlStyle{{\verb|{}|}}{{}}}}{}", "x".repeat(2000), r"\u ".repeat(140))),
            ("middles", format!(r"\def\b{{{}}}{}", "y".repeat(100), nest_in(r"\left({\middle|}", r"\right)", 8, r"\b"))),
            ("levels", format!(r"\def\b{{{}}}{}", "y".repeat(1000), nest_in(r"\text{", "}", 20, r"\b\b"))),
            ("levels of proofs", format!(r"\def\b{{{}}}{}", "y".repeat(1000), nest_in(r"\begin{prooftree}\AxiomC{", r"}\end{prooftree}", 20, r"\b\b"))),
            ("columns", format!(r"\def\b{{\begin{{array}}{{{}}}\end{{array}}}}{}", "c".repeat(900), r"\b ".repeat(10))),
            ("middles in proofs", format!(r"\def\b{{{}}}{}", "y".repeat(100), nest_in(r"\left(", r"\right)", 7, r"\begin{prooftree}\AxiomC{\left(\middle|\b\right)}\end{prooftree}"))),
            ("nodes", many("x", 1000, 9)), ("long paths", many(r"\overbrace x", 40, 10)), ("macro output", many("x ", 500, 14)), ("diagrams in diagrams", nested(14, r"\begin{CD}A@>\@>>B\end{CD}")),
        ] {
            let e = ratex_parser::parse(&over).expect_err(what).to_string();
            assert!(e.contains("resource limit"), "{what}: {e}");
        }
    }

    #[test]
    fn a_formula_that_crashes_or_hangs_is_never_begun_again() {
        let ctx = ctx_with(true, true);
        let asked = |s: &str| {
            frame(&ctx, |ui| picture(ui, s, true));
            !lock(&shared(&ctx)).kept.is_empty()
        };
        let image = || Some(ColorImage::filled([1, 1], DARK));
        assert!(guarded(&key("crash"), |_| panic!("a bug in the layout")).is_none());
        assert!(guarded(&key("slow"), |_| { std::thread::sleep(MAX_TIME); image() }).is_some());
        assert!(guarded(&key("fine"), |_| image()).is_some() && guarded(&key("wrong"), |_| None).is_none());
        // one that never ends counts from the start
        guarded(&key("hangs"), |k| { assert!(lock(&BAD.1).contains(&BAD.0.hash_one(k.source.as_str()))); None });
        for (s, begun) in [("crash", false), ("slow", false), ("fine", true), ("wrong", true)] {
            assert_eq!(asked(s), begun, "{s}");
            forget(&ctx); // another sign-in
            enable(&ctx, true, true);
        }
    }

    /// RaTeX's own bug (`\href` around something of negative width): it costs this formula, not the thread or the app.
    #[test]
    fn a_panic_in_the_layout_leaves_the_source_and_the_next_formula_is_drawn() {
        let ctx = ctx_with(true, true);
        let mut drawn = (true, false);
        settle(&ctx, |ui| drawn = (picture(ui, r"\href{a}{y\kern-9em}", true).is_some(), picture(ui, "y^7", true).is_some()));
        assert_eq!(drawn, (false, true));
    }

    #[test]
    fn a_formula_that_never_ends_does_not_stop_the_others() {
        let ctx = ctx_with(true, true);
        let long_ago = Instant::now() - 2 * MAX_TIME;
        let all = shared(&ctx);
        {
            let mut s = lock(&all);
            s.kept.insert(key("endless"), (Slot::Waiting, 0));
            s.drawing = Some((key("endless"), long_ago));
        }
        let mut drawn = false;
        settle(&ctx, |ui| drawn = picture(ui, "y^8", true).is_some());
        assert!(drawn && matches!(lock(&all).kept[&key("endless")].0, Slot::Failed));
        // it comes back after all: nothing it made is used, and it ends
        lock(&all).kept.insert(key("late"), (Slot::Failed, 0));
        lock(&all).drawing = Some((key("another"), Instant::now()));
        THREADS.fetch_add(1, Relaxed);
        draw_waiting(&ctx, &all, key("late"), long_ago);
        assert!(matches!(lock(&all).kept[&key("late")].0, Slot::Failed));
        lock(&all).drawing = None;
        // with all threads gone that way, formulas stay source (tests beside this one wait)
        THREADS.fetch_add(MAX_THREADS, Relaxed);
        for _ in 0..3 {
            assert!(frame(&ctx, |ui| picture(ui, "y^9", true)).is_none() && lock(&all).drawing.is_none());
        }
        THREADS.fetch_sub(MAX_THREADS, Relaxed);
        settle(&ctx, |ui| drawn = picture(ui, "y^9", true).is_some());
        assert!(drawn);
    }

    #[test]
    fn a_deleted_message_leaves_no_formula_and_those_on_screen_do_not_flicker() {
        let ctx = ctx_with(true, true);
        settle(&ctx, |ui| { picture(ui, "secret", true); picture(ui, "stays", true); });
        lock(&shared(&ctx)).drawing = Some((key("another"), Instant::now() + Duration::from_secs(60)));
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
        let mut app = crate::App::new(ctx.clone(), Default::default(), Some(crate::demo::Run::for_scene("latex")));
        app.settings.show_latex = show;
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
            (app.draft, app.preview) = ("so $z^2$ is\n\n```latex\n\\frac{1}{2}\n```\n".into(), [true; 2]);
            let before = CALLS.get();
            for _ in 0..40 {
                draw(&mut app, vec![]);
            }
            assert!(app.posts.iter().any(|p| p.message.contains("```latex")) && lock(&shared(&ctx)).blocks, "the messages are there, and the server allows it");
            assert_eq!(CALLS.get() > before, show);
            let s = shared(&ctx);
            let s = lock(&s);
            assert_eq!(s.kept.is_empty(), !show); // (only what is kept is ever given to a thread)
            assert!(show || (s.waiting.is_empty() && s.drawing.is_none()));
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
            let (mut idle, mut at, until) = (0, None, Instant::now() + Duration::from_secs(60));
            while idle < 5 {
                assert!(Instant::now() < until, "still drawing");
                at = draw(app, vec![]);
                let s = shared(&ctx);
                let s = lock(&s);
                idle = if s.waiting.is_empty() && s.drawing.is_none() { idle + 1 } else { 0 };
                drop(s);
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
        let pos = frames(&mut app, vec![]).expect("the switch");
        keep_secret(&ctx);
        let click = |pressed| vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }];
        frames(&mut app, vec![vec![egui::Event::PointerMoved(pos)], vec![]]);
        assert!(has_secret(&ctx) && app.settings.show_latex);
        frames(&mut app, vec![click(true)]);
        assert!(has_secret(&ctx) && app.settings.show_latex);
        frames(&mut app, vec![click(false)]);
        assert!(!app.settings.show_latex && !has_secret(&ctx));
    }

    /// How soon the next frame is asked for after one in which nothing is drawn.
    fn next_frame(ctx: &egui::Context) -> Duration {
        let mut out = ctx.run_ui(Default::default(), |ui| tick(ui.ctx(), false));
        out.textures_delta.clear();
        out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
    }

    #[test]
    fn a_frame_is_asked_for_while_something_is_to_be_dropped_or_given_up() {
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
        lock(&shared(&ctx)).drawing = Some((key("endless"), Instant::now()));
        assert!(next_frame(&ctx) <= MAX_TIME);
    }

    #[test]
    fn formulas_are_off_until_the_user_switches_them_on() {
        let ctx = ctx_with(true, true);
        assert!(inline_on(&ctx));
        settings::set_view(&Default::default());
        assert!(!inline_on(&ctx) && is_plain(&ctx, "$x$") && !frame(&ctx, |ui| block(ui, "latex", "x", 400.0)));
        assert!(lock(&shared(&ctx)).kept.is_empty());
    }

    fn ctx_with(blocks: bool, inline: bool) -> egui::Context {
        let ctx = egui::Context::default();
        crate::theme(&ctx);
        settings::set_view(&settings::Settings { show_latex: true, ..Default::default() });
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
        for _ in 0..2000 {
            frame(ctx, &mut f);
            let s = shared(ctx);
            if lock(&s).drawing.is_none() && lock(&s).waiting.is_empty() {
                return frame(ctx, &mut f);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("still drawing");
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
        assert_eq!((frame(&ctx, many), lock(&shared(&ctx)).drawing.is_none()), (MAX_KEPT, true));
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
                let held: usize = s.kept.values().map(|(s, _)| match s { Slot::Ready(t) => t.resolution().iter().product(), Slot::Waiting => MAX_PIXELS, Slot::Failed => 0 }).sum();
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
        let known = markdown::Known { users: ["bob".to_string()].into(), ..Default::default() };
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
        let median = |s: &str| {
            let mut t: Vec<f64> = (0..15).map(|_| { let t = Instant::now(); std::hint::black_box(render(&key(s))); t.elapsed().as_secs_f64() * 1e3 }).collect();
            t.sort_by(f64::total_cmp);
            (t[7], t[14], render(&key(s)).map(|i| i.resolution()))
        };
        std::thread::Builder::new().stack_size(16 << 20).spawn(move || {
            for (name, s) in [("small", "x^2".to_string()), ("typical", r"\int_0^\infty e^{-x^2}\,dx = \frac{-b \pm \sqrt{b^2-4ac}}{2a}".into())].into_iter().chain(hostile()) {
                let (mid, max, size) = median(&s);
                println!("{name:<16} median {mid:7.2} ms, max {max:7.2} ms, {size:?}");
            }
        }).unwrap().join().unwrap();
    }
}
