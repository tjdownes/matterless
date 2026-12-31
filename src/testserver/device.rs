// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The whole app (window code, worker, live connection) signed in to the test server, and a way to take its network away.

use super::*;
use crate::{App, store::Config};
use eframe::egui;
use std::net::{Shutdown, TcpListener, TcpStream};

pub(crate) struct Device {
    pub(crate) app: App,
    start: Instant,
    /// Added to the app's clock (seconds).
    pub(crate) skip: f64,
    /// The window's (a tall one shows a long page without scrolling).
    pub(crate) size: egui::Vec2,
}

impl Device {
    /// Signed in at `url` with the session of `c`, its channels listed.
    pub(crate) fn new(url: &str, c: &Client) -> Device {
        Device::with(url, c, Config::default())
    }

    /// As after a start with this settings file.
    pub(crate) fn with(url: &str, c: &Client, cfg: Config) -> Device {
        assert!(local(url));
        let mut d = Device::start(cfg);
        // (the number of the newest sign-in is the process's: this one is never the older one)
        (d.app.login.stay, d.app.logged_in) = (true, true);
        d.app.cmd(Cmd::Resume { url: url.into(), token: c.token().into(), pat: false, attempt: u64::MAX, offline: false });
        d.ready();
        d
    }

    /// Not signed in: at the login page.
    pub(crate) fn start(cfg: Config) -> Device {
        let ctx = egui::Context::default();
        crate::theme(&ctx);
        Device { app: App::with_config(ctx, Default::default(), cfg, true), start: Instant::now(), skip: 0.0, size: egui::vec2(1280.0, 900.0) }
    }

    /// Signs in on the login page: with a password, or (no user name) an access token.
    pub(crate) fn log_in(&mut self, url: &str, user: &str, secret: &str) {
        assert!(local(url));
        self.app.login.use_token = user.is_empty();
        self.app.login.url = url.into();
        if user.is_empty() {
            self.app.login.pat = secret.into();
        } else {
            (self.app.login.user, self.app.login.pass) = (user.into(), secret.into());
        }
        self.click("Log in");
        self.ready();
    }

    fn ready(&mut self) {
        let start = Instant::now();
        while self.app.teams.is_empty() {
            assert!(start.elapsed() < Duration::from_secs(60), "not signed in: {}", self.app.status);
            self.app.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        while self.app.channels.is_empty() || !self.app.dsync.prefs_known || !self.app.missed.status_known {
            let a = &self.app;
            assert!(start.elapsed() < Duration::from_secs(100), "not ready: {} channels, settings {}, connection {}, status {:?}", a.channels.len(), a.dsync.prefs_known, a.missed.status_known, a.status);
            drop(self.frame(vec![]));
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// One frame of the window: what was drawn.
    pub(crate) fn frame(&mut self, events: Vec<egui::Event>) -> Vec<egui::epaint::ClippedShape> {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, self.size);
        let input = egui::RawInput { time: Some(self.start.elapsed().as_secs_f64() + self.skip), screen_rect: Some(rect), events, ..Default::default() };
        let app = &mut self.app;
        let mut out = app.ctx.clone().run_ui(input, |ui| app.main_ui(ui));
        out.textures_delta.clear();
        out.shapes
    }

    /// Where this text stands in the window, in the order drawn (the last one is on top).
    pub(crate) fn all(&mut self, text: &str) -> Vec<egui::Pos2> {
        self.frame(vec![]).iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { (t.galley.text() == text).then(|| t.visual_bounding_rect().center()) } else { None }).collect()
    }

    /// How wide this (last drawn) text is.
    pub(crate) fn width(&mut self, text: &str) -> f32 {
        self.frame(vec![]).iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { (t.galley.text() == text).then(|| t.visual_bounding_rect().width()) } else { None }).next_back().unwrap_or(0.0)
    }

    /// A click on this text.
    #[track_caller]
    pub(crate) fn click(&mut self, text: &str) {
        let pos = self.all(text).pop().unwrap_or_else(|| panic!("no {text:?} in the window"));
        self.press(pos);
    }

    /// Every text in the window.
    pub(crate) fn texts(&mut self) -> Vec<String> {
        self.frame(vec![]).iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect()
    }

    /// Runs the app until a text in the window contains `what`; fails after 60 s.
    #[track_caller]
    pub(crate) fn wait_for(&mut self, what: &str) {
        let start = Instant::now();
        while !self.texts().iter().any(|t| t.contains(what)) {
            assert!(start.elapsed() < Duration::from_secs(60), "no {what:?} in {:?}", self.texts());
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Types into the (last drawn) box with this label, in place of what is there.
    pub(crate) fn type_in(&mut self, label: &str, text: &str) {
        self.tap(&format!("field {label}"));
        self.replace(text);
    }

    /// Types into the box that has the focus, in place of what is there.
    pub(crate) fn replace(&mut self, text: &str) {
        let all = |pressed| egui::Event::Key { key: egui::Key::A, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND };
        self.frame(vec![all(true), all(false)]);
        self.frame(vec![egui::Event::Text(text.into())]);
        self.frame(vec![]);
    }

    /// A click on the (last drawn) control with this name in `icons::SEEN`: what has a picture and no text.
    #[track_caller]
    pub(crate) fn tap(&mut self, name: &str) {
        crate::icons::SEEN.with(|s| s.borrow_mut().clear());
        self.frame(vec![]);
        let at = crate::icons::SEEN.with(|s| s.borrow().iter().rev().find(|(l, _)| l == name).map(|s| s.1.center()));
        self.press(at.unwrap_or_else(|| panic!("no {name:?} in the window")));
    }

    /// A click on a button of the bar over the message with this text ("Reply", "Save", "More actions").
    #[track_caller]
    pub(crate) fn tool(&mut self, message: &str, tool: &str) {
        let at = self.all(message).pop().unwrap_or_else(|| panic!("no message {message:?} in the window"));
        self.frame(vec![egui::Event::PointerMoved(at)]);
        self.tap(&format!("tool {tool}"));
    }

    /// A choice in the "More actions" menu of the message with this text.
    #[track_caller]
    pub(crate) fn menu(&mut self, message: &str, item: &str) {
        self.tool(message, "More actions");
        self.click(item);
    }

    pub(crate) fn press(&mut self, pos: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for events in [vec![egui::Event::PointerMoved(pos)], vec![button(true)], vec![button(false)], vec![]] {
            self.frame(events);
        }
    }

    /// Turns the wheel down over this text, to bring up what is below it.
    #[track_caller]
    pub(crate) fn scroll(&mut self, over: &str, by: f32) {
        let at = self.all(over).pop().unwrap_or_else(|| panic!("no {over:?} in the window"));
        self.frame(vec![egui::Event::PointerMoved(at)]);
        self.frame(vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -by), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: Default::default() }]);
        rest(std::slice::from_mut(self), 0.5);
    }

    /// Presses this text once it is there and stands still; what is under `x` is scrolled down to it.
    pub(crate) fn press_below(&mut self, x: f32, text: &str) {
        let start = Instant::now();
        let mut last = None;
        loop {
            let at = self.all(text).pop().filter(|p| p.y < 850.0); // (not at the edge, where it may be cut off)
            match at {
                Some(pos) if at == last => return self.press(pos),
                Some(_) => {}
                None => {
                    let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -60.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: Default::default() };
                    self.frame(vec![egui::Event::PointerMoved(egui::pos2(x, 450.0)), wheel]);
                }
            }
            assert!(start.elapsed() < Duration::from_secs(30), "no {text:?} in the window; status: {}", self.app.status);
            last = at;
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub(crate) fn open(&mut self, channel: &str) {
        self.app.open_channel(channel.into());
        until(std::slice::from_mut(self), "messages", |d| d[0].app.list.known);
    }

    /// Enter in the message box (`thread`: the reply box).
    pub(crate) fn enter(&mut self, thread: bool) {
        (0..3).for_each(|_| drop(self.frame(vec![])));
        let id = self.app.boxes.ids[usize::from(thread)].expect("the box");
        self.app.ctx.memory_mut(|m| m.request_focus(id));
        self.frame(vec![]);
        for pressed in [true, false] {
            self.frame(vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE }]);
        }
    }
}

/// Runs the apps until this is so; fails after 40 s.
#[track_caller]
pub(crate) fn until(all: &mut [Device], what: &str, is: impl Fn(&[Device]) -> bool) {
    within(40, all, what, is);
}

#[track_caller]
pub(crate) fn within(secs: u64, all: &mut [Device], what: &str, is: impl Fn(&[Device]) -> bool) {
    let start = Instant::now();
    while !is(all) {
        assert!(start.elapsed() < Duration::from_secs(secs), "no {what}; status: {:?}; uploads in flight: {}, attached: {:?}", all.iter().map(|d| (&d.app.status, &d.app.draft)).collect::<Vec<_>>(), crate::attach::IN_FLIGHT.load(std::sync::atomic::Ordering::Relaxed), all.iter().flat_map(|d| d.app.all_atts().map(|a| (&a.name, &a.up))).collect::<Vec<_>>());
        all.iter_mut().for_each(|d| drop(d.frame(vec![])));
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Runs the apps until the `n`th one shows this text.
#[track_caller]
pub(crate) fn shown(all: &mut [Device], n: usize, text: &str) {
    let start = Instant::now();
    while all[n].all(text).is_empty() {
        assert!(start.elapsed() < Duration::from_secs(40), "no {text:?} in the window: {:?}", all[n].texts());
        rest(all, 0.05);
    }
    rest(all, 0.3); // (it may still move)
}

/// Runs the apps for a while.
pub(crate) fn rest(all: &mut [Device], secs: f64) {
    let start = Instant::now();
    while start.elapsed().as_secs_f64() < secs {
        all.iter_mut().for_each(|d| drop(d.frame(vec![])));
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The way from one app to the server, which can be cut.
#[derive(Default)]
struct Wire {
    down: bool,
    open: Vec<TcpStream>,
}

pub(crate) struct Relay {
    pub(crate) url: String,
    wire: Arc<Mutex<Wire>>,
}

impl Relay {
    pub(crate) fn new(s: &Server) -> Relay {
        let to = s.url.strip_prefix("http://").unwrap().to_string();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let wire = Arc::new(Mutex::new(Wire::default()));
        let shared = wire.clone();
        std::thread::spawn(move || {
            for from in listener.incoming().flatten() {
                let mut w = shared.lock().unwrap();
                if w.down {
                    continue; // closed
                }
                let Ok(to) = TcpStream::connect(&to) else { continue };
                for (a, b) in [(&from, &to), (&to, &from)] {
                    let (mut a, mut b) = (a.try_clone().unwrap(), b.try_clone().unwrap());
                    std::thread::spawn(move || {
                        let _ = std::io::copy(&mut a, &mut b);
                        let _ = b.shutdown(Shutdown::Write);
                    });
                }
                w.open.extend([from, to]);
            }
        });
        Relay { url, wire }
    }

    pub(crate) fn cut(&self, down: bool) {
        let mut w = self.wire.lock().unwrap();
        w.down = down;
        w.open.drain(..).for_each(|s| drop(s.shutdown(Shutdown::Both)));
    }
}
