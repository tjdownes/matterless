// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Message priority, acknowledgements and burn-on-read (spec 071): what the server offers, what a message is sent with, how a received
//! post is classified, and the small pieces of interface (label tags, the composer buttons and their popover).

use crate::api::Post;
use crate::icons::{self, Icon};
use crate::settings::pal;
use eframe::egui::{self, Color32, FontId, Sense, vec2};
use serde::Deserialize;
use serde_json::{Value, json};

/// At most this many acknowledgements of one post are kept (a hostile or huge channel cannot grow it).
pub const MAX_ACKS: usize = 500;

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Ack {
    pub user_id: String,
    #[serde(default)]
    pub post_id: String,
    #[serde(default)]
    pub acknowledged_at: i64,
}

/// The acknowledgements in a post's metadata; bad entries are skipped.
pub fn acks(v: &Value) -> Vec<Ack> {
    let list = v.as_array().map(Vec::as_slice).unwrap_or_default();
    list.iter().filter_map(|a| serde_json::from_value::<Ack>(a.clone()).ok()).filter(|a| crate::api::safe_id(&a.user_id).is_ok()).take(MAX_ACKS).collect()
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Level {
    #[default]
    Standard,
    Important,
    Urgent,
}

impl Level {
    pub fn label(self) -> &'static str {
        match self {
            Level::Standard => "Standard",
            Level::Important => "Important",
            Level::Urgent => "Urgent",
        }
    }
    fn wire(self) -> &'static str {
        match self {
            Level::Standard => "",
            Level::Important => "important",
            Level::Urgent => "urgent",
        }
    }
    fn color(self) -> Color32 {
        if self == Level::Urgent { pal().error } else { pal().accent }
    }
}

/// A message's priority settings: the level, whether it asks for acknowledgement, and (urgent only) persistent notifications.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Prio {
    pub level: Level,
    pub ack: bool,
    pub persistent: bool,
}

impl Prio {
    /// From a post's `metadata.priority`, whatever shape the server sends; `None` when it says nothing.
    pub fn from_json(v: &Value) -> Option<Prio> {
        let level = match v["priority"].as_str() {
            Some("important") => Level::Important,
            Some("urgent") => Level::Urgent,
            _ => Level::Standard,
        };
        let p = Prio { level, ack: v["requested_ack"].as_bool().unwrap_or(false), persistent: v["persistent_notifications"].as_bool().unwrap_or(false) };
        p.is_set().then_some(p)
    }

    pub fn is_set(&self) -> bool {
        self.level != Level::Standard || self.ack
    }

    /// Text of the composer's chip: `URGENT · ACKNOWLEDGEMENT · PERSISTENT`.
    pub fn chip_text(&self) -> String {
        let mut t = self.level.label().to_uppercase();
        if self.ack {
            t.push_str(" · ACKNOWLEDGEMENT");
        }
        if self.persistent && self.level == Level::Urgent {
            t.push_str(" · PERSISTENT");
        }
        t
    }
}

/// What the server offers (from `GET /config/client?format=old`; every switch is a string "true"/"false" there). Off when unreadable.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Caps {
    pub priority: bool,
    pub ack: bool,
    pub persistent: bool,
    pub interval_min: u32,
    pub burn: bool,
    pub burn_secs: u32,
}

impl Caps {
    pub fn priority_or_burn(&self) -> bool {
        self.priority || self.burn
    }

    pub fn parse(v: &Value) -> Caps {
        let on = |k: &str| v[k].as_str() == Some("true") || v[k].as_bool() == Some(true);
        let num = |k: &str| v[k].as_str().and_then(|s| s.parse::<u32>().ok()).or(v[k].as_u64().and_then(|n| u32::try_from(n).ok())).unwrap_or(0);
        Caps {
            priority: on("PostPriority"),
            ack: on("PostPriority") && on("PostAcknowledgements"),
            persistent: on("PostPriority") && on("AllowPersistentNotifications"),
            interval_min: num("PersistentNotificationIntervalMinutes").clamp(1, 1440),
            burn: on("EnableBurnOnRead") && on("FeatureFlagBurnOnRead"),
            burn_secs: num("BurnOnReadDurationSeconds"),
        }
    }
}

/// "10m", "1h", "45s": how long a burn-on-read message lives after it is opened.
pub fn short_span(secs: u32) -> String {
    match secs {
        s if s >= 3600 && s % 3600 == 0 => format!("{}h", s / 3600),
        s if s >= 60 && s % 60 == 0 => format!("{}m", s / 60),
        s if s >= 60 => format!("{}m", s.div_ceil(60)),
        s => format!("{s}s"),
    }
}

/// What the channel box will send beyond the text: priority and burn-on-read, for one channel (a switch to another channel resets it,
/// so an "urgent" is never carried into the wrong place).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SendOpts {
    pub channel: String,
    pub prio: Prio,
    pub burn: bool,
}

impl SendOpts {
    /// Forget everything when the box moved to another channel.
    pub fn for_channel(&mut self, channel: &str) {
        if self.channel != channel {
            *self = SendOpts { channel: channel.to_string(), ..Default::default() };
        }
    }

    pub fn is_set(&self) -> bool {
        self.prio.is_set() || self.burn
    }

    /// Why this cannot be sent now: what it asks for the server does not offer (any more). Never downgraded silently: a burn-on-read message
    /// must not go out as a plain one.
    pub fn missing(&self, caps: &Caps) -> Option<&'static str> {
        if self.burn && !caps.burn {
            Some("Burn-on-read is not available on this server right now.")
        } else if self.prio.is_set() && !caps.priority {
            Some("Message priority is not available on this server right now.")
        } else if self.prio.ack && !caps.ack {
            Some("Acknowledgement requests are not available on this server right now.")
        } else if self.prio.persistent && self.prio.level == Level::Urgent && !caps.persistent {
            Some("Persistent notifications are not available on this server right now.")
        } else {
            None
        }
    }

    /// Add the settings to the body of `POST /posts`. Persistent notifications only go with urgent.
    pub fn add_to(&self, body: &mut Value) {
        if self.prio.is_set() {
            body["metadata"] = json!({"priority": {"priority": self.prio.level.wire(), "requested_ack": self.prio.ack, "persistent_notifications": self.prio.persistent && self.prio.level == Level::Urgent}});
        }
        if self.burn {
            body["type"] = json!("burn_on_read");
        }
    }
}

/// What a received post is, burn-on-read wise.
#[derive(Debug, PartialEq)]
pub enum Burn {
    No,
    /// My own: always readable.
    Mine,
    /// Someone's, not opened yet: the server sends no text.
    Sealed,
    /// Opened; milliseconds left before it burns for me.
    Open(i64),
    Gone,
}

/// True for a burn-on-read post (whoever wrote it): no reply, reaction, edit, quote, save or pin makes sense on it, and its text is never
/// used outside its own drawing.
pub fn is_burn(p: &Post) -> bool {
    p.kind == "burn_on_read"
}

/// What the server answered differently from what a send asked for (burn-on-read, priority level): a warning for the status line, or
/// `None` when it matches. A server that ignores the burn type would otherwise leave a "burning" secret in the channel for good.
pub fn unapplied(o: &SendOpts, p: &Post) -> Option<String> {
    if o.burn && !is_burn(p) {
        return Some("The server did not apply burn-on-read: this message was sent as a normal message".into());
    }
    if !o.prio.is_set() {
        return None;
    }
    let got = p.metadata.priority.unwrap_or_default();
    let want = Prio { persistent: o.prio.persistent && o.prio.level == Level::Urgent, ..o.prio }; // what `add_to` sends
    if want.level != got.level {
        Some(format!("The server did not apply the {} priority: this message was sent as a normal message", want.level.label().to_lowercase()))
    } else if want.ack != got.ack {
        Some("The server did not apply the acknowledgement request on this message".into())
    } else {
        (want.persistent != got.persistent).then(|| "The server did not apply persistent notifications on this message".into())
    }
}

/// `left_ms`: what is left of the time I have to read it, from the local monotonic deadline made when I opened it here (never from
/// the server's `expire_at` against this computer's clock: a wrong clock could keep a message readable). No deadline: not opened here, so
/// sealed (opening an already opened one again is harmless on the server).
pub fn burn_state(p: &Post, me: &str, left_ms: Option<i64>) -> Burn {
    match (is_burn(p), p.user_id == me, left_ms) {
        (false, ..) => Burn::No,
        (_, true, _) => Burn::Mine,
        (_, false, None) => Burn::Sealed,
        (_, false, Some(ms)) if ms <= 0 => Burn::Gone,
        (_, false, Some(ms)) => Burn::Open(ms),
    }
}

/// How long a message just opened stays readable, in milliseconds: the server's `expire_at` against the server's own clock (the `Date` of
/// the answer), or the configured duration when that is unknown; never more than the configured duration (when known), never negative.
pub fn remaining_ms(expire_at: i64, server_now: Option<i64>, cap_ms: i64) -> i64 {
    let cap = if cap_ms > 0 { cap_ms } else { DEFAULT_BURN_MS }; // no configured duration known: a safe one, never the server's word alone
    server_now.map_or(cap, |n| expire_at - n).min(cap).max(0)
}

/// The duration assumed when the client config did not say (the server's own default: 10 minutes).
const DEFAULT_BURN_MS: i64 = 600_000;

/// When a burn-on-read message I opened burns for me, as a monotonic and a wall-clock time: the message is hidden when EITHER has passed
/// (the monotonic clock stops while the computer sleeps, the wall clock does not; a wrong wall clock can only shorten the time).
#[derive(Clone, Copy, Debug)]
pub struct Deadline {
    at: std::time::Instant,
    wall: std::time::SystemTime,
}

impl Deadline {
    pub fn after_ms(ms: i64) -> Deadline {
        let d = std::time::Duration::from_millis(ms.max(0).unsigned_abs());
        Deadline { at: std::time::Instant::now() + d, wall: std::time::SystemTime::now() + d }
    }

    /// Milliseconds left at the given times (negative when past).
    pub fn left_at(&self, now: std::time::Instant, wall_now: std::time::SystemTime) -> i64 {
        let signed = |a: Result<std::time::Duration, std::time::SystemTimeError>| a.map_or_else(|e| -i64::try_from(e.duration().as_millis()).unwrap_or(i64::MAX), |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        let mono = i64::try_from(self.at.saturating_duration_since(now).as_millis()).unwrap_or(i64::MAX);
        mono.min(signed(self.wall.duration_since(wall_now)))
    }

    pub fn left_ms(&self) -> i64 {
        self.left_at(std::time::Instant::now(), std::time::SystemTime::now())
    }
}

/// The time of an HTTP `Date` header in milliseconds: the three forms HTTP allows (IMF-fixdate, RFC 850, asctime); `None` for anything else.
pub fn parse_http_date(d: &str) -> Option<i64> {
    let d = d.trim();
    chrono::DateTime::parse_from_rfc2822(d).ok().map(|t| t.timestamp_millis()).or_else(|| {
        ["%A, %d-%b-%y %H:%M:%S GMT", "%a %b %e %H:%M:%S %Y"].iter().find_map(|f| chrono::NaiveDateTime::parse_from_str(d, f).ok()).map(|t| t.and_utc().timestamp_millis())
    })
}

/// Take the text and files out of a burn-on-read post written by someone else unless I have it open here (a live deadline): the one place
/// every received post passes through (see `App::seal_event`), so a copy from a refetch, a search, a pin list or an edit event never keeps one.
pub fn seal_if_burn(p: &mut Post, me: &str, burns: &std::collections::HashMap<String, Deadline>) {
    if is_burn(p) && p.user_id != me && burns.get(&p.id).is_none_or(|d| d.left_ms() <= 0) {
        p.message.clear();
        p.metadata.files.clear();
        p.metadata.embeds.clear();
        p.metadata.priority = None;
        p.metadata.acks.clear();
        p.metadata.expire_at = 0;
    }
}

/// The words for a desktop notification or screen-reader line about a burn-on-read post (its text is never used there).
pub fn alert_text(p: &Post) -> Option<&'static str> {
    is_burn(p).then_some("New burn-on-read message")
}

/// Milliseconds left of a post's local deadline (`None`: none here).
pub fn left_ms(burns: &std::collections::HashMap<String, Deadline>, id: &str) -> Option<i64> {
    burns.get(id).map(Deadline::left_ms)
}

/// "9:41" (or "45s") for a time left.
pub fn left_text(ms: i64) -> String {
    let s = (ms.max(0) + 999) / 1000;
    if s >= 60 { format!("{}:{:02}", s / 60, s % 60) } else { format!("{s}s") }
}

// ---- interface ----

/// A small label (a rounded tag with an icon): the priority and burn-on-read marks. With `close`, an x clears it (returns true).
pub fn tag(ui: &mut egui::Ui, icon: Icon, text: &str, color: Color32, close: bool) -> bool {
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(10.5), color);
    let w = 8.0 + 12.0 + 4.0 + galley.size().x + 8.0 + if close { 16.0 } else { 0.0 };
    let (rect, r) = ui.allocate_exact_size(vec2(w, 20.0), if close { Sense::click() } else { Sense::hover() });
    r.widget_info(|| egui::WidgetInfo::labeled(if close { egui::Role::Button } else { egui::Role::Label }, true, if close { format!("{text}, press to remove") } else { text.to_string() }));
    let p = ui.painter();
    p.rect_filled(rect, 10, color.gamma_multiply(0.16));
    icons::paint(p, egui::Rect::from_center_size(egui::pos2(rect.left() + 14.0, rect.center().y), vec2(12.0, 12.0)), icon, color);
    p.galley(egui::pos2(rect.left() + 24.0, rect.center().y - galley.size().y / 2.0), galley, color);
    if close {
        icons::paint(p, egui::Rect::from_center_size(egui::pos2(rect.right() - 12.0, rect.center().y), vec2(8.0, 8.0)), Icon::Close, color);
    }
    close && r.on_hover_text("Remove").clicked()
}

/// The chips above the text: what the message will carry, each cleared by its x.
pub fn chips(ui: &mut egui::Ui, caps: &Caps, o: &mut SendOpts) {
    if !o.is_set() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        if o.prio.is_set() && tag(ui, Icon::Alert, &o.prio.chip_text(), o.prio.level.color(), true) {
            o.prio = Prio::default();
        }
        if o.burn && tag(ui, Icon::Flame, &format!("BURN ON READ ({})", short_span(caps.burn_secs)), pal().error, true) {
            o.burn = false;
        }
    });
    ui.add_space(4.0);
}

/// The composer's two buttons: Message priority (with its popover) and Burn on read.
/// `box_top`: where the box's content starts (its chips): the popover opens above that, never over the chips.
pub fn buttons(ui: &mut egui::Ui, caps: &Caps, o: &mut SendOpts, box_top: f32) {
    if caps.priority {
        let r = icons::toggle(ui, Icon::Alert, "Message priority", "Message priority", o.prio.is_set(), egui::Role::Button);
        // the demo's screenshot scene asks for the popover to be open (once)
        let force = ui.data_mut(|d| d.remove_temp::<bool>(egui::Id::NULL.with("demo_open_priority"))).map(|_| egui::SetOpenCommand::Bool(true));
        egui::Popup::menu(&r).open_memory(force.or(r.clicked().then_some(egui::SetOpenCommand::Toggle))).gap((r.rect.top() - box_top).max(0.0) + 6.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| popover(ui, caps, &mut o.prio));
    }
    if caps.burn {
        let tip = format!("Burn on read: the message burns {} after it is opened", short_span(caps.burn_secs));
        if icons::toggle(ui, Icon::Flame, "Burn on read", &tip, o.burn, egui::Role::CheckBox).clicked() {
            o.burn = !o.burn;
        }
    }
}

/// The popover: Standard, Important, Urgent, then the switches. Changes apply at once (click outside or Esc to close).
fn popover(ui: &mut egui::Ui, caps: &Caps, p: &mut Prio) {
    ui.set_width(270.0);
    ui.label(egui::RichText::new("Message priority").strong());
    ui.add_space(4.0);
    for l in [Level::Standard, Level::Important, Level::Urgent] {
        let text = egui::RichText::new(l.label()).color(if l == Level::Standard { pal().text } else { l.color() });
        if ui.add(egui::Button::selectable(p.level == l, text).min_size(vec2(ui.available_width(), 26.0))).clicked() {
            p.level = l;
            p.persistent &= l == Level::Urgent;
        }
    }
    ui.separator();
    if caps.ack {
        ui.checkbox(&mut p.ack, "Request acknowledgement");
        ui.label(egui::RichText::new("An acknowledgement button will appear with your message").size(11.5).color(pal().muted));
    }
    if p.level == Level::Urgent && caps.persistent {
        ui.add_space(4.0);
        ui.checkbox(&mut p.persistent, "Send persistent notifications");
        ui.label(egui::RichText::new(format!("Recipients will be notified every {} minutes until they acknowledge or reply", caps.interval_min)).size(11.5).color(pal().muted));
    }
}

/// The label above a message: its priority, and for burn-on-read its mark (with the time left once opened).
pub fn post_labels(ui: &mut egui::Ui, p: &Post, burn: &Burn) {
    let prio = p.metadata.priority.unwrap_or_default();
    if prio.level == Level::Standard && matches!(burn, Burn::No) {
        return;
    }
    ui.horizontal(|ui| {
        if prio.level != Level::Standard {
            tag(ui, Icon::Alert, &prio.level.label().to_uppercase(), prio.level.color(), false);
        }
        match burn {
            Burn::Mine => drop(tag(ui, Icon::Flame, "BURN ON READ", pal().error, false)),
            Burn::Open(ms) => {
                tag(ui, Icon::Flame, &format!("BURN ON READ · {} LEFT", left_text(*ms)), pal().error, false);
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
            }
            _ => {}
        }
    });
}

/// What the channel box is about to send and the sends still out. Reset with the session, except `next_id` (a send number is never reused).
#[derive(Default)]
pub struct SendState {
    /// What the channel box will send with its text, and what the last send carried (put back when the send fails, so a burn-on-read
    /// message is never quietly sent as a plain one).
    pub opts: SendOpts,
    /// Sends not yet answered: the channel and the settings of each, by send number (so each failure restores exactly its own).
    pub in_flight: std::collections::HashMap<u64, (String, SendOpts, std::time::Instant)>,
    /// Settings of sends that failed, per channel: they come back when that channel's box is shown again.
    pub parked: std::collections::HashMap<String, SendOpts>,
    pub next_id: u64,
}

/// Burn-on-read this session. Reset with the session.
#[derive(Default)]
pub struct BurnState {
    /// Messages I opened here: when each burns for me (a local monotonic deadline).
    pub burns: std::collections::HashMap<String, Deadline>,
    /// Messages burned or timed out this session: a refetch must not show them again.
    pub burned: std::collections::HashSet<String>,
    /// The posts whose acknowledge / reveal / burn request is still out (a second click is ignored).
    pub act_busy: std::collections::HashMap<(String, &'static str), std::time::Instant>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_capabilities_are_read_from_the_string_switches() {
        let v = json!({"PostPriority": "true", "PostAcknowledgements": "true", "AllowPersistentNotifications": "false", "PersistentNotificationIntervalMinutes": "5",
            "EnableBurnOnRead": "true", "FeatureFlagBurnOnRead": "true", "BurnOnReadDurationSeconds": "600"});
        assert_eq!(Caps::parse(&v), Caps { priority: true, ack: true, persistent: false, interval_min: 5, burn: true, burn_secs: 600 });
        assert_eq!(Caps::parse(&json!({})), Caps { interval_min: 1, ..Default::default() }); // nothing offered
        let off = Caps::parse(&json!({"PostPriority": "false", "PostAcknowledgements": "true", "EnableBurnOnRead": "true"}));
        assert!(!off.priority && !off.ack && !off.burn, "acknowledgements need priority; burn-on-read needs its flag too");
        assert_eq!(Caps::parse(&json!({"PersistentNotificationIntervalMinutes": "999999999"})).interval_min, 1440);
    }

    #[test]
    fn the_post_body_carries_priority_and_the_burn_type() {
        let mut b = json!({"message": "x"});
        SendOpts::default().add_to(&mut b);
        assert_eq!(b, json!({"message": "x"}));
        let o = SendOpts { channel: "c".into(), prio: Prio { level: Level::Urgent, ack: true, persistent: true }, burn: true };
        o.add_to(&mut b);
        assert_eq!(b["metadata"]["priority"], json!({"priority": "urgent", "requested_ack": true, "persistent_notifications": true}));
        assert_eq!(b["type"], "burn_on_read");
        // persistent without urgent is never sent
        let mut b = json!({});
        SendOpts { prio: Prio { level: Level::Important, ack: false, persistent: true }, ..Default::default() }.add_to(&mut b);
        assert_eq!(b["metadata"]["priority"], json!({"priority": "important", "requested_ack": false, "persistent_notifications": false}));
        // acknowledgement alone is a standard message that asks for one
        let mut b = json!({});
        SendOpts { prio: Prio { ack: true, ..Default::default() }, ..Default::default() }.add_to(&mut b);
        assert_eq!(b["metadata"]["priority"]["priority"], "");
    }

    #[test]
    fn a_send_the_server_did_not_honour_is_reported() {
        let post = |v: Value| -> Post { serde_json::from_value(v).unwrap() };
        let burn = SendOpts { burn: true, ..Default::default() };
        let urgent = SendOpts { prio: Prio { level: Level::Urgent, ..Default::default() }, ..Default::default() };
        let plain = post(json!({"id": "p", "user_id": "u", "channel_id": "c", "message": "x"}));
        assert!(unapplied(&burn, &plain).unwrap().contains("did not apply burn-on-read"));
        assert!(unapplied(&burn, &post(json!({"id": "p", "user_id": "u", "channel_id": "c", "message": "", "type": "burn_on_read"}))).is_none());
        assert!(unapplied(&urgent, &plain).unwrap().contains("urgent priority"));
        let marked = post(json!({"id": "p", "user_id": "u", "channel_id": "c", "message": "x", "metadata": {"priority": {"priority": "urgent", "requested_ack": false}}}));
        assert!(unapplied(&urgent, &marked).is_none() && unapplied(&SendOpts::default(), &plain).is_none());
        let ack = SendOpts { prio: Prio { level: Level::Urgent, ack: true, persistent: true }, ..Default::default() };
        assert!(unapplied(&ack, &marked).unwrap().contains("acknowledgement"));
        let acked = post(json!({"id": "p", "user_id": "u", "channel_id": "c", "message": "x", "metadata": {"priority": {"priority": "urgent", "requested_ack": true}}}));
        assert!(unapplied(&ack, &acked).unwrap().contains("persistent"));
        let full = post(json!({"id": "p", "user_id": "u", "channel_id": "c", "message": "x", "metadata": {"priority": {"priority": "urgent", "requested_ack": true, "persistent_notifications": true}}}));
        assert!(unapplied(&ack, &full).is_none());
    }

    #[test]
    fn a_priority_is_read_leniently() {
        assert_eq!(Prio::from_json(&json!({"priority": "urgent", "requested_ack": true})), Some(Prio { level: Level::Urgent, ack: true, persistent: false }));
        assert_eq!(Prio::from_json(&json!({"priority": "", "requested_ack": false})), None);
        assert_eq!(Prio::from_json(&json!({"priority": 5, "requested_ack": "yes"})), None);
        assert_eq!(Prio::from_json(&Value::Null), None);
        assert_eq!(Prio::from_json(&json!({"priority": "bogus"})), None);
    }

    #[test]
    fn chip_text_and_spans() {
        assert_eq!(Prio { level: Level::Urgent, ack: true, persistent: true }.chip_text(), "URGENT · ACKNOWLEDGEMENT · PERSISTENT");
        assert_eq!(Prio { ack: true, ..Default::default() }.chip_text(), "STANDARD · ACKNOWLEDGEMENT");
        assert_eq!((short_span(600), short_span(45), short_span(7200), short_span(90)), ("10m".into(), "45s".into(), "2h".into(), "2m".into()));
        assert_eq!((left_text(61_000), left_text(1), left_text(-5)), ("1:01".into(), "1s".into(), "0s".into()));
    }

    #[test]
    fn acknowledgements_skip_bad_entries_and_are_bounded() {
        let v = json!([{"user_id": "abcdefghijklmnopqrstuvwxyz", "acknowledged_at": 5}, {"user_id": "../x"}, {"nope": 1}, 7]);
        assert_eq!(acks(&v).len(), 1);
        let many: Vec<Value> = (0..MAX_ACKS + 50).map(|_| json!({"user_id": "abcdefghijklmnopqrstuvwxyz"})).collect();
        assert_eq!(acks(&Value::Array(many)).len(), MAX_ACKS);
    }

    #[test]
    fn burn_state_follows_the_local_deadline_only() {
        let post = |user: &str| -> Post { serde_json::from_value(json!({"id": "p", "user_id": user, "channel_id": "c", "message": "", "type": "burn_on_read", "metadata": {"expire_at": 1}})).unwrap() };
        assert_eq!(burn_state(&post("me"), "me", None), Burn::Mine);
        assert_eq!(burn_state(&post("you"), "me", None), Burn::Sealed, "the server's expire_at alone never opens it");
        assert_eq!(burn_state(&post("you"), "me", Some(0)), Burn::Gone);
        assert_eq!(burn_state(&post("you"), "me", Some(-5)), Burn::Gone);
        assert_eq!(burn_state(&post("you"), "me", Some(50)), Burn::Open(50));
        let plain: Post = serde_json::from_value(json!({"id": "p", "user_id": "you", "channel_id": "c", "message": "hi"})).unwrap();
        assert_eq!(burn_state(&plain, "me", None), Burn::No);
    }

    #[test]
    fn the_time_left_comes_from_the_servers_clock_and_is_capped() {
        // server clock 1000, expires 601_000: 600 s left, whatever this computer's clock says
        assert_eq!(remaining_ms(601_000, Some(1_000), 600_000), 600_000);
        assert_eq!(remaining_ms(301_000, Some(1_000), 600_000), 300_000);
        // a server clock far behind (or a hostile expire_at) never gives more than the configured duration
        assert_eq!(remaining_ms(i64::MAX / 2, Some(1_000), 600_000), 600_000);
        // already expired, or negative: nothing
        assert_eq!(remaining_ms(500, Some(1_000), 600_000), 0);
        // no server time: the configured duration; no configured duration: the difference
        assert_eq!(remaining_ms(5_000, None, 600_000), 600_000);
        assert_eq!(remaining_ms(5_000, Some(1_000), 0), 4_000);
    }

    #[test]
    fn a_deadline_ends_at_the_earlier_of_the_two_clocks() {
        use std::time::{Duration, Instant, SystemTime};
        let d = Deadline::after_ms(60_000);
        let (t0, w0) = (Instant::now(), SystemTime::now());
        assert!((59_000..=60_000).contains(&d.left_at(t0, w0)));
        // the computer slept: the monotonic clock did not move, the wall clock jumped 2 minutes
        assert!(d.left_at(t0, w0 + Duration::from_secs(120)) < 0);
        // the wall clock was set back: only the monotonic one counts
        assert!(d.left_at(t0 + Duration::from_secs(61), w0 - Duration::from_secs(3600)) <= 0);
        assert!(d.left_at(t0 + Duration::from_secs(30), w0 - Duration::from_secs(3600)) > 0);
    }

    #[test]
    fn http_dates_in_all_three_forms() {
        let want = Some(784_111_777_000);
        assert_eq!(parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT"), want);
        assert_eq!(parse_http_date("Sunday, 06-Nov-94 08:49:37 GMT"), want);
        assert_eq!(parse_http_date("Sun Nov  6 08:49:37 1994"), want);
        assert_eq!(parse_http_date("yesterday"), None);
        assert_eq!(remaining_ms(5_000, Some(1_000), 0), 4_000, "no configured duration: the default cap, not the server's word alone");
        assert_eq!(remaining_ms(i64::MAX / 2, Some(0), 0), 600_000);
    }

    #[test]
    fn sealing_keeps_only_posts_open_here() {
        let mut burns = std::collections::HashMap::new();
        let mk = |u: &str| -> Post { serde_json::from_value(json!({"id": "p", "user_id": u, "channel_id": "c", "message": "secret", "type": "burn_on_read", "metadata": {"files": [{"id": "f"}], "expire_at": 9, "priority": {"priority": "urgent", "requested_ack": true}, "acknowledgements": [{"user_id": "abcdefghijklmnopqrstuvwxyz"}]}})).unwrap() };
        let mut p = mk("you");
        seal_if_burn(&mut p, "me", &burns);
        assert!(p.message.is_empty() && p.metadata.files.is_empty() && p.metadata.expire_at == 0 && p.metadata.priority.is_none() && p.metadata.acks.is_empty() && p.metadata.embeds.is_empty());
        let mut mine = mk("me");
        seal_if_burn(&mut mine, "me", &burns);
        assert_eq!(mine.message, "secret", "the author's own copy stays");
        burns.insert("p".to_string(), Deadline::after_ms(60_000));
        let mut open = mk("you");
        seal_if_burn(&mut open, "me", &burns);
        assert_eq!(open.message, "secret");
        burns.insert("p".to_string(), Deadline::after_ms(0));
        let mut late = mk("you");
        seal_if_burn(&mut late, "me", &burns);
        assert!(late.message.is_empty(), "an expired deadline seals again");
        let mut plain: Post = serde_json::from_value(json!({"id": "q", "user_id": "you", "channel_id": "c", "message": "hi"})).unwrap();
        seal_if_burn(&mut plain, "me", &burns);
        assert_eq!(plain.message, "hi");
    }

    #[test]
    fn a_burn_post_never_lends_its_text_to_an_alert() {
        let burn: Post = serde_json::from_value(json!({"id": "p", "user_id": "u", "channel_id": "c", "message": "secret", "type": "burn_on_read"})).unwrap();
        let plain: Post = serde_json::from_value(json!({"id": "p", "user_id": "u", "channel_id": "c", "message": "hi"})).unwrap();
        assert_eq!(alert_text(&burn), Some("New burn-on-read message"));
        assert_eq!(alert_text(&plain), None);
    }

    #[test]
    fn switching_channel_forgets_the_settings() {
        let mut o = SendOpts { channel: "a".into(), burn: true, prio: Prio { level: Level::Urgent, ..Default::default() } };
        o.for_channel("a");
        assert!(o.is_set());
        assert!(o.missing(&Caps { burn: true, priority: true, ..Default::default() }).is_none());
        assert!(o.missing(&Caps { priority: true, ..Default::default() }).unwrap().contains("Burn-on-read"), "caps lost: refused, never sent plain");
        let urgent = SendOpts { prio: Prio { level: Level::Urgent, ..Default::default() }, ..Default::default() };
        assert!(urgent.missing(&Caps::default()).unwrap().contains("priority"));
        assert!(SendOpts::default().missing(&Caps::default()).is_none());
        let all = Caps { priority: true, ack: true, persistent: true, burn: true, ..Default::default() };
        let ack = SendOpts { prio: Prio { ack: true, ..Default::default() }, ..Default::default() };
        assert!(ack.missing(&all).is_none() && ack.missing(&Caps { ack: false, ..all.clone() }).unwrap().contains("Acknowledgement"));
        let persistent = SendOpts { prio: Prio { level: Level::Urgent, persistent: true, ..Default::default() }, ..Default::default() };
        assert!(persistent.missing(&all).is_none() && persistent.missing(&Caps { persistent: false, ..all }).unwrap().contains("Persistent"));
        o.for_channel("b");
        assert!(!o.is_set() && o.channel == "b");
    }
}
