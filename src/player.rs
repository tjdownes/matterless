// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The in-window video player: a modal with the picture, a seek bar, play/pause, time and volume. The helper process decodes; this module
//! decides which picture is on screen. Sound drives the clock (the position the sound device has reached); a video without sound, or whose
//! sound ended or failed, runs on the wall clock. Of the pictures that are due the newest is shown and older ones are dropped.

use crate::api::FileInfo;
use crate::audio::{self, AudioOut};
use crate::video::{Event, Session, VFrame};
use crate::{ACCENT, BORDER, FAINT, MUTED, PANEL, RAISED, TEXT, media};
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, FontId, Layout, Margin, RichText, Sense, Stroke, vec2};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Volume and mute are kept between videos (until the app closes).
pub struct VideoPrefs {
    pub volume: f32,
    pub muted: bool,
}

impl Default for VideoPrefs {
    fn default() -> Self {
        VideoPrefs { volume: 1.0, muted: false }
    }
}

/// While the seek bar is dragged, a keyframe seek is sent at most this often.
const SCRUB_EVERY: Duration = Duration::from_millis(80);
/// Playing, but the clock and the picture have not moved for this long: give up with a message.
const NO_PROGRESS: Duration = Duration::from_secs(20);
const SKIP_MS: i64 = 5000;

// ---- pure logic ----

/// `m:ss`, or `h:mm:ss` from an hour on.
pub fn fmt_time(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// Position in the video for a pointer at `x` over a bar that starts at `left` and is `width` wide.
pub fn seek_target(x: f32, left: f32, width: f32, duration_ms: i64) -> i64 {
    if width <= 0.0 || duration_ms <= 0 {
        return 0;
    }
    (f64::from(((x - left) / width).clamp(0.0, 1.0)) * duration_ms as f64) as i64
}

/// The size a picture of `aspect` (width / height) gets inside `max`: as large as fits, either way (small clips are enlarged).
pub fn fit_box(aspect: f32, max: egui::Vec2) -> egui::Vec2 {
    let aspect = if aspect.is_finite() && aspect > 0.0 { aspect } else { 16.0 / 9.0 };
    if max.x / max.y > aspect { vec2(max.y * aspect, max.y) } else { vec2(max.x, max.x / aspect) }
}

/// Time when there is no sound to follow (or it has ended): the position moves with the clock on the wall while running.
#[derive(Default)]
pub struct WallClock {
    base_ms: i64,
    since: Option<Instant>,
}

impl WallClock {
    pub fn pos(&self, now: Instant) -> i64 {
        self.base_ms + self.since.map_or(0, |s| now.saturating_duration_since(s).as_millis() as i64)
    }
    pub fn pause(&mut self, now: Instant) {
        self.base_ms = self.pos(now);
        self.since = None;
    }
    pub fn resume(&mut self, now: Instant) {
        if self.since.is_none() {
            self.since = Some(now);
        }
    }
    /// Move to `ms`, keeping running or stopped.
    pub fn seek(&mut self, ms: i64, now: Instant) {
        self.base_ms = ms;
        self.since = self.since.map(|_| now);
    }
}

/// Decoded pictures waiting for their time. One is held back (not yet due) while the channel behind it fills.
#[derive(Default)]
pub struct FrameQueue {
    held: Option<VFrame>,
    /// After a seek the first picture is shown at once, however early it is: a paused player must still show where it jumped to.
    force: bool,
}

impl FrameQueue {
    pub fn arm(&mut self) {
        self.held = None;
        self.force = true;
    }

    pub fn has_held(&self) -> bool {
        self.held.is_some()
    }

    /// The newest picture of seek `seq` that is due at `clock_ms` (older due ones are dropped, stale ones too), and how many
    /// milliseconds until the next one is due, if one is waiting.
    pub fn take_due(&mut self, clock_ms: i64, seq: u32, mut pull: impl FnMut() -> Option<VFrame>) -> (Option<VFrame>, Option<i64>) {
        let mut shown = None;
        for _ in 0..400 {
            let Some(f) = self.held.take().or_else(&mut pull) else { return (shown, None) };
            if f.seq != seq {
                continue;
            }
            if f.pts_ms <= clock_ms || self.force {
                self.force = false;
                shown = Some(f);
            } else {
                let wait = f.pts_ms - clock_ms;
                self.held = Some(f);
                return (shown, Some(wait));
            }
        }
        (shown, Some(0)) // a flood of due pictures: carry on next frame
    }
}

// ---- the player ----

enum State {
    Downloading,
    Open,
    Failed(String),
}

struct Scrub {
    target_ms: i64,
    was_playing: bool,
    last_sent: Instant,
}

pub struct Player {
    id: String,
    title: String,
    /// Shape of the picture before the first frame is known.
    hint_aspect: f32,
    state: State,
    sess: Option<Session>,
    audio: Option<AudioOut>,
    /// Why there is no sound, when it is not simply the video's choice.
    note: Option<String>,
    meta: bool,
    duration_ms: i64,
    /// The sound device is the clock.
    audio_clock: bool,
    wall: WallClock,
    playing: bool,
    eof: bool,
    ended: bool,
    queue: FrameQueue,
    tex: Option<egui::TextureHandle>,
    frame_aspect: Option<f32>,
    scrub: Option<Scrub>,
    progress: (i64, Instant),
    /// The audio clock's last position and when it last moved (to notice sound that ran out while pictures are still waiting).
    audio_stall: (i64, Instant),
    last_update: Instant,
}

impl Player {
    pub fn new(f: &FileInfo) -> Player {
        let aspect = if f.width > 0 && f.height > 0 { f.width as f32 / f.height as f32 } else { 16.0 / 9.0 };
        Player {
            id: f.id.clone(),
            title: format!("{} ({})", crate::clean_name(&f.name), media::human_size(f.size)),
            hint_aspect: aspect,
            state: State::Downloading,
            sess: None,
            audio: None,
            note: None,
            meta: false,
            duration_ms: 0,
            audio_clock: false,
            wall: WallClock::default(),
            playing: false,
            eof: false,
            ended: false,
            queue: FrameQueue::default(),
            tex: None,
            frame_aspect: None,
            scrub: None,
            progress: (0, Instant::now()),
            audio_stall: (0, Instant::now()),
            last_update: Instant::now(),
        }
    }

    pub fn file_id(&self) -> &str {
        &self.id
    }

    /// The whole file arrived (or did not): open the sound device and start the helper.
    pub fn on_bytes(&mut self, ctx: &egui::Context, bytes: Result<Arc<Vec<u8>>, String>) {
        if !matches!(self.state, State::Downloading) {
            return;
        }
        let bytes = match bytes {
            Ok(b) => b,
            Err(e) => return self.fail(format!("The video could not be downloaded: {e}")),
        };
        match AudioOut::open() {
            Ok(a) => self.audio = Some(a),
            Err(e) => self.note = Some(e),
        }
        let c = ctx.clone();
        let ring = self.audio.as_ref().map(|a| (a.ring.clone(), a.rate));
        match Session::start(bytes, ring, move || c.request_repaint()) {
            Ok(s) => {
                self.sess = Some(s);
                self.state = State::Open;
            }
            Err(e) => self.fail(e),
        }
    }

    fn fail(&mut self, why: String) {
        self.sess = None; // kills the helper
        self.audio = None;
        self.playing = false;
        self.state = State::Failed(why);
    }

    fn can_hear(&self) -> bool {
        self.audio.is_some()
    }

    fn clock_ms(&self, now: Instant) -> i64 {
        let ms = match (&self.audio, self.audio_clock) {
            (Some(a), true) => a.position_ms(),
            _ => self.wall.pos(now),
        };
        ms.clamp(0, self.duration_ms.max(0))
    }

    fn set_playing(&mut self, on: bool, now: Instant) {
        if !self.meta || self.sess.is_none() {
            return;
        }
        if on && self.ended {
            self.seek(0, true, now);
        }
        self.playing = on;
        if on {
            self.wall.resume(now);
        } else {
            self.wall.pause(now);
        }
        if let Some(a) = &self.audio {
            audio::lock(&a.ring).set_paused(!on);
        }
        if let Some(s) = &self.sess {
            s.set_paused(!on);
        }
        self.progress = (self.clock_ms(now), now);
    }

    fn seek(&mut self, ms: i64, exact: bool, now: Instant) {
        let Some(s) = self.sess.as_mut() else { return };
        let ms = ms.clamp(0, self.duration_ms.max(0));
        let audio = &self.audio;
        s.seek(ms, exact, |seq| {
            if let Some(a) = audio {
                audio::lock(&a.ring).flush(seq, ms);
            }
        });
        // the sound is the clock again after a seek, if it can be
        if let Some(a) = &self.audio {
            self.audio_clock = !a.failed();
        }
        self.wall.seek(ms, now);
        self.queue.arm();
        self.eof = false;
        self.ended = false;
        self.progress = (ms, now);
    }

    fn start_playing(&mut self, now: Instant) {
        self.playing = true;
        self.wall.resume(now);
        if let Some(a) = &self.audio {
            audio::lock(&a.ring).set_paused(false);
        }
        self.progress = (0, now);
    }

    /// Take what the helper has sent, move the clock, pick the picture. Returns when the next look is due.
    fn update(&mut self, ctx: &egui::Context, prefs: &VideoPrefs, now: Instant) -> Option<Duration> {
        if let Some(a) = &self.audio {
            a.set_gain(prefs.volume, prefs.muted);
        }
        let events: Vec<Event> = self.sess.as_ref().map(|s| s.events.try_iter().collect()).unwrap_or_default();
        for e in events {
            match e {
                Event::Meta { duration_ms, has_audio } => {
                    self.meta = true;
                    self.duration_ms = duration_ms;
                    if has_audio && self.audio.is_some() {
                        self.audio_clock = true;
                    } else if has_audio {
                        self.note.get_or_insert_with(|| "this video's sound cannot be played".into());
                    } else {
                        self.note = None;
                        self.audio = None; // nothing to play: do not keep the device open
                    }
                    self.start_playing(now);
                }
                Event::Eof(seq) if self.sess.as_ref().is_some_and(|s| s.seq() == seq) => self.eof = true,
                Event::Eof(_) => {}
                Event::Failed(why) => {
                    self.fail(why);
                    return None;
                }
            }
        }
        if !self.meta || self.sess.is_none() {
            return None;
        }
        // the sound device went away: carry on without it, from where it was
        if self.audio.as_ref().is_some_and(|a| a.failed()) && self.audio_clock {
            let pos = self.clock_ms(now);
            if let Some(a) = &self.audio {
                audio::lock(&a.ring).set_discard();
            }
            self.audio_clock = false;
            self.wall.seek(pos, now);
            self.note = Some("the sound device stopped working".into());
        }
        // the sound ended before the picture did: the wall clock takes over from where the sound stopped
        if self.audio_clock && self.eof && self.audio.as_ref().is_some_and(|a| audio::lock(&a.ring).buffered_frames() == 0) {
            let pos = self.clock_ms(now);
            self.audio_clock = false;
            self.wall.seek(pos, now);
        }
        let clock = match &self.scrub {
            Some(s) => s.target_ms,
            None => self.clock_ms(now),
        };
        // asleep (laptop lid) or not drawn for a while: the no-progress timers must not count that time
        if now.saturating_duration_since(self.last_update) > Duration::from_secs(2) {
            self.progress = (self.progress.0, now);
            self.audio_stall = (self.audio_stall.0, now);
        }
        self.last_update = now;
        let seq = self.sess.as_ref().map_or(0, Session::seq);
        let (shown, next_due) = {
            let frames = self.sess.as_ref().map(|s| &s.frames);
            self.queue.take_due(clock, seq, || frames.and_then(|f| f.try_recv().ok()))
        };
        if let Some(f) = shown {
            self.show_frame(ctx, f);
            self.progress = (clock, now);
        }
        // The sound ran dry while pictures wait (sound shorter than the picture, or starting late): the sound clock would stand still
        // for ever, so time carries on from the wall clock and the rest of the sound is dropped until the next seek.
        if self.playing && self.audio_clock && next_due.is_some() && self.audio.as_ref().is_some_and(|a| audio::lock(&a.ring).buffered_frames() == 0) {
            if clock != self.audio_stall.0 {
                self.audio_stall = (clock, now);
            } else if now.saturating_duration_since(self.audio_stall.1) > Duration::from_millis(300) {
                if let Some(a) = &self.audio {
                    audio::lock(&a.ring).flush(u32::MAX, clock);
                }
                self.audio_clock = false;
                self.wall.seek(clock, now);
            }
        } else {
            self.audio_stall = (clock, now);
        }
        if self.playing && !self.ended {
            if self.eof && next_due.is_none() && !self.queue.has_held() && (!self.audio_clock || self.audio.as_ref().is_none_or(|a| audio::lock(&a.ring).buffered_frames() == 0)) {
                self.ended = true;
                self.playing = false;
                self.wall.pause(now);
                if let Some(a) = &self.audio {
                    audio::lock(&a.ring).set_paused(true);
                }
                if let Some(s) = &self.sess {
                    s.set_idle(true);
                }
            } else if clock != self.progress.0 {
                self.progress = (clock, now);
            } else if now.saturating_duration_since(self.progress.1) > NO_PROGRESS {
                self.fail("This video stopped moving. Its sound and picture may be stored too far apart to play.".into());
                return None;
            }
        }
        if self.playing {
            Some(Duration::from_millis(next_due.map_or(100, |d| d.clamp(1, 100)) as u64))
        } else {
            None
        }
    }

    fn show_frame(&mut self, ctx: &egui::Context, f: VFrame) {
        let img = egui::ColorImage::from_rgba_unmultiplied([f.w, f.h], &f.rgba);
        match &mut self.tex {
            Some(t) => t.set(img, egui::TextureOptions::LINEAR),
            None => self.tex = Some(ctx.load_texture("video-frame", img, egui::TextureOptions::LINEAR)),
        }
        self.frame_aspect = Some(f.w as f32 / f.h.max(1) as f32);
    }

    /// Draw the player over the window. Returns true when it should be closed (Esc or a click outside).
    pub fn show(&mut self, ui: &mut egui::Ui, prefs: &mut VideoPrefs) -> bool {
        let ctx = ui.ctx().clone();
        let now = Instant::now();
        // keys: the message box behind must not see them
        let (mut toggle, mut jump) = (false, 0i64);
        ctx.input_mut(|i| {
            toggle = i.consume_key(egui::Modifiers::NONE, egui::Key::Space);
            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft) {
                jump = -SKIP_MS;
            }
            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight) {
                jump = SKIP_MS;
            }
            i.events.retain(|e| !matches!(e, egui::Event::Text(t) if t == " "));
        });
        if self.meta {
            if toggle {
                let on = !self.playing;
                self.set_playing(on, now);
            }
            if jump != 0 {
                let to = self.scrub.as_ref().map_or_else(|| self.clock_ms(now), |s| s.target_ms) + jump;
                self.seek(to, true, now);
            }
        }
        let wait = self.update(&ctx, prefs, now);
        if let Some(w) = wait {
            ctx.request_repaint_after(w);
        }
        let screen = ctx.content_rect().size();
        let resp = egui::Modal::new(ui.make_persistent_id("video_player"))
            .frame(egui::Frame::new().fill(PANEL).stroke(Stroke::new(1.0, BORDER)).corner_radius(12).inner_margin(Margin::same(12)))
            .show(&ctx, |ui| self.body(ui, prefs, screen, now));
        resp.should_close()
    }

    fn body(&mut self, ui: &mut egui::Ui, prefs: &mut VideoPrefs, screen: egui::Vec2, now: Instant) {
        let max = vec2((screen.x * 0.82).max(360.0), (screen.y * 0.66).max(200.0));
        let size = fit_box(self.frame_aspect.unwrap_or(self.hint_aspect), max);
        let width = size.x.max(380.0);
        ui.set_width(width);
        let (rect, _) = ui.allocate_exact_size(vec2(width, size.y), Sense::hover());
        ui.painter().rect_filled(rect, CornerRadius::same(8), Color32::BLACK);
        let shown = egui::Rect::from_center_size(rect.center(), size);
        if let Some(t) = &self.tex {
            ui.painter().image(t.id(), shown, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        }
        let say = |text: &str, color: Color32| {
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(13.0), color);
        };
        match &self.state {
            State::Downloading => say("Loading video…", FAINT),
            State::Failed(why) => say(why, Color32::from_rgb(0xff, 0xb0, 0xa8)),
            State::Open if !self.meta => say("Starting…", FAINT),
            State::Open => {}
        }
        if self.meta && self.tex.is_none() && !matches!(self.state, State::Failed(_)) {
            say("Loading video…", FAINT);
        }
        ui.add_space(8.0);
        if self.meta && matches!(self.state, State::Open) {
            self.seek_bar(ui, width, now);
            ui.add_space(4.0);
            self.controls(ui, prefs, width, now);
        }
        ui.add_space(4.0);
        let mut line = self.title.clone();
        if let Some(n) = &self.note {
            line.push_str(&format!(" · No sound: {n}."));
        }
        ui.label(RichText::new(line).size(12.0).color(MUTED));
    }

    fn controls(&mut self, ui: &mut egui::Ui, prefs: &mut VideoPrefs, width: f32, now: Instant) {
        ui.allocate_ui_with_layout(vec2(width, 28.0), Layout::left_to_right(Align::Center), |ui| {
            let label = if self.ended { "Replay" } else if self.playing { "Pause" } else { "Play" };
            if ui.add_sized(vec2(64.0, 26.0), egui::Button::new(RichText::new(label).color(TEXT))).on_hover_text("Space").clicked() {
                let on = !self.playing;
                self.set_playing(on, now);
            }
            let shown = self.scrub.as_ref().map_or_else(|| self.clock_ms(now), |s| s.target_ms);
            ui.label(RichText::new(format!("{} / {}", fmt_time(shown), fmt_time(self.duration_ms))).size(12.5).color(MUTED).monospace());
            if self.can_hear() {
                let rest = ui.available_width() - 64.0 - 100.0 - 16.0;
                ui.add_space(rest.max(8.0));
                if ui.add_sized(vec2(64.0, 26.0), egui::Button::new(RichText::new(if prefs.muted { "Unmute" } else { "Mute" }).color(TEXT))).clicked() {
                    prefs.muted = !prefs.muted;
                }
                ui.spacing_mut().slider_width = 90.0;
                if ui.add(egui::Slider::new(&mut prefs.volume, 0.0..=1.0).show_value(false)).changed() && prefs.muted && prefs.volume > 0.0 {
                    prefs.muted = false; // moving the slider up is asking to hear it
                }
            }
        });
    }

    fn seek_bar(&mut self, ui: &mut egui::Ui, width: f32, now: Instant) {
        let (rect, resp) = ui.allocate_exact_size(vec2(width, 20.0), Sense::click_and_drag());
        let frac = if self.duration_ms > 0 {
            let pos = self.scrub.as_ref().map_or_else(|| self.clock_ms(now), |s| s.target_ms);
            (pos as f32 / self.duration_ms as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let track = egui::Rect::from_center_size(rect.center(), vec2(width, 6.0));
        let done = egui::Rect::from_min_max(track.min, egui::pos2(track.min.x + track.width() * frac, track.max.y));
        ui.painter().rect_filled(track, CornerRadius::same(3), RAISED);
        ui.painter().rect_filled(done, CornerRadius::same(3), ACCENT);
        ui.painter().circle_filled(egui::pos2(done.max.x, rect.center().y), if resp.hovered() || self.scrub.is_some() { 8.0 } else { 6.0 }, Color32::WHITE);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let target = resp.interact_pointer_pos().map(|p| seek_target(p.x, track.min.x, track.width(), self.duration_ms));
        let Some(target) = target else { return };
        if resp.drag_started() {
            // scrubbing pauses; a keyframe seek is sent now and then, and the exact one when the button is let go
            self.scrub = Some(Scrub { target_ms: target, was_playing: self.playing, last_sent: now - SCRUB_EVERY });
            if self.playing {
                self.set_playing(false, now);
            }
        }
        if resp.dragged() {
            let due = self.scrub.as_ref().is_some_and(|s| s.target_ms != target && now.saturating_duration_since(s.last_sent) >= SCRUB_EVERY);
            if let Some(s) = self.scrub.as_mut() {
                s.target_ms = target;
                if due {
                    s.last_sent = now;
                }
            }
            if due {
                self.seek(target, false, now);
            }
        }
        if resp.drag_stopped() {
            if let Some(s) = self.scrub.take() {
                self.seek(target, true, now);
                if s.was_playing {
                    self.set_playing(true, now);
                }
            }
        } else if resp.clicked() {
            self.seek(target, true, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    fn frame(seq: u32, pts: i64) -> VFrame {
        VFrame { seq, pts_ms: pts, w: 2, h: 2, rgba: vec![0; 16] }
    }

    fn pull_from(v: &mut VecDeque<VFrame>) -> impl FnMut() -> Option<VFrame> + '_ {
        move || v.pop_front()
    }

    #[test]
    fn times_read_naturally() {
        assert_eq!(fmt_time(0), "0:00");
        assert_eq!(fmt_time(-5), "0:00");
        assert_eq!(fmt_time(65_900), "1:05");
        assert_eq!(fmt_time(3_600_000), "1:00:00");
        assert_eq!(fmt_time(3_725_000), "1:02:05");
    }

    #[test]
    fn the_bar_maps_the_pointer_to_a_position() {
        assert_eq!(seek_target(100.0, 100.0, 200.0, 60_000), 0);
        assert_eq!(seek_target(200.0, 100.0, 200.0, 60_000), 30_000);
        assert_eq!(seek_target(300.0, 100.0, 200.0, 60_000), 60_000);
        assert_eq!(seek_target(-50.0, 100.0, 200.0, 60_000), 0); // outside clamps
        assert_eq!(seek_target(900.0, 100.0, 200.0, 60_000), 60_000);
        assert_eq!(seek_target(150.0, 100.0, 0.0, 60_000), 0); // no width, no duration: no panic
        assert_eq!(seek_target(150.0, 100.0, 200.0, 0), 0);
        assert_eq!(seek_target(f32::NAN, 100.0, 200.0, 60_000), 0);
    }

    #[test]
    fn the_picture_box_keeps_its_shape() {
        let max = vec2(800.0, 400.0);
        assert_eq!(fit_box(2.0, max), vec2(800.0, 400.0));
        assert_eq!(fit_box(1.0, max), vec2(400.0, 400.0)); // square: limited by the height
        assert_eq!(fit_box(4.0, max), vec2(800.0, 200.0)); // wide: limited by the width
        assert_eq!(fit_box(0.0, max), fit_box(16.0 / 9.0, max)); // nonsense falls back
        assert_eq!(fit_box(f32::NAN, max), fit_box(16.0 / 9.0, max));
    }

    #[test]
    fn the_wall_clock_runs_pauses_and_seeks() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let mut c = WallClock::default();
        assert_eq!(c.pos(at(500)), 0); // stopped
        c.resume(at(1000));
        assert_eq!(c.pos(at(1750)), 750);
        c.resume(at(1800)); // resuming a running clock changes nothing
        assert_eq!(c.pos(at(2000)), 1000);
        c.pause(at(2000));
        assert_eq!(c.pos(at(9000)), 1000);
        c.seek(5000, at(9000)); // stays stopped
        assert_eq!(c.pos(at(9500)), 5000);
        c.resume(at(10_000));
        c.seek(100, at(10_500)); // stays running, from the new place
        assert_eq!(c.pos(at(10_700)), 300);
        assert_eq!(c.pos(t0), 100); // time never runs backwards past the anchor
    }

    #[test]
    fn the_newest_due_picture_is_shown_and_late_ones_are_dropped() {
        let mut q = FrameQueue::default();
        let mut v: VecDeque<VFrame> = [frame(0, 0), frame(0, 33), frame(0, 66), frame(0, 100)].into();
        let (shown, next) = q.take_due(70, 0, pull_from(&mut v));
        assert_eq!(shown.map(|f| f.pts_ms), Some(66)); // 0 and 33 were late: dropped
        assert_eq!(next, Some(30)); // 100 is held, due in 30 ms
        assert!(q.has_held());
        // nothing due yet: nothing shown, the held one stays
        let (shown, next) = q.take_due(80, 0, || None);
        assert!(shown.is_none() && next == Some(20));
        let (shown, next) = q.take_due(100, 0, || None);
        assert_eq!(shown.map(|f| f.pts_ms), Some(100));
        assert_eq!(next, None);
    }

    #[test]
    fn stale_pictures_are_dropped_and_the_first_after_a_seek_shows_even_early() {
        let mut q = FrameQueue::default();
        let mut v: VecDeque<VFrame> = [frame(1, 0), frame(1, 10), frame(2, 5000), frame(2, 5033)].into();
        q.arm();
        let (shown, next) = q.take_due(5000, 2, pull_from(&mut v));
        assert_eq!(shown.map(|f| (f.seq, f.pts_ms)), Some((2, 5000)));
        assert_eq!(next, Some(33));
        // paused at the seek target, the first picture is a little late to its clock: still shown
        let mut q = FrameQueue::default();
        q.arm();
        let mut v: VecDeque<VFrame> = [frame(3, 5020), frame(3, 5053)].into();
        let (shown, next) = q.take_due(5000, 3, pull_from(&mut v));
        assert_eq!(shown.map(|f| f.pts_ms), Some(5020));
        assert_eq!(next, Some(53)); // the second is not forced
        // a held picture of an older seek is thrown away by arm()
        q.arm();
        assert!(!q.has_held());
    }

    #[test]
    fn a_flood_of_due_pictures_does_not_freeze_the_window() {
        let mut q = FrameQueue::default();
        let (shown, next) = q.take_due(i64::MAX, 0, || Some(frame(0, 1)));
        assert!(shown.is_some() && next == Some(0)); // gave up after a bounded number, asks to be called again
    }

    #[test]
    fn nothing_comes_out_of_an_empty_queue() {
        let mut q = FrameQueue::default();
        assert_eq!(q.take_due(0, 0, || None).1, None);
    }

    /// Draws the player in each of its states in a headless egui context: layout code must not panic (looks cannot be judged here).
    #[test]
    fn every_state_draws_without_panicking() {
        let ctx = egui::Context::default();
        let mut prefs = VideoPrefs::default();
        let file = FileInfo { id: "f".into(), name: "clip\u{202E}.mp4".into(), size: 1 << 20, width: 1920, height: 1080, ..Default::default() };
        let mut p = Player::new(&file);
        let frame = |p: &mut Player, prefs: &mut VideoPrefs, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), vec2(1000.0, 700.0))), events, ..Default::default() };
            let mut closed = false;
            ctx.run_ui(input, |ui| closed = p.show(ui, prefs)).textures_delta.clear();
            closed
        };
        assert!(!frame(&mut p, &mut prefs, vec![])); // downloading
        p.on_bytes(&ctx, Err("no network".into()));
        assert!(matches!(p.state, State::Failed(_)));
        assert!(!frame(&mut p, &mut prefs, vec![]));
        // opened with metadata, a picture, a scrub in progress, no helper behind it
        let mut p = Player::new(&file);
        (p.state, p.meta, p.duration_ms, p.playing) = (State::Open, true, 90_000, true);
        let t = Instant::now();
        p.show_frame(&ctx, VFrame { seq: 0, pts_ms: 0, w: 4, h: 4, rgba: vec![255; 64] });
        assert!(!frame(&mut p, &mut prefs, vec![]));
        p.scrub = Some(Scrub { target_ms: 45_000, was_playing: true, last_sent: t });
        assert!(!frame(&mut p, &mut prefs, vec![]));
        p.ended = true;
        p.duration_ms = 0; // a zero length must not divide by zero
        assert!(!frame(&mut p, &mut prefs, vec![]));
        // the space bar and arrows are taken by the player, Esc closes it
        let key = |k| egui::Event::Key { key: k, physical_key: Some(k), pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        assert!(!frame(&mut p, &mut prefs, vec![key(egui::Key::Space), key(egui::Key::ArrowLeft), key(egui::Key::ArrowRight)]));
        assert!(frame(&mut p, &mut prefs, vec![key(egui::Key::Escape)]));
    }
}
