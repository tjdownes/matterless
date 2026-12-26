// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! `mattermost://` links that arrive from outside the app (macOS "open URL" Apple event, spec 056; the command line and the single-instance hand-over on Windows and Linux, `instance.rs`). The text comes from any other
//! program, so it is checked here before anything looks at it; `permalink::parse` then decides whether it is for the signed-in server.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Where the Apple-event callback leaves a link for the UI thread: one slot, so a flood of events cannot grow a queue.
pub type Inbox = Arc<Mutex<Option<String>>>;

/// Called for every event, before anything else: drops what is over `MAX_LEN` (the string is already in memory, but it is not kept) and
/// otherwise replaces the waiting link, so only the newest is kept. Returns whether it was kept.
pub fn offer(slot: &Inbox, raw: String) -> bool {
    let keep = raw.len() <= MAX_LEN;
    if keep {
        *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(raw);
    }
    keep
}

/// The link waiting in the slot, if any (the slot is left empty).
pub fn take_inbox(slot: &Inbox) -> Option<String> {
    slot.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// Longest accepted link, in bytes. Real permalinks are far shorter.
pub const MAX_LEN: usize = 2048;

/// The link as it will be used, or `None` when it is not a short `mattermost://` link without control characters (the scheme is
/// matched in any letter case).
pub fn accept(raw: &str) -> Option<String> {
    let s = raw.trim();
    let ok = s.len() <= MAX_LEN && s.get(.."mattermost://".len()).is_some_and(|p| p.eq_ignore_ascii_case("mattermost://")) && !s.chars().any(char::is_control);
    ok.then(|| s.to_string())
}

/// How long a link may wait for a sign-in before it is forgotten (a link opened long ago must not jump the app later).
pub const TTL: Duration = Duration::from_secs(300);

/// Links from outside the app.
#[derive(Default)]
pub struct State {
    /// `mattermost://` links from outside the app (macOS Apple event), and the latest one that waits for a signed-in app.
    pub inbox: Inbox,
    pub pending: Pending,
    pub focus: Option<std::time::Instant>,
}

/// The one latest link that waits until the app can open it (signed in, channels loaded), for at most `TTL`. A newer link replaces an
/// older one. The clock is a parameter so tests need no sleeping.
#[derive(Default)]
pub struct Pending(Option<(String, Instant)>);

impl Pending {
    /// Remember `raw` if it is acceptable; returns whether it was.
    pub fn push(&mut self, raw: &str, now: Instant) -> bool {
        match accept(raw) {
            Some(u) => {
                self.0 = Some((u, now));
                true
            }
            None => false,
        }
    }

    /// Forget a link older than `TTL`; true if there was one, so the user can be told.
    pub fn expired(&mut self, now: Instant) -> bool {
        let old = self.0.as_ref().is_some_and(|(_, t)| now.saturating_duration_since(*t) > TTL);
        if old {
            self.0 = None;
        }
        old
    }

    /// The waiting link, if `ready` and not older than `TTL`; it is forgotten once taken (or once expired).
    pub fn take(&mut self, ready: bool, now: Instant) -> Option<String> {
        self.expired(now);
        if ready { self.0.take().map(|(u, _)| u) } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_short_mattermost_links_pass() {
        assert!(accept("mattermost://h/t/channels/c").is_some());
        assert!(accept("  MatterMost://h/t/pl/abc \n").is_some());
        assert_eq!(accept(" mattermost://h/x ").as_deref(), Some("mattermost://h/x"));
        assert!(accept("https://h/t/channels/c").is_none());
        assert!(accept("file:///etc/passwd").is_none());
        assert!(accept("mattermost:/h").is_none());
        assert!(accept("").is_none());
        assert!(accept("mattermost://h/\u{0}x").is_none());
        assert!(accept("mattermost://h/a\nb").is_none());
        let long = format!("mattermost://h/{}", "a".repeat(MAX_LEN));
        assert!(accept(&long).is_none());
        let edge = format!("mattermost://h/{}", "a".repeat(MAX_LEN - "mattermost://h/".len()));
        assert!(accept(&edge).is_some());
        assert!(accept("mattermost://h/é").is_some()); // multi-byte text near the prefix must not panic
        assert!(accept("matté").is_none());
    }

    #[test]
    fn the_inbox_holds_one_short_link_and_the_newest_wins() {
        let slot = Inbox::default();
        assert!(offer(&slot, "mattermost://h/a".into()));
        assert!(offer(&slot, "mattermost://h/b".into()));
        assert!(!offer(&slot, "x".repeat(MAX_LEN + 1))); // over the cap: dropped, the waiting link stays
        assert_eq!(take_inbox(&slot).as_deref(), Some("mattermost://h/b"));
        assert_eq!(take_inbox(&slot), None);
    }

    #[test]
    fn pending_keeps_the_latest_until_ready() {
        let t0 = Instant::now();
        let mut p = Pending::default();
        assert!(p.push("mattermost://h/t/channels/a", t0));
        assert!(!p.push("https://evil/", t0)); // a rejected link changes nothing
        assert!(p.push("mattermost://h/t/channels/b", t0));
        assert_eq!(p.take(false, t0), None);
        assert_eq!(p.take(true, t0).as_deref(), Some("mattermost://h/t/channels/b"));
        assert_eq!(p.take(true, t0), None);
    }

    #[test]
    fn pending_expires_after_the_ttl() {
        let t0 = Instant::now();
        let mut p = Pending::default();
        p.push("mattermost://h/t/channels/a", t0);
        assert_eq!(p.take(false, t0 + TTL + Duration::from_secs(1)), None); // expired while waiting: gone even when ready later
        assert_eq!(p.take(true, t0 + TTL), None);
        p.push("mattermost://h/t/channels/b", t0);
        assert!(p.take(true, t0 + TTL).is_some()); // exactly at the limit still counts
        p.push("mattermost://h/t/channels/c", t0);
        assert!(!p.expired(t0 + TTL));
        assert!(p.expired(t0 + TTL + Duration::from_secs(1)));
        assert!(!p.expired(t0 + TTL + Duration::from_secs(1)), "told once");
        assert_eq!(p.take(true, t0), None);
    }
}
