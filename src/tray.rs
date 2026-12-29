// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The tray (menu bar) icon and "closing the window hides it there" (spec 076). Both are off by default. The icon shows the same unread
//! and mention state as the taskbar badge, and offers Open, Settings and Quit. The platform code is `tray-icon` (on Linux its StatusNotifierItem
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
    settings: AtomicBool,
    /// The next close request is a real quit, not the window's close button.
    quit: AtomicBool,
}

impl Signals {
    pub fn show(&self, ctx: &egui::Context) {
        self.show.store(true, Ordering::Relaxed);
        ctx.request_repaint(); // wakes an idle or hidden app so `logic` runs
    }

    fn settings(&self, ctx: &egui::Context) {
        self.settings.store(true, Ordering::Relaxed);
        self.show(ctx);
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
    /// The system does not ask for the frame it was asked for (`App::unseen_tick`): what arrives is not seen until one is drawn.
    pub withheld: bool,
    /// The window came back with this channel behind it: `read_after_show` reads it once it is clear that it stays.
    pub back: Option<Option<String>>,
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

/// Whether something on this desktop shows tray icons, and ours still answers. Linux only has one if a StatusNotifierWatcher runs (stock
/// GNOME has none), and hiding the window without one would leave no way back; nor would an icon whose own connection was cut
/// (RUSTSEC-2026-0724): it stays on screen, but nothing it is asked arrives.
fn tray_shown() -> bool {
    #[cfg(target_os = "linux")]
    {
        use launcher::ask;
        let names: Vec<String> = ask("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "ListNames", &()).unwrap_or_default();
        icon_answers(&names, std::process::id(), |item| ask::<()>(item, "/StatusNotifierItem", "org.freedesktop.DBus.Peer", "Ping", &()).is_some())
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

/// Whether something on the session bus shows tray icons and this process's own, if it has a name there, `answers`.
/// shortcut: an icon without a name counts as shown, cut off or not, also when its name has left the bus. `ksni` takes none in a Flatpak or
/// Snap, nor when a program from a Snap (a terminal, an editor) started the app; ask `tray-icon` for the icon's address once it tells.
#[cfg(any(test, target_os = "linux"))]
fn icon_answers(names: &[String], pid: u32, mut answers: impl FnMut(&str) -> bool) -> bool {
    let prefix = format!("org.kde.StatusNotifierItem-{pid}-");
    // every one: a cut icon can keep its name on the bus beside the one made after it
    let mut mine = names.iter().filter(|n| n.starts_with(&prefix)).peekable();
    names.iter().any(|n| n == "org.kde.StatusNotifierWatcher") && (mine.peek().is_none() || mine.any(|n| answers(n)))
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
            "settings" => s.settings(&c),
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

#[allow(clippy::disallowed_methods)] // the one place, and a test run stops at its first line
fn build(label: &str) -> Result<TrayIcon, String> {
    if cfg!(test) {
        return Err("a test run shows no icon".into());
    }
    let menu = Menu::new();
    for (id, text) in [("open", "Open matterless"), ("settings", "Settings…"), ("quit", "Quit matterless")] {
        menu.append(&MenuItem::with_id(id, text, true, None)).map_err(|e| e.to_string())?;
    }
    let mut b = TrayIconBuilder::new().with_id("matterless").with_menu(Box::new(menu)).with_tooltip(desktop::window_title(label)).with_menu_on_left_click(cfg!(target_os = "macos"));
    if let Some(icon) = picture(label) {
        b = b.with_icon(icon);
    }
    b.build().map_err(|e| e.to_string())
}

impl App {
    /// `tray_shown`, after one try at a new icon on Linux when the one there is does not show or answer (its connection was cut).
    fn icon_usable(&mut self, ctx: &egui::Context) -> bool {
        tray_shown()
            || cfg!(target_os = "linux") && {
                self.tray.icon = None;
                self.sync_icon(ctx);
                self.tray.icon.is_some() && tray_shown()
            }
    }

    pub(crate) fn show_window(&mut self, ctx: &egui::Context) {
        // nothing is read here: a link or a click may be about to open another channel (the console reads what it covers when it closes)
        if (std::mem::take(&mut self.tray.hidden) | std::mem::take(&mut self.tray.withheld)) && !self.admin_open() {
            self.tray.back = Some(self.current.clone());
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
        // shortcut: on Linux this asks the session bus on the UI thread, when the icon is made and at each click of the close button:
        // at most 1 s for each of this process's icon names until one answers, so 1 s more for every icon cut off earlier that kept its name
        // (and again for the new one made when none answers), and no limit on connecting, if nothing did before
        if !quit && self.settings.tray && self.settings.close_to_tray && self.tray.icon.is_some() && can_hide_windows() && self.icon_usable(ctx) {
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

    /// The one place that reads what arrived while the window was hidden (or, for a link, behind the console): after navigation is
    /// settled, and only if the same channel is still there. A channel that was opened instead has been read by opening it.
    fn read_after_show(&mut self) {
        use permalink::Jump;
        if self.tray.withheld || !self.window_focused {
            return;
        }
        if self.jump.as_ref().is_some_and(Jump::asking) || matches!(self.jump, Some(Jump::Switching { .. } | Jump::Finding { .. } | Jump::Joining { .. } | Jump::Resolving { .. })) {
            return; // a link is still on its way
        }
        if self.tray.back.take().is_some_and(|was| was == self.current) && !self.chat_hidden() {
            self.read_shown();
        }
    }

    /// Make, update or remove the icon to match the setting and the badge, and answer a request to show the window. Every frame, on the
    /// main thread (as macOS wants); it does nothing unless something changed.
    pub(crate) fn tray_tick(&mut self, ctx: &egui::Context) {
        if self.tray.signals.show.swap(false, Ordering::Relaxed) {
            self.show_window(ctx);
        }
        // signed out or with a dialog open (which Settings could discard), the item only brings the app up
        if self.tray.signals.settings.swap(false, Ordering::Relaxed) && self.me.is_some() && !self.over_admin() {
            self.settings_open.get_or_insert_default();
        }
        self.sync_icon(ctx);
        self.read_after_show();
    }

    fn sync_icon(&mut self, ctx: &egui::Context) {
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
                            self.status = "This desktop shows no tray icons (GNOME needs an AppIndicator extension) or the icon does not answer, so closing the window quits.".into();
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
    fn closing_hides_unless_nothing_shows_icons_or_ours_does_not_answer() {
        let (watcher, other, mine) = ("org.kde.StatusNotifierWatcher", "org.kde.StatusNotifierItem-123-1", "org.kde.StatusNotifierItem-12-2");
        let shown = |names: &[&str], alive: bool| {
            let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
            icon_answers(&names, 12, |item| {
                assert_eq!(item, mine, "only this process's icon is asked");
                alive
            })
        };
        assert!(shown(&[":1.5", other, mine, watcher], true));
        assert!(!shown(&[":1.5", other, mine, watcher], false), "cut off");
        assert!(shown(&[other, watcher], false), "no name of ours: started from a Snap");
        assert!(!shown(&[other, mine], true), "nothing shows it");
        assert!(!shown(&[], true), "the bus did not answer");
        // a cut icon's name stays beside the new one's, whichever the bus lists first
        let new = "org.kde.StatusNotifierItem-12-3".to_string();
        for names in [vec![watcher.to_string(), mine.to_string(), new.clone()], vec![watcher.to_string(), new.clone(), mine.to_string()]] {
            assert!(icon_answers(&names, 12, |item| item == new));
        }
    }

    #[test]
    fn what_arrives_while_hidden_is_read_only_when_shown() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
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
        assert_eq!(reads(), 0, "not before it is known where the window goes");
        app.tray_tick(&ctx);
        assert_eq!((reads(), app.unread.get(demo::MAIN)), (1, None));
        app.show_window(&ctx);
        app.tray_tick(&ctx);
        assert_eq!(reads(), 0, "showing a window that was on screen reads nothing");
        // marked unread by hand: stays unread
        app.tray.hidden = true;
        app.unread_state.hold = true;
        app.on_posted(post("new2"), None);
        app.show_window(&ctx);
        app.tray_tick(&ctx);
        assert_eq!((reads(), app.unread.get(demo::MAIN).map(|u| u.0)), (0, Some(1)));
    }

    #[test]
    fn what_was_hidden_is_not_read_when_the_window_comes_up_elsewhere() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        for _ in 0..8 {
            ctx.run_ui(Default::default(), |ui| app.main_ui(ui)).textures_delta.clear();
        }
        let (tx, sent) = std::sync::mpsc::channel();
        app.tx = tx;
        let read = || sent.try_iter().filter_map(|c| if let Cmd::Read(ch) = c { Some(ch) } else { None }).collect::<Vec<_>>();
        let other = app.channels.iter().find(|c| c.id != demo::MAIN).expect("another channel").id.clone();
        let me = app.my_id().to_string();
        // a notification of another channel: only that one is read
        app.tray.hidden = true;
        app.on_open_channel(me.clone(), other.clone(), String::new());
        app.tray_tick(&ctx);
        assert_eq!(read(), std::slice::from_ref(&other));
        // of the channel that was hidden: read, once
        app.tray.hidden = true;
        app.on_open_channel(me.clone(), other.clone(), String::new());
        app.tray_tick(&ctx);
        assert_eq!(read(), std::slice::from_ref(&other));
        // a refused click leaves the channel on screen: it is read
        app.tray.hidden = true;
        app.about = true;
        app.settings_open = Some(Default::default());
        app.on_open_channel(me, demo::MAIN.into(), String::new());
        app.tray_tick(&ctx);
        assert_eq!((app.current.as_deref(), read()), (Some(other.as_str()), vec![other.clone()]));
        // a link still being looked up: nothing is read until it lands, and not the channel it leads away from
        app.tray.hidden = true;
        app.show_window(&ctx);
        app.jump = Some(permalink::Jump::Resolving { post: "p1".into(), switched: false, from: app.current.clone(), started: app.now });
        app.tray_tick(&ctx);
        assert!(read().is_empty());
        app.jump = None;
        app.open_channel(demo::MAIN.into());
        app.tray_tick(&ctx);
        assert_eq!(read(), [demo::MAIN.to_string()]);
    }

    #[test]
    fn settings_from_the_icon_bring_the_window_up_with_settings_open() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        for signed_in in [false, true] {
            app.me = signed_in.then(demo::me);
            app.tray.hidden = true;
            app.tray.signals.settings(&ctx);
            app.tray_tick(&ctx);
            assert_eq!((app.tray.hidden, app.settings_open.is_some()), (false, signed_in));
        }
        (app.settings_open, app.about) = (None, true);
        app.tray.signals.settings(&ctx);
        app.tray_tick(&ctx);
        assert!(app.settings_open.is_none());
    }

    #[test]
    fn a_link_or_a_sign_out_brings_a_hidden_window_up() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        let now = std::time::Instant::now();
        app.focus_for_link(&ctx, now);
        app.tray.hidden = true;
        app.focus_for_link(&ctx, now); // within the 5 s of the one before
        assert!(!app.tray.hidden);
        app.tray.hidden = true;
        app.sign_out_keeping(true, Cmd::Abandon);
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
