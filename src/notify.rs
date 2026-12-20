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

#[cfg(target_os = "macos")]
const MAX_WAITERS: usize = 8;

#[cfg(target_os = "macos")]
fn deliver(title: String, body: String, on_click: OnClick) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static WAITING: AtomicUsize = AtomicUsize::new(0);
    if WAITING.fetch_add(1, Ordering::SeqCst) >= MAX_WAITERS {
        WAITING.fetch_sub(1, Ordering::SeqCst);
        let _ = notify_rust::Notification::new().summary(&title).body(&body).show(); // the handle is dropped: sent without waiting
        return;
    }
    let spawned = std::thread::Builder::new().name("notification-wait".into()).spawn(move || {
        if let Ok(h) = notify_rust::Notification::new().summary(&title).body(&body).show() {
            h.wait_for_action(|action| {
                if action == "default" {
                    on_click();
                }
            });
        }
        WAITING.fetch_sub(1, Ordering::SeqCst);
    });
    if spawned.is_err() {
        WAITING.fetch_sub(1, Ordering::SeqCst);
    }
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
