// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Tells the server whether I am at the app (mtl-76fk), so it shows Away after a while without input and Online again on the next one.
//! The server only applies this to an automatic status: one I chose myself (Away, Do not disturb, Offline) is left alone.
//! shortcut: only input in this window counts (like the web app in a browser), so working in another program shows Away; use the
//! system's idle time (platform APIs) if that is not wanted.

use super::*;
use std::time::{Duration, Instant};

/// Without input for this long I am idle (the server's default `UserStatusAwayTimeout`).
const IDLE: Duration = Duration::from_secs(300);
/// While I am active the server is told again this often: it marks me away by its own clock otherwise.
const BEAT: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Activity {
    input_at: Option<Instant>,
    sent: Option<(bool, Instant)>,
}

impl Activity {
    /// What to tell the server now, if anything.
    fn report(&mut self, now: Instant, input: bool) -> Option<bool> {
        if input {
            self.input_at = Some(now);
        }
        let last = *self.input_at.get_or_insert(now);
        if !input && now.duration_since(last) < IDLE {
            return None;
        }
        match self.sent {
            Some((a, at)) if a == input && (!input || now.duration_since(at) < BEAT) => None,
            _ => {
                self.sent = Some((input, now));
                Some(input)
            }
        }
    }

    /// Time until I would count as idle, None once that has been reported.
    fn idle_in(&self, now: Instant) -> Option<Duration> {
        if matches!(self.sent, Some((false, _))) {
            return None;
        }
        self.input_at.map(|t| IDLE.saturating_sub(now.duration_since(t)))
    }
}

impl App {
    /// Once a frame. `seen` is false where there can be no input (a hidden window, whose old events must not count).
    pub(crate) fn activity_tick(&mut self, ctx: &egui::Context, seen: bool) {
        if !self.logged_in {
            return;
        }
        use egui::Event as E;
        let input = seen && ctx.input(|i| i.events.iter().any(|e| matches!(e, E::PointerMoved(_) | E::PointerButton { .. } | E::MouseWheel { .. } | E::Key { .. } | E::Text(_) | E::Paste(_) | E::Copy | E::Cut | E::Ime(_) | E::AccessKitActionRequest(_) | E::Touch { .. } | E::WindowFocused(true))));
        let now = Instant::now();
        if let Some(active) = self.activity.report(now, input) {
            self.cmd(Cmd::Active(active));
        }
        if let Some(wait) = self.activity.idle_in(now) {
            ctx.request_repaint_after(wait);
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
        assert_eq!(a.report(t, false), None); // nothing yet: the server set me online on connect
        assert_eq!(a.report(t + s(1), true), Some(true));
        assert_eq!(a.report(t + s(30), true), None);
        assert_eq!(a.report(t + s(62), true), Some(true));
        assert_eq!(a.report(t + s(62 + 299), false), None);
        assert_eq!(a.idle_in(t + s(62 + 299)), Some(s(1)));
        assert_eq!(a.report(t + s(62 + 300), false), Some(false));
        assert_eq!(a.report(t + s(900), false), None);
        assert_eq!(a.idle_in(t + s(900)), None);
        assert_eq!(a.report(t + s(901), true), Some(true)); // back at once, not after the next minute
    }
}
