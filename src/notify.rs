// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Desktop notifications. Failures are ignored: a missing permission or daemon must never affect the app.

use crate::settings::NotifyMode;
use serde_json::Value;
#[cfg(test)]
use serde_json::json;
use std::collections::{HashMap, HashSet};

/// Limits for text from the server and from messages (both are untrusted).
const KEYS_MAX: usize = 50;
const KEY_LEN: usize = 64;
/// Only the start of a message is searched for mentions.
const SCAN_MAX: usize = 20_000;

/// A desktop notification level (`desktop` in Mattermost's notify props).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Level {
    /// Channel: use my global setting.
    #[default]
    Default,
    All,
    Mention,
    Nothing,
}

impl Level {
    fn parse(v: Option<&Value>) -> Level {
        match v.and_then(Value::as_str) {
            Some("all") => Level::All,
            Some("mention") => Level::Mention,
            Some("none") => Level::Nothing,
            _ => Level::Default,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Level::Default => "default",
            Level::All => "all",
            Level::Mention => "mention",
            Level::Nothing => "none",
        }
    }
}

/// `ignore_channel_mentions`: Default means "ignored exactly when the channel is muted", as on the server.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Ignore {
    #[default]
    Default,
    On,
    Off,
}

/// My notification settings for one channel (the parts this app uses). `mark_mentions_only` is `mark_unread: "mention"`, which is what Mute sets.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ChannelProps {
    pub desktop: Level,
    pub mark_mentions_only: bool,
    pub ignore: Ignore,
    /// `desktop_threads`: which replies to followed threads notify at the level "mention" (read only).
    pub threads: Level,
}

impl ChannelProps {
    /// From a member's `notify_props`; anything absent or odd means the default.
    pub fn from_map(p: Option<&HashMap<String, Value>>) -> ChannelProps {
        let Some(p) = p else { return ChannelProps::default() };
        ChannelProps {
            desktop: Level::parse(p.get("desktop")),
            threads: Level::parse(p.get("desktop_threads")),
            mark_mentions_only: p.get("mark_unread").and_then(Value::as_str) == Some("mention"),
            ignore: match p.get("ignore_channel_mentions").and_then(Value::as_str) {
                Some("on") => Ignore::On,
                Some("off") => Ignore::Off,
                _ => Ignore::Default,
            },
        }
    }

    /// Muted, as the sidebar shows it.
    pub fn muted(&self) -> bool {
        self.mark_mentions_only
    }

    /// The body of the request that saves what differs from `orig` (what the dialog opened with); `None` if nothing does. Keys the user
    /// did not touch are not sent, so a stale copy of them can never overwrite a change made elsewhere.
    pub fn diff(&self, orig: &ChannelProps) -> Option<Value> {
        let mut b = serde_json::Map::new();
        if self.desktop != orig.desktop {
            b.insert("desktop".into(), self.desktop.as_str().into());
        }
        if self.mark_mentions_only != orig.mark_mentions_only {
            b.insert("mark_unread".into(), if self.mark_mentions_only { "mention" } else { "all" }.into());
        }
        if self.ignore != orig.ignore {
            b.insert("ignore_channel_mentions".into(), match self.ignore {
                Ignore::Default => "default",
                Ignore::On => "on",
                Ignore::Off => "off",
            }.into());
        }
        (!b.is_empty()).then_some(Value::Object(b))
    }

    fn ignores_channel_mentions(&self) -> bool {
        match self.ignore {
            Ignore::On => true,
            Ignore::Off => false,
            Ignore::Default => self.mark_mentions_only,
        }
    }
}

/// My global notification settings (`notify_props` of my user), compiled once so that matching a message costs one pass over its words.
#[derive(Clone, Debug)]
pub struct Prefs {
    desktop: Level,
    threads: Level,
    channel: bool,
    /// My first name if enabled: compared as written, as the server does.
    first: Option<String>,
    /// Lowercase words that mention me: "@username", my own keywords.
    keys: HashSet<String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { desktop: Level::Mention, threads: Level::Default, channel: true, first: None, keys: HashSet::new() }
    }
}

/// Characters of a word for mention matching.
fn word_char(c: char) -> bool {
    c.is_alphanumeric() || is_mark(c) || matches!(c, '_' | '-' | '@' | '.')
}

/// Combining marks (Unicode categories Mn and Mc, the main blocks): they belong to the letter before them, as in decomposed accents,
/// Thai vowels and tone marks, and Devanagari vowel signs. `char::is_alphanumeric` does not cover them.
pub fn is_mark(c: char) -> bool {
    matches!(c as u32,
        0x0300..=0x036F | 0x0483..=0x0489 | 0x0591..=0x05BD | 0x05BF | 0x05C1..=0x05C2 | 0x05C4..=0x05C5 | 0x05C7 | 0x0610..=0x061A | 0x064B..=0x065F | 0x0670
        | 0x06D6..=0x06DC | 0x06DF..=0x06E4 | 0x06E7..=0x06E8 | 0x06EA..=0x06ED | 0x0900..=0x0903 | 0x093A..=0x093C | 0x093E..=0x094F | 0x0951..=0x0957 | 0x0962..=0x0963
        | 0x0E31 | 0x0E34..=0x0E3A | 0x0E47..=0x0E4E | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
}

/// A word as compared: no dots or dashes at its ends (so "@tj." at the end of a sentence still matches).
fn word_of(w: &str) -> Option<&str> {
    let w = w.trim_matches(['.', '-']);
    (w.chars().any(char::is_alphanumeric) && w.chars().count() <= KEY_LEN && w.chars().all(word_char)).then_some(w)
}

fn norm(w: &str) -> Option<String> {
    word_of(w).map(str::to_lowercase)
}

impl Prefs {
    /// From my user. A keyword that could never match a whole word (spaces, symbols, too long) is dropped; at most `KEYS_MAX` are kept.
    pub fn of(me: &crate::api::Me) -> Prefs {
        let p = me.notify_props.as_ref();
        let get = |k: &str| p.and_then(|p| p.get(k)).and_then(Value::as_str).unwrap_or_default();
        let mut keys = HashSet::new();
        if !me.username.is_empty() {
            keys.extend(norm(&format!("@{}", me.username)));
        }
        for k in get("mention_keys").split(',').take(KEYS_MAX * 2) {
            if keys.len() >= KEYS_MAX {
                break;
            }
            keys.extend(norm(k.trim()));
        }
        Prefs {
            desktop: match Level::parse(p.and_then(|p| p.get("desktop"))) {
                Level::Default => Level::All, // absent: as in the web app
                l => l,
            },
            threads: Level::parse(p.and_then(|p| p.get("desktop_threads"))),
            // (`Me` keeps script joiners, which are no word characters)
            first: if get("first_name") == "true" { word_of(&crate::text::clean_name(&me.first_name)).map(String::from) } else { None },
            channel: get("channel") != "false",
            keys,
        }
    }

    /// My global desktop level, for the dialog's "Default" line.
    pub fn desktop(&self) -> Level {
        self.desktop
    }

    /// Whether `msg` names me: a keyword as a whole word, or @channel / @all / @here when those count.
    fn names_me(&self, msg: &str, ignore_channel: bool) -> bool {
        let channel = self.channel && !ignore_channel;
        let mut word = String::new();
        let mut long = false;
        let hit = |w: &mut String, long: &mut bool| {
            let found = !*long && word_of(w).is_some_and(|word| {
                let w = word.to_lowercase();
                self.first.as_ref().is_some_and(|f| f == word || *f == w) || self.keys.contains(&w) || (channel && matches!(w.as_str(), "@channel" | "@all" | "@here"))
            });
            w.clear();
            *long = false;
            found
        };
        for c in msg.chars().take(SCAN_MAX) {
            if word_char(c) {
                if word.len() < KEY_LEN * 4 {
                    word.push(c);
                } else {
                    long = true; // longer than any keyword
                }
            } else if !word.is_empty() && hit(&mut word, &mut long) {
                return true;
            }
        }
        !word.is_empty() && hit(&mut word, &mut long)
    }
}

/// A new post, as far as the decision needs it. Whom it names and who follows its thread is the server's word (the `posted` event):
/// the text alone cannot tell (`@channel` without the permission, a name inside code, a reply that counts as a mention).
pub struct Incoming<'a> {
    pub message: &'a str,
    pub mine: bool,
    /// A direct or group message, and which.
    pub direct: bool,
    pub group: bool,
    pub named: bool,
    /// With collapsed reply threads: a reply, and whether I follow its thread.
    pub reply: bool,
    pub follows: bool,
    /// An integration asked for no notification, or it is the server's own message (an automatic reply too).
    pub silent: bool,
}

impl Incoming<'_> {
    /// `kind`: the channel's type; `named`, `follows`: whether the event's `mentions` and `followers` have me.
    pub fn of<'a>(p: &'a crate::api::Post, me: &str, kind: &str, crt: bool, named: bool, follows: bool) -> Incoming<'a> {
        let reply = crt && !p.root_id.is_empty();
        Incoming { message: &p.message, mine: p.user_id == me, direct: matches!(kind, "D" | "G"), group: kind == "G", named, reply, follows: reply && follows, silent: p.props.silent || p.kind.starts_with("system_") }
    }

    fn unfollowed(&self) -> bool {
        self.reply && !self.follows
    }
}

/// What a new post does for me.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Verdict {
    /// Raise a desktop notification (before the "you are looking at it" and rate checks).
    pub desktop: bool,
    /// Raise the channel's unread mark.
    pub unread: bool,
    /// Count as a mention (the red badge): a direct message, or my name, keywords, @channel or a reply as I asked for.
    pub mention: bool,
}

/// The rules, as in the web app (`shouldSkipNotification`): the channel's settings first, then my global ones. A muted channel
/// (`mark_unread: mention`) never notifies, whatever its own level; my own posts do nothing.
pub fn decide(post: &Incoming, channel: &ChannelProps, prefs: &Prefs) -> Verdict {
    if post.mine {
        return Verdict::default();
    }
    let level = if channel.desktop == Level::Default { prefs.desktop } else { channel.desktop };
    let desktop = !post.silent && !channel.muted() && match level {
        Level::Nothing => false,
        Level::All => !post.unfollowed(),
        // the server counts every group message as a mention: with the group's own level at "mention" the text decides
        // shortcut: a name inside code counts here
        _ if post.group && channel.desktop == Level::Mention => prefs.names_me(post.message, channel.ignores_channel_mentions()),
        _ if post.group => !post.unfollowed(),
        _ => post.direct || post.named || post.follows,
    };
    // a muted direct message stays quiet: it brings no unread mark back
    Verdict { desktop, unread: !channel.mark_mentions_only || (post.named && !post.direct), mention: post.direct || post.named }
}

/// My app-wide choice from Settings on top of the rules: "nothing" silences everything; "all" also raises a notification for ordinary
/// messages, but never for my own, in a muted channel, or in one whose own level I set (a channel's own setting wins over my global one).
pub fn apply_mode(v: Verdict, mode: NotifyMode, post: &Incoming, channel: &ChannelProps) -> Verdict {
    match mode {
        NotifyMode::Nothing => Verdict { desktop: false, ..v },
        NotifyMode::All if !post.mine && !post.silent && channel.desktop == Level::Default && !channel.muted() => Verdict { desktop: v.desktop || !post.unfollowed(), ..v },
        _ => v,
    }
}

/// How many of the messages that arrived in a channel while I was offline are worth telling about, by the same levels as for a live
/// message (a direct message counts as a mention on the server). `now`: the channel's message total, how many I have seen and the
/// mentions waiting; `before`: the total and the mentions as known before. Older backlog never counts.
pub fn missed(now: (i64, i64, i64), before: (i64, i64), channel: &ChannelProps, prefs: &Prefs, mode: NotifyMode) -> i64 {
    let level = match channel.desktop {
        _ if channel.muted() => Level::Nothing,
        Level::Default if mode == NotifyMode::All => Level::All,
        Level::Default => prefs.desktop,
        l => l,
    };
    let (arrived, unread) = (now.0.saturating_sub(before.0), now.0.saturating_sub(now.1));
    let n = match level {
        _ if mode == NotifyMode::Nothing => 0,
        Level::Nothing => 0,
        Level::All => arrived.min(unread),
        Level::Mention | Level::Default => arrived.min(now.2.saturating_sub(before.1)),
    };
    n.max(0)
}

/// Whether every reply to a thread I follow is worth a notification at the level "mention", or only one that names me. The server applies
/// this to a live reply itself (`followers`, `addFollowerToNotify`); anything but "all" means mentions, as there.
pub fn every_reply(channel: &ChannelProps, prefs: &Prefs) -> bool {
    if channel.desktop == Level::Default { prefs.threads == Level::All } else { channel.threads == Level::All && prefs.threads != Level::Mention }
}

/// Whether the app may show a notification now: the verdict says yes, alerts are on, I am not looking at that channel, and Do Not Disturb is
/// off (unread marks and badges follow the verdict and are not affected by it).
pub fn should_show(v: Verdict, alerts: bool, channel_is_open: bool, window_focused: bool, dnd: bool) -> bool {
    alerts && !dnd && v.desktop && !(channel_is_open && window_focused)
}

/// First `max` characters of `text`, with an ellipsis if cut; newlines become spaces.
pub fn preview(text: &str, max: usize) -> String {
    let text = crate::text::clean(text);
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

#[cfg(test)]
thread_local! {
    /// What a test run would have shown: (title, text).
    pub static SHOWN: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A function to run when the user clicks the notification (see `show`).
pub type OnClick = Box<dyn FnOnce() + Send + 'static>;

/// Queue a notification. One background thread delivers them in order, so a flood cannot spawn a flood of threads.
///
/// `on_click` runs when the user clicks the notification: notify-rust reports the click through `wait_for_response`, which blocks until
/// the notification is clicked or closed, so each such wait gets its own thread, at most `MAX_WAITERS` recent ones (beyond that the
/// notification is still shown, just without the click). On Linux the server must support actions.
/// shortcut: on Windows only while the banner is on screen (the library stops listening when it moves to the notification centre);
/// lifting that needs an app id and a COM activator, registered by the installer.
/// False: not queued (a test run).
pub fn show(title: String, body: String, sound: bool, on_click: impl FnOnce() + Send + 'static) -> bool {
    use std::sync::{OnceLock, mpsc};
    if cfg!(test) {
        #[cfg(test)]
        SHOWN.with(|s| s.borrow_mut().push((title, body)));
        return false; // a test run shows nothing on the developer's desktop
    }
    static TX: OnceLock<mpsc::Sender<(String, String, bool, OnClick)>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<(String, String, bool, OnClick)>();
        std::thread::spawn(move || {
            for (title, body, sound, on_click) in rx {
                // Only the freedesktop (Linux/BSD) servers interpret markup; macOS and Windows would show the escapes literally.
                #[cfg(all(unix, not(target_os = "macos")))]
                let body = escape_markup(&body); // only the body is markup in the freedesktop spec; the title is plain text
                deliver(title, body, sound, on_click);
            }
        });
        tx
    });
    tx.send((title, body, sound, Box::new(on_click))).is_ok()
}

static DELIVERY_FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

static REPAINT: std::sync::OnceLock<eframe::egui::Context> = std::sync::OnceLock::new();

/// Lets the delivery threads wake the UI when the failure flag flips.
pub fn set_repaint(ctx: &eframe::egui::Context) {
    let _ = REPAINT.set(ctx.clone());
}

/// Forget an old failure (alerts were switched on again: the next delivery decides afresh).
pub fn clear_failed() {
    DELIVERY_FAILED.store(false, std::sync::atomic::Ordering::Relaxed);
}

/// Remember whether the last delivery worked (the system refused it, e.g. notifications are blocked for the app).
fn seen<T, E>(r: Result<T, E>) -> Option<T> {
    note(&DELIVERY_FAILED, r.is_err());
    r.ok()
}

/// Sets what the hint depends on, which appears or clears at once.
fn note(flag: &std::sync::atomic::AtomicBool, on: bool) {
    if flag.swap(on, std::sync::atomic::Ordering::Relaxed) != on
        && let Some(c) = REPAINT.get()
    {
        c.request_repaint();
    }
}

/// True when the last notification could not be delivered.
pub fn delivery_failed() -> bool {
    DELIVERY_FAILED.load(std::sync::atomic::Ordering::Relaxed)
}

/// macOS: the user has switched this app's notifications off.
static SWITCHED_OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Asks macOS again whether this app may show notifications, on a thread of its own; the hint follows the answer. Not in a test run.
#[allow(clippy::disallowed_methods)] // the one place
pub fn read_permission() {
    #[cfg(target_os = "macos")]
    if !cfg!(test) {
        let ask = || url_handler::notification_status(|status| note(&SWITCHED_OFF, denied(status)));
        let _ = std::thread::Builder::new().name("notification-permission".into()).spawn(ask);
    }
}

/// `UNAuthorizationStatus`: only 1 is the user's no. 0 (never asked) is what an app has that has not sent under its own name.
#[cfg(any(test, target_os = "macos"))]
fn denied(status: isize) -> bool {
    status == 1
}

/// The hint under the Desktop alerts switch, for `hint_text`.
pub fn hint(alerts_on: bool) -> Option<&'static str> {
    hint_text(alerts_on, SWITCHED_OFF.load(std::sync::atomic::Ordering::Relaxed), delivery_failed())
}

/// Only while alerts are on: that the system has them switched off, or that the last delivery failed.
/// shortcut: on macOS notify-rust sends as Finder, so the system knows no permission of matterless to deny yet and the first text cannot
/// show; it starts to work once the app sends under its own bundle id (`notify_rust::set_application`, to be tried in the signed app, mtl-kel).
fn hint_text(alerts_on: bool, switched_off: bool, failed: bool) -> Option<&'static str> {
    match (alerts_on, switched_off, failed) {
        (true, true, _) => Some("Notifications are switched off for matterless in System Settings > Notifications."),
        (true, false, true) if cfg!(target_os = "macos") => Some("macOS may be blocking notifications: check System Settings > Notifications."),
        (true, false, true) => Some("Notifications may be blocked: check your system settings."),
        _ => None,
    }
}

const MAX_WAITERS: usize = 8;
/// A click-wait older than this stops counting against the cap (macOS may never return from it for an ignored banner).
const SLOT_TTL: std::time::Duration = std::time::Duration::from_secs(300);
/// Threads that wait for a click, old ones included.
const MAX_THREADS: usize = 200;

/// Take a click-wait slot, unless `max` newer than `ttl` or `MAX_THREADS` in all are in use. Returns its id; the thread gives it back.
fn claim_slot(slots: &mut Vec<(u64, std::time::Instant)>, next_id: &mut u64, now: std::time::Instant, max: usize, ttl: std::time::Duration) -> Option<u64> {
    if slots.len() >= MAX_THREADS || slots.iter().filter(|(_, at)| now.duration_since(*at) < ttl).count() >= max {
        return None;
    }
    *next_id += 1;
    slots.push((*next_id, now));
    Some(*next_id)
}

/// The notification, with the platform's default message sound if asked for.
fn build(title: &str, body: &str, sound: bool) -> notify_rust::Notification {
    let mut n = notify_rust::Notification::new();
    n.summary(title).body(body);
    if sound {
        n.sound_name(if cfg!(target_os = "macos") { "default" } else { "message-new-instant" });
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    if has_actions() {
        n.action("default", "Open"); // a click on the notification itself, by the freedesktop spec
    }
    n
}

/// Whether the notification server knows clicks (one without actions may open a dialog for them instead).
#[allow(clippy::disallowed_methods)] // only `build` calls it, for `deliver`
#[cfg(all(unix, not(target_os = "macos")))]
fn has_actions() -> bool {
    static YES: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *YES.get_or_init(|| notify_rust::get_capabilities().is_ok_and(|c| c.iter().any(|c| c == "actions")))
}

#[allow(clippy::disallowed_methods)] // only `show` calls it
fn deliver(title: String, body: String, sound: bool, on_click: OnClick) {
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
        let _ = seen(build(&title, &body, sound).show()); // the handle is dropped: sent without waiting
        return;
    };
    let guard = Slot(id);
    let spawned = std::thread::Builder::new().name("notification-wait".into()).spawn(move || {
        let _guard = guard;
        if let Some(h) = seen(build(&title, &body, sound).show()) {
            let end = h.wait_for_response(|r: &notify_rust::NotificationResponse| {
                if r.is_default_action() {
                    on_click();
                }
            });
            // on macOS `show` always succeeds and this is what sends; elsewhere an error only means that the wait broke off
            if cfg!(target_os = "macos") && end.is_err() {
                seen(end);
            }
        }
    });
    // if the thread could not start, the closure (and its guard) was dropped and the slot is free again
    let _ = spawned;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn me(props: &str, first: &str) -> crate::api::Me {
        serde_json::from_str(&format!(r#"{{"id":"u1","username":"tj","first_name":"{first}","notify_props":{props}}}"#)).unwrap()
    }

    fn post<'a>(message: &'a str) -> Incoming<'a> {
        Incoming { message, mine: false, direct: false, group: false, named: false, reply: false, follows: false, silent: false }
    }

    fn prefs(props: &str) -> Prefs {
        Prefs::of(&me(props, "Timothy"))
    }

    #[test]
    fn only_what_would_have_notified_counts_after_a_reconnect() {
        let (chat, muted) = (ChannelProps::default(), ChannelProps { mark_mentions_only: true, ..Default::default() });
        let p = Prefs::default();
        // 100 old messages unseen, then 6 more, 2 of them mentions
        let n = |props: &ChannelProps, mode| missed((206, 100, 3), (200, 1), props, &p, mode);
        assert_eq!(n(&chat, NotifyMode::Mentions), 2); // mentions (and direct messages) only
        assert_eq!(n(&chat, NotifyMode::All), 6);
        assert_eq!(n(&chat, NotifyMode::Nothing), 0);
        assert_eq!(n(&muted, NotifyMode::All), 0);
        assert_eq!(n(&ChannelProps { desktop: Level::Nothing, ..Default::default() }, NotifyMode::All), 0);
        let loud = ChannelProps { desktop: Level::All, mark_mentions_only: true, ..Default::default() };
        assert_eq!(n(&loud, NotifyMode::Mentions), 0, "a mute wins over the channel's own level");
        assert_eq!(missed((206, 206, 0), (200, 2), &chat, &p, NotifyMode::All), 0, "read elsewhere meanwhile");
    }

    #[test]
    fn the_global_mode_sits_on_top_of_the_channel_rules() {
        let p = prefs(r#"{"desktop":"mention"}"#);
        let chat = post("hello");
        let off = decide(&chat, &NONE, &p);
        assert!(!off.desktop);
        assert!(apply_mode(off, NotifyMode::All, &chat, &NONE).desktop); // ordinary chatter, "all"
        assert!(!apply_mode(off, NotifyMode::Mentions, &chat, &NONE).desktop);
        let muted = ChannelProps { mark_mentions_only: true, ..NONE };
        assert!(!apply_mode(decide(&chat, &muted, &p), NotifyMode::All, &chat, &muted).desktop); // "all" does not bypass a mute
        let quiet = ChannelProps { desktop: Level::Nothing, ..NONE };
        assert!(!apply_mode(decide(&chat, &quiet, &p), NotifyMode::All, &chat, &quiet).desktop); // nor a channel's own Nothing
        let mine = Incoming { mine: true, ..post("hello") };
        assert!(!apply_mode(decide(&mine, &NONE, &p), NotifyMode::All, &mine, &NONE).desktop);
        let dm = Incoming { direct: true, ..post("hi") };
        let v = decide(&dm, &NONE, &p);
        assert!(v.desktop && v.mention);
        let silenced = apply_mode(v, NotifyMode::Nothing, &dm, &NONE);
        assert!(!silenced.desktop && silenced.mention && silenced.unread); // badges are unaffected
    }

    const NONE: ChannelProps = ChannelProps { desktop: Level::Default, mark_mentions_only: false, ignore: Ignore::Default, threads: Level::Default };

    #[test]
    fn blocked_hint_needs_alerts_on_and_a_failed_delivery() {
        assert!(hint_text(true, false, true).unwrap().contains("may be"));
        assert_eq!((hint_text(false, true, true), hint_text(true, false, false)), (None, None));
        // not through `seen`: its flag is one for the process, and the hint moves the footer that other tests measure at this moment
        let flag = std::sync::atomic::AtomicBool::new(false);
        for on in [true, false] {
            note(&flag, on);
            assert_eq!(flag.load(std::sync::atomic::Ordering::Relaxed), on);
        }
        assert!(!delivery_failed(), "nothing is delivered in a test run");
    }

    #[test]
    fn only_a_denied_permission_says_that_notifications_are_switched_off() {
        for status in [isize::MIN, -1, 0, 1, 2, 3, 4, isize::MAX] {
            let text = hint_text(true, denied(status), false);
            assert_eq!(text.is_some_and(|t| t.contains("switched off for matterless")), status == 1, "{status}");
        }
        assert!(hint_text(true, true, true).unwrap().contains("switched off"), "what is known wins over a guess");
        read_permission();
        assert_eq!(hint(true), None, "a test run does not ask the system");
    }

    #[test]
    fn username_matches_as_a_whole_word_only() {
        let p = prefs("{}");
        for (msg, want) in [
            ("hi @tj, ready?", true),
            ("@tj", true),
            ("thanks @tj.", true),
            ("Hey @TJ!", true),
            ("(@tj)", true),
            ("hi @tjohnson", false),
            ("mail me at a@tj.com", false),
            ("@tj_2 here", false),
            ("ask @tj.smith", false),
            ("tj without the at sign", false),
            ("anything", false),
        ] {
            assert_eq!(p.names_me(msg, false), want, "{msg}");
        }
    }

    #[test]
    fn first_name_and_custom_keywords_need_to_be_enabled_and_match_whole_words() {
        let off = prefs(r#"{"first_name":"false","mention_keys":""}"#);
        assert!(!off.names_me("Timothy, are you there", false));
        let on = prefs(r#"{"first_name":"true","mention_keys":"deploy, Release-Day ,not a word,,c++"}"#);
        assert!(on.names_me("Timothy, are you there", false) && !on.names_me("timothy, are you there", false), "as written, like the server");
        assert!(on.names_me("the DEPLOY failed", false));
        assert!(on.names_me("it is release-day!", false));
        assert!(!on.names_me("redeploy it", false));
        assert!(!on.names_me("timothys cat", false));
        assert!(!on.names_me("not a word", false)); // keywords with spaces can never match
    }

    #[test]
    fn a_first_name_with_joiners_still_alerts() {
        let p = Prefs::of(&me(r#"{"first_name":"true"}"#, "Ti\u{200C}m\u{200F}"));
        assert!(p.names_me("Tim, look", false));
    }

    #[test]
    fn channel_mentions_follow_the_setting_and_the_channel_override() {
        let on = prefs(r#"{"channel":"true"}"#);
        for m in ["@channel look", "hey @all", "@here now", "@HERE."] {
            assert!(on.names_me(m, false), "{m}");
        }
        assert!(!on.names_me("@channelx", false));
        assert!(!prefs(r#"{"channel":"false"}"#).names_me("@channel", false));
        let ignore = ChannelProps { ignore: Ignore::On, ..NONE };
        assert!(!on.names_me("@channel", ignore.ignores_channel_mentions()));
        assert!(on.names_me("@channel @tj", ignore.ignores_channel_mentions())); // my name still counts
        // default: ignored exactly when muted
        let muted = ChannelProps { mark_mentions_only: true, ..NONE };
        assert!(!on.names_me("@all", muted.ignores_channel_mentions()));
        assert!(on.names_me("@all", ChannelProps { ignore: Ignore::Off, ..muted }.ignores_channel_mentions()));
    }

    #[test]
    fn the_servers_word_decides_whether_i_am_named() {
        let p = prefs(r#"{"desktop":"mention"}"#);
        for text in ["@channel without the permission", "`@tj` in code", "@tj"] {
            let v = decide(&post(text), &NONE, &p);
            assert!(!v.desktop && !v.mention, "{text}");
        }
        let v = decide(&Incoming { named: true, ..post("a group of mine") }, &NONE, &p);
        assert!(v.desktop && v.mention);
        let silent = Incoming { named: true, silent: true, ..post("@tj") };
        for props in [NONE, ChannelProps { desktop: Level::All, ..NONE }] {
            assert!(!apply_mode(decide(&silent, &props, &p), NotifyMode::All, &silent, &props).desktop);
        }
    }

    #[test]
    fn a_silent_or_automatic_message_is_known_by_its_json() {
        let p = Prefs::default();
        let told = |extra: Value| {
            let mut v = json!({"id": "p", "user_id": "bob", "channel_id": "c", "message": "hi"});
            v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            let post: crate::api::Post = serde_json::from_value(v).unwrap();
            let i = Incoming::of(&post, "me", "D", false, true, false);
            apply_mode(decide(&i, &NONE, &p), NotifyMode::All, &i, &NONE).desktop
        };
        assert!(told(json!({})) && told(json!({"props": {"silent_notification": false}})));
        assert!(!told(json!({"props": {"silent_notification": true}})));
        assert!(told(json!({"props": {"silent_notification": true, "force_notification": "x"}})), "an ordinary message again");
        assert!(!told(json!({"type": "system_auto_responder"})));
    }

    #[test]
    fn desktop_threads_is_read_as_the_server_does() {
        let all = |account: &str, channel: &str| every_reply(&ChannelProps::from_map(serde_json::from_str(channel).ok().as_ref()), &prefs(account));
        assert!(all(r#"{"desktop_threads":"all"}"#, "{}") && !all(r#"{"desktop_threads":"mention"}"#, "{}") && !all("{}", "{}"));
        // a channel with a level of its own has its own choice, but the account's "mention" wins
        let own = r#"{"desktop":"mention","desktop_threads":"all"}"#;
        assert!(all(r#"{"desktop_threads":"all"}"#, own) && all("{}", own) && !all(r#"{"desktop_threads":"mention"}"#, own));
        assert!(!all(r#"{"desktop_threads":"all"}"#, r#"{"desktop":"mention"}"#));
    }

    #[test]
    fn a_group_message_is_told_as_the_web_app_does() {
        let group = |message| Incoming { direct: true, group: true, named: true, ..post(message) }; // (the server names everyone in it)
        let mention = ChannelProps { desktop: Level::Mention, ..NONE };
        for global in ["mention", "all"] {
            let p = prefs(&format!(r#"{{"desktop":"{global}"}}"#));
            assert!(decide(&group("hi"), &NONE, &p).desktop);
            assert!(!decide(&group("hi"), &mention, &p).desktop);
            assert!(decide(&group("hi @tj"), &mention, &p).desktop);
        }
        let dm = Incoming { group: false, ..group("hi") };
        assert!(decide(&dm, &mention, &prefs("{}")).desktop, "a direct message is always one");
    }

    #[test]
    fn collapsed_threads_are_told_to_who_follows_them() {
        let (all, mention) = (ChannelProps { desktop: Level::All, ..NONE }, ChannelProps { desktop: Level::Mention, ..NONE });
        let p = prefs(r#"{"desktop":"mention"}"#);
        let told = |r: &Incoming, props: &ChannelProps, mode| apply_mode(decide(r, props, &p), mode, r, props).desktop;
        let other = Incoming { reply: true, ..post("hi") };
        assert!(!told(&other, &all, NotifyMode::Mentions) && !told(&other, &mention, NotifyMode::Mentions) && !told(&other, &NONE, NotifyMode::All));
        let followed = Incoming { follows: true, ..other };
        assert!(told(&followed, &all, NotifyMode::Mentions) && told(&followed, &mention, NotifyMode::Mentions) && told(&followed, &NONE, NotifyMode::Mentions));
        assert!(!told(&followed, &ChannelProps { mark_mentions_only: true, ..all }, NotifyMode::All), "muted");
        assert!(!told(&Incoming { named: true, ..other }, &all, NotifyMode::Mentions), "named, but not followed: at \"all\" the thread decides");
        // the server names everyone in a direct or group message, so there following decides as well, except for a direct one at "mention"
        let direct = |group, follows| Incoming { direct: true, group, named: true, reply: true, follows, ..post("hi") };
        for (group, follows, at_all, at_default) in [(true, false, false, false), (true, true, true, true), (false, false, false, true), (false, true, true, true)] {
            let m = direct(group, follows);
            let global = prefs(r#"{"desktop":"mention"}"#);
            assert_eq!((decide(&m, &all, &global).desktop, decide(&m, &NONE, &global).desktop), (at_all, at_default), "group: {group}, follows: {follows}");
        }
    }

    #[test]
    fn desktop_level_is_the_channels_then_the_global_one() {
        let chatter = post("ordinary chatter");
        let named = Incoming { named: true, ..post("hi") };
        let mut dm = post("ordinary chatter");
        dm.direct = true;
        let global = |d: &str| prefs(&format!(r#"{{"desktop":"{d}"}}"#));
        // global levels (and a missing one means mentions)
        assert!(!decide(&chatter, &NONE, &global("mention")).desktop);
        assert!(decide(&named, &NONE, &global("mention")).desktop);
        assert!(decide(&dm, &NONE, &global("mention")).desktop);
        assert!(decide(&chatter, &NONE, &global("all")).desktop);
        assert!(!decide(&named, &NONE, &global("none")).desktop);
        assert!(!decide(&dm, &NONE, &global("none")).desktop);
        assert!(decide(&named, &NONE, &prefs("{}")).desktop);
        // the channel wins over the global one
        let all = ChannelProps { desktop: Level::All, ..NONE };
        let mention = ChannelProps { desktop: Level::Mention, ..NONE };
        let nothing = ChannelProps { desktop: Level::Nothing, ..NONE };
        assert!(decide(&chatter, &all, &global("none")).desktop);
        assert!(!decide(&chatter, &mention, &global("all")).desktop);
        assert!(decide(&named, &mention, &global("none")).desktop);
        assert!(!decide(&dm, &nothing, &global("all")).desktop);
        assert!(!decide(&named, &nothing, &global("all")).desktop);
    }

    #[test]
    fn a_mute_always_wins() {
        let p = prefs(r#"{"desktop":"all"}"#);
        let (chatter, named) = (post("chatter"), Incoming { named: true, ..post("hi @tj") });
        let dm = Incoming { direct: true, named: true, ..post("hello") };
        for desktop in [Level::Default, Level::All, Level::Mention, Level::Nothing] {
            let muted = ChannelProps { desktop, mark_mentions_only: true, ..NONE };
            for mode in [NotifyMode::All, NotifyMode::Mentions] {
                assert!([&chatter, &named, &dm].iter().all(|m| !apply_mode(decide(m, &muted, &p), mode, m, &muted).desktop), "{desktop:?}");
                assert_eq!(missed((9, 0, 9), (0, 0), &muted, &p, mode), 0, "{desktop:?}");
            }
            let (c, n, d) = (decide(&chatter, &muted, &p), decide(&named, &muted, &p), decide(&dm, &muted, &p));
            assert!(!c.unread && !c.mention && n.unread && n.mention && !d.unread && d.mention, "only a mention brings the mark back");
        }
    }

    #[test]
    fn unread_follows_mark_unread() {
        let p = prefs("{}");
        assert!(decide(&post("chatter"), &NONE, &p).unread);
        let mentions_only = ChannelProps { mark_mentions_only: true, ..NONE };
        assert!(!decide(&post("chatter"), &mentions_only, &p).unread);
        assert!(decide(&Incoming { named: true, ..post("x") }, &mentions_only, &p).unread);
    }

    #[test]
    fn combining_marks_belong_to_their_word() {
        let p = prefs(r#"{"mention_keys":"cafe\u0301,\u0e2a\u0e27\u0e31\u0e2a\u0e14\u0e35,\u0928\u092e\u0938\u094d\u0924\u0947"}"#);
        assert!(p.names_me("un CAFE\u{301}!", false)); // decomposed é
        assert!(!p.names_me("cafe", false));
        assert!(!p.names_me("cafe\u{301}s", false)); // a longer word
        assert!(p.names_me("\u{e2a}\u{e27}\u{e31}\u{e2a}\u{e14}\u{e35} ครับ", false)); // Thai, with vowel marks
        assert!(!p.names_me("\u{e2a}\u{e27}\u{e31}\u{e2a}\u{e14}\u{e35}ครับ", false));
        assert!(p.names_me("\u{928}\u{92e}\u{938}\u{94d}\u{924}\u{947}, friend", false)); // Devanagari
        assert!(!p.names_me("\u{928}\u{92e}\u{938}\u{94d}\u{924}\u{947}\u{92f}", false));
    }

    #[test]
    fn my_own_posts_do_nothing() {
        let mut p = post("@tj @channel");
        p.mine = true;
        assert_eq!(decide(&p, &ChannelProps { desktop: Level::All, ..NONE }, &prefs("{}")), Verdict::default());
    }

    #[test]
    fn hostile_input_is_bounded() {
        let many: String = (0..500).map(|i| format!("k{i}")).collect::<Vec<_>>().join(",");
        let p = prefs(&format!(r#"{{"mention_keys":"{many}"}}"#));
        assert_eq!(p.keys.len(), KEYS_MAX);
        assert!(p.names_me("k3", false));
        assert!(!p.names_me("k400", false));
        let huge = "x".repeat(1_000_000);
        assert!(!p.names_me(&huge, false));
        let late = format!("{} @tj", "a ".repeat(SCAN_MAX)); // past the scanned part
        assert!(!p.names_me(&late, false));
        let long_key = "a".repeat(KEY_LEN + 1);
        assert!(prefs(&format!(r#"{{"mention_keys":"{long_key}"}}"#)).keys.len() == 1); // only @tj
        assert!(!decide(&post(&long_key), &NONE, &prefs(&format!(r#"{{"mention_keys":"{long_key}"}}"#))).mention);
        // odd types in the props mean defaults
        let odd = prefs(r#"{"desktop":5,"channel":[],"comments":null,"mention_keys":7,"first_name":true}"#);
        assert!(odd.desktop() == Level::All && odd.names_me("@all", false));
    }

    #[test]
    fn channel_props_read_and_write_the_servers_names() {
        let m: HashMap<String, Value> = serde_json::from_str(r#"{"desktop":"none","mark_unread":"mention","ignore_channel_mentions":"on","push":"all"}"#).unwrap();
        let c = ChannelProps::from_map(Some(&m));
        assert_eq!(c, ChannelProps { desktop: Level::Nothing, mark_mentions_only: true, ignore: Ignore::On, threads: Level::Default });
        assert_eq!(c.diff(&ChannelProps::default()), Some(json!({"desktop": "none", "mark_unread": "mention", "ignore_channel_mentions": "on"})));
        assert_eq!(c.diff(&ChannelProps { desktop: Level::All, ..c }), Some(json!({"desktop": "none"}))); // untouched keys are not sent
        assert_eq!(c.diff(&c), None);
        assert_eq!(ChannelProps::from_map(None), ChannelProps::default());
        let odd: HashMap<String, Value> = serde_json::from_str(r#"{"desktop":3,"mark_unread":null}"#).unwrap();
        assert_eq!(ChannelProps::from_map(Some(&odd)), ChannelProps::default());
        assert_eq!(ChannelProps { ignore: Ignore::Default, ..c }.diff(&c), Some(json!({"ignore_channel_mentions": "default"})));
    }

    #[test]
    fn nothing_shows_while_you_look_at_the_channel_or_with_alerts_off() {
        let v = Verdict { desktop: true, unread: true, mention: true };
        assert!(should_show(v, true, false, true, false));
        assert!(should_show(v, true, true, false, false));
        assert!(!should_show(v, true, true, true, false));
        assert!(!should_show(v, false, false, false, false));
        assert!(!should_show(Verdict::default(), true, false, false, false));
    }

    #[test]
    fn do_not_disturb_silences_the_popup_but_not_the_unread_mark() {
        let v = Verdict { desktop: true, unread: true, mention: true };
        assert!(!should_show(v, true, false, false, true));
        assert!(v.unread && v.mention, "the verdict itself is unchanged, so unread counts and badges still follow it");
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
        while slots.len() < MAX_THREADS {
            slots.push((0, t0));
        }
        assert_eq!(claim_slot(&mut slots, &mut next, t0 + 9 * ttl, 2, ttl), None, "waits that never end are bounded too");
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
