// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The live connection (WebSocket): its events, and connecting again.

use super::*;

/// The same OS-backed certificate checking for the WebSocket. There is deliberately no way to switch verification off.
pub(super) fn ws_tls() -> R<Arc<rustls::ClientConfig>> {
    use rustls_platform_verifier::ConfigVerifierExt;
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default(); // fails harmlessly if one is already installed
    Ok(Arc::new(rustls::ClientConfig::with_platform_verifier()?))
}

/// The wait before reconnect number `fails`: 3 s doubling to 60 s, plus up to half as much again so clients do not return in step.
pub(super) fn backoff(fails: u32, random: u32) -> Duration {
    let base = (3000u64 << fails.saturating_sub(1).min(5)).min(60_000);
    Duration::from_millis(base + u64::from(random) % (base / 2))
}

pub enum WsEvent {
    /// A new post, with the channel type ("D", "G", "O", "P") the server reports, which is known even for channels we have not loaded.
    /// Last, the event's own data (names, who is mentioned), used for servers that are not on screen.
    Post(Box<Post>, String, Value),
    /// A post was edited (by anyone).
    PostEdited(Box<Post>),
    /// A post only I can see (`ephemeral_message`).
    Ephemeral(Box<Post>),
    /// A post was deleted: (its id, the id of the thread root it belonged to, "" if none).
    PostDeleted(String, String),
    /// Someone added (`true`) or removed (`false`) a reaction.
    Reaction(bool, Reaction),
    /// Someone acknowledged (`true`) or took back the acknowledgement of a post.
    Ack(bool, crate::priority::Ack),
    /// Burn-on-read, to the author: someone opened my post (post id, the new reader), or everyone did (post id, when it is deleted for everyone).
    BurnRead(String, Vec<String>),
    BurnAllRead(String, i64),
    /// Someone's presence changed: (user id, status text).
    Status(String, String, Option<i64>),
    /// A user object with `props`, or my own, arrived (`user_updated`): the user's id and custom status.
    /// ... and the whole user when it brings notification settings (only my own does).
    UserProps(String, Option<crate::custom_status::CustomStatus>, Option<Box<Me>>),
    /// Someone is typing: (`typing_scope` of the channel and thread, user id).
    Typing(String, String),
    /// My read mark of a channel moved back ("mark as unread", here or on another device): the channel and where it stands now.
    Unread(String, UnreadAt),
    /// My preferences changed (here or on another device): the ones the app knows, at most `PREFS_LIVE_MAX`; `true` when they were deleted.
    Prefs(Vec<Value>, bool),
    /// An integration asks for a form (`interact.rs`).
    Dialog(Box<crate::interact::Request>),
    /// My sidebar categories changed (here or elsewhere) in this team: refetch them.
    Categories(String),
    /// One of my scheduled messages was created, changed, sent or deleted.
    Scheduled,
    /// A followed thread changed (new reply, read, follow or unfollow, here or on another device): the thread list is out of date.
    Threads,
    /// A channel was renamed, edited, converted or restored (`channel_updated`, `channel_converted`, `channel_restored`) or deleted (`channel_deleted`): refetch the list. Carries the channel.
    ChannelChanged(Option<String>),
    /// The bookmarks of this channel changed.
    Bookmarks(String),
    /// My settings for a channel changed (`channel_member_updated`; muted here, by a muted category or on another device): (channel id, user id, muted).
    MemberMuted(String, String, crate::notify::ChannelProps),
    /// Somebody added a custom emoji (`emoji_added`).
    EmojiAdded(crate::custom_emoji::Emoji),
    /// I was added to or removed from a channel, or one was deleted (`user_added`, `user_removed`, `channel_deleted`): refetch the list. Carries the user, the team and the channel the event names (`None` when it names none), and whether that user, or everybody, lost the channel.
    ChannelMember(Option<String>, Option<String>, Option<String>, bool),
    /// A team event (`added_to_team`, `leave_team`, `update_team`, `delete_team`, `restore_team`).
    Team(crate::teams::TeamEvent),
    /// The server's settings changed (`config_changed`): whether burn-on-read is offered now, and its seconds.
    BurnOffered(bool, u32),
    /// The socket dropped and came back (or came up late): anything sent in between was missed, so refetch.
    Reconnected,
    /// The token was rejected, by the server or by a gateway in front of it. `Retry` follows.
    AuthFailed,
    /// The connection is up and answering.
    Connected,
    /// I read channels, here or on another device (`multiple_channels_viewed`).
    /// With them: whom it was sent to ("": not said), and each channel with the time of the last post that is read there (`channel_times`).
    Viewed(String, Vec<(String, i64)>),
    /// A connection was made: its socket, so that it can be closed from outside.
    Socket(Arc<TcpStream>),
    /// The connection's thread is awake: at least every `WS_TICK`.
    Tick,
    /// A draft was written (`false`) or deleted (`true`) on another device.
    Draft(bool, Box<ServerDraft>),
    /// The connection failed, dropped or went silent; we will retry. The number of attempts in a row that failed so far (1 for a link
    /// that just dropped, then +1 for each reconnect that did not come up).
    Retry(u32),
}

#[derive(Debug)]
pub(crate) struct AuthFailed;

impl std::fmt::Display for AuthFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the server rejected the session on the live connection")
    }
}

impl Error for AuthFailed {}

/// What to do about missed posts when a connection comes up.
#[derive(Debug, PartialEq)]
pub(super) enum Refetch {
    No,
    Now,
    /// The previous connection was very short-lived (a flapping server): wait until this one has lasted a while.
    Later,
}

const STABLE: Duration = Duration::from_secs(10);

pub(super) fn refetch_policy(later: bool, previous_uptime: Duration) -> Refetch {
    match (later, previous_uptime >= STABLE) {
        (false, _) => Refetch::No,
        (true, true) => Refetch::Now,
        (true, false) => Refetch::Later,
    }
}

/// State kept across connections by `ws_loop`.
struct Link {
    /// How long the last *working* connection lasted (failed connect attempts do not count). Starts as STABLE so that a first
    /// attempt that failed is followed by an immediate refetch.
    previous_uptime: Duration,
    /// Set by `ws_once` when the current connection was announced as working.
    announced: bool,
    owed_refetch: bool,
}

/// Failed attempts in a row after one more failure. A link that worked for at least `STABLE` and then dropped starts the count again at 1;
/// one that came up and fell over at once (a flapping server) keeps counting.
pub(super) fn next_fails(prev: u32, announced: bool, uptime: Duration) -> u32 {
    if announced && uptime >= STABLE { 1 } else { prev.saturating_add(1) }
}

/// How long a read waits, which is also how often my idle time is looked at (see `away`).
const WS_TICK: Duration = Duration::from_secs(2);

/// The `user_update_active_status` action. `manual` is false, so a status I chose myself is never changed by it.
pub(super) fn activity_message(seq: u64, active: bool) -> String {
    json!({"seq": seq, "action": "user_update_active_status", "data": {"user_is_active": active, "manual": false}}).to_string()
}

/// A `FAIL` reply that ends the connection: any 401, or a failed authentication (request 1). A refused later request does not.
pub(super) fn ws_fatal(v: &Value) -> bool {
    v["status"] == "FAIL" && (v["error"]["status_code"] == 401 || v["seq_reply"].as_u64().is_none_or(|n| n <= 1))
}

/// Runs until `stop` is set. Reconnects with growing, jittered waits (`backoff`), also after a rejected token (`AuthFailed`, then `Retry`): that
/// can be a gateway's doing, so `on` decides if the session is over.
pub fn ws_loop(c: Client, stop: Arc<AtomicBool>, mut on: impl FnMut(WsEvent)) {
    let url = format!("{}/api/v4/websocket", c.base.replacen("http", "ws", 1));
    let mut attempts = 0u32;
    let mut link = Link { previous_uptime: STABLE, announced: false, owed_refetch: false };
    let mut fails = 0u32;
    while !stop.load(Ordering::Relaxed) {
        // Every connection after the first attempt may have missed posts.
        let later = attempts > 0;
        attempts += 1;
        let started = std::time::Instant::now();
        link.announced = false;
        let r = ws_once(&c, &url, &stop, later, &mut link, &mut on);
        if link.announced {
            link.previous_uptime = started.elapsed();
        }
        if r.as_ref().is_err_and(|e| e.is::<AuthFailed>()) && !stop.load(Ordering::Relaxed) {
            on(WsEvent::AuthFailed);
        }
        fails = next_fails(fails, link.announced, started.elapsed());
        if !stop.load(Ordering::Relaxed) {
            on(WsEvent::Retry(fails));
        }
        // a proxy that is wrong or refuses is something only the user can fix: say so (no credentials in these)
        if let Err(e) = &r
            && e.to_string().starts_with("web proxy:")
        {
            eprintln!("matterless: live connection: {}", crate::clean_to(&e.to_string(), ERR_MAX));
        }
        let asked = r.err().and_then(|e| e.downcast_ref::<RateLimited>().map(|l| l.0));
        let wait = backoff(fails, getrandom::u32().unwrap_or(0)).max(asked.unwrap_or_default());
        pause(wait, || stop.load(Ordering::Relaxed));
    }
}

/// Most preferences one live event may carry into the app.
pub(super) const PREFS_LIVE_MAX: usize = 100;

/// `preferences_changed` and `preferences_deleted` carry a JSON list in `data.preferences`, `preference_changed` one object in `data.preference`
/// (both as strings). Only the sidebar's (favorites too), saved posts, the emoji skin tone, my theme, my recent custom statuses,
/// my choice of collapsed reply threads and the settings the app shares with my account are kept;
/// anything else (or an unreadable value) is ignored.
fn prefs_event(v: &Value) -> Option<WsEvent> {
    let one = v["event"] == "preference_changed";
    let text = v["data"][if one { "preference" } else { "preferences" }].as_str()?;
    let parsed: Value = serde_json::from_str(text).ok()?;
    let items = if one { vec![parsed] } else { parsed.as_array()?.iter().take(PREFS_LIVE_MAX).cloned().collect() };
    let wanted = |p: &Value| match p["category"].as_str() {
        Some("direct_channel_show" | "group_channel_show" | "favorite_channel" | "flagged_post" | "sidebar_settings" | "emoji" | "teams_order" | "theme" | "light_theme" | "dark_theme") => true,
        Some("custom_status") => p["name"] == "recent_custom_statuses",
        Some("display_settings") if p["name"] == "collapsed_reply_threads" || p["name"] == "sync_theme_with_os" => true,
        _ => crate::serverprefs::synced(p),
    };
    let keep: Vec<Value> = items.into_iter().filter(wanted).collect();
    (!keep.is_empty()).then(|| WsEvent::Prefs(keep, v["event"] == "preferences_deleted"))
}

/// The key of a "who is typing" line: the channel, or the channel and thread root. Both, because the sender chooses `parent_id`: it must
/// never show under another channel or that channel's thread.
pub fn typing_scope(channel: &str, root: &str) -> String {
    if root.is_empty() { channel.to_string() } else { format!("{channel}/{root}") }
}

/// The channel an event is about: the server sends it there, or names it in the data when it goes to a team or a person.
fn channel_of(v: &Value) -> Option<String> {
    let to = v["broadcast"]["channel_id"].as_str().filter(|c| !c.is_empty());
    to.or_else(|| v["data"]["channel_id"].as_str()).filter(|c| safe_id(c).is_ok()).map(String::from)
}

/// `post_edited` / `post_deleted` events: `data.post` is the whole post as a JSON string. Anything else (or an unreadable post) is ignored.
pub(super) fn post_change_event(v: &Value) -> Option<WsEvent> {
    if matches!(v["event"].as_str(), Some("draft_created" | "draft_updated" | "draft_deleted")) {
        let d = serde_json::from_str::<Value>(v["data"]["draft"].as_str()?).ok()?;
        return ServerDraft::parse(&d).map(|d| WsEvent::Draft(v["event"] == "draft_deleted", Box::new(d)));
    }
    if matches!(v["event"].as_str(), Some("channel_updated" | "channel_converted" | "channel_restored")) {
        return Some(WsEvent::ChannelChanged(channel_of(v)));
    }
    if v["event"] == "emoji_added" {
        let e: Value = serde_json::from_str(v["data"]["emoji"].as_str()?).ok()?;
        return crate::custom_emoji::parse_one(&e).map(WsEvent::EmojiAdded);
    }
    if v["event"] == "channel_member_updated" {
        let m: Value = serde_json::from_str(v["data"]["channelMember"].as_str()?).ok()?;
        let (channel, user) = (m["channel_id"].as_str()?, m["user_id"].as_str()?);
        let props = serde_json::from_value(m["notify_props"].clone()).ok().filter(|_| m["notify_props"].is_object())?;
        return (safe_id(channel).is_ok() && safe_id(user).is_ok()).then(|| WsEvent::MemberMuted(channel.to_string(), user.to_string(), crate::notify::ChannelProps::from_map(Some(&props))));
    }
    if matches!(v["event"].as_str(), Some("user_added" | "user_removed")) {
        let key = |k: &str| v["data"][k].as_str().map(String::from);
        return Some(WsEvent::ChannelMember(key("user_id"), key("team_id"), channel_of(v), v["event"] == "user_removed"));
    }
    if matches!(v["event"].as_str(), Some("channel_bookmark_created" | "channel_bookmark_updated" | "channel_bookmark_deleted" | "channel_bookmark_sorted")) {
        let channel = v["broadcast"]["channel_id"].as_str().filter(|c| safe_id(c).is_ok())?;
        return Some(WsEvent::Bookmarks(channel.to_string()));
    }
    if v["event"] == "channel_deleted" {
        return Some(WsEvent::ChannelMember(None, None, channel_of(v), true));
    }
    if v["event"] == "multiple_channels_viewed" {
        let times = v["data"]["channel_times"].as_object().into_iter().flatten().take(FLAGS_MAX);
        let user = v["broadcast"]["user_id"].as_str().unwrap_or("").to_string();
        return Some(WsEvent::Viewed(user, times.filter(|(id, _)| safe_id(id).is_ok()).filter_map(|(id, at)| Some((id.clone(), at.as_i64()?))).collect()));
    }
    if v["event"] == "reaction_added" || v["event"] == "reaction_removed" {
        let r: Reaction = serde_json::from_str(v["data"]["reaction"].as_str()?).ok()?;
        return (!r.post_id.is_empty() && valid_emoji_name(&r.emoji_name)).then_some(WsEvent::Reaction(v["event"] == "reaction_added", r));
    }
    if matches!(v["event"].as_str(), Some("post_acknowledgement_added" | "post_acknowledgement_removed")) {
        let a: crate::priority::Ack = serde_json::from_str(v["data"]["acknowledgement"].as_str()?).ok()?;
        return (safe_id(&a.post_id).is_ok() && safe_id(&a.user_id).is_ok()).then_some(WsEvent::Ack(v["event"] == "post_acknowledgement_added", a));
    }
    // a post burned for me (my own burn from another device, or its time ran out): gone from the screen like a deleted one
    if v["event"] == "post_burned" {
        let id = v["data"]["post_id"].as_str().filter(|id| safe_id(id).is_ok())?;
        return Some(WsEvent::PostDeleted(id.to_string(), String::new()));
    }
    // to the author only; the same event also goes to a reader's other devices (with the text, and no `recipients`: ignored here)
    if v["event"] == "post_revealed" {
        let post: Value = serde_json::from_str(v["data"]["post"].as_str()?).ok()?;
        let id = post["id"].as_str().filter(|id| safe_id(id).is_ok())?;
        let who = crate::priority::recipients(&v["data"]["recipients"]);
        return (!who.is_empty()).then(|| WsEvent::BurnRead(id.to_string(), who));
    }
    if v["event"] == "burn_on_read_all_revealed" {
        let id = v["data"]["post_id"].as_str().filter(|id| safe_id(id).is_ok())?;
        return Some(WsEvent::BurnAllRead(id.to_string(), crate::priority::clamp_ms(v["data"]["sender_expire_at"].as_i64()?)));
    }
    if v["event"] == "status_change" {
        let (user, status) = (v["data"]["user_id"].as_str()?, v["data"]["status"].as_str()?);
        return safe_id(user).is_ok().then(|| WsEvent::Status(user.to_string(), status.chars().take(16).collect(), v["data"]["dnd_end_time"].as_i64()));
    }
    if v["event"] == "user_updated" {
        // a trimmed user object without `props` says nothing about the custom status and must not clear it; my own is whole, and the server
        // leaves empty `props` out of it
        let u = v["data"]["user"].as_object()?;
        let mine = u.get("notify_props").and_then(Value::as_object).is_some_and(|p| !p.is_empty());
        let none = Value::Object(Default::default());
        let (id, props) = (u.get("id")?.as_str()?, u.get("props").or(mine.then_some(&none))?);
        return (safe_id(id).is_ok() && props.is_object()).then(|| {
            let me = mine.then(|| serde_json::from_value(v["data"]["user"].clone()).ok()).flatten();
            WsEvent::UserProps(id.to_string(), crate::custom_status::from_props(props), me)
        });
    }
    if v["event"] == "typing" {
        let (user, channel) = (v["data"]["user_id"].as_str()?, v["broadcast"]["channel_id"].as_str()?);
        let root = v["data"]["parent_id"].as_str().unwrap_or("");
        return (safe_id(user).is_ok() && safe_id(channel).is_ok() && (root.is_empty() || safe_id(root).is_ok())).then(|| WsEvent::Typing(typing_scope(channel, root), user.to_string()));
    }
    if v["event"] == "open_dialog" {
        return crate::interact::parse_event(v["data"]["dialog"].as_str()?).map(|r| WsEvent::Dialog(Box::new(r)));
    }
    if matches!(v["event"].as_str(), Some("preferences_changed" | "preference_changed" | "preferences_deleted")) {
        return prefs_event(v);
    }
    if v["event"] == "post_unread" {
        let channel = v["broadcast"]["channel_id"].as_str()?;
        let at: UnreadAt = serde_json::from_value(v["data"].clone()).ok()?;
        return safe_id(channel).is_ok().then(|| WsEvent::Unread(channel.to_string(), at));
    }
    if matches!(v["event"].as_str(), Some("sidebar_category_created" | "sidebar_category_updated" | "sidebar_category_deleted" | "sidebar_category_order_updated")) {
        let team = v["broadcast"]["team_id"].as_str().unwrap_or("");
        return (team.is_empty() || safe_id(team).is_ok()).then(|| WsEvent::Categories(team.to_string())); // no team id: it concerns every team I am in
    }
    if matches!(v["event"].as_str(), Some("scheduled_post_created" | "scheduled_post_updated" | "scheduled_post_deleted")) {
        return Some(WsEvent::Scheduled);
    }
    if v["event"] == "config_changed" {
        let config = &v["data"]["config"];
        config["EnableBurnOnRead"].as_str()?; // (a server that does not know it, or says nothing: what was read stands)
        let caps = crate::priority::Caps::parse(config);
        return Some(WsEvent::BurnOffered(caps.burn, caps.burn_secs));
    }
    if matches!(v["event"].as_str(), Some("thread_updated" | "thread_follow_changed" | "thread_read_changed")) {
        return Some(WsEvent::Threads);
    }
    if let Some(e) = crate::teams::event(v) {
        return Some(WsEvent::Team(e));
    }
    if v["event"] == "ephemeral_message" {
        let p: Post = serde_json::from_str(v["data"]["post"].as_str()?).ok()?;
        return (safe_id(&p.id).is_ok() && safe_id(&p.channel_id).is_ok()).then(|| WsEvent::Ephemeral(Box::new(p)));
    }
    let edited = v["event"] == "post_edited";
    if !edited && v["event"] != "post_deleted" {
        return None;
    }
    let p: Post = serde_json::from_str(v["data"]["post"].as_str()?).ok()?;
    Some(if edited { WsEvent::PostEdited(Box::new(p)) } else { WsEvent::PostDeleted(p.id, p.root_id) })
}

/// A message from the server is at most 4 MiB, a frame 1 MiB: a hostile or broken server cannot make the app buffer more.
pub(super) fn ws_config() -> tungstenite::protocol::WebSocketConfig {
    tungstenite::protocol::WebSocketConfig::default().max_message_size(Some(4 << 20)).max_frame_size(Some(1 << 20))
}

/// Connect with timeouts at every stage (TCP connect to each resolved address, TLS and HTTP upgrade, then reads), through `proxy`
/// when there is one (`wsproxy`). Also returns the socket, to change the read timeout.
pub(crate) fn ws_connect(url: &str, proxy: Option<&ureq::Proxy>) -> R<(Ws, Arc<TcpStream>)> {
    let u = url::Url::parse(url)?;
    let host = u.host_str().ok_or("no host")?;
    let port = u.port_or_known_default().ok_or("no port")?;
    // 30s read timeout: also covers the handshake, and lets the read loop notice silence and the stop flag.
    let (stream, socket) = crate::wsproxy::open(host, port, proxy, ws_tls)?;
    // Only wss:// needs a TLS verifier; building it for plain ws:// (localhost) could fail on a machine with no system certificates for no reason.
    let connector = if url.starts_with("wss:") { Some(tungstenite::Connector::Rustls(ws_tls()?)) } else { None };
    let (ws, _) = tungstenite::client_tls_with_config(url, stream, Some(ws_config()), connector).map_err(|e| -> Box<dyn Error> {
        // a proxy or newer server may refuse the upgrade itself with 401
        if let tungstenite::HandshakeError::Failure(tungstenite::Error::Http(r)) = &e
            && r.status().as_u16() == 401
        {
            return Box::new(AuthFailed);
        }
        if let tungstenite::HandshakeError::Failure(tungstenite::Error::Http(r)) = &e
            && r.status().as_u16() == 429
        {
            return Box::new(RateLimited(retry_after(r.headers())));
        }
        format!("websocket handshake failed: {e}").into()
    })?;
    Ok((ws, socket))
}

pub(crate) type Ws = tungstenite::WebSocket<MaybeTlsStream<Box<dyn crate::wsproxy::Duplex>>>;

fn ws_once(c: &Client, url: &str, stop: &AtomicBool, later: bool, link: &mut Link, on: &mut impl FnMut(WsEvent)) -> R<()> {
    let (mut ws, socket) = ws_connect(url, crate::wsproxy::for_url(url, c.agent.config().proxy()))?;
    on(WsEvent::Socket(socket.clone()));
    if stop.load(Ordering::Relaxed) {
        return Ok(()); // signed out while connecting
    }
    ws.send(Message::text(json!({"seq": 1, "action": "authentication_challenge", "data": {"token": c.token}}).to_string()))?;
    // the handshake had the long timeout; from here reads are short so my activity is looked at often
    socket.set_read_timeout(Some(WS_TICK))?;
    // A dead connection (sleep, Wi-Fi change) never errors on its own: ping after 30s of silence, after ~90s give up and reconnect.
    let (mut heard, mut pinged, mut announced, mut seq) = (std::time::Instant::now(), std::time::Instant::now(), false, 1);
    let mut activity = crate::away::Activity::default();
    let up_since = std::time::Instant::now();
    while !stop.load(Ordering::Relaxed) {
        if announced && let Some(active) = activity.look(std::time::Instant::now(), WS_TICK, crate::away::idle) {
            seq += 1;
            ws.send(Message::text(activity_message(seq, active)))?;
        }
        let frame = ws.read();
        if stop.load(Ordering::Relaxed) {
            break; // signed out while blocked in the read: emit nothing for a dead session
        }
        if link.owed_refetch && up_since.elapsed() >= STABLE {
            link.owed_refetch = false;
            on(WsEvent::Reconnected);
        }
        on(WsEvent::Tick); // after the read, not at once after a frame: the server's totals may lag the event (replica)
        match frame {
            Ok(Message::Text(t)) => {
                heard = std::time::Instant::now();
                let Ok(mut v) = serde_json::from_str::<Value>(&t) else { continue };
                if ws_fatal(&v) {
                    return Err(if v["error"]["status_code"] == 401 { Box::new(AuthFailed) } else { "websocket authentication failed".into() });
                }
                if v["status"] == "FAIL" {
                    continue; // a refused activity report
                }
                // The first frame after authenticating proves the connection works; only then ask the UI to refetch.
                // (A server that accepts and immediately closes never gets here, so it cannot cause a refetch storm.)
                if !announced {
                    announced = true;
                    link.announced = true;
                    on(WsEvent::Connected);
                    on(WsEvent::Tick); // the first counts are asked for now, not a read later
                    match refetch_policy(later, link.previous_uptime) {
                        Refetch::Now => on(WsEvent::Reconnected),
                        Refetch::Later => link.owed_refetch = true,
                        Refetch::No => {}
                    }
                }
                if v["event"] == "hello"
                    && let Some(id) = v["data"]["connection_id"].as_str()
                    && safe_id(id).is_ok()
                    && let Ok(mut conn) = c.conn.lock()
                {
                    *conn = id.to_string();
                }
                if c.crt() && v["event"] == "post_unread" {
                    rooted(&mut v["data"]);
                }
                if let Some(e) = post_change_event(&v) {
                    on(e);
                }
                if v["event"] == "posted"
                    && let Some(s) = v["data"]["post"].as_str()
                    && let Ok(p) = serde_json::from_str::<Post>(s)
                {
                    on(WsEvent::Post(Box::new(p), v["data"]["channel_type"].as_str().unwrap_or("").to_string(), v["data"].take()));
                }
            }
            Ok(_) => heard = std::time::Instant::now(),
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                if heard.elapsed() >= Duration::from_secs(90) {
                    return Err("connection went quiet".into());
                }
                if heard.elapsed() >= Duration::from_secs(30) && pinged.elapsed() >= Duration::from_secs(30) {
                    pinged = std::time::Instant::now();
                    ws.send(Message::Ping(Default::default()))?;
                }
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}
