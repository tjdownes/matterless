// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Desktop integration: the unread badge on the app icon (Dock on macOS, taskbar overlay on Windows, launcher count on Linux), the window
//! title that carries the same count, and the rule for when the "connection lost" banner shows. The label, title and rule are plain
//! functions with tests; the only platform call is `set_badge`, which is safe Rust here (the Windows COM code is in `taskbar-badge`).

/// Consecutive failed connection attempts (the first one that drops a working link counts as one) before the banner shows.
pub const FAILS_BEFORE_BANNER: u32 = 3;

/// Whether the "Connection lost, retrying…" banner shows. A single blip reconnects within seconds and needs no banner.
pub fn connection_lost(consecutive_failures: u32) -> bool {
    consecutive_failures >= FAILS_BEFORE_BANNER
}

/// Dock badge text, as Mattermost does: the number of mentions (`99+` past 99), else a dot when some channel is unread, else nothing.
pub fn badge_label(mentions: i64, unread_channels: usize) -> String {
    match (mentions, unread_channels) {
        (m, _) if m > 99 => "99+".into(),
        (m, _) if m > 0 => m.to_string(),
        (_, 0) => String::new(),
        _ => "•".into(),
    }
}

/// Whether the badge must be sent: the label changed, or the window regained focus while one is showing (a retry for a send that was lost).
pub fn badge_due(last: &str, label: &str, regained_focus: bool) -> bool {
    label != last || (regained_focus && !label.is_empty())
}

/// Window title for a badge label: `(3) matterless`, `• matterless` when only unread, plain `matterless` when nothing waits. The OS shows it
/// in the Windows taskbar tooltip, alt-tab and Linux task lists.
pub fn window_title(label: &str) -> String {
    match label {
        "" => "matterless".into(),
        "•" => "• matterless".into(),
        n => format!("({n}) matterless"),
    }
}

/// Linux launcher count (`com.canonical.Unity.LauncherEntry`): the mention count, shown only while it is above zero (the launcher has no
/// dot, so unread-only shows nothing there).
#[cfg(any(target_os = "linux", test))]
pub fn launcher_count(label: &str) -> (i64, bool) {
    let n = label.trim_end_matches('+').parse::<i64>().unwrap_or(0);
    (n, n > 0)
}

/// The window handle the taskbar overlay needs, remembered from the UI thread (`eframe::Frame` is not available where the badge is set).
#[cfg(windows)]
static HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Remember the main window's handle. Call from `App::ui` and `App::logic` (cheap). No-op off Windows.
#[cfg(windows)]
pub fn remember_window(frame: &eframe::Frame) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if let Ok(RawWindowHandle::Win32(h)) = frame.window_handle().map(|w| w.as_raw()) {
        HWND.store(h.hwnd.get(), std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(not(windows))]
pub fn remember_window(_frame: &eframe::Frame) {}

/// Put `label` on the app icon (empty clears it). Must be called on the main thread (the UI thread is). macOS: Dock badge (elsewhere on
/// macOS it does nothing off the main thread); Windows: taskbar overlay icon; Linux: launcher count, nothing without a session bus.
#[cfg(target_os = "macos")]
pub fn set_badge(label: &str) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;
    let Some(mtm) = MainThreadMarker::new().filter(|_| !cfg!(test)) else { return };
    let tile = NSApplication::sharedApplication(mtm).dockTile();
    if label.is_empty() {
        tile.setBadgeLabel(None);
    } else {
        tile.setBadgeLabel(Some(&NSString::from_str(label)));
    }
}

#[cfg(windows)]
pub fn set_badge(label: &str) {
    let hwnd = HWND.load(std::sync::atomic::Ordering::Relaxed);
    if hwnd != 0 {
        taskbar_badge::set_overlay(hwnd, label);
    }
}

#[cfg(target_os = "linux")]
pub fn set_badge(label: &str) {
    crate::launcher::set_count(launcher_count(label));
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
pub fn set_badge(_label: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badge_shows_mentions_then_a_dot_then_nothing() {
        assert_eq!(badge_label(0, 0), "");
        assert_eq!(badge_label(0, 4), "•");
        assert_eq!(badge_label(3, 0), "3");
        assert_eq!(badge_label(3, 5), "3"); // mentions win over the dot
        assert_eq!(badge_label(99, 1), "99");
        assert_eq!(badge_label(100, 1), "99+");
        assert_eq!(badge_label(-2, 0), ""); // a bad count never shows
    }

    #[test]
    fn the_title_carries_the_badge() {
        assert_eq!(window_title(""), "matterless");
        assert_eq!(window_title("•"), "• matterless");
        assert_eq!(window_title("3"), "(3) matterless");
        assert_eq!(window_title("99+"), "(99+) matterless");
    }

    #[test]
    fn the_badge_is_sent_on_change_and_resent_on_focus() {
        assert!(!badge_due("", "", false) && !badge_due("3", "3", false)); // a quiet frame sends nothing
        assert!(badge_due("", "3", false) && badge_due("3", "", false) && badge_due("3", "•", false));
        assert!(badge_due("3", "3", true)); // focus regained: try again
        assert!(!badge_due("", "", true)); // nothing to show, nothing to retry
    }

    #[test]
    fn the_launcher_shows_mentions_only() {
        assert_eq!(launcher_count(""), (0, false));
        assert_eq!(launcher_count("•"), (0, false));
        assert_eq!(launcher_count("7"), (7, true));
        assert_eq!(launcher_count("99+"), (99, true));
    }

    #[test]
    fn the_banner_waits_for_three_failures() {
        assert!(!connection_lost(0) && !connection_lost(1) && !connection_lost(2));
        assert!(connection_lost(3) && connection_lost(10));
    }
}
