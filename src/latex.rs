// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! LaTeX formulas in messages: `latex` and `tex` code blocks, and `$...$` in text, when the user switches them on (off by default)
//! and the server allows them (`EnableLatex`, `EnableInlineLatex`), as in the web app.
//!
//! The source is hostile input and the library that reads it is young, so nothing here looks at it: `latex-helper`, a process of its own
//! with hard limits on memory and time, parses, lays out and paints. What it refuses, and what ends it, stays on screen as its source.
//! Formulas are asked for on a thread, one at a time, and kept.

use crate::helper::{self, Answer, Helper};
use crate::latex_proto::{MAX_PIXELS, MAX_REPLY, MAX_SOURCE, Request, decode_picture};
use crate::{custom_emoji, markdown, settings, video};
use eframe::egui::{self, Color32, ColorImage, TextureHandle, Vec2};
use pulldown_cmark::{Event, Parser};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{BuildHasher, RandomState};
use std::ops::Range;
use std::process::Command;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// A formula that is not drawn after this time ends the helper, and is not drawn again. By the clock, so it is generous: on a busy machine an
/// innocent formula waits for the processor. On macOS and Linux the helper's own limit, of processor time, comes long before.
const MAX_TIME: Duration = Duration::from_secs(5);
/// Kept formulas and their pixels (32 MB; each one still to be drawn counts as the largest picture). Only formulas that are off screen are
/// dropped for new ones; when those on screen fill it, further ones stay source.
const MAX_KEPT: usize = 256;
const MAX_KEPT_PIXELS: usize = 8_000_000;
/// Most `$...$` in one message; one with more is shown as typed.
const MAX_INLINE: usize = 64;
/// KaTeX's size against the text around it.
const SCALE: f32 = 1.21;

enum Slot {
    Waiting,
    Failed,
    /// Its picture, and how much of it is below the line of text (a share of its height).
    Ready(TextureHandle, f32),
}

#[derive(Default)]
struct State {
    blocks: bool,
    inline: bool,
    /// The formulas, and the frame each was last drawn in.
    kept: HashMap<Request, (Slot, u64)>,
    waiting: VecDeque<Request>,
    /// Started with the first formula, ended by `stop`.
    helper: Option<Arc<Helper>>,
    /// A thread asks the helper for what waits (it ends when nothing does).
    busy: bool,
    /// When the helper could not be used: nothing is asked for a while.
    paused: Option<Instant>,
    /// The sandbox ended the helper at least once: said until the sign-out, so that somebody reports it.
    forbidden: bool,
    /// The frame of the last `scrub`, until it is done.
    scrub: Option<u64>,
}

impl State {
    fn full(&self) -> bool {
        let pixels = |s: &Slot| match s {
            Slot::Ready(t, _) => t.resolution().iter().product(),
            Slot::Waiting => MAX_PIXELS,
            Slot::Failed => 0,
        };
        self.kept.len() >= MAX_KEPT || self.kept.values().map(|(s, _)| pixels(s)).sum::<usize>() + MAX_PIXELS > MAX_KEPT_PIXELS
    }

    /// Nothing that waits is drawn, and the helper process ends, also in the middle of a formula.
    fn stop(&mut self) {
        if let Some(h) = self.helper.take() {
            h.stop();
        }
        (self.busy, self.paused) = (false, None);
        self.give_up_waiting();
    }

    fn give_up_waiting(&mut self) {
        self.waiting.clear();
        self.kept.retain(|_, (slot, _)| !matches!(slot, Slot::Waiting));
    }
}

type Shared = Arc<Mutex<State>>;

/// The formulas of this sign-in, in egui's memory until `forget`.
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
    if !settings::show_latex() {
        s.stop();
    }
}

/// At sign-out, a server switch and the end of the app: message text must not linger, nor the helper process. Off until the server says otherwise.
pub fn forget(ctx: &egui::Context) {
    lock(&shared(ctx)).stop();
    ctx.data_mut(|d| d.remove::<Shared>(egui::Id::NULL.with("latex")));
}

/// `markdown::is_plain`, but a text that may hold a `$...$` formula is not.
pub fn is_plain(ctx: &egui::Context, text: &str) -> bool {
    markdown::is_plain(text) && !(text.contains('$') && text.len() <= markdown::MAX_RICH && inline_on(ctx))
}

/// The picture of a formula, its size in points and how much of it hangs below the line (a share of its height), or None: not drawn yet, or it cannot be (show the source).
fn picture(ui: &egui::Ui, source: &str, display: bool) -> Option<(TextureHandle, Vec2, f32)> {
    #[cfg(test)]
    CALLS.set(CALLS.get() + 1);
    if !settings::show_latex() || source.len() > MAX_SOURCE || source.trim().is_empty() {
        return None; // (the callers ask the switch too; this holds whatever draws a message later)
    }
    let (ctx, ppp) = (ui.ctx(), ui.ctx().pixels_per_point());
    let em = (egui::TextStyle::Body.resolve(ui.style()).size * SCALE * ppp).round() as u32;
    let key = Request { source: source.to_string(), display, em, color: ui.visuals().text_color().to_srgba_unmultiplied() };
    let (all, now) = (shared(ctx), ctx.cumulative_frame_nr());
    let mut s = lock(&all);
    if let Some((slot, drawn)) = s.kept.get_mut(&key) {
        *drawn = now;
        let Slot::Ready(t, below) = slot else { return None };
        return Some((t.clone(), t.resolution_vec2() / ppp, *below));
    }
    if s.full() {
        s.kept.retain(|_, (slot, drawn)| matches!(slot, Slot::Waiting) || *drawn + 2 >= now);
    }
    if s.full() || s.paused.is_some_and(|t| t.elapsed() < helper::WINDOW) || lock(&BAD.1).contains(&BAD.0.hash_one(source)) {
        return None; // (full or paused: asked again in a later frame)
    }
    s.kept.insert(key.clone(), (Slot::Waiting, now));
    s.waiting.push_back(key);
    start(&mut s, ctx, &all);
    None
}

/// A thread for what waits, if there is none.
fn start(s: &mut State, ctx: &egui::Context, all: &Shared) {
    if s.busy {
        return;
    }
    let helper = s.helper.get_or_insert_with(|| Arc::new(Helper::new(command, MAX_TIME, MAX_REPLY))).clone();
    let (ctx, all) = (ctx.clone(), all.clone());
    s.busy = std::thread::Builder::new().name("latex".into()).spawn(move || draw_waiting(&ctx, &all, &helper)).is_ok();
    if !s.busy {
        s.paused = Some(Instant::now()); // no thread to be had
        s.give_up_waiting();
    }
}

/// On macOS always in the sandbox: one that cannot start draws nothing (`trouble`).
fn command() -> Option<Command> {
    video::beside("matterless-latex").map(|program| video::sandboxed(&program, ""))
}

/// Why no formula is drawn at the moment, for the settings.
pub fn trouble(ctx: &egui::Context) -> Option<&'static str> {
    let s = shared(ctx);
    let s = lock(&s);
    if s.forbidden {
        return Some("Some formulas stay as typed: the program that draws them (matterless-latex) was stopped by its sandbox. Please report this, with the name and version of your system.");
    }
    let paused = s.paused.is_some_and(|t| t.elapsed() < helper::WINDOW);
    paused.then_some("Formulas stay as typed for now: the program that draws them (matterless-latex) is missing, could not start in its sandbox, or ended too often. It is tried again after a minute.")
}

fn draw_waiting(ctx: &egui::Context, all: &Shared, helper: &Arc<Helper>) {
    // (after `State::stop` nothing here is this thread's any more)
    let mine = || Some(lock(all)).filter(|s| s.helper.as_ref().is_some_and(|h| Arc::ptr_eq(h, helper)));
    while let Some(mut s) = mine() {
        let Some(key) = s.waiting.pop_front() else {
            s.busy = false;
            return;
        };
        drop(s);
        let answer = helper.ask(key.encode());
        if answer == Answer::Fatal {
            note_bad(&mut lock(&BAD.1), BAD.0.hash_one(key.source.as_str()));
        }
        let side = ctx.input(|i| i.max_texture_side); // (egui panics on a larger one)
        let drawn = if let Answer::Reply(r) = &answer { image(r).filter(|(i, _)| i.resolution().iter().all(|s| *s <= side)).map(|(i, below)| Slot::Ready(ctx.load_texture("latex", i, egui::TextureOptions::LINEAR), below)) } else { None };
        let Some(mut s) = mine() else { return };
        s.forbidden |= answer == Answer::Forbidden; // (only this formula stays as typed: others may well work)
        if answer == Answer::Unavailable {
            s.paused = Some(Instant::now());
            s.give_up_waiting();
            ctx.request_repaint_after(helper::WINDOW);
        } else if let Some(kept) = s.kept.get_mut(&key) {
            kept.0 = drawn.unwrap_or(Slot::Failed);
        }
        ctx.request_repaint();
    }
}

fn image(reply: &[u8]) -> Option<(ColorImage, f32)> {
    let p = decode_picture(reply)?;
    let image = ColorImage::new(p.size, p.pixels.iter().map(|&[r, g, b, a]| Color32::from_rgba_premultiplied(r, g, b, a)).collect());
    Some((image, p.below as f32 / p.size[1] as f32))
}

/// Formulas that ended the helper (hashes with a random key, no text), for as long as the app runs: also after another sign-in, where
/// `State` is new.
static BAD: LazyLock<(RandomState, Mutex<HashSet<u64>>)> = LazyLock::new(Default::default);
const BAD_MAX: usize = 1000;

/// shortcut: a full list starts empty again, so its formulas may each end the helper once more; drop the oldest if that ever shows.
fn note_bad(bad: &mut HashSet<u64>, hash: u64) {
    if bad.len() >= BAD_MAX {
        bad.clear();
    }
    bad.insert(hash);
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
    let Some((texture, size, _)) = picture(ui, source, true) else { return false };
    const MARGIN: f32 = 6.0;
    const BUTTON: f32 = 30.0;
    let look = ui.visuals();
    let frame = egui::Frame::new().inner_margin(MARGIN).fill(look.extreme_bg_color).stroke(look.widgets.noninteractive.bg_stroke).corner_radius(look.widgets.noninteractive.corner_radius);
    let id = ui.next_auto_id();
    // (a scope: the button must not count as the next thing in the line)
    ui.scope(|ui| {
        let shown = frame.show(ui, |ui| {
            let inner = (width - 2.0 * MARGIN - 2.0).min(ui.available_width()).max(BUTTON * 2.0); // (an indented block has less room than `width` says)
            ui.set_width(inner);
            egui::ScrollArea::horizontal().id_salt(id).max_width(inner - BUTTON).auto_shrink([false, true]).show(ui, |ui| ui.add(egui::Image::new((texture.id(), size)).fit_to_exact_size(size).alt_text(source)));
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
    let (t, size, below) = picture(ui, source, false)?;
    let (above, below) = hang(size.y, below * size.y, ui.text_style_height(&egui::TextStyle::Body));
    Some(format!("{}/{}/{}", custom_emoji::sized_uri(&t, size.x, size.y), above / size.y, below / size.y))
}

/// Most that a formula reaches into the lines above and below its own, in points: into their empty space, not their letters.
const MAX_HANG: f32 = 4.0;

/// How far a picture of `height` points, `below` of them below a line of text `line` high, reaches out of the line above and below it. The
/// line itself is not made taller for that, so a fraction stands on the baseline of the words around it.
/// shortcut: what reaches further (a matrix) makes the line taller, and words before it stay at the top; the viewer places words one by one
fn hang(height: f32, below: f32, line: f32) -> (f32, f32) {
    ((height - below - line).clamp(0.0, MAX_HANG), below.clamp(0.0, MAX_HANG))
}

/// What `uri` says of `hang`, as shares of the picture's height (the Markdown viewer's `HANG` hook).
pub fn hang_of(uri: &str) -> Option<(f32, f32)> {
    let mut parts = uri.strip_prefix(custom_emoji::SCHEME)?.split('/').skip(3).map(|p| p.parse().ok().filter(|n| (0.0..1.0).contains(n)));
    Some((parts.next()??, parts.next()??))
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
    lock(&shared(ctx)).kept.insert(Request { source: "secret".into(), display: true, em: 1, color: [0; 4] }, (Slot::Failed, 0));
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

    fn key(source: &str) -> Request {
        Request { source: source.into(), display: true, em: 34, color: [220, 220, 225, 255] }
    }

    fn idle(ctx: &egui::Context) -> bool {
        let s = shared(ctx);
        let s = lock(&s);
        !s.busy && s.waiting.is_empty()
    }

    fn is_bad(source: &str) -> bool {
        lock(&BAD.1).contains(&BAD.0.hash_one(source))
    }

    #[test]
    fn a_fraction_hangs_out_of_the_line_and_a_matrix_makes_it_taller() {
        assert_eq!(hang(10.0, 0.0, 18.0), (0.0, 0.0));
        assert_eq!(hang(22.0, 2.5, 18.0), (1.5, 2.5));
        assert_eq!(hang(80.0, 30.0, 18.0), (MAX_HANG, MAX_HANG));
        assert_eq!(hang_of("ml-emoji://7/20/22/0.25/0.125"), Some((0.25, 0.125)));
        for other in ["ml-emoji://7/20/20", "ml-emoji://7/20/20/1", "ml-emoji://7/20/20/NaN/0", "ml-emoji://7/20/20/0/2", "https://x.example/1/2/3/0.1/0.1"] {
            assert_eq!(hang_of(other), None, "{other}");
        }
    }

    /// The words around a fraction are on one line, and so is what comes after it.
    #[test]
    fn a_fraction_does_not_move_the_words_around_it() {
        let ctx = ctx_with(true, true);
        ctx.enable_accesskit();
        let _ = egui_commonmark_backend::misc::HANG.set(hang_of);
        ctx.add_texture_loader(Arc::new(custom_emoji::Loader));
        let (text, spots) = prepare(&ctx, r"before $\frac{1}{2}$ after", &Default::default());
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let mut show = |ui: &mut egui::Ui| {
            let t = markdown::pictured(&text, &spots, |n| uri(ui, n));
            egui_commonmark::CommonMarkViewer::new().show(ui, &mut cache, &t);
        };
        settle(&ctx, &mut show);
        let mut out = ctx.run_ui(Default::default(), &mut show);
        out.textures_delta.clear();
        let nodes = out.platform_output.accesskit_update.unwrap().nodes;
        let bottom = |name: &str| nodes.iter().find(|(_, n)| n.label().or(n.value()).is_some_and(|l| l.trim() == name)).and_then(|(_, n)| n.bounds()).unwrap_or_else(|| panic!("{name}")).y1;
        assert!((bottom("before") - bottom("after")).abs() < 0.1, "{} {}", bottom("before"), bottom("after"));
    }

    /// An edited message: the scroll bar that is pressed must not become shorter than its handle (egui panics).
    #[test]
    fn a_wide_block_that_becomes_tiny_under_a_pressed_scroll_bar_does_no_harm() {
        let ctx = ctx_with(true, true);
        let wide = "a+".repeat(30) + "a";
        for tex in [&wide, "."] {
            settle(&ctx, |ui| {
                block(ui, "latex", tex, 300.0);
            });
        }
        let frame = |tex: &str, events| {
            let input = egui::RawInput { events, ..Default::default() };
            ctx.run_ui(input, |ui| assert!(block(ui, "latex", tex, 300.0), "{tex}")).textures_delta.clear();
        };
        for y in 10..60 {
            let pos = egui::pos2(150.0, y as f32);
            let press = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            (0..3).for_each(|_| frame(&wide, vec![egui::Event::PointerMoved(pos)]));
            frame(".", vec![press(true)]);
            frame(".", vec![press(false)]);
        }
    }

    #[test]
    fn the_list_of_bad_formulas_is_bounded() {
        let mut bad = HashSet::new();
        (0..=BAD_MAX as u64).for_each(|h| note_bad(&mut bad, h));
        assert_eq!(bad, HashSet::from([BAD_MAX as u64]));
    }

    fn pid(ctx: &egui::Context) -> Option<u32> {
        lock(&shared(ctx)).helper.as_ref()?.pid()
    }

    /// The helper without its own limits (`latex-helper/tests/limits.rs` has what then ends it; a debug build has the switch).
    #[cfg(debug_assertions)]
    #[test]
    fn what_ends_the_helper_costs_one_formula_and_nothing_in_the_app() {
        alone("bombs");
    }

    #[cfg(debug_assertions)]
    #[test]
    #[ignore = "run by what_ends_the_helper_costs_one_formula_and_nothing_in_the_app"]
    fn bombs() {
        let ctx = ctx_with(true, true);
        fn unlimited() -> Option<Command> {
            let mut c = command()?;
            c.arg("--no-limits");
            Some(c)
        }
        lock(&shared(&ctx)).helper = Some(Arc::new(Helper::new(unlimited, MAX_TIME, MAX_REPLY)));
        // 26 GB, no end, no end
        let bombs = [r"\begin{alignat}{99999999}x\end{alignat}".to_string(), format!(r"\kern{}em", "9".repeat(3900)), format!(r"\def\a{{{}}}\kern{}em", "9".repeat(1000), r"\a".repeat(90))];
        let before = memory();
        let (mut slowest, mut drawn) = (Duration::ZERO, false);
        settle(&ctx, |ui| {
            let begun = Instant::now();
            for b in &bombs {
                assert!(picture(ui, b, true).is_none());
            }
            drawn = picture(ui, "y^7", true).is_some();
            slowest = slowest.max(begun.elapsed());
        });
        assert!(drawn && bombs.iter().all(|b| is_bad(b)) && !is_bad("y^7"));
        assert!(slowest < Duration::from_millis(100), "the UI waited {slowest:?}");
        assert!(memory() < before + 120, "{before} MB, then {} MB", memory());
        println!("{before} MB, then {} MB", memory());
        // not begun again, also after another sign-in
        forget(&ctx);
        enable(&ctx, true, true);
        frame(&ctx, |ui| picture(ui, &bombs[0], true));
        assert!(lock(&shared(&ctx)).kept.is_empty() && pid(&ctx).is_none());
    }

    /// What a busy machine does to the helper: it gets no processor time for a while.
    #[cfg(unix)]
    #[test]
    fn a_formula_that_waits_for_the_processor_is_drawn() {
        let ctx = ctx_with(true, true);
        settle(&ctx, |ui| drop(picture(ui, "y^5", true)));
        let id = pid(&ctx).unwrap();
        let signal = |s: &str| assert!(Command::new("/bin/kill").args([s, &id.to_string()]).status().unwrap().success());
        signal("-STOP");
        frame(&ctx, |ui| drop(picture(ui, "y^6", true)));
        std::thread::sleep(Duration::from_secs(1));
        assert!(!idle(&ctx));
        signal("-CONT");
        let mut drawn = false;
        settle(&ctx, |ui| drawn = picture(ui, "y^6", true).is_some());
        assert!(drawn && pid(&ctx) == Some(id) && !is_bad("y^6"));
    }

    /// Runs an ignored test in a process of its own, where no other test takes memory.
    fn alone(name: &str) {
        let o = Command::new(std::env::current_exe().unwrap()).args(["--exact", "--ignored", "--nocapture", &format!("latex::tests::{name}")]).output().unwrap();
        let said = String::from_utf8_lossy(&o.stdout) + String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success() && said.contains("1 passed"), "{said}");
    }

    #[cfg(unix)]
    #[test]
    fn large_pictures_leave_no_memory_behind() {
        alone("memory_of_large_pictures");
    }

    #[test]
    #[ignore = "run by large_pictures_leave_no_memory_behind"]
    fn memory_of_large_pictures() {
        let ctx = ctx_with(true, true);
        settle(&ctx, |ui| drop(picture(ui, "x", true)));
        let (before, mut drawn, mut most) = (memory(), 0, 0);
        for n in 0..200 {
            let mut last = false;
            settle(&ctx, |ui| last = picture(ui, &format!(r"\rule{{{n}sp}}{{0pt}}\rule{{78em}}{{78em}}"), true).is_some());
            drawn += usize::from(last);
            most = most.max(memory());
        }
        println!("{drawn} drawn, {before} MB before, {most} MB at most, {} MB after", memory());
        assert!(drawn == 200 && most < before + 120, "(32 MB are kept, the rest is on its way)");
    }

    /// Resident memory of this process in MB (0 on Windows).
    fn memory() -> u64 {
        let o = Command::new("/bin/ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output();
        o.ok().and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u64>().ok()).unwrap_or(0) / 1024
    }

    /// RaTeX's own bug (`\href` around something of negative width): it does not even end the helper.
    #[test]
    fn a_panic_in_the_layout_leaves_the_source_and_the_next_formula_is_drawn() {
        let ctx = ctx_with(true, true);
        let mut drawn = (true, false);
        settle(&ctx, |ui| drawn = (picture(ui, r"\href{a}{y\kern-9em}", true).is_some(), picture(ui, "y^7", true).is_some()));
        assert_eq!(drawn, (false, true));
        assert!(!is_bad(r"\href{a}{y\kern-9em}"));
    }

    #[test]
    fn without_a_helper_formulas_stay_source_and_are_asked_for_again_later() {
        let ctx = ctx_with(true, true);
        lock(&shared(&ctx)).helper = Some(Arc::new(Helper::new(|| None, MAX_TIME, MAX_REPLY)));
        let mut both = |ui: &mut egui::Ui| (picture(ui, "y^8", true).is_some(), picture(ui, "y^9", true).is_some());
        settle(&ctx, |ui| { both(ui); });
        assert!(lock(&shared(&ctx)).paused.is_some() && !is_bad("y^8"));
        assert!(trouble(&ctx).is_some());
        frame(&ctx, &mut both);
        assert!(idle(&ctx) && lock(&shared(&ctx)).kept.is_empty(), "nothing is asked while it pauses");
        let s = shared(&ctx);
        lock(&s).helper = None;
        lock(&s).paused = Some(Instant::now() - helper::WINDOW);
        let mut drawn = (false, false);
        settle(&ctx, |ui| drawn = both(ui));
        assert_eq!(drawn, (true, true));
    }

    #[cfg(unix)]
    #[test]
    fn a_helper_ended_by_its_sandbox_is_reported_and_the_formula_not_blamed() {
        let ctx = ctx_with(true, true);
        let command = || {
            let mut c = Command::new("/bin/sh");
            c.args(["-c", r"printf '\000\000\000\000'; kill -SYS $$"]);
            Some(c)
        };
        lock(&shared(&ctx)).helper = Some(Arc::new(Helper::new(command, MAX_TIME, MAX_REPLY)));
        settle(&ctx, |ui| assert!(picture(ui, "y^6", true).is_none()));
        assert!(!is_bad("y^6") && trouble(&ctx).unwrap().contains("report"));
        assert!(lock(&shared(&ctx)).paused.is_none(), "others are still drawn");
    }

    #[cfg(unix)]
    #[test]
    fn the_helper_ends_with_the_sign_in_the_switch_and_the_app() {
        for how in ["sign-out", "another server", "switch", "quit"] {
            let (ctx, mut app, mut draw) = app(true);
            let until = Instant::now() + Duration::from_secs(60);
            while pid(&ctx).is_none() || !idle(&ctx) {
                assert!(Instant::now() < until);
                draw(&mut app, vec![]);
                std::thread::sleep(Duration::from_millis(2));
            }
            let id = pid(&ctx).unwrap();
            let old = shared(&ctx); // (as the drawing thread holds it)
            match how {
                "another server" => app.switch_server(crate::servers::Act::Add),
                "sign-out" => app.sign_out_keeping(true, crate::proto::Cmd::Abandon),
                "switch" => {
                    app.settings.show_latex = false;
                    draw(&mut app, vec![]);
                }
                _ => eframe::App::on_exit(&mut app),
            }
            assert!(lock(&old).helper.is_none() && pid(&ctx).is_none() && helper::gone(id), "{how}");
        }
    }

    #[test]
    fn a_deleted_message_leaves_no_formula_and_those_on_screen_do_not_flicker() {
        let ctx = ctx_with(true, true);
        settle(&ctx, |ui| { picture(ui, "secret", true); picture(ui, "stays", true); });
        lock(&shared(&ctx)).busy = true; // (nothing takes what waits)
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
            assert!(show || (s.waiting.is_empty() && s.helper.is_none()));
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
            let (mut still, mut at, until) = (0, None, Instant::now() + Duration::from_secs(60));
            while still < 5 {
                assert!(Instant::now() < until, "still drawing");
                at = draw(app, vec![]);
                still = if idle(&ctx) { still + 1 } else { 0 };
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
        let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -250.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: Default::default() };
        let scroll = vec![vec![egui::Event::PointerMoved(egui::pos2(700.0, 500.0))], vec![], vec![wheel]]; // it is below the first screenful
        let pos = frames(&mut app, scroll).expect("the switch");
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
    fn a_frame_is_asked_for_while_something_is_to_be_dropped() {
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
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            frame(ctx, &mut f);
            if idle(ctx) {
                return frame(ctx, &mut f);
            }
            assert!(Instant::now() < until, "still drawing");
            std::thread::sleep(Duration::from_millis(5));
        }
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
        assert_eq!((frame(&ctx, many), idle(&ctx)), (MAX_KEPT, true));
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
                let held: usize = s.kept.values().map(|(s, _)| match s { Slot::Ready(t, _) => t.resolution().iter().product(), Slot::Waiting => MAX_PIXELS, Slot::Failed => 0 }).sum();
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
        let known = markdown::Known { users: std::rc::Rc::new(["bob".to_string()].into()), ..Default::default() };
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
        for (name, s) in [("small", "x^2".to_string()), ("typical", r"\int_0^\infty e^{-x^2}\,dx = \frac{-b \pm \sqrt{b^2-4ac}}{2a}".into()), ("largest", r"\rule{41em}{41em}".into())] {
            let h = Helper::new(command, MAX_TIME, MAX_REPLY);
            let ask = || {
                let t = Instant::now();
                let Answer::Reply(r) = h.ask(key(&s).encode()) else { panic!("{name}") };
                (std::hint::black_box(image(&r)).expect(name).0.resolution(), t.elapsed().as_secs_f64() * 1e3)
            };
            let (size, first) = ask();
            let mut t: Vec<f64> = (0..1001).map(|_| ask().1).collect();
            t.sort_by(f64::total_cmp);
            println!("{name:<8} {size:?}: first (with the start of the helper) {first:.2} ms, then median {:.3} ms, 99% {:.3} ms, max {:.3} ms", t[500], t[990], t[1000]);
        }
    }
}
