// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes
//! Start-up state machine (spec 068): with a saved sign-in the login form is never drawn; a splash covers the read of the keychain,
//! the resume and the wait for the first channel list. Pure, so the transitions are unit-tested.

/// Seconds before the splash offers "Use a different account".
pub const CANCEL_AFTER: f64 = 3.0;
/// Seconds a restore may take before the form is shown (the saved sign-in is kept).
pub const RESTORE_TIMEOUT: f64 = 20.0;
/// Seconds the splash waits for the first channel list before showing the normal loading view.
pub const LOADING_TIMEOUT: f64 = 10.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    /// The login form (first run, nothing saved, a failure, a cancel, or after sign-out).
    Login,
    /// A saved sign-in is being read and tried.
    Restoring,
    /// Signed in, the first channel list has not arrived.
    Loading,
    /// The normal UI.
    Ready,
}

/// How the drain loop sees an event (see `Gate::admit`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ev {
    /// The worker starts handling this attempt.
    Attempt(u64),
    /// The keychain answered.
    Stored,
    /// Belongs to one sign-in attempt: `Me`, `Teams`, `ResumeFailed`, `Err`.
    Attempted,
    /// Not tied to a session (the update check): applied signed in or out.
    Always,
    /// Everything else: only while signed in.
    Other,
}

/// Which sign-in attempt is the newest (`sign`) and whose events the worker is delivering (`seen`).
#[derive(Default, Debug)]
pub struct Gate {
    sign: u64,
    seen: u64,
}

impl Gate {
    /// A new attempt (login, resume) or the end of one (cancel): everything of the older ones is stale from now on.
    pub fn next(&mut self) -> u64 {
        self.sign += 1;
        self.sign
    }

    /// Whether the drain loop applies the event. An `Attempt` marker is recorded here, so it must pass while signed out.
    pub fn admit(&mut self, logged_in: bool, ev: Ev) -> bool {
        match ev {
            Ev::Attempt(n) => {
                self.seen = n;
                true
            }
            Ev::Stored | Ev::Always => true,
            Ev::Attempted => logged_in || accept(self.seen, self.sign),
            Ev::Other => logged_in,
        }
    }
}

/// Whether an event of sign-in attempt `evt` still belongs to the newest attempt `current`.
pub fn accept(evt: u64, current: u64) -> bool {
    evt == current
}

/// What a restore was waiting for when it gave up.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GaveUp {
    Keychain,
    Host,
}

#[derive(Debug)]
pub struct Boot {
    phase: Phase,
    /// The resume command has been sent (the restore timer runs from then, not from the start).
    sent: bool,
    /// When the current phase was first drawn (the app's clock).
    since: Option<f64>,
}

impl Boot {
    /// `maybe_saved`: "Stay signed in" is on and a server is known, so a saved token may exist.
    pub fn new(maybe_saved: bool) -> Self {
        Self { phase: if maybe_saved { Phase::Restoring } else { Phase::Login }, sent: false, since: None }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    fn go(&mut self, p: Phase) {
        self.phase = p;
        self.since = None;
    }

    /// The saved token was found and `Resume` sent: the wait for the server starts now.
    pub fn resume_sent(&mut self) {
        self.sent = true;
        self.since = None;
    }

    /// The keychain answered: nothing saved means the login form.
    pub fn stored(&mut self, found: bool) {
        if self.phase == Phase::Restoring && !found {
            self.go(Phase::Login);
        }
    }

    /// The resume failed (401 or network) or the keychain could not be read; the caller shows the message.
    pub fn failed(&mut self) {
        if self.phase == Phase::Restoring {
            self.go(Phase::Login);
        }
    }

    /// The user gave up waiting.
    pub fn cancel(&mut self) {
        self.failed();
    }

    /// The team list arrived. A fresh login goes straight to the app; a restore waits for the channels.
    pub fn teams(&mut self, any: bool) {
        self.go(if self.phase == Phase::Restoring && any { Phase::Loading } else { Phase::Ready });
    }

    pub fn channels(&mut self) {
        if self.phase == Phase::Loading {
            self.go(Phase::Ready);
        }
    }

    pub fn sign_out(&mut self) {
        self.go(Phase::Login);
    }

    /// Call once per frame with the app's clock; ends a wait that took too long. `Some` when a restore gave up (show the form, say why).
    pub fn tick(&mut self, now: f64) -> Option<GaveUp> {
        let since = *self.since.get_or_insert(now);
        if self.phase == Phase::Loading && now - since >= LOADING_TIMEOUT {
            self.go(Phase::Ready);
        }
        if self.phase == Phase::Restoring && now - since >= RESTORE_TIMEOUT {
            let why = if self.sent { GaveUp::Host } else { GaveUp::Keychain };
            self.go(Phase::Login);
            return Some(why);
        }
        None
    }

    pub fn splash(&self) -> bool {
        matches!(self.phase, Phase::Restoring | Phase::Loading)
    }

    pub fn can_cancel(&self, now: f64) -> bool {
        self.phase == Phase::Restoring && self.since.is_some_and(|s| now - s >= CANCEL_AFTER)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn restoring() -> Boot {
        let mut b = Boot::new(true);
        b.tick(0.0);
        b
    }

    #[test]
    fn nothing_saved_shows_the_form_at_once() {
        assert_eq!(Boot::new(false).phase(), Phase::Login);
        let mut b = Boot::new(true);
        assert!(b.splash());
        b.stored(false);
        assert_eq!(b.phase(), Phase::Login);
    }

    #[test]
    fn saved_and_accepted_goes_splash_loading_ready() {
        let mut b = restoring();
        b.stored(true);
        assert_eq!(b.phase(), Phase::Restoring);
        b.teams(true);
        assert_eq!(b.phase(), Phase::Loading);
        assert!(b.splash());
        b.channels();
        assert_eq!(b.phase(), Phase::Ready);
        assert!(!b.splash());
    }

    #[test]
    fn rejected_or_unreachable_shows_the_form() {
        let mut b = restoring();
        b.failed(); // 401 and network errors alike; the message differs, the screen does not
        assert_eq!(b.phase(), Phase::Login);
        b.failed();
        assert_eq!(b.phase(), Phase::Login);
    }

    #[test]
    fn no_channel_list_in_time_shows_the_normal_view() {
        let mut b = restoring();
        b.teams(true);
        b.tick(1.0);
        b.tick(1.0 + LOADING_TIMEOUT - 0.1);
        assert!(b.splash());
        b.tick(1.0 + LOADING_TIMEOUT);
        assert_eq!(b.phase(), Phase::Ready);
    }

    #[test]
    fn cancel_is_offered_after_a_while_and_leaves_the_splash() {
        let mut b = restoring();
        assert!(!b.can_cancel(CANCEL_AFTER - 0.1));
        assert!(b.can_cancel(CANCEL_AFTER));
        b.cancel();
        assert_eq!(b.phase(), Phase::Login);
        assert!(!b.can_cancel(100.0));
    }

    #[test]
    fn a_restore_that_never_answers_gives_up() {
        let mut b = restoring();
        assert_eq!(b.tick(RESTORE_TIMEOUT - 0.1), None);
        assert_eq!(b.tick(RESTORE_TIMEOUT), Some(GaveUp::Keychain)); // the keychain never answered
        assert_eq!(b.phase(), Phase::Login);
        assert_eq!(b.tick(RESTORE_TIMEOUT + 1.0), None);
    }

    #[test]
    fn the_host_timer_starts_when_resume_is_sent() {
        let mut b = restoring();
        b.tick(15.0); // a slow keychain
        b.resume_sent();
        assert_eq!(b.tick(16.0), None);
        assert_eq!(b.tick(16.0 + RESTORE_TIMEOUT), Some(GaveUp::Host));
    }

    #[test]
    fn only_the_newest_attempt_is_accepted() {
        assert!(accept(3, 3));
        assert!(!accept(2, 3));
    }

    fn run(g: &mut Gate, logged_in: bool, evs: &[Ev]) -> Vec<bool> {
        evs.iter().map(|&e| g.admit(logged_in, e)).collect()
    }

    #[test]
    fn a_sign_in_completes() {
        let mut g = Gate::default();
        let n = g.next();
        // Attempt(n), Me, Teams while signed out: all applied (the blocker of review 2: the marker itself must pass)
        assert_eq!(run(&mut g, false, &[Ev::Attempt(n), Ev::Attempted, Ev::Attempted]), [true; 3]);
        assert!(g.admit(true, Ev::Other)); // then the rest, signed in
        assert!(!g.admit(false, Ev::Other)); // late events after sign-out
    }

    #[test]
    fn cancelled_attempt_is_dropped_and_the_next_one_applies() {
        let mut g = Gate::default();
        let one = g.next();
        assert!(g.admit(false, Ev::Attempt(one)));
        g.next(); // cancel
        assert!(!g.admit(false, Ev::Attempted)); // late Me of attempt 1
        let two = g.next();
        assert!(!g.admit(false, Ev::Attempted)); // still attempt 1's, the marker of 2 has not come yet
        assert!(g.admit(false, Ev::Attempt(two)));
        assert!(g.admit(false, Ev::Attempted)); // Me of attempt 2
    }

    #[test]
    fn a_wrong_password_error_of_the_current_attempt_is_shown_an_old_one_is_not() {
        let mut g = Gate::default();
        let n = g.next();
        g.admit(false, Ev::Attempt(n));
        assert!(g.admit(false, Ev::Attempted)); // Err
        g.next();
        assert!(!g.admit(false, Ev::Attempted)); // ResumeFailed of the old attempt
    }

    #[test]
    fn the_keychain_answer_always_reaches_the_boot_logic() {
        let mut g = Gate::default();
        g.next();
        assert!(g.admit(false, Ev::Stored));
    }

    #[test]
    fn the_update_check_answers_signed_out_too() {
        let mut g = Gate::default();
        g.next();
        assert!(g.admit(false, Ev::Always) && g.admit(true, Ev::Always));
    }

    #[test]
    fn cancel_then_a_new_login_goes_straight_to_the_app() {
        let mut b = restoring();
        b.cancel();
        b.failed(); // the cancelled attempt's late failure changes nothing
        b.teams(true); // the new login's teams: no splash, the form was the user's choice
        assert_eq!(b.phase(), Phase::Ready);
    }

    #[test]
    fn a_typed_login_and_no_teams_skip_the_splash() {
        let mut b = Boot::new(false);
        b.teams(true);
        assert_eq!(b.phase(), Phase::Ready);
        let mut b = restoring();
        b.teams(false); // a member of no team: nothing to wait for
        assert_eq!(b.phase(), Phase::Ready);
        b.sign_out();
        assert_eq!(b.phase(), Phase::Login);
        b.channels();
        assert_eq!(b.phase(), Phase::Login);
    }
}
