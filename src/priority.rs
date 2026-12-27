// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Message priority, acknowledgements and burn-on-read (spec 071): what the server offers, what a message is sent with, how a received
//! post is classified, and the small pieces of interface (label tags, the composer buttons and their popover).

use crate::api::Post;
use crate::icons::{self, Icon};
use crate::settings::{PRESETS, Theme, pal};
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
    pub(crate) fn color(self) -> Color32 {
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

/// What the server offers and asks for (from `GET /config/client?format=old`; every switch is a string "true"/"false" there). Off when unreadable.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Caps {
    pub priority: bool,
    pub ack: bool,
    pub persistent: bool,
    pub interval_min: u32,
    pub burn: bool,
    pub burn_secs: u32,
    /// Webhooks may replace the name / picture of their posts.
    pub override_name: bool,
    pub override_icon: bool,
    /// Ask before @all, @channel or @here in a big channel.
    pub confirm_mentions: bool,
    /// Public file links are switched on.
    pub public_link: bool,
    /// Scheduled messages: the server only says so when it is licensed and the setting is on.
    pub scheduled: bool,
    /// Scheduled messages may repeat every week.
    pub weekly: bool,
    /// Collapsed reply threads are on for me (from the server's config and my preference, see `threads::crt_on`; not set by `parse`).
    pub crt: bool,
    /// The server leaves collapsed reply threads to each user: its default (`None`: fixed for everyone).
    pub crt_default: Option<bool>,
    /// The server keeps drafts for all of my devices.
    pub sync_drafts: bool,
    /// The server says it has no image proxy: link pictures load straight from their sites, like in its own web app. Anything else
    /// (also an unreadable answer) counts as "has one": nothing is loaded directly.
    pub no_image_proxy: bool,
    /// LaTeX is drawn as formulas: in `latex` code blocks, and (only with the first) also between `$` signs in text.
    pub latex: bool,
    pub inline_latex: bool,
    /// The server says its own (custom) emoji are switched off: it refuses uploads.
    pub no_custom_emoji: bool,
    /// The server says it sends no push notifications / no email notifications to anyone.
    pub no_push: bool,
    pub no_email: bool,
    /// The server shows nobody when people were last active.
    pub last_active: bool,
    /// The theme of an account that has set none (None: Mattermost's own default).
    pub default_theme: Option<Theme>,
    /// For an account whose theme follows the system (newer servers).
    pub theme_rules: ThemeRules,
}

/// What a server lets an account choose whose theme follows the system. A server that says nothing has no such accounts.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ThemeRules {
    pub no_choice: bool,
    /// The default dark and light theme.
    pub defaults: [Option<Theme>; 2],
    /// The presets that may be used, light ones first; empty: all.
    pub allowed: Vec<Theme>,
    /// Themes with colours of their own may be used.
    pub custom: bool,
}

impl ThemeRules {
    fn parse(v: &Value) -> ThemeRules {
        let text = |k: &str| v[k].as_str().unwrap_or("");
        let preset = |k: &str| Theme::preset(text(k).trim());
        let names = || text("AllowedThemes").split(',').map(str::trim).filter(|n| !n.is_empty());
        let mut allowed: Vec<Theme> = PRESETS.into_iter().filter(|t| names().any(|n| Theme::preset(n) == Some(*t))).collect();
        if allowed.is_empty() && names().next().is_some() {
            allowed.push(preset("DefaultTheme").unwrap_or(Theme::Denim)); // only names that nobody knows
        }
        ThemeRules { no_choice: text("EnableThemeSelection") == "false", defaults: [preset("DefaultDarkTheme"), preset("DefaultLightTheme")], allowed, custom: text("AllowCustomThemes") == "true" }
    }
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
            override_name: on("EnablePostUsernameOverride"),
            override_icon: on("EnablePostIconOverride"),
            confirm_mentions: on("EnableConfirmNotificationsToChannel"),
            public_link: on("EnablePublicLink"),
            scheduled: on("ScheduledPosts"),
            weekly: on("FeatureFlagRecurringScheduledPosts"),
            last_active: on("EnableLastActiveTime"),
            default_theme: v["DefaultTheme"].as_str().and_then(Theme::preset),
            theme_rules: ThemeRules::parse(v),
            crt: false,
            crt_default: None,
            sync_drafts: on("AllowSyncedDrafts"),
            no_image_proxy: v["HasImageProxy"].as_str() == Some("false"),
            latex: on("EnableLatex"),
            inline_latex: on("EnableLatex") && on("EnableInlineLatex"),
            no_custom_emoji: v["EnableCustomEmoji"].as_str() == Some("false"),
            no_push: v["SendPushNotifications"].as_str() == Some("false"),
            no_email: v["SendEmailNotifications"].as_str() == Some("false"),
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

/// What the channel box will send beyond the text: priority and burn-on-read, for one channel. It stays with that channel's draft (see
/// `SendState::switch_box`), so an "urgent" is never carried into the wrong place and burn-on-read text never turns into a plain message.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SendOpts {
    pub channel: String,
    pub prio: Prio,
    pub burn: bool,
}

impl SendOpts {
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

/// At most this many readers of one burn-on-read post are kept (a hostile server or a huge channel cannot grow it).
pub const MAX_RECIPIENTS: usize = 1000;

/// The latest time any server number may mean (year 2100, in milliseconds): bigger values are cut to it, negative ones to 0.
const MAX_TIME_MS: i64 = 4_102_444_800_000;
/// The longest reading time kept from a post (31 days).
const MAX_READ_MS: i64 = 31 * 86_400_000;

pub fn clamp_ms(v: i64) -> i64 {
    v.clamp(0, MAX_TIME_MS)
}

/// The ids of the people who opened a burn-on-read post (`metadata.recipients`, or `data.recipients` of an event): valid ids only, each
/// once, at most `MAX_RECIPIENTS`; anything else (not a list, numbers, odd ids) is skipped.
pub fn recipients(v: &Value) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let ids = v.as_array().into_iter().flatten().filter_map(Value::as_str).filter(|id| crate::api::safe_id(id).is_ok());
    ids.filter(|id| seen.insert(*id)).take(MAX_RECIPIENTS).map(String::from).collect()
}

/// Add readers from a live event to what a post already lists (same bounds as `recipients`).
pub fn add_recipients(list: &mut Vec<String>, new: &[String]) {
    for id in new {
        if list.len() < MAX_RECIPIENTS && !list.contains(id) {
            list.push(id.clone());
        }
    }
}

/// `props.expire_at` (when an unopened burn-on-read post is deleted for everyone) and `props.read_duration` (how long a reader has, per
/// post), both milliseconds, 0 when absent or odd. `about`: the people a join/leave notice concerns (well-formed usernames only).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PostProps {
    pub expire_at: i64,
    pub read_ms: i64,
    pub about: Vec<String>,
    /// The server leaves this post out of the unread counts and tells nobody (`silent_notification`, unless `force_notification`).
    pub silent: bool,
    /// The old and new value of a header or purpose change.
    pub old: String,
    pub new: String,
    /// The bot and webhook marks of the same `props` object.
    pub bot: crate::botpost::BotProps,
    /// Bot cards (`props.attachments`).
    pub cards: Vec<crate::cards::Card>,
    /// The channels its text names with `~` that the server says I may know of (`props.channel_mentions`): (URL name, its team's).
    pub channels: Vec<(String, String)>,
}

/// Most channels taken from `props.channel_mentions` of one post.
const MAX_CHANNELS: usize = 50;

impl PostProps {
    pub fn from_json(props: &Value) -> PostProps {
        let username = |s: &&str| !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
        let about = ["username", "addedUsername", "removedUsername"].iter().filter_map(|k| props[*k].as_str()).filter(username).map(String::from).collect();
        let text = |a: &str, b: &str| props[a].as_str().or_else(|| props[b].as_str()).unwrap_or("").chars().take(600).collect();
        let (old, new) = (text("old_header", "old_purpose"), text("new_header", "new_purpose"));
        let channels = props["channel_mentions"].as_object().into_iter().flatten().filter_map(|(name, c)| Some((name.clone(), c["team_name"].as_str()?.to_string()))).take(MAX_CHANNELS).collect();
        let force = &props["force_notification"];
        let silent = props["silent_notification"] == true && force != &Value::Bool(true) && force.as_str().is_none_or(str::is_empty);
        PostProps { silent, channels, old, new, expire_at: clamp_ms(props["expire_at"].as_i64().unwrap_or(0)), read_ms: props["read_duration"].as_i64().unwrap_or(0).clamp(0, MAX_READ_MS), about, bot: crate::botpost::BotProps::from_json(props), cards: crate::cards::parse(&props["attachments"]) }
    }
}

/// The server's clock minus this computer's wall clock (ms), from a `Date` header: how far to shift the local clock to read a server time.
pub fn skew_ms(server_now: i64, wall_ms: i64) -> i64 {
    clamp_ms(server_now) - wall_ms
}

/// "6d 18h", "2h 5m" or "04:32": a span of time left, rounded up.
pub fn span_text(ms: i64) -> String {
    let s = (ms.max(0) + 999) / 1000;
    match s {
        s if s >= 86_400 => format!("{}d {}h", s / 86_400, s % 86_400 / 3600),
        s if s >= 3600 => format!("{}h {}m", s / 3600, s % 3600 / 60),
        s => format!("{:02}:{:02}", s / 60, s % 60),
    }
}

/// Which deadline a countdown on my own burn-on-read post is: the one for unread posts, or (everyone has opened it) the one for all.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Left {
    Unread(i64),
    Everyone(i64),
}

/// What the author sees on their own burn-on-read post.
#[derive(Debug, PartialEq)]
pub struct AuthorView {
    pub read: usize,
    /// The other members (`None`: the channel's size is not known).
    pub of: Option<usize>,
    pub left: Option<Left>,
}

impl AuthorView {
    /// `members`: the channel's member count; `skew`: see `skew_ms` (`None`: no server clock yet, so no countdown: this computer's clock
    /// alone is never trusted); `wall_ms`: this computer's clock.
    pub fn of_post(p: &Post, me: &str, members: Option<i64>, skew: Option<i64>, wall_ms: i64) -> AuthorView {
        let read = p.metadata.recipients.iter().filter(|r| *r != me).count();
        let of = members.filter(|m| *m >= 2).map(|m| usize::try_from(m - 1).unwrap_or(0).max(read));
        let left = skew.and_then(|k| {
            let now = wall_ms.saturating_add(k);
            let (all, at) = if p.metadata.expire_at > 0 { (true, p.metadata.expire_at) } else { (false, p.props.expire_at) };
            let ms = clamp_ms(at) - now;
            (at > 0 && ms > 0).then_some(if all { Left::Everyone(ms) } else { Left::Unread(ms) })
        });
        AuthorView { read, of, left }
    }

    pub fn read_text(&self) -> String {
        self.of.map_or_else(|| format!("READ BY {}", self.read), |m| format!("READ BY {} OF {m}", self.read))
    }

    /// The hover text, as the web client words it.
    pub fn read_tip(&self) -> String {
        self.of.map_or_else(|| format!("Read by {} recipient{}", self.read, if self.read == 1 { "" } else { "s" }), |m| format!("Read by {} of {m} recipients", self.read))
    }

    /// How soon the countdown text changes (milliseconds): at the next second, minute or hour boundary of the unit it shows (seconds in the
    /// last hour, minutes up to a day, then hours), never sooner than 100 ms or later than a minute.
    pub fn repaint_ms(&self) -> Option<u64> {
        self.left.map(|l| {
            let (Left::Unread(ms) | Left::Everyone(ms)) = l;
            let unit = if ms < 3_600_000 { 1000 } else if ms < 86_400_000 { 60_000 } else { 3_600_000 };
            (if ms % unit == 0 { unit } else { ms % unit }).clamp(100, 60_000).unsigned_abs()
        })
    }

    pub fn left_text(&self) -> Option<String> {
        self.left.map(|l| match l {
            Left::Unread(ms) => format!("DELETES UNREAD IN {}", span_text(ms).to_uppercase()),
            Left::Everyone(ms) => format!("DELETES FOR EVERYONE IN {}", span_text(ms).to_uppercase()),
        })
    }
}

/// A refetched copy `f` of my own burn-on-read post must not lose what live events told me while the request was out: the readers are
/// united (same bounds) and the later non-zero all-opened deadline kept.
pub fn keep_progress(f: &mut Post, live: &Post) {
    add_recipients(&mut f.metadata.recipients, &live.metadata.recipients);
    f.metadata.expire_at = f.metadata.expire_at.max(live.metadata.expire_at);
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

/// What is kept of a burn-on-read message to clean up after it: its ids, and the ids of its files and the addresses of its previews. None of its text.
pub fn burn_note(p: &Post) -> Post {
    use crate::embeds::Embed;
    let files = p.metadata.files.iter().map(|f| crate::api::FileInfo { id: f.id.clone(), ..Default::default() }).collect();
    let bare = |e: &Embed| match e {
        Embed::Card { url, image, .. } => Some(Embed::Card { site: String::new(), title: String::new(), text: String::new(), url: url.clone(), image: image.clone() }),
        Embed::Image { .. } => Some(e.clone()),
        Embed::Quote { .. } => None,
    };
    let metadata = crate::api::Metadata { files, embeds: p.metadata.embeds.iter().filter_map(bare).collect(), ..Default::default() };
    Post { message: String::new(), props: Default::default(), metadata, ..p.clone() }
}

/// What the server answered differently from what a send asked for (burn-on-read, priority level): a warning for the status line, or
/// `None` when it matches. A server that ignores the burn type would otherwise leave a "burning" secret in the channel for good.
pub fn unapplied(o: &SendOpts, p: &Post) -> Option<String> {
    unapplied_to(o, is_burn(p), p.metadata.priority.unwrap_or_default())
}

/// `unapplied` for an answer that is not a `Post` (a stored scheduled message).
pub fn unapplied_to(o: &SendOpts, burns: bool, got: Prio) -> Option<String> {
    if o.burn && !burns {
        return Some("The server did not apply burn-on-read: this message was sent as a normal message".into());
    }
    // a burn-on-read post is answered without its priority
    if !o.prio.is_set() || (burns && got == Prio::default()) {
        return None;
    }
    let want = Prio { persistent: o.prio.persistent && o.prio.level == Level::Urgent, ..o.prio }; // what `add_to` sends
    if want.level != got.level {
        Some(format!("The server did not apply the {} priority: this message was sent as a normal message", want.level.label().to_lowercase()))
    } else if want.ack != got.ack {
        Some("The server did not apply the acknowledgement request on this message".into())
    } else {
        (want.persistent != got.persistent).then(|| "The server did not apply persistent notifications on this message".into())
    }
}

/// The answer to a create, read once more when it lacks what was asked for: the server answers a second try of the same message with the
/// post it already made, without its priority (seen on 12.2.1).
pub fn confirmed<P>(posted: P, lost: impl Fn(&P) -> bool, read: impl FnOnce(&P) -> Option<P>) -> P {
    if lost(&posted) { read(&posted).unwrap_or(posted) } else { posted }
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
    let utc = |f| jiff::civil::DateTime::strptime(f, d).and_then(|t| jiff::tz::TimeZone::UTC.to_timestamp(t));
    let at = jiff::fmt::rfc2822::parse(d).map(|t| t.timestamp()).or_else(|_| utc("%A, %d-%b-%y %H:%M:%S GMT")).or_else(|_| utc("%a %b %e %H:%M:%S %Y"));
    at.ok().map(|t| t.as_millisecond())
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
        p.props.cards.clear();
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

/// What a reader is told before opening: the post's own reading time when it carries one, else the configured one, else nothing exact.
pub fn sealed_text(read_ms: i64, configured_secs: u32) -> String {
    let secs = if read_ms > 0 { u32::try_from((read_ms + 999) / 1000).unwrap_or(u32::MAX) } else { configured_secs };
    if secs == 0 { "Burn on read message: it burns for you a while after you open it.".into() } else { format!("Burn on read message: it burns for you {} after you open it.", short_span(secs)) }
}

/// "9:41" (or "45s") for a time left.
pub fn left_text(ms: i64) -> String {
    let s = (ms.max(0) + 999) / 1000;
    if s >= 60 { format!("{}:{:02}", s / 60, s % 60) } else { format!("{s}s") }
}

// ---- interface ----

/// A small label (a rounded tag with an icon): the priority and burn-on-read marks. With `close`, an x clears it (returns true).
pub fn tag(ui: &mut egui::Ui, icon: Icon, text: &str, color: Color32, close: bool) -> bool {
    tag_tip(ui, icon, text, color, close, None)
}

type Tip<'a> = Option<&'a dyn Fn() -> String>;

/// `tag` with a hover text (instead of "Remove" when it has no x).
fn tag_tip(ui: &mut egui::Ui, icon: Icon, text: &str, color: Color32, close: bool, tip: Tip) -> bool {
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(10.5), color);
    let w = 8.0 + 12.0 + 4.0 + galley.size().x + 8.0 + if close { 16.0 } else { 0.0 };
    let (rect, r) = ui.allocate_exact_size(vec2(w, 20.0), if close { Sense::click() } else { Sense::hover() });
    r.widget_info(|| egui::WidgetInfo::labeled(if close { egui::Role::Button } else { egui::Role::Label }, true, if close { format!("{text}, press to remove") } else { text.to_string() }));
    crate::kit::focus_ring(ui, &r);
    let p = ui.painter();
    p.rect_filled(rect, 10, color.gamma_multiply(0.16));
    icons::paint(p, egui::Rect::from_center_size(egui::pos2(rect.left() + 14.0, rect.center().y), vec2(12.0, 12.0)), icon, color);
    p.galley(egui::pos2(rect.left() + 24.0, rect.center().y - galley.size().y / 2.0), galley, color);
    if close {
        icons::paint(p, egui::Rect::from_center_size(egui::pos2(rect.right() - 12.0, rect.center().y), vec2(8.0, 8.0)), Icon::Close, color);
    }
    match (close, tip) {
        (false, Some(tip)) => drop(r.on_hover_ui(|ui| drop(ui.label(tip())))),
        _ => return close && r.on_hover_text("Remove").clicked(),
    }
    false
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
        #[cfg(not(any(test, feature = "demo")))]
        let force = None;
        #[cfg(any(test, feature = "demo"))]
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
        let r = ui.add(egui::Button::selectable(p.level == l, text).min_size(vec2(ui.available_width(), 26.0)));
        crate::kit::focus_ring(ui, &r);
        if r.clicked() {
            p.level = l;
            p.persistent &= l == Level::Urgent;
        }
    }
    ui.separator();
    if caps.ack {
        crate::kit::outlined(ui, |ui| ui.checkbox(&mut p.ack, "Request acknowledgement"));
        ui.label(egui::RichText::new("An acknowledgement button will appear with your message").size(11.5).color(pal().muted));
    }
    if p.level == Level::Urgent && caps.persistent {
        ui.add_space(4.0);
        crate::kit::outlined(ui, |ui| ui.checkbox(&mut p.persistent, "Send persistent notifications"));
        ui.label(egui::RichText::new(format!("Recipients will be notified every {} minutes until they acknowledge or reply", caps.interval_min)).size(11.5).color(pal().muted));
    }
}

/// The label above a message: its priority, and for burn-on-read its mark (with the time left once opened).
pub fn post_labels(ui: &mut egui::Ui, p: &Post, burn: &Burn, me: &str, st: &BurnState) {
    let prio = p.metadata.priority.unwrap_or_default();
    if prio.level == Level::Standard && matches!(burn, Burn::No) {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        if prio.level != Level::Standard {
            tag(ui, Icon::Alert, &prio.level.label().to_uppercase(), prio.level.color(), false);
        }
        match burn {
            Burn::Mine => {
                tag(ui, Icon::Flame, "BURN ON READ", pal().error, false);
                let wall = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0));
                let a = AuthorView::of_post(p, me, st.members.get(&p.channel_id).copied(), st.skew, wall);
                tag_tip(ui, Icon::Eye, &a.read_text(), pal().muted, false, Some(&|| a.read_tip()));
                if let (Some(text), Some(again)) = (a.left_text(), a.repaint_ms()) {
                    tag_tip(ui, Icon::Flame, &text, pal().error, false, Some(&|| "When the message is deleted for everyone".into()));
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(again));
                }
            }
            Burn::Open(ms) => {
                tag(ui, Icon::Flame, &format!("BURN ON READ · {} LEFT", left_text(*ms)), pal().error, false);
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
            }
            _ => {}
        }
    });
}

/// What the channel box is about to send and the sends still out. It ends with the session (`App::start_over`).
#[derive(Default)]
pub struct SendState {
    /// What the channel box will send with its text.
    pub opts: SendOpts,
    /// The settings of the drafts of the other channels, by channel id (memory only).
    pub kept: std::collections::HashMap<String, SendOpts>,
    /// The settings of sends not yet answered, by send number: the answer is checked against them.
    pub in_flight: std::collections::HashMap<u64, SendOpts>,
    /// The live event of a send still on its way showed it without its priority: the warning, for when its answer never comes.
    pub echo_warn: std::collections::HashMap<u64, String>,
    /// Messages the server has not confirmed (see `outbox`).
    pub unsent: Vec<crate::outbox::Unsent>,
    pub next_id: u64,
}

impl SendState {
    /// The box moved to `channel`: the settings of the draft left behind are kept, those of this channel's draft come back.
    pub fn switch_box(&mut self, channel: &str) {
        if self.opts.channel == channel {
            return;
        }
        let new = self.kept.remove(channel).unwrap_or_else(|| SendOpts { channel: channel.to_string(), ..Default::default() });
        let old = std::mem::replace(&mut self.opts, new);
        if old.is_set() {
            self.kept.insert(old.channel.clone(), old);
        }
    }

    /// The channels whose draft has burn-on-read on: that text is never saved.
    pub fn burn_channels(&self) -> impl Iterator<Item = &str> {
        std::iter::once(&self.opts).chain(self.kept.values()).filter(|o| o.burn).map(|o| o.channel.as_str())
    }
}

/// Burn-on-read this session. Reset with the session.
#[derive(Default)]
pub struct BurnState {
    /// Messages I opened here: when each burns for me (a local monotonic deadline).
    pub burns: std::collections::HashMap<String, Deadline>,
    /// The same messages, and my own that were loaded, without their content (`burn_note`): what to forget when one burns, also while another channel is open.
    pub opened: std::cell::RefCell<std::collections::HashMap<String, Post>>,
    /// Files of burned messages: not asked for or listed again, until about 5,000 have burned (then the list starts over).
    pub gone_files: std::collections::HashSet<String>,
    /// Messages burned or timed out this session: a refetch must not show them again.
    pub burned: std::collections::HashSet<String>,
    /// The posts whose acknowledge / reveal / burn request is still out (a second click is ignored).
    pub act_busy: std::collections::HashMap<(String, &'static str), std::time::Instant>,
    /// The author's view of my own burn-on-read posts: members per channel, when each channel was last asked, and the server's clock
    /// minus this computer's (`skew_ms`; `None` until an answer carried it).
    pub members: std::collections::HashMap<String, i64>,
    pub asked: std::collections::HashMap<String, std::time::Instant>,
    pub skew: Option<i64>,
    /// The reading time the server is configured with (seconds), for a post that does not carry its own.
    pub secs: u32,
    /// A post that was sent as burn-on-read but came back as a normal one: the banner above the box offers to delete it.
    pub unburned: Option<(String, String)>,
    /// Ids of files that belong to a burn-on-read post I have seen (recorded before the post is sealed, so a Files-window row for one is
    /// still view only). At most `BURN_FILES_MAX`; cleared at sign-out. shortcut: at the cap new ids are not added, which is only a risk after 5,000 such files.
    pub files: std::cell::RefCell<std::collections::HashSet<String>>,
}

/// Channels whose size is remembered for the author's view.
const MEMBERS_MAX: usize = 200;
/// A channel's size is asked again after this long, and one that never came (the request failed) after `MEMBERS_RETRY`.
const MEMBERS_TTL: std::time::Duration = std::time::Duration::from_secs(300);
const MEMBERS_RETRY: std::time::Duration = std::time::Duration::from_secs(60);

impl BurnState {
    /// True when the member count of `channel` should be asked now (see `MEMBERS_TTL`); marks it asked.
    pub fn ask_members(&mut self, channel: &str) -> bool {
        self.ask_members_at(channel, std::time::Instant::now())
    }

    fn ask_members_at(&mut self, channel: &str, now: std::time::Instant) -> bool {
        let wait = if self.members.contains_key(channel) { MEMBERS_TTL } else { MEMBERS_RETRY };
        if self.asked.get(channel).is_some_and(|t| now.duration_since(*t) < wait) {
            return false;
        }
        if self.asked.len() >= MEMBERS_MAX {
            self.asked.clear();
            self.members.clear();
        }
        self.asked.insert(channel.to_string(), now);
        true
    }

    /// An answer: the channel's size (0 = unknown) and the server's clock.
    pub fn set_info(&mut self, channel: String, members: i64, server_now: Option<i64>) {
        if members > 0 && self.asked.contains_key(&channel) {
            self.members.insert(channel, members);
        }
        if let Some(n) = server_now {
            self.note_server_time(n);
        }
    }

    pub fn note_server_time(&mut self, server_now: i64) {
        let wall = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0));
        self.skew = Some(skew_ms(server_now, wall));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_without_its_priority_is_read_once_more_before_it_counts_as_lost() {
        let lost = |p: &&str| p.is_empty();
        assert_eq!(confirmed("urgent", lost, |_| panic!("complete: no second request")), "urgent");
        assert_eq!(confirmed("", lost, |_| Some("urgent")), "urgent");
        assert_eq!(confirmed("", lost, |_| None), "", "still lost when it cannot be read");
    }

    #[test]
    fn server_capabilities_are_read_from_the_string_switches() {
        let v = json!({"PostPriority": "true", "PostAcknowledgements": "true", "AllowPersistentNotifications": "false", "PersistentNotificationIntervalMinutes": "5",
            "EnableBurnOnRead": "true", "FeatureFlagBurnOnRead": "true", "BurnOnReadDurationSeconds": "600"});
        assert_eq!(Caps::parse(&v), Caps { priority: true, ack: true, persistent: false, interval_min: 5, burn: true, burn_secs: 600, ..Default::default() });
        assert_eq!(Caps::parse(&json!({})), Caps { interval_min: 1, ..Default::default() }); // nothing offered
        assert!(Caps::parse(&json!({"EnableCustomEmoji": "false"})).no_custom_emoji && !Caps::parse(&json!({"EnableCustomEmoji": "true"})).no_custom_emoji && !Caps::parse(&json!({})).no_custom_emoji);
        assert_eq!(Caps::parse(&json!({"DefaultTheme": "onyx"})).default_theme, Some(crate::settings::Theme::Onyx));
        let mail = Caps::parse(&json!({"SendPushNotifications": "true", "SendEmailNotifications": "false"}));
        assert!(!mail.no_push && mail.no_email);
        let seen = |v: &str| Caps::parse(&json!({"EnableLastActiveTime": v})).last_active;
        assert!(seen("true") && !seen("false") && !seen("") && !Caps::default().last_active, "hidden unless the server says otherwise");
        let latex = |a: &str, b: &str| { let c = Caps::parse(&json!({"EnableLatex": a, "EnableInlineLatex": b})); (c.latex, c.inline_latex) };
        assert_eq!([latex("true", "true"), latex("true", "false"), latex("false", "true")], [(true, true), (true, false), (false, false)]); // inline needs both
        assert!(Caps::parse(&json!({"HasImageProxy": "false"})).no_image_proxy && !Caps::parse(&json!({"HasImageProxy": "true"})).no_image_proxy);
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
        let both = SendOpts { burn: true, ..urgent.clone() };
        assert!(unapplied_to(&both, true, Prio::default()).is_none(), "a burn reply has no priority");
        assert!(unapplied_to(&both, true, Prio { level: Level::Important, ..Default::default() }).is_some());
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
        let mk = |u: &str| -> Post { serde_json::from_value(json!({"id": "p", "user_id": u, "channel_id": "c", "message": "secret", "type": "burn_on_read", "props": {"attachments": [{"text": "secret"}]}, "metadata": {"files": [{"id": "f"}], "expire_at": 9, "priority": {"priority": "urgent", "requested_ack": true}, "acknowledgements": [{"user_id": "abcdefghijklmnopqrstuvwxyz"}]}})).unwrap() };
        let mut p = mk("you");
        seal_if_burn(&mut p, "me", &burns);
        assert!(p.message.is_empty() && p.metadata.files.is_empty() && p.metadata.expire_at == 0 && p.metadata.priority.is_none() && p.metadata.acks.is_empty() && p.metadata.embeds.is_empty() && p.props.cards.is_empty());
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
    fn settings_stay_with_their_channel_and_are_never_downgraded() {
        let o = SendOpts { channel: "a".into(), burn: true, prio: Prio { level: Level::Urgent, ..Default::default() } };
        let mut s = SendState { opts: o.clone(), ..Default::default() };
        s.switch_box("a");
        s.switch_box("b");
        assert!(!s.opts.is_set() && s.burn_channels().eq(["a"]), "not carried over, still known to be burn");
        s.switch_box("a");
        assert!(s.opts == o && s.kept.is_empty());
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
    }

    fn author_post(extra: serde_json::Value) -> Post {
        let mut v = json!({"id": "p", "user_id": "me", "channel_id": "c", "message": "x", "type": "burn_on_read", "metadata": {}});
        for (k, val) in extra.as_object().unwrap() {
            v[k] = val.clone();
        }
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn readers_are_validated_deduplicated_and_capped() {
        let big: Vec<Value> = (0..10_000).map(|i| json!(format!("u{i}"))).collect();
        assert_eq!(recipients(&Value::Array(big)).len(), MAX_RECIPIENTS);
        assert_eq!(recipients(&json!(["a", "a", "b", 5, null, "../x", "", {"x": 1}])), vec!["a", "b"]);
        assert!(recipients(&json!("a")).is_empty() && recipients(&json!(null)).is_empty());
        let mut l = vec!["a".to_string()];
        add_recipients(&mut l, &["a".into(), "b".into()]);
        assert_eq!(l, ["a", "b"]);
        let mut full: Vec<String> = (0..MAX_RECIPIENTS).map(|i| format!("u{i}")).collect();
        add_recipients(&mut full, &["new".into()]);
        assert_eq!(full.len(), MAX_RECIPIENTS, "live events cannot grow the list either");
    }

    #[test]
    fn props_numbers_are_clamped() {
        let b = PostProps::from_json(&json!({"expire_at": i64::MAX, "read_duration": -5}));
        assert_eq!(b, PostProps { expire_at: MAX_TIME_MS, read_ms: 0, ..Default::default() });
        assert_eq!(PostProps::from_json(&json!({"expire_at": -9, "read_duration": i64::MAX})), PostProps { expire_at: 0, read_ms: MAX_READ_MS, ..Default::default() });
        assert_eq!(PostProps::from_json(&json!({"expire_at": "soon", "read_duration": 1.5})), PostProps::default());
        assert_eq!(PostProps::from_json(&json!(7)), PostProps::default());
        let p = author_post(json!({"props": {"expire_at": 5000, "read_duration": 60000}, "metadata": {"recipients": ["a", 3, "b"]}}));
        assert_eq!((p.props, p.metadata.recipients), (PostProps { expire_at: 5000, read_ms: 60000, ..Default::default() }, vec!["a".to_string(), "b".into()]));
    }

    #[test]
    fn spans_read_like_the_web_client() {
        assert_eq!(span_text((6 * 86_400 + 18 * 3600 + 5) * 1000), "6d 18h");
        assert_eq!(span_text((2 * 3600 + 5 * 60 + 9) * 1000), "2h 5m");
        assert_eq!(span_text(272_000), "04:32");
        assert_eq!(span_text(1), "00:01");
        assert_eq!(span_text(-50), "00:00");
    }

    #[test]
    fn the_author_sees_readers_and_the_right_countdown() {
        let now = 1_000_000_000;
        let skew = Some(5_000); // the server is 5 s ahead of this computer
        let unread = author_post(json!({"props": {"expire_at": now + 5_000 + 90_000_000}, "metadata": {"recipients": ["a", "me", "b"]}}));
        let v = AuthorView::of_post(&unread, "me", Some(4), skew, now);
        assert_eq!((v.read, v.of, v.read_text()), (2, Some(3), "READ BY 2 OF 3".to_string()));
        assert_eq!(v.left, Some(Left::Unread(90_000_000)), "the server clock, not this computer's, decides");
        assert_eq!(v.left_text().unwrap(), "DELETES UNREAD IN 1D 1H");
        assert_eq!(v.read_tip(), "Read by 2 of 3 recipients");
        // everyone opened it: the author's own expire_at wins over the unread deadline
        let all = author_post(json!({"props": {"expire_at": now * 2}, "metadata": {"expire_at": now + 5_000 + 272_000, "recipients": ["a"]}}));
        let v = AuthorView::of_post(&all, "me", Some(2), skew, now);
        assert_eq!((v.left, v.left_text().unwrap(), v.repaint_ms()), (Some(Left::Everyone(272_000)), "DELETES FOR EVERYONE IN 04:32".to_string(), Some(1000)));
        let hours = author_post(json!({"metadata": {"expire_at": now + 5_000 + 7_500_000}}));
        assert_eq!(AuthorView::of_post(&hours, "me", None, skew, now).left_text().unwrap(), "DELETES FOR EVERYONE IN 2H 5M", "both texts are upper case");
        // no server clock yet: no countdown; no member count: no "of"; a stale count never shows fewer than who read it
        let v = AuthorView::of_post(&unread, "me", None, None, now);
        assert_eq!((v.of, v.left, v.read_text(), v.read_tip()), (None, None, "READ BY 2".to_string(), "Read by 2 recipients".to_string()));
        assert_eq!(AuthorView::of_post(&unread, "me", Some(2), skew, now).of, Some(2));
        assert_eq!(AuthorView::of_post(&unread, "me", Some(1), skew, now).of, None, "a one member channel has no recipients");
        // hostile and past values
        let past = author_post(json!({"props": {"expire_at": 1}}));
        assert_eq!(AuthorView::of_post(&past, "me", None, skew, now).left, None);
        let huge = author_post(json!({"props": {"expire_at": i64::MAX}}));
        assert!(AuthorView::of_post(&huge, "me", None, Some(i64::MAX), i64::MAX).left.is_none(), "overflow never panics");
        assert!(AuthorView::of_post(&huge, "me", None, skew, now).left.is_some());
        assert_eq!(AuthorView::of_post(&author_post(json!({})), "me", None, skew, now).left, None);
        assert_eq!(AuthorView::of_post(&unread, "me", None, skew, now).repaint_ms(), Some(60_000), "an hour text changes on the hour: never waits more than a minute");
        let at = |ms: i64| AuthorView { read: 0, of: None, left: Some(Left::Unread(ms)) }.repaint_ms();
        assert_eq!((at(272_400), at(7_500_000), at(3_600_000), at(1)), (Some(400), Some(60_000), Some(60_000), Some(100)));
    }

    #[test]
    fn the_clock_skew_and_the_member_cache_are_bounded() {
        assert_eq!(skew_ms(10_000, 4_000), 6_000);
        assert_eq!(skew_ms(i64::MAX, 0), MAX_TIME_MS);
        let mut st = BurnState::default();
        assert!(st.ask_members("c") && !st.ask_members("c"), "asked once per interval");
        st.set_info("c".into(), 5, Some(MAX_TIME_MS));
        assert_eq!(st.members.get("c"), Some(&5));
        assert!(st.skew.is_some());
        st.set_info("other".into(), 9, None);
        assert!(!st.members.contains_key("other"), "only channels that were asked");
        for i in 0..MEMBERS_MAX + 5 {
            st.ask_members(&format!("c{i}"));
        }
        assert!(st.asked.len() <= MEMBERS_MAX);
    }

    #[test]
    fn a_member_count_that_failed_is_asked_again_sooner_than_one_that_came() {
        let (mut st, start) = (BurnState::default(), std::time::Instant::now());
        assert!(st.ask_members_at("c", start));
        st.set_info("c".into(), 0, None); // failed
        assert!(!st.ask_members_at("c", start + MEMBERS_RETRY / 2));
        assert!(st.ask_members_at("c", start + MEMBERS_RETRY));
        st.set_info("c".into(), 7, None);
        assert!(!st.ask_members_at("c", start + MEMBERS_RETRY * 3));
        assert!(st.ask_members_at("c", start + MEMBERS_RETRY + MEMBERS_TTL));
    }

    #[test]
    fn a_reader_is_told_the_posts_own_time_first() {
        assert!(sealed_text(60_000, 600).contains("1m"));
        assert!(sealed_text(0, 600).contains("10m"));
        assert!(!sealed_text(0, 0).contains("10m"));
    }
}
