// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The tray (menu bar) icon and "closing the window hides it there" (spec 076). Both are off by default. The icon shows the same unread
//! and mention state as the taskbar badge, and offers Open and Quit. The platform code is `tray-icon` (on Linux its StatusNotifierItem
//! backend over D-Bus, so no GTK).

use super::*;
use std::sync::atomic::AtomicBool;
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// What other threads (and the OS) ask of the window. Read by `App` on the UI thread.
#[derive(Default)]
pub struct Signals {
    /// Bring the window up: tray "Open", a second launch, a Dock click.
    show: AtomicBool,
    /// The next close request is a real quit, not the window's close button.
    quit: AtomicBool,
}

impl Signals {
    pub fn show(&self, ctx: &egui::Context) {
        self.show.store(true, Ordering::Relaxed);
        ctx.request_repaint(); // wakes an idle or hidden app so `logic` runs
    }

    /// Quit the app. Every quit must come through here: a bare `Close` only hides the window when "close to tray" is on.
    pub fn quit(&self, ctx: &egui::Context) {
        self.quit.store(true, Ordering::Relaxed);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        ctx.request_repaint();
    }
}

#[derive(Default)]
pub struct State {
    pub signals: Arc<Signals>,
    /// The window is hidden to the tray: `ui` may not run, so `logic` does its work.
    pub hidden: bool,
    icon: Option<TrayIcon>,
    /// The badge label the icon shows.
    shown: String,
    /// The icon could not be made: not tried again until the setting is switched off and on.
    failed: bool,
}

/// Wayland cannot hide a window or bring one back, so closing to the tray is not offered there.
pub fn can_hide_windows() -> bool {
    !(cfg!(target_os = "linux") && ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"].iter().any(|v| std::env::var_os(v).is_some_and(|s| !s.is_empty())))
}

/// Whether something on this desktop shows tray icons. Linux only has one if a StatusNotifierWatcher runs (stock GNOME has none), and
/// hiding the window without one would leave no way back.
fn tray_shown() -> bool {
    #[cfg(target_os = "linux")]
    {
        launcher::bus().is_some_and(|bus| {
            bus.call_method(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus"), "NameHasOwner", &("org.kde.StatusNotifierWatcher",))
                .and_then(|m| m.body().deserialize::<bool>())
                .unwrap_or(false)
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

/// The app icon, with the taskbar badge (`taskbar_badge::overlay_bitmap`) over its bottom right quarter when something waits.
/// `base` is RGBA, `side` x `side`; the badge is premultiplied BGRA, half as wide.
fn compose(mut base: Vec<u8>, side: usize, label: &str) -> Vec<u8> {
    if label.is_empty() {
        return base;
    }
    let badge = taskbar_badge::overlay_bitmap(label);
    let b = (badge.len() / 4).isqrt();
    for (i, p) in badge.as_chunks::<4>().0.iter().enumerate() {
        let at = ((side - b + i / b) * side + side - b + i % b) * 4;
        let under = &mut base[at..at + 4];
        let keep = 255 - u32::from(p[3]);
        let alpha = u32::from(p[3]) + u32::from(under[3]) * keep / 255;
        for (c, over) in [p[2], p[1], p[0]].into_iter().enumerate() {
            // over in premultiplied terms, then back to straight alpha
            let pre = u32::from(over) + u32::from(under[c]) * u32::from(under[3]) / 255 * keep / 255;
            under[c] = (pre * 255).checked_div(alpha).unwrap_or(0).min(255) as u8;
        }
        under[3] = alpha as u8;
    }
    base
}

fn picture(label: &str) -> Option<Icon> {
    const SIDE: u32 = 64; // twice the badge's 32
    let icon = about::window_icon()?;
    let img = image::RgbaImage::from_raw(icon.width, icon.height, icon.rgba)?;
    let small = image::imageops::resize(&img, SIDE, SIDE, image::imageops::FilterType::Triangle);
    Icon::from_rgba(compose(small.into_raw(), SIDE as usize, label), SIDE, SIDE).ok()
}

/// Route the menu and click events (global in `tray-icon`, set once) to the app.
fn listen(signals: Arc<Signals>, ctx: egui::Context) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let (s, c) = (signals.clone(), ctx.clone());
        MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| match e.id.0.as_str() {
            "open" => s.show(&c),
            "quit" => s.quit(&c),
            _ => {}
        })));
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
            use tray_icon::{MouseButton, MouseButtonState};
            // on a Mac a click opens the menu, as menu bar icons do
            if !cfg!(target_os = "macos") && matches!(e, TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. }) {
                signals.show(&ctx);
            }
        }));
    });
}

fn build(label: &str) -> Result<TrayIcon, String> {
    let menu = Menu::new();
    for (id, text) in [("open", "Open matterless"), ("quit", "Quit matterless")] {
        menu.append(&MenuItem::with_id(id, text, true, None)).map_err(|e| e.to_string())?;
    }
    let mut b = TrayIconBuilder::new().with_id("matterless").with_menu(Box::new(menu)).with_tooltip(desktop::window_title(label)).with_menu_on_left_click(cfg!(target_os = "macos"));
    if let Some(icon) = picture(label) {
        b = b.with_icon(icon);
    }
    b.build().map_err(|e| e.to_string())
}

impl App {
    pub(crate) fn show_window(&mut self, ctx: &egui::Context) {
        // what arrived while it was hidden is read now that it is on screen (not what the Admin console still covers)
        if std::mem::take(&mut self.tray.hidden) && !self.chat_hidden() {
            self.read_shown();
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    /// The window was asked to close: hide it to the tray if that is switched on and this is not a quit, else stay if the Admin console
    /// has something typed to ask about.
    pub(crate) fn close_guard(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        let quit = self.tray.signals.quit.swap(false, Ordering::Relaxed);
        // shortcut: on Linux this asks the session bus on the UI thread, once per click of the close button
        if !quit && self.settings.tray && self.settings.close_to_tray && self.tray.icon.is_some() && can_hide_windows() && tray_shown() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            // hiding a full-screen window leaves an empty Space on a Mac: the first close only leaves full screen
            if ctx.input(|i| i.viewport().fullscreen == Some(true)) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            } else {
                self.tray.hidden = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            }
        } else if !self.may_quit() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.show_window(ctx);
        }
    }

    /// Make, update or remove the icon to match the setting and the badge, and answer a request to show the window. Every frame, on the
    /// main thread (as macOS wants); it does nothing unless something changed.
    pub(crate) fn tray_tick(&mut self, ctx: &egui::Context) {
        if self.tray.signals.show.swap(false, Ordering::Relaxed) {
            self.show_window(ctx);
        }
        if !self.settings.tray {
            (self.tray.icon, self.tray.failed) = (None, false);
            if self.tray.hidden {
                self.show_window(ctx);
            }
            return;
        }
        match &self.tray.icon {
            Some(icon) if self.tray.shown != self.badge => {
                self.tray.shown = self.badge.clone();
                // a failed update keeps the old picture until the next change
                let _ = icon.set_icon(picture(&self.badge));
                let _ = icon.set_tooltip(Some(desktop::window_title(&self.badge)));
            }
            None if !self.tray.failed => {
                listen(self.tray.signals.clone(), ctx.clone());
                match build(&self.badge) {
                    Ok(icon) => {
                        (self.tray.icon, self.tray.shown) = (Some(icon), self.badge.clone());
                        if !tray_shown() {
                            self.status = "This desktop shows no tray icons (GNOME needs an AppIndicator extension), so closing the window quits.".into();
                        }
                    }
                    Err(e) => {
                        self.tray.failed = true;
                        self.status = format!("The tray icon could not be made: {e}");
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_badge_covers_only_its_corner() {
        let clear = vec![0u8; 64 * 64 * 4];
        assert_eq!(compose(clear.clone(), 64, ""), clear);
        let px = compose(clear, 64, "•");
        let at = |x: usize, y: usize| &px[(y * 64 + x) * 4..][..4];
        assert_eq!(at(0, 0), [0, 0, 0, 0]);
        assert_eq!(at(31, 48), [0, 0, 0, 0], "left of the badge");
        assert_eq!(at(48, 48), [255, 255, 255, 255], "the dot, RGBA");
        assert_eq!(at(48, 34), [0xDD, 0x33, 0x33, 255], "red, not blue");
    }

    #[test]
    fn what_arrives_while_hidden_is_read_only_when_shown() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene("main")));
        for _ in 0..8 {
            ctx.run_ui(Default::default(), |ui| app.main_ui(ui)).textures_delta.clear();
        }
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        let reads = || sent.try_iter().filter(|c| matches!(c, Cmd::Read(ch) if ch == demo::MAIN)).count();
        let post = |id: &str| serde_json::from_value::<Post>(serde_json::json!({"id": id, "user_id": "u9", "channel_id": demo::MAIN, "message": "hello", "create_at": i64::MAX})).unwrap();
        app.unread.remove(demo::MAIN);
        app.tray.hidden = true;
        app.on_posted(post("new1"), None);
        app.auto_read(demo::MAIN);
        // the window may still be drawn while hidden (Windows)
        ctx.run_ui(Default::default(), |ui| app.main_ui(ui)).textures_delta.clear();
        assert_eq!((reads(), app.unread.get(demo::MAIN).map(|u| u.0)), (0, Some(1)));
        app.show_window(&ctx);
        assert_eq!((reads(), app.unread.get(demo::MAIN)), (1, None));
        app.show_window(&ctx);
        assert_eq!(reads(), 0, "showing a window that was on screen reads nothing");
        // marked unread by hand: stays unread
        app.tray.hidden = true;
        app.unread_state.hold = true;
        app.on_posted(post("new2"), None);
        app.show_window(&ctx);
        assert_eq!((reads(), app.unread.get(demo::MAIN).map(|u| u.0)), (0, Some(1)));
    }

    #[test]
    fn a_link_or_a_sign_out_brings_a_hidden_window_up() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene("main")));
        let now = std::time::Instant::now();
        app.focus_for_link(&ctx, now);
        app.tray.hidden = true;
        app.focus_for_link(&ctx, now); // within the 5 s of the one before
        assert!(!app.tray.hidden);
        app.tray.hidden = true;
        app.sign_out_keeping(true);
        assert!(!app.tray.hidden);
    }

    fn close(app: &mut App, ctx: &egui::Context) -> Vec<egui::ViewportCommand> {
        let mut raw = egui::RawInput::default();
        raw.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().events.push(egui::ViewportEvent::Close);
        let mut out = ctx.run_ui(raw, |ui| app.close_guard(ui.ctx()));
        out.textures_delta.clear();
        out.viewport_output[&egui::ViewportId::ROOT].commands.clone()
    }

    #[test]
    fn closing_quits_unless_a_tray_icon_is_there() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), None);
        // switched on, but no icon exists (it failed, or was not made yet): the window must not vanish with no way back
        (app.settings.tray, app.settings.close_to_tray) = (true, true);
        assert!(!close(&mut app, &ctx).contains(&egui::ViewportCommand::CancelClose));
        assert!(!app.tray.hidden);
    }

    #[test]
    fn a_show_request_brings_the_window_back() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), None);
        app.settings.tray = false;
        app.tray.hidden = true;
        app.tray.signals.show(&ctx);
        let mut out = ctx.run_ui(Default::default(), |ui| app.tray_tick(ui.ctx()));
        out.textures_delta.clear();
        assert!(!app.tray.hidden);
        assert!(out.viewport_output[&egui::ViewportId::ROOT].commands.contains(&egui::ViewportCommand::Visible(true)));
    }
}
