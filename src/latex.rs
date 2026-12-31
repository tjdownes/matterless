// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! LaTeX formulas in messages: `latex` and `tex` code blocks, and `$...$` in text, unless the user switches them off,
//! when the server allows them (`EnableLatex`, `EnableInlineLatex`), as in the web app.
//!
//! The source is hostile input and the library that reads it is young, so nothing here looks at it: `latex-helper`, a process of its own
//! with hard limits on memory and time, parses, lays out and paints. What it refuses, and what ends it, stays on screen as its source.
//! Formulas are asked for on a thread, one at a time, and kept.

use crate::sync::lock;
use crate::helper::{self, Answer, Helper};
use crate::latex_proto::{MAX_PIXELS, MAX_REPLY, MAX_SOURCE, Request, decode_picture};
use crate::{custom_emoji, markdown, settings, video};
use eframe::egui::{self, Color32, ColorImage, TextureHandle, Vec2};
use pulldown_cmark::{Event, Parser};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{BuildHasher, RandomState};
use std::ops::Range;
use std::process::Command;
use std::sync::{Arc, LazyLock, Mutex};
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
mod tests;
