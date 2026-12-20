// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Desktop integration: the Dock badge (macOS) and the rule for when the "connection lost" banner shows. The label and the rule are
//! plain functions with tests; the only platform call is `set_badge`, which is safe Rust (objc2 wraps the Objective-C calls).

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

/// Put `label` on the Dock icon (empty clears it). Must be called on the main thread (the UI thread is); elsewhere it does nothing.
/// No-op off macOS.
#[cfg(target_os = "macos")]
pub fn set_badge(label: &str) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;
    let Some(mtm) = MainThreadMarker::new() else { return };
    let tile = NSApplication::sharedApplication(mtm).dockTile();
    if label.is_empty() {
        tile.setBadgeLabel(None);
    } else {
        tile.setBadgeLabel(Some(&NSString::from_str(label)));
    }
}

#[cfg(not(target_os = "macos"))]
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
    fn the_banner_waits_for_three_failures() {
        assert!(!connection_lost(0) && !connection_lost(1) && !connection_lost(2));
        assert!(connection_lost(3) && connection_lost(10));
    }
}
