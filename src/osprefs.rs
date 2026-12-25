// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The system's accessibility settings the app follows (mtl-q0k): reduced motion, and the size of text. They add to the app's own
//! settings: motion is reduced when either asks for it, and the Text size setting multiplies the system's.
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
        let now = (reduced_motion(), text_percent());
        if (REDUCED.swap(now.0, Relaxed), TEXT_PERCENT.swap(now.1, Relaxed)) != now {
            ctx.request_repaint();
        }
    };
    if cfg!(target_os = "linux") {
        let _ = std::thread::Builder::new().name("osprefs".into()).spawn(read); // D-Bus: up to seconds when a service hangs
    } else {
        read();
    }
}

/// The system asks apps for less motion.
pub fn reduced() -> bool {
    REDUCED.load(Relaxed)
}

/// What the app's own zoom is multiplied by.
pub fn text_scale() -> f32 {
    scale(TEXT_PERCENT.load(Relaxed))
}

/// Between the sizes in the systems' settings (GNOME's slider goes down to 50 percent, Windows' up to 225).
fn scale(percent: u32) -> f32 {
    percent.clamp(50, 225) as f32 / 100.0
}

#[cfg(target_os = "macos")]
fn reduced_motion() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

#[cfg(target_os = "macos")]
fn text_percent() -> u32 {
    100
}

#[cfg(windows)]
use taskbar_badge::system::{reduced_motion, text_percent};

#[cfg(target_os = "linux")]
fn reduced_motion() -> bool {
    use crate::launcher::setting;
    let standard = setting("org.freedesktop.appearance", "reduced-motion").and_then(|v| u32::try_from(v).ok()) == Some(1);
    standard || setting("org.gnome.desktop.interface", "enable-animations").and_then(|v| bool::try_from(v).ok()) == Some(false)
}

#[cfg(target_os = "linux")]
fn text_percent() -> u32 {
    if std::env::var_os("WAYLAND_DISPLAY").is_none_or(|d| d.is_empty()) {
        return 100;
    }
    crate::launcher::setting("org.gnome.desktop.interface", "text-scaling-factor").and_then(|v| f64::try_from(v).ok()).map_or(100, |f| (f * 100.0).round() as u32)
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn reduced_motion() -> bool {
    false
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn text_percent() -> u32 {
    100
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
        assert!(text_percent() > 0);
    }
}
