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
}

impl Device {
    /// Signed in at `url` with the session of `c`, its channels listed.
    pub(crate) fn new(url: &str, c: &Client) -> Device {
        Device::with(url, c, Config::default())
    }

    /// As after a start with this settings file.
    pub(crate) fn with(url: &str, c: &Client, cfg: Config) -> Device {
        assert!(local(url));
        let ctx = egui::Context::default();
        crate::theme(&ctx);
        let mut app = App::with_config(ctx, Default::default(), cfg, true);
        // (the number of the newest sign-in is the process's: this one is never the older one)
        (app.login.stay, app.logged_in) = (true, true);
        app.cmd(Cmd::Resume { url: url.into(), token: c.token().into(), pat: false, attempt: u64::MAX });
        let mut d = Device { app, start: Instant::now(), skip: 0.0 };
        while d.app.teams.is_empty() {
            assert!(d.start.elapsed() < Duration::from_secs(60), "not signed in: {}", d.app.status);
            d.app.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        until(std::slice::from_mut(&mut d), "channels, settings and connection", |d| !d[0].app.channels.is_empty() && d[0].app.dsync.prefs_known && d[0].app.notif.status_known);
        d
    }

    /// One frame of the window: what was drawn.
    pub(crate) fn frame(&mut self, events: Vec<egui::Event>) -> Vec<egui::epaint::ClippedShape> {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 900.0));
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

    /// A click on this text.
    pub(crate) fn click(&mut self, text: &str) {
        let pos = self.all(text).pop().unwrap_or_else(|| panic!("no {text:?} in the window"));
        self.press(pos);
    }

    pub(crate) fn press(&mut self, pos: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for events in [vec![egui::Event::PointerMoved(pos)], vec![button(true)], vec![button(false)], vec![]] {
            self.frame(events);
        }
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
pub(crate) fn until(all: &mut [Device], what: &str, is: impl Fn(&[Device]) -> bool) {
    within(40, all, what, is);
}

pub(crate) fn within(secs: u64, all: &mut [Device], what: &str, is: impl Fn(&[Device]) -> bool) {
    let start = Instant::now();
    while !is(all) {
        assert!(start.elapsed() < Duration::from_secs(secs), "no {what}; status: {:?}", all.iter().map(|d| (&d.app.status, &d.app.draft)).collect::<Vec<_>>());
        all.iter_mut().for_each(|d| drop(d.frame(vec![])));
        std::thread::sleep(Duration::from_millis(10));
    }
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
