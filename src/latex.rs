// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! LaTeX formulas in messages: `latex` and `tex` code blocks, and `$...$` in text, when the server switches them on (`EnableLatex`,
//! `EnableInlineLatex`), as in the web app. RaTeX parses and lays out; `draw` paints its list into a picture with the KaTeX fonts.
//!
//! The source is hostile input. Nothing in it can reach a file or the network: RaTeX has no such command (`\input` and
//! `\includegraphics` are errors, `\href` is only its text). Length, nesting, expansion, picture size and memory have limits, and anything over
//! them, wrong or unknown stays on screen as its source. Each formula is drawn once, on a thread of its own, and kept.

use crate::{custom_emoji, markdown};
use eframe::egui::{self, Color32, ColorImage, TextureHandle, Vec2};
use pulldown_cmark::{Event, Parser};
use ratex_types::{Color, DisplayItem, DisplayList, MathStyle, PathCommand};
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use vello_cpu::kurbo::{Affine, BezPath, Rect, Shape, Stroke};

/// Longest source, in bytes. Nesting (32 deep), macro expansion (1000) and laid-out nodes are limited by RaTeX.
const MAX_SOURCE: usize = 4_000;
/// Most glyphs, lines and shapes in one formula.
const MAX_ITEMS: usize = 5_000;
/// Largest picture, in pixels: a side, and all of it (8 MB).
const MAX_SIDE: f64 = 4_096.0;
const MAX_PIXELS: usize = 2_000_000;
/// Longest time spent painting one formula.
const MAX_TIME: Duration = Duration::from_millis(200);
/// Kept formulas, their pixels (32 MB, and what is still waiting comes on top), and how many may wait to be drawn. Only formulas that are off screen are dropped for new ones;
/// when those on screen fill it, further ones stay source.
const MAX_KEPT: usize = 256;
const MAX_KEPT_PIXELS: usize = 8_000_000;
const MAX_WAITING: usize = 8;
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
    /// The drawing thread runs (it ends when nothing waits).
    drawing: bool,
}

impl State {
    fn full(&self) -> bool {
        let pixels = |s: &Slot| if let Slot::Ready(t) = s { t.resolution().iter().product() } else { 0 };
        self.kept.len() >= MAX_KEPT || self.kept.values().map(|(s, _)| pixels(s)).sum::<usize>() >= MAX_KEPT_PIXELS
    }
}

type Shared = Arc<Mutex<State>>;

/// The formulas of this sign-in. They live in egui's memory, so a server switch (which clears it) forgets them.
fn shared(ctx: &egui::Context) -> Shared {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Shared>(egui::Id::NULL.with("latex")).clone())
}

fn lock(s: &Shared) -> MutexGuard<'_, State> {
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
    lock(&shared(ctx)).inline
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
    if source.len() > MAX_SOURCE || source.trim().is_empty() {
        return None;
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
    if s.full() || s.waiting.len() >= MAX_WAITING {
        return None; // asked again in the next frame
    }
    s.kept.insert(key.clone(), (Slot::Waiting, now));
    s.waiting.push_back(key);
    if !s.drawing {
        let (ctx, all) = (ctx.clone(), all.clone());
        // the layout is recursive: far more stack than its nesting limit needs
        s.drawing = std::thread::Builder::new().name("latex".into()).stack_size(16 << 20).spawn(move || draw_waiting(&ctx, &all)).is_ok();
    }
    None
}

fn draw_waiting(ctx: &egui::Context, all: &Shared) {
    loop {
        let key = {
            let mut s = lock(all);
            let Some(key) = s.waiting.pop_front() else {
                s.drawing = false;
                return;
            };
            key
        };
        // a bug in the layout must not cost more than this formula
        let image = std::panic::catch_unwind(|| render(&key)).ok().flatten();
        let slot = image.map_or(Slot::Failed, |i| Slot::Ready(ctx.load_texture("latex", i, egui::TextureOptions::LINEAR)));
        if let Some(kept) = lock(all).kept.get_mut(&key) {
            kept.0 = slot;
        }
        ctx.request_repaint();
    }
}

fn render(key: &Key) -> Option<ColorImage> {
    let [r, g, b, a] = key.color.to_srgba_unmultiplied().map(|c| f32::from(c) / 255.0);
    let options = ratex_layout::LayoutOptions { style: if key.display { MathStyle::Display } else { MathStyle::Text }, color: Color::new(r, g, b, a), ..Default::default() };
    let laid_out = ratex_layout::layout(&ratex_parser::parse(&key.source).ok()?, &options);
    ratex_layout::validate_layout(&laid_out).ok()?;
    draw(&ratex_layout::to_display_list(&laid_out), f64::from(key.em), key.display)
}

/// Paints a laid-out formula, `em` pixels to the em. None: too big, or it needs a character the KaTeX fonts do not have.
fn draw(list: &DisplayList, em: f64, display: bool) -> Option<ColorImage> {
    let started = Instant::now();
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
    let mut paint = |mut path: BezPath, color: &Color, to: Affine, even_odd: bool| {
        path.apply_affine(to);
        let b = path.bounding_box();
        if !b.is_finite() || started.elapsed() > MAX_TIME {
            return None;
        }
        // nothing outside the picture reaches the rasterizer
        if b.x1 > 0.0 && b.y1 > 0.0 && b.x0 < f64::from(w) && b.y0 < f64::from(h) {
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
    if !is_latex(lang) || !lock(&shared(ui.ctx())).blocks {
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
            ("dashes", format!(r"\begin{{array}}{{{}}}x\\[100em]y\end{{array}}", ":c".repeat(500))),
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
        ]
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

    fn ctx_with(blocks: bool, inline: bool) -> egui::Context {
        let ctx = egui::Context::default();
        crate::theme(&ctx);
        enable(&ctx, blocks, inline);
        ctx
    }

    fn frame<R>(ctx: &egui::Context, mut f: impl FnMut(&mut egui::Ui) -> R) -> R {
        let mut r = None;
        ctx.run_ui(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0))), ..Default::default() }, |ui| r = Some(f(ui))).textures_delta.clear();
        r.unwrap()
    }

    /// Frames until nothing waits.
    fn settle(ctx: &egui::Context, mut f: impl FnMut(&mut egui::Ui)) {
        for _ in 0..2000 {
            frame(ctx, &mut f);
            if !lock(&shared(ctx)).drawing {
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
        assert_eq!((frame(&ctx, many), lock(&shared(&ctx)).drawing), (MAX_KEPT, false));
        // off screen they make room
        for _ in 0..3 {
            frame(&ctx, |_| ());
        }
        settle(&ctx, |ui| drop(picture(ui, "y", true)));
        assert_eq!(lock(&shared(&ctx)).kept.len(), 1);
        forget(&ctx);
        assert!(!inline_on(&ctx) && lock(&shared(&ctx)).kept.is_empty());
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
        let (text, spots) = prepare(&ctx, "so $x^2$ is\n\n```latex\n\\frac{1}{2}\n```\n", &Default::default());
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let mut show = |ui: &mut egui::Ui| {
            let t = markdown::pictured(&text, &spots, |n| uri(ui, n));
            egui_commonmark::CommonMarkViewer::new().show(ui, &mut cache, &t);
        };
        settle(&ctx, &mut show);
        let mut out = ctx.run_ui(Default::default(), &mut show);
        out.textures_delta.clear();
        let nodes = out.platform_output.accesskit_update.unwrap().nodes;
        for name in ["$x^2$", "\\frac{1}{2}", "Copy code"] {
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
