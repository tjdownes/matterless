// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Draws a formula: RaTeX parses and lays out, `draw` paints its list into a picture with the KaTeX fonts.
//!
//! The source is hostile input. Nothing in it can reach a file or the network: RaTeX has no such command (`\input` and
//! `\includegraphics` are errors, `\href` is only its text). The parser is a vendored copy with tighter limits (`vendor/ratex-parser`):
//! nesting, macros and laid-out nodes are bounded there, before anything is laid out; the source, the picture and the painting here. What is
//! over a limit, wrong or unknown is refused. These limits keep ordinary use fast; they are measured, not proven (docs/decisions.md), and
//! what gets past them ends with this process (`limits`).

use crate::latex_proto::{MAX_PIXELS, MAX_SIDE, Request, encode_picture};
use crate::limits::time_used;
use ratex_types::{Color, DisplayItem, DisplayList, MathStyle, PathCommand};
use std::collections::HashMap;
use std::time::Duration;
use vello_cpu::kurbo::{Affine, BezPath, Rect, Shape, Stroke};

/// Most glyphs, lines and shapes in one formula.
const MAX_ITEMS: usize = 5_000;
/// Most pixels painted for one formula, counting those painted over again, and `EDGE` for each pixel along a shape's sides: the
/// rasterizer's memory grows with the length of the edges, so a tall thin shape is not cheap.
const MAX_PAINTED: f64 = 64e6;
const EDGE: f64 = 64.0;
/// How far a line of text goes below its baseline, in ems.
const TEXT_DEPTH: f64 = 0.2;
/// The painting is given up after this much processor time for the formula (`time_used`): before that ends the process (`renew_time`).
const MAX_TIME: Duration = Duration::from_millis(400);

/// The reply for a formula, or None: refused.
pub fn render(r: &Request) -> Option<Vec<u8>> {
    let deadline = time_used() + MAX_TIME;
    draw(&lay_out(r)?, f64::from(r.em), r.display, deadline)
}

fn unlimited() -> bool {
    cfg!(debug_assertions) && ratex_parser::NO_LIMITS.load(std::sync::atomic::Ordering::Relaxed)
}

fn lay_out(r: &Request) -> Option<DisplayList> {
    let [red, green, blue, alpha] = r.color.map(|c| f32::from(c) / 255.0);
    let options = ratex_layout::LayoutOptions { style: if r.display { MathStyle::Display } else { MathStyle::Text }, color: Color::new(red, green, blue, alpha), ..Default::default() };
    let laid_out = ratex_layout::layout(&ratex_parser::parse(&r.source).ok()?, &options);
    if !unlimited() {
        ratex_layout::validate_layout(&laid_out).ok()?; // (a dashed line of any length is one node)
    }
    Some(ratex_layout::to_display_list(&laid_out))
}

/// Paints a laid-out formula, `em` pixels to the em. None: too big, or it needs a character the KaTeX fonts do not have.
fn draw(list: &DisplayList, em: f64, display: bool, deadline: Duration) -> Option<Vec<u8>> {
    let pad = (em * 0.1).ceil(); // slanted letters lean out of their box
    // A line of text is aligned at its bottom: there the picture ends as far below the baseline as the text does, with nothing added. What
    // goes further down (a fraction) is said with the picture, so the app can let it hang below the line.
    let (depth, top) = if display { (list.depth, pad) } else { (list.depth.max(TEXT_DEPTH), 0.0) };
    let below = if display { 0.0 } else { (depth - TEXT_DEPTH) * em };
    let (w, h) = ((list.width * em + 2.0 * pad).ceil(), ((list.height + depth) * em + 2.0 * top).ceil());
    let fits = |side: f64| (1.0..=MAX_SIDE as f64).contains(&side); // (not for NaN)
    if !fits(w) || !fits(h) || (w * h) as usize > MAX_PIXELS || (list.items.len() > MAX_ITEMS && !unlimited()) {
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
        let over = b.width().max(b.height()) > MAX_SIDE as f64 || painted > MAX_PAINTED || time_used() > deadline;
        if !b.is_finite() || (over && !unlimited()) {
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
                // (dashes like those RaTeX makes of a vertical line; each is painted alone, so each counts for the limits)
                let dash = if *dashed { 4.0 * t } else { *width };
                if *dashed && (width.is_nan() || *width * em > MAX_SIDE as f64) {
                    return None; // (so the loop is short)
                }
                let mut from = 0.0;
                while from < *width {
                    paint(Rect::new(from, -t / 2.0, (from + dash).min(*width), t / 2.0).to_path(0.1), color, place(*x, *y, em), false)?;
                    from += 2.0 * dash;
                }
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
    Some(encode_picture(w, h, below.round() as u16, out.data_as_u8_slice()))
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

#[cfg(test)]
#[path = "../tests/hostile/mod.rs"]
mod hostile;

#[cfg(test)]
mod tests {
    use super::hostile::*;
    use super::*;
    use crate::latex_proto::{MAX_SOURCE, decode_picture};

    const DARK: [u8; 4] = [220, 220, 225, 255];

    fn key(source: &str) -> Request {
        Request { source: source.into(), display: true, em: 34, color: DARK }
    }

    fn inked(i: &[u8]) -> usize {
        decode_picture(i).unwrap().pixels.iter().filter(|p| p[3] > 0).count()
    }

    #[test]
    fn formulas_are_drawn() {
        for s in [r"E = mc^2", r"\frac{-b \pm \sqrt{b^2-4ac}}{2a}", r"\int_0^\infty e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2}", r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}", r"\left\{\begin{aligned} x &= 1 \\ y &= 2 \end{aligned}\right.", r"\overbrace{a+b}^{n} \xrightarrow{f} \hat{x} \in \mathbb{R}", r"\text{if } \mathcal{L} \mathfrak{g}"] {
            let i = render(&key(s)).unwrap_or_else(|| panic!("{s}"));
            assert!(inked(&i) > 50, "{s}");
        }
        // the text colour, and the formula's own
        let has = |s: &str, c: [u8; 4]| decode_picture(&render(&key(s)).unwrap()).unwrap().pixels.contains(&c);
        assert!(has(r"\rule{1em}{1em}", DARK) && has(r"\color{red}\rule{1em}{1em}", [255, 0, 0, 255]));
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
                let t = time_used();
                assert!(render(&key(&s)).is_none_or(|i| decode_picture(&i).is_some()), "{name}");
                assert!(time_used() - t < Duration::from_secs(5), "{name}: {:?}", time_used() - t); // (a debug build)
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
        let later = || time_used() + Duration::from_secs(60);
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
        assert!(draw(&shapes(1, 1.0, 241.0), 34.0, true, later()).is_none(), "one shape");
        assert!(draw(&squares(1, 1.0), 34.0, true, Duration::ZERO).is_none(), "time");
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
        let long_link = |n: usize| format!(r"\def\u{{\href{{\verb|{}|}}{{}}}}{}", "x".repeat(2000), nest_in("{", "}", 9, &r"\u ".repeat(n))); // (nine levels: charged three times)
        assert!(ratex_parser::parse(&long_link(100)).is_ok());
        for (what, over) in [
            ("text of macros", format!(r"\let\{name}\relax\def\b{{\{name}}}{}", r"\b ".repeat(450))),
            ("wide accents", many(r"\widehat x", 100, 8)),
            ("wide accents below", many(r"\utilde x", 100, 8)),
            ("long links", long_link(140)),
            ("long styles", format!(r"\def\u{{\htmlStyle{{\verb|{}|}}{{}}}}{}", "x".repeat(2000), nest_in("{", "}", 9, &r"\u ".repeat(140)))),
            ("middles", format!(r"\def\b{{{}}}{}", "y".repeat(100), nest_in(r"\left({\middle|}", r"\right)", 9, r"\b"))),
            ("levels", format!(r"\def\b{{{}}}{}", "y".repeat(1000), nest_in(r"\text{", "}", 20, r"\b\b\b\b\b"))),
            ("levels of proofs", format!(r"\def\b{{{}}}{}", "y".repeat(1000), nest_in(r"\begin{prooftree}\AxiomC{", r"}\end{prooftree}", 20, r"\b\b\b\b\b"))),
            ("columns", format!(r"\def\b{{\begin{{array}}{{{}}}\end{{array}}}}{}", "c".repeat(900), nest_in("{", "}", 9, &r"\b ".repeat(10)))),
            ("middles in proofs", format!(r"\def\b{{{}}}{}", "y".repeat(100), nest_in(r"\left(", r"\right)", 7, r"\begin{prooftree}\AxiomC{\left(\middle|\b\right)}\end{prooftree}"))),
            ("nodes", format!(r"\def\b{{{}}}{}", "x".repeat(1000), nest_in("{", "}", 9, &r"\b ".repeat(9)))), ("long paths", many(r"\overbrace x", 40, 20)), ("macro output", many("x ", 500, 14)), ("diagrams in diagrams", nested(14, r"\begin{CD}A@>\@>>B\end{CD}")),
        ] {
            let e = ratex_parser::parse(&over).map(drop).expect_err(what).to_string();
            assert!(e.contains(if what.contains("macro") { "Macro expansion resource limit" } else { "Layout resource limit" }), "{what}: {e}");
        }
    }

    #[test]
    fn a_dashed_line_has_gaps_and_is_bounded() {
        let line = |width: f64, dashed| DisplayList { items: vec![DisplayItem::Line { x: 0.0, y: 0.5, width, thickness: 0.04, color: Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }, dashed }], width: 10.0, height: 1.0, depth: 0.0 };
        let ink = |l: DisplayList| draw(&l, 50.0, true, time_used() + Duration::from_secs(60)).map(|p| inked(&p));
        let (solid, dashed) = (ink(line(10.0, false)).unwrap(), ink(line(10.0, true)).unwrap());
        assert!((solid * 4 / 10..solid * 6 / 10).contains(&dashed), "{solid} {dashed}");
        for bad in [f64::NAN, f64::INFINITY, 1e12] {
            assert!(ink(line(bad, true)).is_none(), "{bad}");
        }
        // thousands of them are given up in time
        let mut many = line(150.0, true);
        many.items = vec![many.items[0].clone(); MAX_ITEMS];
        assert!(draw(&many, 50.0, true, time_used() + MAX_TIME).is_none());
        assert!(inked(&render(&key(r"\begin{array}{c:c}a&b\\\hdashline c&d\end{array}")).unwrap()) > 0);
    }

    /// A formula in a line of text says how far it goes below the line.
    #[test]
    fn what_hangs_below_the_line_is_said() {
        let below = |s: &str, display| decode_picture(&render(&Request { display, ..key(s) }).unwrap()).unwrap().below;
        assert_eq!((below("x", false), below(r"\frac{1}{2}", true)), (0, 0));
        assert!((3..8).contains(&below(r"\frac{1}{2}", false)), "{}", below(r"\frac{1}{2}", false)); // 0.345 em deep, of which 0.2 are the line's
    }

    /// Large formulas of an ordinary kind, which must be drawn.
    fn large() -> Vec<(&'static str, String)> {
        let matrix = |kind: &str, n: usize, cell: &dyn Fn(usize, usize) -> String| {
            let rows: Vec<String> = (1..=n).map(|i| (1..=n).map(|j| cell(i, j)).collect::<Vec<_>>().join("&")).collect();
            format!(r"\begin{{{kind}}}{}\end{{{kind}}}", rows.join(r"\\"))
        };
        let hat = |i, j| format!(r"\widehat{{x}}_{{{i}{j}}}");
        let middle = |n| format!(r"\left({}\middle|{}\right)", matrix("matrix", n, &|i, j| format!(r"\widehat{{x}}_{{{i}{j}}}")), matrix("matrix", n, &|i, _| format!("b_{i}")));
        vec![
            ("hats 12x12", matrix("pmatrix", 12, &hat)),
            ("middle 8x8", middle(8)),
            ("middle 10x10", middle(10)),
            ("line of 131 em", (0..156).map(|i| ["a", "+", "b", "-"][i % 4]).collect()),
            ("diagram of 30 rows", format!(r"\begin{{CD}}{}\end{{CD}}", vec![r"A@>f>>B@>g>>C"; 30].join(r"\\@VVV@VVV@VVV\\"))),
            ("overbraces", matrix("aligned", 12, &|i, j| if j < 4 { format!(r"\overbrace{{a_{i}+b_{j}}}^{{n}}") } else { String::new() })),
            ("fractions 15x15", matrix("bmatrix", 15, &|i, j| format!(r"\frac{{{i}}}{{{j}}}"))),
        ]
    }

    #[test]
    fn large_ordinary_formulas_are_drawn() {
        for (name, s) in large() {
            // not `render`: its 400 ms of processor time fit a release build; a debug build on a slow CI machine ran out of them (mtl-0kj0)
            let r = key(&s);
            let drawn = lay_out(&r).and_then(|l| draw(&l, f64::from(r.em), r.display, time_used() + Duration::from_secs(60)));
            assert!(drawn.is_some(), "{name}");
        }
    }

    /// For each way to make work, the most of it that the parser lets through.
    fn fullest() -> Vec<(String, String)> {
        let mut out = vec![];
        let mut add = |name: String, make: &dyn Fn(usize) -> String| {
            let fits = |n: usize| { let s = make(n); s.len() <= MAX_SOURCE && ratex_parser::parse(&s).is_ok() };
            let (mut lo, mut hi) = (0, 4096);
            while lo + 1 < hi {
                let mid = (lo + hi) / 2;
                if fits(mid) { lo = mid } else { hi = mid }
            }
            if lo > 0 {
                out.push((format!("{name} x{lo}"), make(lo)));
            }
        };
        let pieces = [r"x ", r"\cong ", r"\frac ab", r"\sqrt x", r"\boxed x", r"\overbrace x", r"\underbrace x", r"\xrightarrow x", r"\xtofrom x", r"\overleftrightarrow x", r"\underleftrightarrow x", r"\utilde x", r"\widehat{xx}", r"\widetilde x", r"\pmb x", r"\Bigg\|", r"\Bigg\{", r"\left(\middle|x\right)", r"\left\{\rule{0em}{50em}\right\}", r"\cancel x", r"\overline x", r"\sum_a^b ", r"\text{x}", r"\phase x", r"\begin{CD}A@>f>>B\end{CD}", r"\begin{alignat*}{100}\end{alignat*}", r"\begin{array}{|c|c|}\hline a\\\hline\end{array}"];
        for p in pieces {
            for around in ["", r"\pmb{", r"\text{", r"\left("] {
                let close = if around.is_empty() { "" } else if around == r"\left(" { r"\right)" } else { "}" };
                for (each, depth) in [(10, 0), (100, 0), (10, 1), (10, 4), (100, 4), (10, 12), (10, 28)] {
                    if depth == 0 || !around.is_empty() {
                        add(format!("{around}{depth} {each} {p}"), &|n| format!(r"\def\b{{{}}}{}", p.repeat(each), nest_in(around, close, depth, &r"\b ".repeat(n))));
                    }
                }
            }
            add(format!("cells {p}"), &|n| format!(r"\def\b{{{}\\}}\begin{{matrix}}{}\end{{matrix}}", format!("{p}&").repeat(20), r"\b ".repeat(n)));
        }
        out
    }

    #[test]
    #[ignore = "measurement, run by hand (see docs/audits/README.md)"]
    fn perf_latex() {
        use crate::limits::memory;
        use std::sync::{Arc, atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed}};
        let (peak, over) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
        let watch = std::thread::spawn({
            let (peak, over) = (peak.clone(), over.clone());
            move || while !over.load(Relaxed) { peak.fetch_max(memory(), Relaxed); }
        });
        let small = [("small", "x^2".to_string()), ("typical", r"\int_0^\infty e^{-x^2}\,dx = \frac{-b \pm \sqrt{b^2-4ac}}{2a}".into())];
        std::thread::Builder::new().stack_size(16 << 20).spawn(move || {
            for (name, s) in small.into_iter().chain(large()).chain(hostile()).map(|(n, s)| (n.to_string(), s)).chain(fullest()) {
                peak.store(0, Relaxed);
                let mut t: Vec<f64> = (0..5).map(|_| { let t = std::time::Instant::now(); std::hint::black_box(render(&key(&s))); t.elapsed().as_secs_f64() * 1e3 }).collect();
                t.sort_by(f64::total_cmp);
                println!("{name:<28} median {:7.2} ms, max {:7.2} ms, {:4} MB, {:?}", t[2], t[4], peak.load(Relaxed) >> 20, render(&key(&s)).and_then(|i| Some(decode_picture(&i)?.size)));
            }
        }).unwrap().join().unwrap();
        over.store(true, Relaxed);
        watch.join().unwrap();
    }
}
