// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Desktop notifications. Failures are ignored: a missing permission or daemon must never affect the app.

/// Whether a new post should raise a notification.
pub fn should_notify(enabled: bool, muted: bool, mine: bool, is_dm: bool, mentioned: bool, channel_is_open: bool, window_focused: bool) -> bool {
    enabled && !muted && !mine && (is_dm || mentioned) && !(channel_is_open && window_focused)
}

/// First `max` characters of `text`, with an ellipsis if cut; newlines become spaces.
pub fn preview(text: &str, max: usize) -> String {
    let flat: String = text.chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).collect();
    let mut out: String = flat.chars().take(max).collect();
    if flat.chars().count() > max {
        out.push('…');
    }
    out
}

/// Linux notification servers render `<b>`, `<i>` and `<a href>` in the body, so message text must not be passed through as markup.
#[cfg_attr(any(target_os = "macos", not(unix)), allow(dead_code))] // only used where the notification server renders markup
pub fn escape_markup(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// A function to run when the user clicks the notification (macOS only: see `show`).
pub type OnClick = Box<dyn FnOnce() + Send + 'static>;

/// Queue a notification. One background thread delivers them in order, so a flood cannot spawn a flood of threads.
///
/// `on_click` runs when the user clicks the notification, on macOS only: notify-rust reports the click there through
/// `wait_for_action`, which blocks until the notification is clicked or closed, so each such wait gets its own thread, at most
/// `MAX_WAITERS` at once (beyond that the notification is still shown, just without the click). Elsewhere it is dropped unused: the
/// Linux server would need an action button, and Windows toasts have no callback in this library.
pub fn show(title: String, body: String, on_click: impl FnOnce() + Send + 'static) {
    use std::sync::{OnceLock, mpsc};
    static TX: OnceLock<mpsc::Sender<(String, String, OnClick)>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<(String, String, OnClick)>();
        std::thread::spawn(move || {
            for (title, body, on_click) in rx {
                // Only the freedesktop (Linux/BSD) servers interpret markup; macOS and Windows would show the escapes literally.
                #[cfg(all(unix, not(target_os = "macos")))]
                let body = escape_markup(&body); // only the body is markup in the freedesktop spec; the title is plain text
                deliver(title, body, on_click);
            }
        });
        tx
    });
    let _ = tx.send((title, body, Box::new(on_click)));
}

const MAX_WAITERS: usize = 8;
/// A click-wait older than this stops counting against the cap (macOS may never return from it for an ignored banner).
const SLOT_TTL: std::time::Duration = std::time::Duration::from_secs(300);

/// Take a click-wait slot: drop the expired ones, then claim a new one unless `max` are in use. Returns its id.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // the waits are macOS only; the rule is tested everywhere
fn claim_slot(slots: &mut Vec<(u64, std::time::Instant)>, next_id: &mut u64, now: std::time::Instant, max: usize, ttl: std::time::Duration) -> Option<u64> {
    slots.retain(|(_, at)| now.duration_since(*at) < ttl);
    if slots.len() >= max {
        return None;
    }
    *next_id += 1;
    slots.push((*next_id, now));
    Some(*next_id)
}

#[cfg(target_os = "macos")]
fn deliver(title: String, body: String, on_click: OnClick) {
    use std::sync::Mutex;
    static SLOTS: Mutex<(Vec<(u64, std::time::Instant)>, u64)> = Mutex::new((Vec::new(), 0));
    /// Gives the slot back when the wait thread ends, however it ends (a panic included).
    struct Slot(u64);
    impl Drop for Slot {
        fn drop(&mut self) {
            if let Ok(mut g) = SLOTS.lock() {
                g.0.retain(|(id, _)| *id != self.0);
            }
        }
    }
    let id = SLOTS.lock().ok().and_then(|mut g| {
        let (slots, next) = &mut *g;
        claim_slot(slots, next, std::time::Instant::now(), MAX_WAITERS, SLOT_TTL)
    });
    let Some(id) = id else {
        let _ = notify_rust::Notification::new().summary(&title).body(&body).show(); // the handle is dropped: sent without waiting
        return;
    };
    let guard = Slot(id);
    let spawned = std::thread::Builder::new().name("notification-wait".into()).spawn(move || {
        let _guard = guard;
        if let Ok(h) = notify_rust::Notification::new().summary(&title).body(&body).show() {
            h.wait_for_action(|action| {
                if action == "default" {
                    on_click();
                }
            });
        }
    });
    // if the thread could not start, the closure (and its guard) was dropped and the slot is free again
    let _ = spawned;
}

#[cfg(not(target_os = "macos"))]
fn deliver(title: String, body: String, _on_click: OnClick) {
    let _ = notify_rust::Notification::new().summary(&title).body(&body).show();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifies_for_dms_and_mentions_you_are_not_looking_at() {
        assert!(should_notify(true, false, false, true, false, false, true)); // DM in another channel
        assert!(should_notify(true, false, false, false, true, true, false)); // mention in the open channel but window in background
        assert!(!should_notify(true, false, false, false, true, true, true)); // you are looking right at it
        assert!(!should_notify(true, false, true, true, true, false, false)); // your own message
        assert!(!should_notify(true, false, false, false, false, false, false)); // ordinary chatter
        assert!(!should_notify(false, false, false, true, true, false, false)); // alerts off
        assert!(!should_notify(true, true, false, true, true, false, false)); // muted channel, even a mention
    }

    #[test]
    fn click_slots_are_capped_and_expire() {
        use std::time::{Duration, Instant};
        let (mut slots, mut next) = (vec![], 0);
        let t0 = Instant::now();
        let ttl = Duration::from_secs(300);
        let ids: Vec<_> = (0..2).map(|_| claim_slot(&mut slots, &mut next, t0, 2, ttl)).collect();
        assert_eq!(ids, [Some(1), Some(2)]);
        assert_eq!(claim_slot(&mut slots, &mut next, t0 + Duration::from_secs(299), 2, ttl), None); // full
        assert_eq!(claim_slot(&mut slots, &mut next, t0 + ttl, 2, ttl), Some(3)); // both expired
        assert_eq!(slots.len(), 1);
    }

    #[test]
    fn markup_in_message_text_is_escaped() {
        assert_eq!(escape_markup(r#"<a href="https://evil">hi</a> & bye"#), r#"&lt;a href="https://evil"&gt;hi&lt;/a&gt; &amp; bye"#);
    }

    #[test]
    fn preview_flattens_and_truncates_on_characters() {
        assert_eq!(preview("hi\nthere", 20), "hi there");
        assert_eq!(preview("héllo wörld", 5), "héllo…");
        assert_eq!(preview("short", 5), "short");
    }
}
