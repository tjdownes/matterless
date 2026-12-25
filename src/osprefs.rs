// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The system's accessibility settings the app follows (mtl-q0k): reduced motion, and the size of text. They add to the app's own
//! settings: motion is reduced when either asks for it, and the Text size setting multiplies the system's, unless that is switched off in
//! Settings, and only as far as the window has room (`zoom`).
//! Read at the start and each time the window gets the focus (one changes them in another window). Reduced motion: macOS, Windows, and Linux
//! through the settings portal. Text size: Windows, and GNOME on Wayland (on X11 the window system's scale already has it).
//! macOS has no text size for apps to read: its setting covers only the apps that take part, by name.

use eframe::egui;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

static REDUCED: AtomicBool = AtomicBool::new(false);
static TEXT_PERCENT: AtomicU32 = AtomicU32::new(100);
static READ_ONCE: AtomicBool = AtomicBool::new(false);

/// Once a drawn frame, not in demo mode (its pictures must not depend on this computer).
pub fn follow(ctx: &egui::Context) {
    let focused = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true))));
    if READ_ONCE.swap(true, Relaxed) && !focused {
        return;
    }
    let ctx = ctx.clone();
    let read = move || {
        let last = (REDUCED.load(Relaxed), TEXT_PERCENT.load(Relaxed));
        let now = known(last, (reduced_motion(), text_percent()));
        if now != last {
            REDUCED.store(now.0, Relaxed);
            TEXT_PERCENT.store(now.1, Relaxed);
            ctx.request_repaint();
        }
    };
    if cfg!(target_os = "linux") {
        let _ = std::thread::Builder::new().name("osprefs".into()).spawn(read); // D-Bus: up to seconds when a service hangs
    } else {
        read();
    }
}

/// What holds after a reading: a part that could not be read (a portal that is slow at login) stays as it was.
fn known(last: (bool, u32), read: (Option<bool>, Option<u32>)) -> (bool, u32) {
    (read.0.unwrap_or(last.0), read.1.unwrap_or(last.1))
}

/// The system asks apps for less motion.
pub fn reduced() -> bool {
    REDUCED.load(Relaxed)
}

/// The size of text the system asks for (1.0: normal).
pub fn text_scale() -> f32 {
    scale(TEXT_PERCENT.load(Relaxed))
}

/// The smallest window everything fits in, with a thread open too, at zoom 1.
pub const MIN_WINDOW: egui::Vec2 = egui::vec2(900.0, 500.0);

/// The app's zoom: its `own` text size times the `system`'s, but a system that asks for more never makes the window (its size at zoom 1)
/// smaller than `MIN_WINDOW` in the app's units: Send would be outside it. The own size always holds.
pub fn zoom(own: f32, system: f32, window: egui::Vec2) -> f32 {
    let room = (window / MIN_WINDOW).min_elem();
    (own * system).min(own.max((room * 20.0).floor() / 20.0)) // (in steps: not another size of every letter at each point of a resize)
}

/// Between the sizes in the systems' settings (GNOME's slider goes down to 50 percent, Windows' up to 225).
fn scale(percent: u32) -> f32 {
    percent.clamp(50, 225) as f32 / 100.0
}

#[cfg(target_os = "macos")]
fn reduced_motion() -> Option<bool> {
    Some(objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion())
}

#[cfg(target_os = "macos")]
fn text_percent() -> Option<u32> {
    None
}

#[cfg(windows)]
use taskbar_badge::system::{reduced_motion, text_percent};

#[cfg(target_os = "linux")]
fn reduced_motion() -> Option<bool> {
    use crate::launcher::setting;
    let standard = setting("org.freedesktop.appearance", "reduced-motion").and_then(|v| u32::try_from(v).ok()).map(|v| v == 1);
    let gnome = setting("org.gnome.desktop.interface", "enable-animations").and_then(|v| bool::try_from(v).ok()).map(|on| !on);
    standard.max(gnome) // reduced when either says so, None when neither answers
}

#[cfg(target_os = "linux")]
fn text_percent() -> Option<u32> {
    if std::env::var_os("WAYLAND_DISPLAY").is_none_or(|d| d.is_empty()) {
        return Some(100);
    }
    crate::launcher::setting("org.gnome.desktop.interface", "text-scaling-factor").and_then(|v| f64::try_from(v).ok()).map(|f| (f * 100.0).round() as u32)
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn reduced_motion() -> Option<bool> {
    None
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn text_percent() -> Option<u32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_odd_text_size_from_the_system_cannot_break_the_window() {
        assert_eq!([0, 50, 100, 225, u32::MAX].map(scale), [0.5, 0.5, 1.0, 2.25, 2.25]);
    }

    #[test]
    fn the_system_settings_can_be_read() {
        let _ = reduced_motion();
        assert_ne!(text_percent(), Some(0));
    }

    #[test]
    fn a_setting_that_cannot_be_read_stays_as_it_was() {
        assert_eq!(known((true, 150), (None, None)), (true, 150));
        assert_eq!(known((true, 150), (Some(false), None)), (false, 150));
        assert_eq!(known((true, 150), (None, Some(100))), (true, 100));
    }

    #[test]
    fn a_large_system_text_stops_where_the_window_has_no_more_room() {
        let w = egui::vec2;
        assert_eq!(zoom(1.0, 2.25, w(1280.0, 800.0)), 1.4);
        assert_eq!(zoom(1.3, 2.25, w(4000.0, 3000.0)), 1.3 * 2.25, "room enough");
        assert_eq!(zoom(1.0, 2.25, w(2500.0, 500.0)), 1.0, "low window");
        assert_eq!(zoom(1.3, 2.25, w(900.0, 500.0)), 1.3, "the app's own size is a choice");
        assert_eq!(zoom(1.3, 1.0, w(900.0, 500.0)), 1.3);
        assert_eq!(zoom(1.0, 0.5, w(1280.0, 800.0)), 0.5);
    }

    /// At the largest system text and in the smallest window, with and without a thread: every Send button is inside.
    #[test]
    fn send_stays_in_the_window_at_the_largest_system_text() {
        use crate::{App, demo};
        for (scene, sends) in [("main", 1), ("thread", 2)] {
            for window in [MIN_WINDOW, egui::vec2(1280.0, 800.0), egui::vec2(1920.0, 1080.0)] {
                let ctx = egui::Context::default();
                ctx.enable_accesskit();
                let mut app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene(scene)));
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, window / zoom(1.0, scale(u32::MAX), window));
                let mut found = vec![];
                for n in 0..20 {
                    let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), time: Some(f64::from(n) * 0.1), ..Default::default() }, |ui| app.main_ui(ui));
                    out.textures_delta.clear();
                    app.demo_tick(&ctx);
                    let nodes = out.platform_output.accesskit_update.unwrap().nodes;
                    let named = |n: &egui::accesskit::Node| (n.role() == egui::Role::Button && n.label() == Some("Send")) || n.role() == egui::Role::MultilineTextInput;
                    found = nodes.iter().filter(|(_, n)| named(n)).map(|(_, n)| (n.role(), n.bounds().unwrap())).collect();
                }
                assert_eq!(found.iter().filter(|(r, _)| *r == egui::Role::Button).count(), sends, "{scene} {window:?}");
                for (role, b) in found {
                    let r = egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32));
                    assert!(screen.contains_rect(r) && r.width() >= if role == egui::Role::Button { 32.0 } else { 100.0 }, "{scene} {window:?}: {role:?} {r:?} in {screen:?}");
                }
            }
        }
    }
}
