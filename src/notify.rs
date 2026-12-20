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

/// Queue a notification. One background thread delivers them in order, so a flood cannot spawn a flood of threads.
pub fn show(title: String, body: String) {
    use std::sync::{OnceLock, mpsc};
    static TX: OnceLock<mpsc::Sender<(String, String)>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<(String, String)>();
        std::thread::spawn(move || {
            for (title, body) in rx {
                // Only the freedesktop (Linux/BSD) servers interpret markup; macOS and Windows would show the escapes literally.
                #[cfg(all(unix, not(target_os = "macos")))]
                let body = escape_markup(&body); // only the body is markup in the freedesktop spec; the title is plain text
                let _ = notify_rust::Notification::new().summary(&title).body(&body).show();
            }
        });
        tx
    });
    let _ = tx.send((title, body));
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
