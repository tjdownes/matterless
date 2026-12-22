// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Tells the server whether I am at the computer (mtl-76fk), so it shows Away after a while without input and Online again on the next one.
//! The live connection's thread asks every time it wakes (every 2 s), so it works with the window hidden. The server leaves a status of
//! Away, Do not disturb or Offline that I chose myself alone.
//! shortcut: only macOS has the system's idle time; elsewhere input in this window counts (like the web app in a browser), so working in
//! another program shows Away. Use the Windows and Linux idle APIs when that is not wanted.

use eframe::egui;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Without input for this long I am idle (the server's default `UserStatusAwayTimeout`).
const IDLE: Duration = Duration::from_secs(300);
/// Input this recent means I am here now (a little more than the live connection's tick).
const FRESH: Duration = Duration::from_secs(3);
/// While I am active the server is told again this often: it marks me away by its own clock otherwise.
const BEAT: Duration = Duration::from_secs(60);

/// When this window last had input.
static LAST_INPUT: Mutex<Option<Instant>> = Mutex::new(None);

fn last_input() -> std::sync::MutexGuard<'static, Option<Instant>> {
    LAST_INPUT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Once a drawn frame: note input in this window (what counts where the system's idle time is not read).
pub fn note_input(ctx: &egui::Context) {
    use egui::Event as E;
    if ctx.input(|i| i.events.iter().any(|e| matches!(e, E::PointerMoved(_) | E::PointerButton { .. } | E::MouseWheel { .. } | E::Key { .. } | E::Text(_) | E::Paste(_) | E::Copy | E::Cut | E::Ime(_) | E::AccessKitActionRequest(_) | E::Touch { .. } | E::WindowFocused(true)))) {
        *last_input() = Some(Instant::now());
    }
}

/// How long I have been without input.
pub fn idle() -> Duration {
    #[cfg(target_os = "macos")]
    let system = {
        use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGEventType};
        // the type with all bits set is "any input event" (`kCGAnyInputEventType`)
        let secs = CGEventSource::seconds_since_last_event_type(CGEventSourceStateID::CombinedSessionState, CGEventType(u32::MAX));
        Some(Duration::try_from_secs_f64(secs).unwrap_or_default())
    };
    #[cfg(not(target_os = "macos"))]
    let system: Option<Duration> = None;
    system.unwrap_or_else(|| last_input().get_or_insert_with(Instant::now).elapsed())
}

/// What one connection has told the server (a new connection starts clean: the server sets me online when it connects).
#[derive(Default)]
pub struct Activity {
    sent: Option<(bool, Instant)>,
}

impl Activity {
    /// What to tell the server now, if anything.
    pub fn report(&mut self, now: Instant, idle: Duration) -> Option<bool> {
        let active = idle <= FRESH;
        if !active && idle < IDLE {
            return None;
        }
        match self.sent {
            Some((a, at)) if a == active && (!active || now.duration_since(at) < BEAT) => None,
            _ => {
                self.sent = Some((active, now));
                Some(active)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_is_repeated_at_most_once_a_minute_and_idle_is_said_once() {
        let (mut a, t) = (Activity::default(), Instant::now());
        let s = Duration::from_secs;
        assert_eq!(a.report(t, s(1)), Some(true));
        assert_eq!(a.report(t + s(30), s(0)), None);
        assert_eq!(a.report(t + s(61), s(2)), Some(true));
        assert_eq!(a.report(t + s(90), s(29)), None, "a pause is neither");
        assert_eq!(a.report(t + s(360), s(299)), None);
        assert_eq!(a.report(t + s(361), s(300)), Some(false));
        assert_eq!(a.report(t + s(900), s(839)), None);
        assert_eq!(a.report(t + s(901), s(1)), Some(true)); // back at once, not after the next minute
    }

    #[test]
    fn the_idle_time_can_be_read() {
        assert!(idle() < Duration::from_secs(60 * 60 * 24 * 365));
    }
}
