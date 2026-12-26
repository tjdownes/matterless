// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Tells the server whether I am at the computer (mtl-76fk), so it shows Away after a while without input and Online again on the next one.
//! The live connection's thread asks every time it wakes (every 2 s), so it works with the window hidden. The server leaves a status of
//! Away, Do not disturb or Offline that I chose myself alone.
//! The system's idle time is read on macOS, Windows, GNOME, KDE on X11 and Wayland desktops with `ext-idle-notify` (`src/wlidle.rs`).
//! shortcut: on other Linux desktops (most on X11) input in this window counts, like in a browser, so working in another program shows Away.

use eframe::egui;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Without input for this long I am idle (the server's default `UserStatusAwayTimeout`).
const IDLE: Duration = Duration::from_secs(300);
/// Input this recent means I am here now (more than two ticks of the live connection: the longest time between two looks).
pub const FRESH: Duration = Duration::from_secs(5);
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
#[cfg(target_os = "macos")]
pub fn idle() -> Option<Duration> {
    use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGEventType};
    // the type with all bits set is "any input event" (`kCGAnyInputEventType`)
    let secs = CGEventSource::seconds_since_last_event_type(CGEventSourceStateID::CombinedSessionState, CGEventType(u32::MAX));
    Some(Duration::try_from_secs_f64(secs).unwrap_or_default())
}

/// How long I have been without input, None when that is not known now.
#[cfg(not(target_os = "macos"))]
pub fn idle() -> Option<Duration> {
    static ANSWERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let system = system_idle();
    let answered = ANSWERED.fetch_or(system.is_some(), std::sync::atomic::Ordering::Relaxed);
    let window = last_input().get_or_insert_with(Instant::now).elapsed();
    choose(system, answered, window)
}

/// The system's idle time, else this window's. But a system that has answered before and does not now leaves only "I am here" to believe:
/// without input in this window I may be typing in another program.
#[cfg(any(test, not(target_os = "macos")))]
fn choose(system: Option<Duration>, answered: bool, window: Duration) -> Option<Duration> {
    system.or_else(|| (!answered || window <= FRESH).then_some(window))
}

#[cfg(windows)]
fn system_idle() -> Option<Duration> {
    taskbar_badge::system::idle_ms().map(|ms| Duration::from_millis(ms.into()))
}

/// The Wayland compositor, else GNOME's shell, or KDE's screen locker (on X11; on Wayland it refuses), both in milliseconds. Where neither of
/// these two answers they are asked again after a minute: one that hangs must not hold up the live connection's thread every time.
#[cfg(target_os = "linux")]
fn system_idle() -> Option<Duration> {
    use crate::launcher::ask;
    if let Some(idle) = crate::wlidle::idle() {
        return Some(idle);
    }
    static NOBODY: Mutex<Option<Instant>> = Mutex::new(None);
    let mut nobody = NOBODY.lock().unwrap_or_else(|e| e.into_inner());
    if nobody.is_some_and(|at| at.elapsed() < Duration::from_secs(60)) {
        return None;
    }
    let ms = ask::<u64>("org.gnome.Mutter.IdleMonitor", "/org/gnome/Mutter/IdleMonitor/Core", "org.gnome.Mutter.IdleMonitor", "GetIdletime", &())
        .or_else(|| ask::<u32>("org.kde.screensaver", "/ScreenSaver", "org.freedesktop.ScreenSaver", "GetSessionIdleTime", &()).map(u64::from));
    *nobody = ms.is_none().then(Instant::now);
    ms.map(Duration::from_millis)
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn system_idle() -> Option<Duration> {
    None
}

/// What one connection has told the server (a new connection starts clean: the server sets me online when it connects).
#[derive(Default)]
pub struct Activity {
    sent: Option<(bool, Instant)>,
    looked: Option<Instant>,
}

impl Activity {
    /// `report`, looking at most once in `every`: on Linux a look is one or two D-Bus calls, and a busy server sends many frames a second.
    pub fn look(&mut self, now: Instant, every: Duration, idle: impl FnOnce() -> Option<Duration>) -> Option<bool> {
        if self.looked.is_some_and(|at| now.duration_since(at) < every) {
            return None;
        }
        self.looked = Some(now);
        idle().and_then(|idle| self.report(now, idle))
    }

    /// What to tell the server now, if anything.
    fn report(&mut self, now: Instant, idle: Duration) -> Option<bool> {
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
        assert!(idle().is_some_and(|i| i < Duration::from_secs(60 * 60 * 24 * 365)));
    }

    #[test]
    fn a_system_that_stops_answering_does_not_make_me_away() {
        let s = Duration::from_secs;
        assert_eq!(choose(Some(s(1)), true, s(900)), Some(s(1)));
        assert_eq!(choose(None, false, s(900)), Some(s(900)), "it never answered: this window is all there is");
        assert_eq!(choose(None, true, s(900)), None);
        assert_eq!(choose(None, true, s(1)), Some(s(1)), "typing here is never away");
        let (mut a, t) = (Activity::default(), Instant::now());
        assert_eq!(a.look(t, s(2), || Some(s(0))), Some(true));
        assert_eq!(a.look(t + s(400), s(2), || None), None, "the last state stays");
        assert_eq!(a.look(t + s(402), s(2), || Some(s(400))), Some(false));
    }

    #[test]
    fn a_busy_connection_does_not_ask_the_system_at_every_frame() {
        let (mut a, t, mut asked) = (Activity::default(), Instant::now(), 0);
        for ms in 0..4000 {
            a.look(t + Duration::from_millis(ms), Duration::from_secs(2), || {
                asked += 1;
                None
            });
        }
        assert_eq!(asked, 2);
    }
}
