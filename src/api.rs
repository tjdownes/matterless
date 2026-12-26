// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

use crate::draftsync::{Remote, ServerDraft};
use crate::{clean_to, forms::{self, Choice}, interact::Lookup};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, PoisonError, atomic::{AtomicBool, AtomicU64, Ordering}};
use std::net::TcpStream;
use std::{collections::HashMap, error::Error, io, time::{Duration, Instant}};
use tungstenite::{Message, stream::MaybeTlsStream};

pub(crate) type R<T> = Result<T, Box<dyn Error>>;

/// Ids from the server are 26 letters/digits; refuse anything else before putting it in a URL path or query.
pub fn safe_id(id: &str) -> R<&str> {
    if !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        Ok(id)
    } else {
        Err(format!("unexpected id {id:?} from the server").into())
    }
}

/// Longest server error text shown (characters): the status line is laid out every frame.
pub const ERR_MAX: usize = 300;
/// Most posts a pinned list keeps, and most saved-post ids kept from my preferences.
pub const LIST_MAX: usize = 100;
pub const FLAGS_MAX: usize = 5000;

/// The body that saves or unsaves one post: my preference list `[{user_id, category, name, value}]`. Both ids are checked.
/// At most this many of my teams are used (the rail, the icon fetches).
const MAX_TEAMS: usize = 200;

/// The HTTP verb to use for `method`: only these five are sent, anything else is a GET. The body (or none) never changes the verb: a POST or PUT without one sends `{}`.
fn verb(method: &str) -> &'static str {
    match method {
        "POST" => "POST",
        "PUT" => "PUT",
        "DELETE" => "DELETE",
        "PATCH" => "PATCH",
        _ => "GET",
    }
}

fn flag_body(me: &str, post: &str) -> R<Value> {
    Ok(json!([{"user_id": safe_id(me)?, "category": "flagged_post", "name": safe_id(post)?, "value": "true"}]))
}

/// The body that makes a channel my favorite (or, sent to the delete endpoint, takes it back): `favorite_channel` preference, name = channel id.
fn favorite_body(me: &str, channel: &str) -> R<Value> {
    Ok(json!([{"user_id": safe_id(me)?, "category": "favorite_channel", "name": safe_id(channel)?, "value": "true"}]))
}

/// Notify props that mute (`mark_unread: mention`, as the web app does) or unmute a channel. The server merges them into the member's other props.
fn mute_props(muted: bool) -> Value {
    json!({"mark_unread": if muted { "mention" } else { "all" }})
}

/// Collapsed reply threads (spec 035): the request paths. Ids are checked; `me` stands for my own id as everywhere in API v4.
pub const THREADS_PER_PAGE: usize = 25;

/// The list of threads I follow in a team, newest activity first; `before` (a thread id, or "") asks for the ones older than that thread.
pub fn threads_url(team: &str, before: &str, unread: bool) -> R<String> {
    let mut u = format!("/users/me/teams/{}/threads?per_page={THREADS_PER_PAGE}&extended=true&unread={unread}", safe_id(team)?);
    if !before.is_empty() {
        u.push_str(&format!("&before={}", safe_id(before)?));
    }
    Ok(u)
}

/// Overwrite the channel counts of one object with the `_root` ones (replies not counted), where the server sends them.
fn rooted(v: &mut Value) {
    let Some(o) = v.as_object_mut() else { return };
    for key in ["total_msg_count", "msg_count", "mention_count"] {
        if let Some(n) = o.get(&format!("{key}_root")).cloned() {
            o.insert(key.into(), n);
        }
    }
}

/// `/threads/{id}` plus a suffix ("", "/following", "/read/{ms}") for one thread.
pub fn thread_path(team: &str, thread: &str, suffix: &str) -> R<String> {
    Ok(format!("/users/me/teams/{}/threads/{}{suffix}", safe_id(team)?, safe_id(thread)?))
}

/// How many public channels the browser keeps at most; the filter box asks the server for the rest.
pub const BROWSE_MAX: usize = 5000;

/// Every page of a list of channels up to `BROWSE_MAX`, and a sentence when it is not the whole list: it was cut there, or a later page
/// failed (what was read is kept). Ends at a page that is not full or brings nothing new (a server that ignores the page number).
fn all_pages(mut page: impl FnMut(usize) -> R<Vec<Channel>>) -> R<(Vec<Channel>, Option<String>)> {
    let (mut all, mut seen) = (Vec::new(), std::collections::HashSet::new());
    for n in 0..BROWSE_MAX / BROWSE_PAGE {
        let rows = match page(n) {
            Err(e) if n > 0 => return Ok((all, Some(format!("Some archived channels are missing: {e}")))),
            r => r?,
        };
        let (full, before) = (rows.len() >= BROWSE_PAGE, all.len());
        all.extend(rows.into_iter().filter(|c| seen.insert(c.id.clone())));
        if !full || all.len() == before {
            return Ok((all, None));
        }
    }
    Ok((all, Some(format!("Only the first {BROWSE_MAX} archived channels are listed."))))
}
/// Channels per page of the browser (the server's own maximum `per_page`).
pub const BROWSE_PAGE: usize = 200;

/// Posts per request; a full page means there may be more.
pub const PAGE: usize = 60;
/// Thread replies read per request.
pub const THREAD_PAGE: usize = 200;
/// Posts (root included) kept from a thread at first; each "Load earlier replies" keeps this many more.
pub const THREAD_CAP: usize = 1000;
/// The most requests one thread fetch makes.
pub const THREAD_MAX_PAGES: usize = 50;

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Team {
    pub id: String,
    /// The name in the team's URLs (`{server}/{name}/channels/...`).
    #[serde(default, deserialize_with = "crate::text::de_name")]
    pub name: String,
    #[serde(deserialize_with = "crate::text::de_name")]
    pub display_name: String,
    /// When the team was deleted (milliseconds), 0 while it is live.
    #[serde(default)]
    pub delete_at: i64,
    /// When the team icon was last changed (milliseconds); 0 while the team has none (`GET /teams/{id}/image` is a 404 then).
    #[serde(default)]
    pub last_team_icon_update: i64,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Channel {
    pub id: String,
    #[serde(deserialize_with = "crate::text::de_name")]
    pub display_name: String,
    #[serde(deserialize_with = "crate::text::de_name")]
    pub name: String,
    /// "O" public, "P" private, "D" direct, "G" group
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, deserialize_with = "crate::text::de")]
    pub purpose: String,
    #[serde(default, deserialize_with = "crate::text::de")]
    pub header: String,
    #[serde(default)]
    pub total_msg_count: i64,
    /// Time of the last post (ms); sorts "recent" sidebar categories.
    #[serde(default)]
    pub last_post_at: i64,
    /// When the channel was archived (milliseconds), 0 while it is live.
    #[serde(default)]
    pub delete_at: i64,
    /// Empty for a direct or group message.
    #[serde(default)]
    pub team_id: String,
}

/// A channel member as the list shows them: user id, channel admin, guest.
pub type ChannelRole = (String, bool, bool);

#[derive(Deserialize, Clone, Debug)]
pub struct Member {
    pub channel_id: String,
    pub msg_count: i64,
    pub mention_count: i64,
    /// My notification settings for the channel; absent, null or odd values mean "default".
    #[serde(default)]
    pub notify_props: Option<std::collections::HashMap<String, Value>>,
}

impl Member {
    /// Muted: the channel only raises the unread mark for mentions (`mark_unread: "mention"`).
    pub fn muted(&self) -> bool {
        self.notify_props.as_ref().and_then(|p| p.get("mark_unread")).and_then(Value::as_str) == Some("mention")
    }
}

/// Where a channel's read mark stands after "mark as unread": the answer of `set_unread` and the data of the `post_unread` event.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
pub struct UnreadAt {
    #[serde(default)]
    pub last_viewed_at: i64,
    #[serde(default)]
    pub msg_count: i64,
    #[serde(default)]
    pub mention_count: i64,
}

/// A user as the server describes them. The profile fields are optional and only what the server's privacy settings let us see is filled
/// (a hidden email comes empty); a missing, `null` or non-text value reads as empty, so an odd value never fails the whole answer.
#[derive(Deserialize, Clone, Debug, Default)]
pub struct Me {
    pub id: String,
    #[serde(deserialize_with = "crate::text::de_name")]
    pub username: String,
    #[serde(default, deserialize_with = "typed")]
    pub first_name: String,
    #[serde(default, deserialize_with = "typed")]
    pub last_name: String,
    #[serde(default, deserialize_with = "typed")]
    pub nickname: String,
    #[serde(default, deserialize_with = "typed")]
    pub position: String,
    #[serde(default, deserialize_with = "text")]
    pub email: String,
    /// My global notification settings (only present on my own user); read by `notify::Prefs::of`, odd values mean defaults.
    #[serde(default, deserialize_with = "props")]
    pub notify_props: Option<HashMap<String, Value>>,
    /// The custom status inside `props` (spec 051); not checked for expiry here (see `CustomStatus::active`).
    #[serde(default, rename = "props", deserialize_with = "custom_status")]
    pub custom_status: Option<crate::custom_status::CustomStatus>,
    /// When the account was deactivated (milliseconds), 0 while it is active.
    #[serde(default)]
    pub delete_at: i64,
    /// Their time zone (automatic, else manual); only a name the zone database knows is kept.
    #[serde(default, deserialize_with = "zone")]
    pub timezone: Option<jiff::tz::TimeZone>,
    /// A system administrator (from `roles`).
    #[serde(default, rename = "roles", deserialize_with = "admin")]
    pub admin: bool,
}

fn zone<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<jiff::tz::TimeZone>, D::Error> {
    Ok(crate::profile::zone_of(&Value::deserialize(d)?))
}

fn admin<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(Value::deserialize(d)?.as_str().is_some_and(|r| r.split_whitespace().any(|x| x == "system_admin")))
}

/// Longest profile text kept from the server (characters); the windows cut further.
const TEXT_MAX: usize = 300;

fn text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let v = Value::deserialize(d)?;
    Ok(crate::text::clean_name(v.as_str().unwrap_or_default()).chars().take(TEXT_MAX).collect())
}

/// A profile field its owner typed and may edit: like `text`, but the joiners and marks that scripts need stay (they would be saved back
/// stripped). Whoever shows it cleans it again as a name.
fn typed<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let v = Value::deserialize(d)?;
    Ok(crate::text::clean(v.as_str().unwrap_or_default()).chars().filter(|c| !c.is_control()).take(TEXT_MAX).collect())
}

/// `props.customStatus` of a user; anything unreadable is no status.
fn custom_status<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<crate::custom_status::CustomStatus>, D::Error> {
    Ok(crate::custom_status::from_props(&Value::deserialize(d)?))
}

/// A props object that is not an object (or has too many entries) reads as absent.
fn props<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<HashMap<String, Value>>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Object(m) if m.len() <= 100 => Some(m.into_iter().collect()),
        _ => None,
    })
}

/// An attachment, as the server describes it in a post's metadata.
#[derive(Deserialize, Clone, Debug, Default)]
pub struct FileInfo {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub mime_type: String,
    #[serde(default)]
    pub width: i64,
    #[serde(default)]
    pub height: i64,
    #[serde(default)]
    pub has_preview_image: bool,
}

/// One person's reaction to one post.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Reaction {
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub post_id: String,
    #[serde(default)]
    pub emoji_name: String,
}

#[derive(Clone, Debug, Default)]
pub struct Metadata {
    pub files: Vec<FileInfo>,
    pub reactions: Vec<Reaction>,
    /// Link previews, already cleaned and capped (see `embeds`).
    pub embeds: Vec<crate::embeds::Embed>,
    /// Priority label, and who acknowledged (spec 071).
    pub priority: Option<crate::priority::Prio>,
    pub acks: Vec<crate::priority::Ack>,
    /// Burn-on-read: when the post burns for me (0 = not revealed yet, or not such a post). For the author: when it is deleted for everyone,
    /// known only once every other member opened it.
    pub expire_at: i64,
    /// Burn-on-read, author's view only: who opened it so far (valid ids, capped, see `priority::recipients`).
    pub recipients: Vec<String>,
}

/// Post metadata is optional decoration: whatever shape the server sends, a bad entry is skipped and never fails the whole page.
fn lenient_metadata<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Metadata, D::Error> {
    let v = Value::deserialize(d)?;
    let files = v.get("files").and_then(Value::as_array).map(|a| a.iter().filter_map(|f| serde_json::from_value::<FileInfo>(f.clone()).ok()).collect()).unwrap_or_default();
    // a reaction with a name that no real server would send (too long, control characters) is dropped, so it can never be displayed
    let reactions = v.get("reactions").and_then(Value::as_array).map(|a| a.iter().filter_map(|r| serde_json::from_value::<Reaction>(r.clone()).ok()).filter(|r| valid_emoji_name(&r.emoji_name)).collect()).unwrap_or_default();
    Ok(Metadata { files, reactions, embeds: crate::embeds::parse(&v), priority: crate::priority::Prio::from_json(&v["priority"]), acks: crate::priority::acks(&v["acknowledgements"]), expire_at: v["expire_at"].as_i64().unwrap_or(0), recipients: crate::priority::recipients(&v["recipients"]) })
}

/// Emoji names (standard and custom) go into a URL path: only the characters real names use (letters of either case, digits, `_`, `+`, `-`),
/// at most 64. Also used to ignore anything else a server sends as a reaction name.
pub fn valid_emoji_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'-'))
}

/// Path of one of my reactions, as the official client builds it: names like "+1" go in literally (a `+` means nothing special in a path).
fn reaction_path(user: &str, post: &str, emoji: &str) -> R<String> {
    if !valid_emoji_name(emoji) {
        return Err(format!("unsupported emoji name {emoji:?}").into());
    }
    Ok(format!("/users/{}/posts/{}/reactions/{emoji}", safe_id(user)?, safe_id(post)?))
}

#[derive(Deserialize, Clone, Debug)]
pub struct Post {
    pub id: String,
    pub user_id: String,
    pub channel_id: String,
    pub message: String,
    #[serde(default)]
    pub create_at: i64,
    /// Id of the first post of the thread this one replies to ("" for a thread's root and for plain posts).
    #[serde(default)]
    pub root_id: String,
    #[serde(default)]
    pub reply_count: i64,
    /// Who wrote in the thread (user ids): sent with root posts when collapsed reply threads are on.
    #[serde(default, deserialize_with = "participants")]
    pub participants: Vec<String>,
    /// The sender's own id for a send, echoed in the answer and the live event (not stored by the server).
    #[serde(default)]
    pub pending_post_id: String,
    /// When the post was last edited (milliseconds; 0 = never).
    #[serde(default)]
    pub edit_at: i64,
    /// Pinned to its channel (the server's own flag; some events and old servers may lack it).
    #[serde(default)]
    pub is_pinned: bool,
    /// "" for a normal message; "system_join_channel" etc. for notices.
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default, deserialize_with = "lenient_metadata")]
    pub metadata: Metadata,
    /// What the app reads from `props` (burn-on-read numbers, who a join/leave notice is about); anything odd reads as absent.
    #[serde(default, deserialize_with = "post_props")]
    pub props: crate::priority::PostProps,
    /// Whom the live event says it names, and which followers of its thread it is for. Only me is kept (`App::seal_event`).
    #[serde(skip)]
    pub names: Vec<String>,
    #[serde(skip)]
    pub followers: Vec<String>,
}

fn participants<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let v = Value::deserialize(d)?;
    Ok(v.as_array().into_iter().flatten().filter_map(|u| u["id"].as_str().map(String::from)).collect())
}

/// Did this person leave their last activity visible? Their profile only says so when it was changed.
fn shows_last_active(user: &Value) -> bool {
    !matches!(&user["props"]["show_last_active"], Value::Bool(false)) && user["props"]["show_last_active"] != "false"
}

fn post_props<'de, D: serde::Deserializer<'de>>(d: D) -> Result<crate::priority::PostProps, D::Error> {
    Ok(crate::priority::PostProps::from_json(&Value::deserialize(d)?))
}

impl Post {
    /// With what the `posted` event says beside the post.
    pub fn told_by(mut self, data: &Value) -> Post {
        let ids = |k: &str| data[k].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
        (self.names, self.followers) = (ids("mentions"), ids("followers"));
        self
    }

    /// A notice drawn as one line. An automatic reply is not one: it is a person's message.
    pub fn is_system(&self) -> bool {
        self.kind.starts_with("system_") && self.kind != "system_auto_responder"
    }

    /// A join, leave, add or remove notice: the types the "join and leave messages" preference hides.
    pub fn is_join_leave(&self) -> bool {
        matches!(
            self.kind.strip_prefix("system_"),
            Some("join_leave" | "join_channel" | "leave_channel" | "add_remove" | "add_to_channel" | "remove_from_channel" | "join_team" | "leave_team" | "add_to_team" | "remove_from_team")
        )
    }
}

#[derive(Deserialize)]
struct PostList {
    order: Vec<String>,
    posts: HashMap<String, Post>,
}

/// The listed posts (each once; the ones listed but not sent are skipped), in the server's order.
fn listed(mut l: PostList) -> Vec<Post> {
    l.order.iter().filter_map(|id| l.posts.remove(id)).collect()
}

/// The posts of a search answer in the server's order (newest first), at most 50.
fn newest_first(l: PostList) -> Vec<Post> {
    let mut out = listed(l);
    out.truncate(crate::searchq::PER_PAGE as usize);
    out
}

/// Listed posts newest first by their own time (the lists of pinned and saved posts), at most `cap`.
fn newest_of(l: PostList, cap: usize) -> Vec<Post> {
    let mut out = listed(l);
    out.sort_by_key(|p| std::cmp::Reverse(p.create_at));
    out.truncate(cap);
    out
}

/// A thread as fetched: the root and the newest replies that were kept, oldest first.
#[derive(Clone, Debug, Default)]
pub struct ThreadFetch {
    pub posts: Vec<Post>,
    /// Older replies were dropped to stay within the cap ("Load earlier replies" can bring them back).
    pub cut: bool,
    /// The page limit was reached with more to read: the newest replies are missing (asking again does not help).
    pub newest_missing: bool,
}

/// Reads a thread through `fetch(cursor)` (the next page after the cursor post: id and time), keeping the root and the newest `cap - 1`
/// replies. Written for servers that misbehave: the page length is judged before duplicates are removed, posts are deduplicated by id
/// (a page may repeat the cursor post, or the whole thread when the paging parameters are ignored), and reading stops at a short page, at
/// a page with nothing new, or after `max_pages` pages.
fn page_thread(cap: usize, max_pages: usize, mut fetch: impl FnMut(Option<(&str, i64)>) -> R<Vec<Post>>) -> R<ThreadFetch> {
    let (mut all, mut seen) = (Vec::<Post>::new(), std::collections::HashSet::<String>::new());
    let (mut cut, mut newest, mut finished) = (false, None::<(String, i64)>, false);
    for _ in 0..max_pages {
        let mut page = fetch(newest.as_ref().map(|(id, at)| (id.as_str(), *at)))?;
        let raw = page.len();
        page.sort_by_key(|p| p.create_at); // don't rely on the server's `order` direction
        page.retain(|p| seen.insert(p.id.clone()));
        let added = page.len();
        if let Some(last) = page.last() {
            newest = Some((last.id.clone(), last.create_at));
        }
        all.extend(page);
        if all.len() > cap + THREAD_PAGE {
            cut |= keep_newest(&mut all, cap); // memory stays bounded while paging
        }
        if raw < THREAD_PAGE || added == 0 {
            finished = true;
            break;
        }
    }
    cut |= keep_newest(&mut all, cap);
    Ok(ThreadFetch { posts: all, cut, newest_missing: !finished })
}

/// Keeps the first post (a thread's root) and the newest `cap - 1` after it; true when something was dropped.
fn keep_newest(posts: &mut Vec<Post>, cap: usize) -> bool {
    let cap = cap.max(2);
    if posts.len() <= cap {
        return false;
    }
    posts.drain(1..posts.len() - cap + 1);
    true
}

/// The server sends `order` newest-first; the UI wants oldest-first.
pub fn oldest_first(body: &str) -> R<Vec<Post>> {
    let mut l: PostList = serde_json::from_str(body)?;
    if l.order.is_empty() {
        // some responses list posts without an order: fall back to time
        let mut all: Vec<Post> = l.posts.into_values().collect();
        all.sort_by_key(|p| p.create_at);
        return Ok(all);
    }
    Ok(l.order.iter().rev().filter_map(|id| l.posts.remove(id)).collect())
}

/// The deleted posts of a `since` answer. An edit keeps the old text as a deleted copy with an `original_id`: not a delete.
fn deleted_in(v: &Value) -> Vec<(String, String)> {
    let gone = |p: &&Value| p["delete_at"].as_i64().unwrap_or(0) > 0 && p["original_id"].as_str().unwrap_or("").is_empty();
    v["posts"].as_object().into_iter().flat_map(|m| m.values()).filter(gone).filter_map(|p| Some((p["id"].as_str()?.to_string(), p["root_id"].as_str().unwrap_or("").to_string()))).collect()
}

#[derive(Clone)]
pub struct Client {
    base: String,
    token: String,
    agent: ureq::Agent,
    /// Answers of `roles_kept`, by path; lives and dies with the sign-in.
    kept: Arc<Mutex<HashMap<String, Value>>>,
    /// Collapsed reply threads are on for me (decided at sign-in): channels, unread counts and read marks are about root posts only.
    /// Shared by every clone, so a changed preference reaches the live connection too.
    pub crt: Arc<AtomicBool>,
    /// The id of the live connection, sent with draft writes so that the server does not echo them back to me.
    conn: Arc<Mutex<String>>,
    /// Mattermost answered some request with 401 since this was last cleared: my session may be over (`worker::live_events` finds out).
    pub refused: Arc<AtomicBool>,
    /// The posts `send` was answered with, so that `arrived` never takes one message for another with the same text.
    sent: Arc<Mutex<std::collections::HashSet<String>>>,
}

/// Most time to make a connection that `Cancel` cannot end yet.
const CONNECT: Duration = Duration::from_secs(15);
/// A download of any length goes on while something comes at least this often.
const SILENCE: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 60 });

/// Most time for a download of up to `max` bytes, so that one that trickles ends too: ten minutes, and what 256 KB a second need.
fn download_secs(max: u64) -> u64 {
    600 + (max >> 18)
}

/// Ends the downloads made for it (`Client::until`) at once, whatever they wait for: also when the server sends nothing.
/// shortcut: a connection that is still being made ends by `CONNECT`; ureq has no handle for it.
#[derive(Default)]
pub struct Cancel {
    on: AtomicBool,
    agent: Mutex<Option<ureq::Agent>>,
}

impl Cancel {
    pub fn cancel(&self) {
        self.on.store(true, Ordering::SeqCst);
        if let Some(a) = self.agent.lock().unwrap_or_else(PoisonError::into_inner).take() {
            a.shutdown();
        }
    }

    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::SeqCst)
    }
}

/// Held by whatever wants a download: however it goes (closed, signed out, server switched), the download goes with it.
#[derive(Default)]
pub struct CancelOnDrop(pub Arc<Cancel>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

/// How far a download is, in bytes. `total` is what the server says, so it may be wrong; 0: it did not say.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
}

/// Counts what is written.
struct Counted<'a, W>(&'a mut W, &'a AtomicU64);

impl<W: std::io::Write> std::io::Write for Counted<'_, W> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let n = self.0.write(b)?;
        self.1.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

/// Turn what the user typed into a base URL (`https://host[:port][/path]`), or say why it is unusable.
/// Only https is accepted (http only for localhost), so the password and token never cross the network in the clear.
pub fn normalize(input: &str) -> R<String> {
    let s = input.trim();
    let has_scheme = s.split_once("://").is_some_and(|(sch, _)| !sch.is_empty() && sch.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)));
    let u = url::Url::parse(&if has_scheme { s.to_string() } else { format!("https://{s}") }).map_err(|e| format!("not a valid server address: {e}"))?;
    let host = u.host_str().ok_or("the server address has no host")?;
    let local = matches!(host, "localhost" | "127.0.0.1" | "[::1]");
    match u.scheme() {
        "https" => {}
        "http" if local => {}
        "http" => return Err("use https:// (plain http is only allowed for localhost)".into()),
        other => return Err(format!("unsupported address type {other}://").into()),
    }
    if !u.username().is_empty() || u.password().is_some() || u.query().is_some() || u.fragment().is_some() {
        return Err("the server address must not contain a login, ?query or #fragment".into());
    }
    Ok(u.as_str().trim_end_matches('/').to_string())
}

/// 30 s per request, and never follow redirects: the API does not redirect, and a redirect could move credentials to another URL.
/// `refused` is set by every 401 of Mattermost's own, whichever thread asked: `worker::live_events` alone decides what it means.
fn agent(base: &str, refused: Arc<AtomicBool>, connect: Option<Duration>) -> ureq::Agent {
    let note = move |req: ureq::http::Request<ureq::SendBody>, next: ureq::middleware::MiddlewareNext| {
        // the image proxy passes the other site's status on, under Mattermost's own header (`imageproxy/local.go`, `ServeImage`)
        let third_party = req.uri().path().ends_with("/api/v4/image");
        let r = next.handle(req)?;
        refused.fetch_or(!third_party && own_401(&r), Ordering::Relaxed);
        Ok(r)
    };
    // Trust what the operating system trusts (including a company CA installed on this computer), not a built-in list.
    let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    ureq::Agent::new_with_config(ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(30))).timeout_connect(connect).max_redirects(0).proxy(proxy_for(base, ureq::Proxy::try_from_env())).tls_config(tls).middleware(note).build())
}

/// A 401 from Mattermost, not from a gateway in front of it: it puts its version on every answer, also on a refusal (seen on 12.2.1).
fn own_401(r: &ureq::http::Response<ureq::Body>) -> bool {
    r.status() == 401 && r.headers().contains_key("x-version-id")
}

/// No proxy for plain http (localhost only, see `normalize`): ureq would hand it the password and token unencrypted.
fn proxy_for(base: &str, env: Option<ureq::Proxy>) -> Option<ureq::Proxy> {
    env.filter(|_| !base.starts_with("http:"))
}

/// Resolves names like the system does but keeps only public addresses, and the connection is made to exactly the addresses returned
/// (so there is no gap between "check" and "connect" for DNS rebinding). A name with no public address is "host not found".
#[derive(Debug)]
struct PublicOnly;

impl ureq::unversioned::resolver::Resolver for PublicOnly {
    fn resolve(&self, uri: &ureq::http::Uri, config: &ureq::config::Config, timeout: ureq::unversioned::transport::NextTimeout) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let all = ureq::unversioned::resolver::DefaultResolver::default().resolve(uri, config, timeout)?;
        let mut keep = self.empty();
        for a in all.iter().filter(|a| crate::embeds::public_ip(a.ip())) {
            keep.push(*a);
        }
        if keep.is_empty() { Err(ureq::Error::HostNotFound) } else { Ok(keep) }
    }
}

/// A picture fetched straight from the site it is on (the user clicked "Load directly"). No sign-in token or any other header of ours;
/// `https` on port 443 only and a real host name (see `embeds::direct_ok`); only public addresses (`PublicOnly`); no proxy from the
/// environment; no redirects; 8 s; at most `PICTURE.max_bytes` (the picture limits are checked by the decoder).
pub fn direct_image(url: &str) -> R<Vec<u8>> {
    direct_get(url, crate::media::PICTURE.max_bytes)
}

/// The same rules for any small reply from another site (`social` uses it for oEmbed).
pub fn direct_get(url: &str, limit: u64) -> R<Vec<u8>> {
    let url = crate::embeds::direct_ok(url).ok_or("not an address that may be loaded directly")?;
    let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    let config = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(8))).max_redirects(0).proxy(None).tls_config(tls).build();
    let agent = ureq::Agent::with_parts(config, ureq::unversioned::transport::DefaultConnector::default(), PublicOnly);
    let mut r = agent.get(url).call()?;
    if !r.status().is_success() {
        return Err(format!("the site answered {}", r.status()).into());
    }
    Ok(r.body_mut().with_config().limit(limit).read_to_vec()?)
}

/// The same OS-backed certificate checking for the WebSocket. There is deliberately no way to switch verification off.
fn ws_tls() -> R<Arc<rustls::ClientConfig>> {
    use rustls_platform_verifier::ConfigVerifierExt;
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default(); // fails harmlessly if one is already installed
    Ok(Arc::new(rustls::ClientConfig::with_platform_verifier()?))
}

/// True for a 4xx that will fail the same way every time (bad request, not found); not for timeouts or rate limits.
pub fn is_client_error(e: &(dyn Error + 'static)) -> bool {
    matches!(e.downcast_ref::<ureq::Error>(), Some(ureq::Error::StatusCode(s)) if (400..500).contains(s) && !matches!(s, 401 | 403 | 408 | 429))
}

/// A change that was answered by nothing readable, or by a failing server or gateway: it may have been carried out all the same.
pub fn may_have_happened(e: &(dyn Error + 'static)) -> bool {
    e.is::<ureq::Error>() || ["500", "502", "503", "504"].iter().any(|s| e.to_string().starts_with(s))
}

/// How long `Client::send` goes on after a lost answer (the server knows a pending id for 30 s, and the ordered worker waits), and how long one
/// try and each request of a look may take.
const SEND_WINDOW: Duration = Duration::from_secs(if cfg!(test) { 6 } else { 28 });
const SEND_TRY: Duration = Duration::from_secs(15);
const SEND_LOOK: Duration = Duration::from_secs(5);
/// A message first tried this long ago (ms) is a retry, or waited behind another request: `Client::send` looks for it first.
const SEND_LATE_MS: i64 = 5000;
/// How much earlier (ms) than the first try a post may be dated and still be it: the server tells its time in whole seconds, and late.
const SEND_SLACK_MS: i64 = 5000;

/// A message with images as the author wrote it, to compare two of them: a server with an image proxy rewrites each address to its own
/// `/api/v4/image?url=…` in what it returns, and writes others anew (`PostWithProxyAddedToImageURLs`), so escapes are resolved on both sides.
/// shortcut: an address without a scheme or with `&amp;` in it still differs.
fn unproxied(text: &str) -> String {
    const PROXY: &str = "/api/v4/image?url=";
    if !text.contains("![") {
        return text.into();
    }
    let decoded = |s: &str| url::form_urlencoded::parse(s.as_bytes()).next().map(|(k, _)| k.into_owned()).unwrap_or_default();
    let (mut out, mut rest) = (String::new(), text);
    while let Some((before, after)) = rest.split_once(PROXY) {
        let host = before.rfind("://").filter(|i| !before[*i..].contains(|c: char| c.is_whitespace() || "()<>".contains(c)));
        out += host.map_or(before, |i| before[..i].trim_end_matches(|c: char| c.is_ascii_alphabetic()));
        let end = after.find(|c: char| !(c.is_ascii_alphanumeric() || "-_.~%+".contains(c))).unwrap_or(after.len());
        out += &decoded(&after[..end]);
        rest = &after[end..];
    }
    out += rest;
    decoded(&out.replace('\\', "").replace('+', "%2B").replace('&', "%26").replace('=', "%3D"))
}

/// The request may have been carried out although no answer says so. `lost`: an earlier one was, so also "I am still at it" (a 500) and
/// not reaching the server leave it open.
fn answer_lost(e: &(dyn Error + 'static), lost: bool) -> bool {
    use std::io::ErrorKind::{ConnectionRefused, HostUnreachable, NetworkUnreachable};
    use ureq::{Error as E, Timeout};
    match e.downcast_ref::<E>() {
        Some(E::StatusCode(s)) => lost && *s >= 500,
        Some(E::HostNotFound | E::ConnectionFailed | E::Tls(_) | E::Rustls(_) | E::Timeout(Timeout::Resolve | Timeout::Connect)) => lost,
        Some(E::Io(io)) if matches!(io.kind(), ConnectionRefused | HostUnreachable | NetworkUnreachable) => lost,
        Some(_) => true,
        None => e.to_string().get(..3).is_some_and(|s| matches!(s, "502" | "503" | "504") || lost && s == "500"),
    }
}

/// Longest wait a server's `Retry-After` can ask of us.
const RETRY_AFTER_MAX: u64 = 60;

/// HTTP 429. Mattermost's rate limiter refuses before the request is handled. The wait is what the server asked, bounded.
#[derive(Debug)]
pub struct RateLimited(pub Duration);

impl std::fmt::Display for RateLimited {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "429 Too Many Requests: the server is busy (rate limit), try again in {} s", self.0.as_secs())
    }
}

impl Error for RateLimited {}

/// The server said no: its words, as every caller shows them, and its own name for the reason (`model.config.is_valid.site_url.app_error`).
#[derive(Debug)]
pub struct Refusal {
    pub id: String,
    text: String,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl Error for Refusal {}

/// `Retry-After` (seconds or an HTTP date, read against the answer's `Date`), else `X-RateLimit-Reset`, else 5 s; 1..=`RETRY_AFTER_MAX`.
fn retry_after(h: &ureq::http::HeaderMap) -> Duration {
    let text = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).map(str::trim);
    let date = |k: &str| text(k).and_then(crate::priority::parse_http_date);
    let secs = text("retry-after")
        .and_then(|v| v.parse::<u64>().ok())
        .or_else(|| {
            let (until, now) = (date("retry-after")?, date("date")?);
            Some((until.saturating_sub(now).max(0) / 1000) as u64)
        })
        .or_else(|| text("x-ratelimit-reset").and_then(|v| v.parse().ok()));
    Duration::from_secs(secs.unwrap_or(5).clamp(1, RETRY_AFTER_MAX))
}

/// For requests made with `http_status_as_error(false)`: 429 becomes `RateLimited`, any other non-2xx the usual `ureq` status error.
fn checked(r: ureq::http::Response<ureq::Body>) -> R<ureq::http::Response<ureq::Body>> {
    match r.status() {
        s if s.is_success() => Ok(r),
        s if s.as_u16() == 429 => Err(RateLimited(retry_after(r.headers())).into()),
        s => Err(ureq::Error::StatusCode(s.as_u16()).into()),
    }
}

/// Sleep for `d`, looking at `stopped` often; false when it stopped.
pub fn pause(d: Duration, stopped: impl Fn() -> bool) -> bool {
    let end = std::time::Instant::now() + d;
    while !stopped() {
        let left = end.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return true;
        }
        std::thread::sleep(left.min(Duration::from_millis(200)));
    }
    false
}

/// The wait before reconnect number `fails`: 3 s doubling to 60 s, plus up to half as much again so clients do not return in step.
fn backoff(fails: u32, random: u32) -> Duration {
    let base = (3000u64 << fails.saturating_sub(1).min(5)).min(60_000);
    Duration::from_millis(base + u64::from(random) % (base / 2))
}

/// Seconds each sign-in step (login, `me`, `teams`) may take. They run on a thread of their own (`worker::begin`), which stops after its
/// current call once a newer attempt started (`worker::stale`).
const SIGN_IN_SECS: u64 = 10;

/// True when the server could not be reached or its gateway failed (no route, DNS, refused, timed out, HTTP 5xx such as 502/503/504).
pub fn is_unreachable(e: &(dyn Error + 'static)) -> bool {
    matches!(e.downcast_ref::<ureq::Error>(), Some(ureq::Error::Io(_) | ureq::Error::Timeout(_) | ureq::Error::HostNotFound | ureq::Error::ConnectionFailed | ureq::Error::StatusCode(500..=599)))
}

/// True when the error is an HTTP 401 (bad or expired credentials).
pub fn is_unauthorized(e: &(dyn Error + 'static)) -> bool {
    matches!(e.downcast_ref::<ureq::Error>(), Some(ureq::Error::StatusCode(401)))
}

impl Client {
    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn crt(&self) -> bool {
        self.crt.load(Ordering::Relaxed)
    }

    /// Reuse a saved session token. Nothing is checked here: the first request (`me`) fails with 401 if it has expired.
    pub fn from_token(url: &str, token: &str) -> R<Self> {
        let base = normalize(url)?;
        let refused = Arc::<AtomicBool>::default();
        Ok(Self { agent: agent(&base, refused.clone(), None), base, token: token.to_string(), kept: Default::default(), crt: Default::default(), conn: Default::default(), refused, sent: Default::default() })
    }

    pub fn logout(&self) -> R<()> {
        let _: Value = self.post("/users/logout", json!({}))?;
        Ok(())
    }

    pub fn login(url: &str, user: &str, pass: &str, mfa: &str) -> R<Self> {
        Self::sign_in(url, "/users/login", json!({"login_id": user, "password": pass, "token": mfa.trim()}))
    }

    /// POST the credentials and take the session token from the `Token` header.
    fn sign_in(url: &str, path: &str, body: Value) -> R<Self> {
        let base = normalize(url)?;
        let refused = Arc::<AtomicBool>::default();
        let agent = agent(&base, refused.clone(), None);
        let mut resp = agent
            .post(format!("{base}/api/v4{path}"))
            .config()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(SIGN_IN_SECS)))
            .build()
            .send_json(body)?;
        if !resp.status().is_success() {
            // Mattermost explains failures in a JSON body: {"id": "...", "message": "..."}
            let v: Value = resp.body_mut().read_json().unwrap_or_default();
            return Err(crate::clean_to(&format!("{}: {} ({})", resp.status(), v["message"].as_str().unwrap_or("login failed"), v["id"].as_str().unwrap_or("?")), ERR_MAX).into());
        }
        let token = resp.headers().get("Token").ok_or("no token in login response")?.to_str()?.to_string();
        Ok(Self { base, token, agent, kept: Default::default(), crt: Default::default(), conn: Default::default(), refused, sent: Default::default() })
    }

    /// What a signed-out client may read of the server's settings (the sign-in services it offers).
    pub fn public_config(url: &str) -> R<(String, Value)> {
        let base = normalize(url)?;
        let v = agent(&base, Default::default(), None).get(format!("{base}/api/v4/config/client?format=old")).config().timeout_global(Some(Duration::from_secs(SIGN_IN_SECS))).build().call()?.body_mut().read_json()?;
        Ok((base, v))
    }

    /// Trade the one-time code of a browser sign-in (`sso`) for a session. The server consumes the code.
    pub fn login_desktop(url: &str, code: &str) -> R<Self> {
        Self::sign_in(url, "/users/login/desktop_token", json!({"token": code}))
    }

    /// An authorised GET with its own time limit; 429 and other refusals are errors (see `checked`).
    fn fetch(&self, url: String, secs: u64) -> R<ureq::http::Response<ureq::Body>> {
        self.fetch_in(url, Duration::from_secs(secs))
    }

    fn fetch_in(&self, url: String, limit: Duration) -> R<ureq::http::Response<ureq::Body>> {
        checked(self.agent.get(url).config().http_status_as_error(false).timeout_global(Some(limit)).timeout_per_read(Some(SILENCE)).build().header("Authorization", format!("Bearer {}", self.token)).call()?)
    }

    fn get<T: DeserializeOwned>(&self, path: &str) -> R<T> {
        self.get_within(path, 30)
    }

    /// A GET that gives up after `secs` (the sign-in steps use `SIGN_IN_SECS`, so a hung server cannot hold up the next attempt for long).
    fn get_within<T: DeserializeOwned>(&self, path: &str, secs: u64) -> R<T> {
        let mut r = self.fetch(format!("{}/api/v4{path}", self.base), secs)?;
        Ok(r.body_mut().read_json()?)
    }

    fn post<T: DeserializeOwned>(&self, path: &str, body: Value) -> R<T> {
        let r = self.agent.post(format!("{}/api/v4{path}", self.base)).config().http_status_as_error(false).build().header("Authorization", format!("Bearer {}", self.token)).send_json(body)?;
        let mut r = checked(r)?;
        Ok(r.body_mut().read_json()?)
    }

    /// Per-channel read state for one team: how many messages I've seen and how many mentioned me.
    pub fn members(&self, team: &str) -> R<Vec<Member>> {
        self.get_rooted(&format!("/users/me/teams/{}/channels/members", safe_id(team)?))
    }

    /// My channels of all teams and my part in each (without direct and group messages, which every team's list has).
    pub fn away(&self) -> R<std::collections::HashMap<String, crate::notifprefs::Away>> {
        Ok(crate::notifprefs::Away::join(self.get_rooted("/users/me/channels")?, self.memberships()?))
    }

    /// My part in every channel of every team, direct and group messages included (at most `FLAGS_MAX`).
    pub fn memberships(&self) -> R<Vec<Member>> {
        const PER_PAGE: usize = 200; // the server's maximum
        let mut members: Vec<Member> = vec![];
        for page in 0..FLAGS_MAX / PER_PAGE {
            let ms: Vec<Member> = self.get_rooted(&format!("/users/me/channel_members?page={page}&per_page={PER_PAGE}"))?;
            let last = ms.len() < PER_PAGE;
            members.extend(ms);
            if last {
                break;
            }
        }
        Ok(members)
    }

    /// A list of channels or memberships; with collapsed reply threads its counts are replaced by the root ones (`rooted`).
    fn get_rooted<T: DeserializeOwned>(&self, path: &str) -> R<T> {
        if !self.crt() {
            return self.get(path);
        }
        let mut v: Value = self.get(path)?;
        v.as_array_mut().into_iter().flatten().for_each(rooted);
        Ok(serde_json::from_value(v)?)
    }

    /// One channel object from an answer; with collapsed reply threads its counts are the root ones, like the list's.
    fn channel_of(&self, mut v: Value) -> R<Channel> {
        if self.crt() {
            rooted(&mut v);
        }
        Ok(serde_json::from_value(v)?)
    }

    /// Presence of these users: (user id, status text), asked 100 at a time. Ids that are not valid are skipped (one odd id must not cost everyone
    /// their dot); a request that fails just leaves out its part.
    pub fn statuses(&self, ids: &[String]) -> Vec<(String, String, Option<i64>)> {
        let ids: Vec<&str> = ids.iter().filter_map(|i| safe_id(i).ok()).collect();
        let mut out = Vec::new();
        for chunk in ids.chunks(100) {
            match self.post::<Value>("/users/status/ids", json!(chunk)) {
                Ok(v) => out.extend(v.as_array().into_iter().flatten().filter_map(|s| Some((s["user_id"].as_str()?.to_string(), s["status"].as_str()?.chars().take(16).collect::<String>(), s["dnd_end_time"].as_i64())))),
                Err(e) if e.is::<RateLimited>() => break, // do not keep hammering: the next poll asks again
                Err(_) => {}
            }
        }
        out
    }

    /// Set my own presence: "online", "away", "dnd" or "offline" (kept until I change it; the server may also set away by itself).
    pub fn set_status(&self, my_id: &str, status: &str) -> R<()> {
        if !["online", "away", "dnd", "offline"].contains(&status) {
            return Err("unknown status".into());
        }
        let r = self.agent.put(format!("{}/api/v4/users/{}/status", self.base, safe_id(my_id)?)).config().http_status_as_error(false).build().header("Authorization", format!("Bearer {}", self.token)).send_json(json!({"user_id": my_id, "status": status}))?;
        Self::explain(r)?;
        Ok(())
    }

    /// Do Not Disturb until `end` (unix seconds), or until I change it.
    pub fn set_dnd(&self, my_id: &str, end: Option<i64>) -> R<()> {
        self.call("PUT", &format!("/users/{}/status", safe_id(my_id)?), Some(crate::custom_status::dnd_body(my_id, end)))?;
        Ok(())
    }

    /// Set (`Some(body)`, built by `custom_status::set_body`) or clear my custom status.
    pub fn set_custom(&self, body: Option<Value>) -> R<()> {
        match body {
            Some(b) => self.call("PUT", "/users/me/status/custom", Some(b)),
            None => self.call("DELETE", "/users/me/status/custom", None),
        }?;
        Ok(())
    }

    /// The slash commands I can use in a team (built-in and custom, those that offer autocomplete): the server's raw list, read by `commands.rs`.
    pub fn commands(&self, team: &str) -> R<Value> {
        self.call("GET", &format!("/teams/{}/commands/autocomplete", safe_id(team)?), None)
    }

    /// People matching `name` for `@` completion: (in this channel, not in it), each at most 20, entries that do not parse are skipped.
    pub fn autocomplete_users(&self, team: &str, channel: &str, name: &str) -> R<(Vec<Me>, Vec<Me>)> {
        let q = url::form_urlencoded::byte_serialize(name.as_bytes()).collect::<String>();
        let v: Value = self.get(&format!("/users/autocomplete?in_team={}&in_channel={}&name={q}", safe_id(team)?, safe_id(channel)?))?;
        Ok((parse_people(&v, "users"), parse_people(&v, "out_of_channel")))
    }

    /// Channels of a team matching `name` for `~` completion (public ones, and private ones I am in), at most 20.
    pub fn autocomplete_channels(&self, team: &str, name: &str) -> R<Vec<Channel>> {
        let q = url::form_urlencoded::byte_serialize(name.as_bytes()).collect::<String>();
        let v: Value = self.get(&format!("/teams/{}/channels/autocomplete?name={q}", safe_id(team)?))?;
        Ok(parse_completable_channels(&v))
    }

    /// Run a slash command typed in a channel (or a thread: `root` is its root post id, "" for none). The answer is the server's raw response.
    pub fn execute_command(&self, team: &str, channel: &str, root: &str, command: &str) -> R<Value> {
        let mut body = json!({"channel_id": safe_id(channel)?, "team_id": safe_id(team)?, "command": command});
        if !root.is_empty() {
            body["root_id"] = json!(safe_id(root)?);
        }
        self.call("POST", "/commands/execute", Some(body))
    }

    /// Press a card's button or choose in its menu. The answer carries the `trigger_id` a form would use.
    pub fn post_action(&self, c: &crate::interact::Click) -> R<Value> {
        if !crate::interact::valid_action_id(&c.action) {
            return Err("unexpected action id".into());
        }
        let mut body = json!({});
        if !c.cookie.is_empty() {
            body["cookie"] = json!(c.cookie);
        }
        if let Some(s) = &c.selected {
            body["selected_option"] = json!(s);
        }
        self.call("POST", &format!("/posts/{}/actions/{}", safe_id(&c.post)?, c.action), Some(body))
    }

    /// Send an integration's form (or that it was cancelled). The server answers an object; anything else did not get there.
    pub fn submit_dialog(&self, body: Value) -> R<Value> {
        listing(self.call("POST", "/actions/dialogs/submit", Some(body))?)
    }

    /// The choices a menu searches for: the integration's own, people of a team, or its channels.
    pub fn dialog_lookup(&self, what: Lookup) -> R<Vec<Choice>> {
        Ok(match what {
            Lookup::Form(body) => forms::options(&listing(self.call("POST", "/actions/dialogs/lookup", Some(body))?)?["items"]),
            Lookup::People { team, term } => self.search_people(&team, &term)?.into_iter().map(|u| (clean_to(format!("{}  {} {}", u.username, u.first_name, u.last_name).trim(), 60), u.id)).collect(),
            Lookup::Channels { team, term } => self.autocomplete_channels(&team, &term)?.into_iter().map(|c| (clean_to(&c.display_name, 60), c.id)).collect(),
        })
    }

    /// Press a button in a form; the answer is the trigger id of the form it opens.
    pub fn execute_dialog(&self, body: Value) -> R<String> {
        Ok(listing(self.call("POST", "/actions/dialogs/execute", Some(body))?)?["trigger_id"].as_str().unwrap_or("").to_string())
    }

    /// Tell the server I am typing in a channel, or (`root` not empty) in a thread of it (best effort; the caller ignores failure).
    pub fn typing(&self, channel: &str, root: &str) -> R<()> {
        let _: Value = self.post("/users/me/typing", json!({"channel_id": channel, "parent_id": root}))?;
        Ok(())
    }

    /// Mark a channel read. The answer carries the time I had last viewed it BEFORE this call (`last_viewed_at_times`), which is where
    /// the "New messages" line goes (spec 028); None if the server did not say.
    pub fn mark_read(&self, channel: &str) -> R<Option<i64>> {
        let v: Value = self.post("/channels/members/me/view", json!({"channel_id": channel, "collapsed_threads_supported": self.crt()}))?;
        Ok(v["last_viewed_at_times"][channel].as_i64())
    }

    /// Make this post and all newer ones in its channel unread for me (`POST /users/{me}/posts/{post}/set_unread`).
    pub fn set_unread(&self, me: &str, post: &str) -> R<UnreadAt> {
        let mut v = self.call("POST", &format!("/users/{}/posts/{}/set_unread", safe_id(me)?, safe_id(post)?), Some(json!({"collapsed_threads_supported": self.crt()})))?;
        if self.crt() {
            rooted(&mut v);
        }
        Ok(serde_json::from_value(v)?)
    }

    /// One page (from 0) of posts matching `terms`, newest first, at most `PER_PAGE`, and whether the page was full. With a team: its
    /// channels I am in; with none: all my teams (and archived channels when `include_deleted`). The server understands `from:`, `in:`,
    /// `on:`, `before:`, `after:`, quotes, `-` and `*` itself.
    pub fn search_posts(&self, team: Option<&str>, terms: &str, page: u32, include_deleted: bool) -> R<(Vec<Post>, bool)> {
        // no team: the search across all my teams (newer servers); an older one answers with an error, which the window shows
        let path = match team {
            Some(t) => format!("/teams/{}/posts/search", safe_id(t)?),
            None => "/posts/search".to_string(),
        };
        let l: PostList = self.post(&path, crate::searchq::request_body(terms, page, include_deleted, jiff::ZonedDateTime::now().offset().seconds()))?;
        let full = l.order.len() >= crate::searchq::PER_PAGE as usize;
        Ok((newest_first(l), full))
    }

    /// Pin (`true`) or unpin one post. The server decides who may; a refusal carries its reason.
    pub fn pin_post(&self, post: &str, pin: bool) -> R<()> {
        self.call("POST", &format!("/posts/{}/{}", safe_id(post)?, if pin { "pin" } else { "unpin" }), Some(json!({})))?;
        Ok(())
    }

    /// The pinned posts of a channel, newest first, at most `LIST_MAX`.
    pub fn pinned_posts(&self, channel: &str) -> R<Vec<Post>> {
        let l: PostList = self.get(&format!("/channels/{}/pinned", safe_id(channel)?))?;
        Ok(newest_of(l, LIST_MAX))
    }

    /// The ids of the posts I have saved (flagged), from my preferences; unusable ids are dropped and the list is capped at `FLAGS_MAX`.
    pub fn flagged_ids(&self) -> R<Vec<String>> {
        let prefs: Vec<Value> = self.get("/users/me/preferences/flagged_post")?;
        Ok(prefs.iter().filter(|p| p["value"] == "true").filter_map(|p| p["name"].as_str()).filter(|n| safe_id(n).is_ok()).take(FLAGS_MAX).map(String::from).collect())
    }

    /// The ids of my favorite channels (`favorite_channel` preferences); unusable ids are dropped, capped at `FLAGS_MAX`.
    pub fn favorite_ids(&self) -> R<Vec<String>> {
        let prefs: Vec<Value> = self.get("/users/me/preferences/favorite_channel")?;
        Ok(prefs.iter().filter(|p| p["value"] == "true").filter_map(|p| p["name"].as_str()).filter(|n| safe_id(n).is_ok()).take(FLAGS_MAX).map(String::from).collect())
    }

    /// Make a channel a favorite (`true`) or not: a `favorite_channel` preference, set or deleted.
    pub fn set_favorite(&self, me: &str, channel: &str, on: bool) -> R<()> {
        let body = favorite_body(me, channel)?;
        self.call(if on { "PUT" } else { "POST" }, &format!("/users/me/preferences{}", if on { "" } else { "/delete" }), Some(body))?;
        Ok(())
    }

    /// A request on my sidebar categories (`categories::CatOp::request` and `list_request` build the path and body; ids are checked there).
    pub fn category_request(&self, method: &str, path: &str, body: Option<Value>) -> R<Value> {
        self.call(method, path, body)
    }

    /// Mute (`true`) or unmute a channel for me.
    pub fn set_muted(&self, channel: &str, muted: bool) -> R<()> {
        self.call("PUT", &format!("/channels/{}/members/me/notify_props", safe_id(channel)?), Some(mute_props(muted)))?;
        Ok(())
    }

    /// Save my notification settings for a channel (the server merges them into the other props).
    pub fn set_notify_props(&self, channel: &str, body: &Value) -> R<()> {
        self.call("PUT", &format!("/channels/{}/members/me/notify_props", safe_id(channel)?), Some(body.clone()))?;
        Ok(())
    }

    /// My settings for one channel.
    pub fn my_notify_props(&self, channel: &str) -> R<crate::notify::ChannelProps> {
        let m: Member = self.get(&format!("/channels/{}/members/me", safe_id(channel)?))?;
        Ok(crate::notify::ChannelProps::from_map(m.notify_props.as_ref()))
    }

    /// My recently used emoji (most used first is decided by the caller): the `recent_emojis` preference, see `recent.rs`.
    pub fn recent_emojis(&self) -> R<Vec<(String, u32)>> {
        let prefs: Vec<Value> = self.get("/users/me/preferences/recent_emojis")?;
        Ok(prefs.iter().filter_map(|p| p["value"].as_str()).map(crate::recent::from_json).find(|l| !l.is_empty()).unwrap_or_default())
    }

    pub fn save_recent_emojis(&self, me: &str, json: &str) -> R<()> {
        self.call("PUT", "/users/me/preferences", Some(json!([{"user_id": safe_id(me)?, "category": "recent_emojis", "name": me, "value": json}])))?;
        Ok(())
    }

    /// Save (`true`) or unsave one post for me: a `flagged_post` preference, set or deleted.
    pub fn set_flag(&self, me: &str, post: &str, on: bool) -> R<()> {
        let body = flag_body(me, post)?;
        self.call(if on { "PUT" } else { "POST" }, &format!("/users/me/preferences{}", if on { "" } else { "/delete" }), Some(body))?;
        Ok(())
    }

    /// One page (0 is the first) of my saved posts, newest first, at most 50, in this team's channels and my direct messages.
    pub fn flagged_posts(&self, team: &str, page: u32) -> R<Vec<Post>> {
        let l: PostList = self.get(&format!("/users/me/posts/flagged?per_page=50&page={page}&team_id={}", safe_id(team)?))?;
        Ok(newest_of(l, 50))
    }

    /// One page of the threads I follow, as the server sent it (`threads.rs` reads it leniently).
    pub fn threads_page(&self, team: &str, before: &str, unread: bool) -> R<Value> {
        self.call("GET", &threads_url(team, before, unread)?, None)
    }

    /// Whether I follow one thread: the server's raw answer (a 404 means not following).
    pub fn thread_info(&self, team: &str, thread: &str) -> R<Value> {
        self.call("GET", &thread_path(team, thread, "")?, None)
    }

    /// Follow (`true`) or unfollow a thread.
    pub fn thread_follow(&self, team: &str, thread: &str, on: bool) -> R<()> {
        self.call(if on { "PUT" } else { "DELETE" }, &thread_path(team, thread, "/following")?, if on { Some(json!({})) } else { None })?;
        Ok(())
    }

    /// Mark one thread read up to `at` (milliseconds).
    pub fn thread_read(&self, team: &str, thread: &str, at: i64) -> R<()> {
        self.call("PUT", &thread_path(team, thread, &format!("/read/{}", at.max(0)))?, Some(json!({})))?;
        Ok(())
    }

    /// Mark `post` and the replies after it unread in its thread.
    pub fn thread_unread(&self, team: &str, thread: &str, post: &str) -> R<()> {
        self.call("POST", &thread_path(team, thread, &format!("/set_unread/{}", safe_id(post)?))?, Some(json!({})))?;
        Ok(())
    }

    /// Mark every thread of the team read.
    pub fn threads_read_all(&self, team: &str) -> R<()> {
        self.call("PUT", &format!("/users/me/teams/{}/threads/read", safe_id(team)?), Some(json!({})))?;
        Ok(())
    }

    /// A few people whose names start with `term` (for `from:` suggestions).
    pub fn suggest_users(&self, term: &str) -> R<Vec<Me>> {
        self.post("/users/search", json!({"term": term, "limit": 20}))
    }

    pub fn search_users(&self, term: &str) -> R<Vec<Me>> {
        self.post("/users/search", json!({"term": term}))
    }

    /// People for the Direct Messages window: active accounts of `team` matching `term`, at most 50. The server cuts the list off before
    /// the app sees it, so deactivated ones asked for as well would push active ones out: `dm.rs` adds those I have a conversation with.
    pub fn search_people(&self, team: &str, term: &str) -> R<Vec<Me>> {
        self.post("/users/search", json!({"term": term, "team_id": safe_id(team)?, "limit": 50}))
    }

    /// Opens (creating if needed) my direct channel with `other`.
    pub fn direct(&self, other: &str) -> R<Channel> {
        self.channel_of(self.post("/channels/direct", json!([self.me()?.id, other]))?)
    }

    pub fn me(&self) -> R<Me> {
        self.get_within("/users/me", SIGN_IN_SECS)
    }

    /// A GET or POST answered as raw JSON, for the Admin console (which reads only the fields it needs and skips the rest).
    pub fn get_value(&self, path: &str) -> R<Value> {
        self.call("GET", path, None)
    }

    /// The `roles` of `/users/me` or of my team membership, asked once per sign-in (a failure is not kept).
    /// shortcut: a role changed meanwhile shows after the next start or sign-in (it only decides which menu items are drawn; the server
    /// still decides); drop the entry on `user_role_updated` / `memberrole_updated` if that matters.
    pub fn roles_kept(&self, path: &str) -> R<Value> {
        if let Some(v) = self.kept.lock().unwrap_or_else(PoisonError::into_inner).get(path) {
            return Ok(v.clone());
        }
        let v = json!({"roles": self.get_value(path)?["roles"]});
        self.kept.lock().unwrap_or_else(PoisonError::into_inner).insert(path.to_string(), v.clone());
        Ok(v)
    }

    /// Like `get_value`, but a body that is not JSON is an error instead of `null`: for answers where `null` means something.
    pub fn get_json(&self, path: &str) -> R<Value> {
        self.get(path)
    }

    pub fn post_value(&self, path: &str, body: Value) -> R<Value> {
        self.call("POST", path, Some(body))
    }

    /// Any GET, POST, PUT or DELETE answered as raw JSON (the team dialogs, `teamdlg.rs`, build their own checked paths).
    pub fn raw(&self, method: &str, path: &str, body: Option<Value>) -> R<Value> {
        self.call(method, path, body)
    }

    pub fn teams(&self) -> R<Vec<Team>> {
        let mut teams: Vec<Team> = self.get_within("/users/me/teams", SIGN_IN_SECS)?;
        teams.truncate(MAX_TEAMS); // a hostile server cannot make us fetch thousands of icons
        Ok(teams)
    }

    /// My `teams_order` preference (comma-separated ids; "" when unset). Read only.
    pub fn teams_order(&self) -> R<String> {
        Ok(crate::teams::order_value(&self.call("GET", "/users/me/preferences/teams_order", None)?))
    }

    /// Unread and mention counts of every team I am in (the server's raw list, read by `teams.rs`).
    pub fn team_unread(&self) -> R<Value> {
        self.call("GET", "/users/me/teams/unread?include_collapsed_threads=true", None)
    }

    /// `team_unread` with direct and group messages too: they have no team, and the server leaves out only the team named in
    /// `exclude_team` (unnamed: the empty one, theirs).
    /// An answer that is no list (a hotel's sign-in page) is an error, not "nothing unread".
    pub fn server_unread(&self, crt: bool) -> R<Vec<Value>> {
        self.get(&format!("/users/me/teams/unread?exclude_team=none&include_collapsed_threads={crt}"))
    }

    /// The pages of `GET /teams` (the teams I could join), at most `MAX_TEAMS` teams.
    pub fn teams_pages(&self) -> R<Vec<Value>> {
        let mut pages = Vec::new();
        for page in 0..(crate::teams::MAX_TEAMS / crate::teams::PAGE_SIZE) as u32 {
            let v = self.call("GET", &crate::teams::list_path(page), None)?;
            let full = v.as_array().is_some_and(|a| a.len() >= crate::teams::PAGE_SIZE);
            pages.push(v);
            if !full {
                break;
            }
        }
        Ok(pages)
    }

    pub fn join_team(&self, team: &str, user: &str) -> R<()> {
        self.call("POST", &format!("/teams/{}/members", safe_id(team)?), Some(crate::teams::join_body(team, user)?))?;
        Ok(())
    }

    /// Join the team an invite is for (already a member: the server answers with my membership all the same); the team's id.
    pub fn join_invite(&self, code: &crate::teams::InviteCode) -> R<String> {
        let m = self.call("POST", &crate::teams::invite_path(code), None)?;
        Ok(safe_id(m["team_id"].as_str().unwrap_or(""))?.to_string())
    }

    pub fn leave_team(&self, team: &str, user: &str) -> R<()> {
        self.call("DELETE", &crate::teams::member_path(team, user)?, None)?;
        Ok(())
    }

    pub fn channels(&self, team: &str) -> R<Vec<Channel>> {
        self.get_rooted(&format!("/users/me/teams/{}/channels", safe_id(team)?))
    }

    pub fn posts(&self, channel: &str) -> R<Vec<Post>> {
        self.fetch_posts(&format!("/channels/{}/posts?per_page={PAGE}{}", safe_id(channel)?, self.roots_only()))
    }

    /// The posts of a channel, replies too, deleted after `since`: (id, its thread's root or "").
    /// shortcut: the server answers with at most 1000 changed posts, so after more changes than that some deletes are missed until the
    /// channel is reopened; so are posts erased from its database, which no answer lists.
    pub fn deleted_since(&self, channel: &str, since: i64) -> R<Vec<(String, String)>> {
        Ok(deleted_in(&self.get(&format!("/channels/{}/posts?since={since}", safe_id(channel)?))?))
    }

    /// One post by id (the server refuses with its own reason when I may not read its channel).
    pub fn post_by_id(&self, id: &str) -> R<Post> {
        Ok(serde_json::from_value(self.call("GET", &format!("/posts/{}", safe_id(id)?), None)?)?)
    }

    /// Where a link points: a message's channel and team (`/posts/{id}/info`, which also answers for channels I have not joined),
    /// a channel of `team` by its name, or a person by username.
    pub fn locate(&self, team: &str, link: &crate::permalink::Link) -> R<crate::permalink::Place> {
        use crate::permalink::{Link, Place};
        match link {
            Link::Post(id) => {
                let info = self.call("GET", &format!("/posts/{}/info", safe_id(id)?), None).or_else(|e| {
                    // an old server without that address: a message I may read says its channel, and the channel its team
                    let channel = self.post_by_id(id).map_err(|_| e)?.channel_id;
                    let c = self.call("GET", &format!("/channels/{}", safe_id(&channel)?), None)?;
                    R::Ok(json!({"team_id": c["team_id"], "channel_id": c["id"], "channel_type": c["type"], "channel_display_name": c["display_name"], "has_joined_team": true, "has_joined_channel": c["type"] != "O"}))
                })?;
                Place::from_info(&info).ok_or_else(|| "unexpected answer".into())
            }
            Link::Person(name) => {
                if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')) || name.starts_with('.') {
                    return Err("not a username".into());
                }
                let u = self.call("GET", &format!("/users/username/{name}"), None)?;
                Ok(Place { team: String::new(), channel: safe_id(u["id"].as_str().unwrap_or(""))?.into(), name: String::new(), open: false, in_team: true, in_channel: false })
            }
            Link::Channel { name, .. } => {
                let team = safe_id(team)?;
                let c: Channel = serde_json::from_value(self.call("GET", &format!("/teams/{team}/channels/name/{}", safe_id(name)?), None)?)?;
                safe_id(&c.id)?;
                // only asked for a channel that is not in my list; the server shows a direct or group message only to its members
                let direct = matches!(c.kind.as_str(), "D" | "G");
                Ok(Place { team: if direct { String::new() } else { team.into() }, channel: c.id, name: crate::clean_to(&c.display_name, 64), open: c.kind == "O", in_team: true, in_channel: direct })
            }
        }
    }

    /// The page of posts just before the post with id `before`.
    pub fn posts_before(&self, channel: &str, before: &str) -> R<Vec<Post>> {
        self.fetch_posts(&format!("/channels/{}/posts?per_page={PAGE}&before={}{}", safe_id(channel)?, safe_id(before)?, self.roots_only()))
    }

    /// The page of posts just after the post with id `after`.
    pub fn posts_after(&self, channel: &str, after: &str) -> R<Vec<Post>> {
        self.fetch_posts(&format!("/channels/{}/posts?per_page={PAGE}&after={}{}", safe_id(channel)?, safe_id(after)?, self.roots_only()))
    }

    /// The post `id` with the page before it and the page after it, and whether there are older ones. The server compares times: asked for
    /// what follows the last post before it, it answers with the post itself and all that share its millisecond.
    pub fn posts_around(&self, channel: &str, id: &str) -> R<(Vec<Post>, bool)> {
        let mut posts = self.posts_before(channel, id)?;
        let more = !posts.is_empty(); // (a short page is not the beginning: an old server hides burn-on-read messages after counting)
        let from = match posts.last().map(|p| p.id.clone()) {
            Some(last) => last,
            None => {
                posts.push(self.post_by_id(id)?); // the channel's first message
                id.to_string()
            }
        };
        posts.extend(self.posts_after(channel, &from)?);
        Ok((posts, more))
    }

    /// With collapsed reply threads a page of a channel is root posts only (their `reply_count` comes with them).
    fn roots_only(&self) -> &'static str {
        if self.crt() { "&collapsedThreads=true" } else { "" }
    }

    fn fetch_posts(&self, path: &str) -> R<Vec<Post>> {
        let mut r = self.fetch(format!("{}/api/v4{path}", self.base), 30)?;
        oldest_first(&r.body_mut().read_to_string()?)
    }

    /// `root` is the thread's root post id, or "" for a new top-level post. `file_ids` are files already uploaded to this channel.
    /// `pending_id` is `{my id}:{when it was first tried, ms}:{n}`. When an answer is lost, the message may have arrived: the channel is asked
    /// first, and only then is it sent again, under the same id, for which the server makes one post in 30 s (`deduplicateCreatePost`). A
    /// later retry by the user starts with the question too. Without an answer to it nothing is sent, nor once `ended` says that the user
    /// signed out.
    /// shortcut: servers in a cluster do not share the ids they remember, so one that is still working on the first try when another gets the
    /// second makes two posts; only the server could prevent that.
    #[allow(clippy::too_many_arguments)]
    pub fn send_unless(&self, ended: &dyn Fn() -> bool, channel: &str, root: &str, message: &str, file_ids: &[String], opts: &crate::priority::SendOpts, pending_id: &str) -> R<Post> {
        let mut body = json!({"channel_id": channel, "root_id": root, "message": message, "file_ids": file_ids, "pending_post_id": pending_id});
        opts.add_to(&mut body);
        let tried = pending_id.split(':').nth(1).and_then(|ms| ms.parse::<i64>().ok());
        let mut look = tried.is_some_and(|t| jiff::Timestamp::now().as_millisecond() - t > SEND_LATE_MS);
        let end = Instant::now() + SEND_WINDOW;
        let left = || end.saturating_duration_since(Instant::now());
        let (mut wait, mut lost) = (Duration::from_secs(1), false);
        loop {
            let there = if let (true, Some(t)) = (look, tried) { self.arrived(&body, t, &left) } else { Ok(None) };
            let post = || if ended() { Err("signed out".into()) } else { self.send_once(&body, left().min(SEND_TRY)) };
            let e = match there.and_then(|p| p.map_or_else(post, Ok)) {
                Ok(p) => {
                    self.sent.lock().unwrap_or_else(PoisonError::into_inner).insert(p.id.clone());
                    return Ok(p);
                }
                Err(e) => e,
            };
            lost |= answer_lost(e.as_ref(), lost);
            if tried.is_none() || !answer_lost(e.as_ref(), lost) || left() <= wait || !pause(wait, ended) {
                return Err(e);
            }
            (wait, look) = (wait * 2, true);
        }
    }

    #[cfg(test)]
    pub fn send(&self, channel: &str, root: &str, message: &str, file_ids: &[String], opts: &crate::priority::SendOpts, pending_id: &str) -> R<Post> {
        self.send_unless(&|| false, channel, root, message, file_ids, opts, pending_id)
    }

    fn send_once(&self, body: &Value, limit: Duration) -> R<Post> {
        let r = self.agent.post(format!("{}/api/v4/posts", self.base)).config().http_status_as_error(false).timeout_global(Some(limit)).build().header("Authorization", format!("Bearer {}", self.token)).send_json(body)?;
        Ok(Self::explain(r)?.body_mut().read_json()?)
    }

    /// The post an earlier try of this message (first made at `tried`, by this computer's clock) left on the server. The server does not keep
    /// pending ids, so it is one of mine from then on with the same text, files and thread that no other send was answered with.
    /// shortcut: not found when a plugin changed the text, or among more than 1000 posts changed since (the server's limit).
    fn arrived(&self, body: &Value, tried: i64, left: &dyn Fn() -> Duration) -> R<Option<Post>> {
        let ping = self.fetch_in(format!("{}/api/v4/system/ping", self.base), left().min(SEND_LOOK))?;
        // `tried` by the server's clock, which stamps the posts
        let now = ping.headers().get("date").and_then(|d| d.to_str().ok()).and_then(crate::priority::parse_http_date);
        let since = (now.map_or(tried, |n| n - (jiff::Timestamp::now().as_millisecond() - tried)) - SEND_SLACK_MS).max(1);
        let channel = safe_id(body["channel_id"].as_str().unwrap_or_default())?;
        let mut v: Value = self.fetch_in(format!("{}/api/v4/channels/{channel}/posts?since={}", self.base, since - 1), left().min(SEND_LOOK))?.body_mut().read_json()?;
        let me = body["pending_post_id"].as_str().and_then(|p| p.split(':').next()).unwrap_or_default();
        let sent = self.sent.lock().unwrap_or_else(PoisonError::into_inner);
        let files = |p: &Value| p["file_ids"].as_array().cloned().unwrap_or_default();
        let text = |p: &Value| unproxied(p["message"].as_str().unwrap_or_default().trim());
        let same = |p: &&mut Value| {
            p["user_id"] == me && p["create_at"].as_i64().is_some_and(|at| at >= since) && p["original_id"].as_str().unwrap_or_default().is_empty()
                && p["root_id"].as_str().unwrap_or_default() == body["root_id"] && text(p) == text(body) && files(p) == files(body)
                && !p["id"].as_str().is_some_and(|id| sent.contains(id))
        };
        let found = v["posts"].as_object_mut().into_iter().flat_map(|m| m.values_mut()).find(same).map(Value::take);
        Ok(found.map(serde_json::from_value).transpose()?)
    }

    /// What the server offers: message priority, acknowledgements, persistent notifications and burn-on-read (all off when unreadable).
    pub fn caps(&self) -> crate::priority::Caps {
        let Ok(v) = self.get::<Value>("/config/client?format=old") else { return Default::default() };
        let mut caps = crate::priority::Caps::parse(&v);
        let server = v["CollapsedThreads"].as_str().unwrap_or("");
        caps.crt = self.crt_for(server).unwrap_or_else(|_| crate::threads::crt_on(server, None));
        caps.crt_default = server.starts_with("default_").then(|| server == "default_on");
        caps
    }

    /// Whether burn-on-read is offered now, and its seconds (`None` when unreadable).
    pub fn burn_offered(&self) -> Option<(bool, u32)> {
        let caps = crate::priority::Caps::parse(&self.get::<Value>("/config/client?format=old").ok()?);
        Some((caps.burn, caps.burn_secs))
    }

    /// Whether collapsed reply threads are on for me, for the server's `CollapsedThreads` setting.
    fn crt_for(&self, server: &str) -> R<bool> {
        // my own choice only matters where the server leaves it to me; unset means the server's default (it answers 400 then, not 404)
        let mine = if server.starts_with("default_") {
            match self.get::<Value>("/users/me/preferences/display_settings/name/collapsed_reply_threads") {
                Err(e) if !matches!(e.downcast_ref(), Some(ureq::Error::StatusCode(400 | 404))) => return Err(e),
                r => r.ok(),
            }
        } else {
            None
        };
        Ok(crate::threads::crt_on(server, mine.as_ref().and_then(|p| p["value"].as_str())))
    }

    /// `caps().crt`, but not being able to tell is an error.
    pub fn my_crt(&self) -> R<bool> {
        self.crt_for(self.get::<Value>("/config/client?format=old")?["CollapsedThreads"].as_str().unwrap_or(""))
    }

    /// My presence ("dnd", ...; "" when the server has statuses switched off, a 404) and when Do Not Disturb ends (unix seconds). Unlike
    /// `statuses`, a failure is an error.
    pub fn my_status(&self, me: &str) -> R<(String, Option<i64>)> {
        let v: Value = match self.get(&format!("/users/{}/status", safe_id(me)?)) {
            Err(e) if matches!(e.downcast_ref(), Some(ureq::Error::StatusCode(404))) => return Ok(Default::default()),
            r => r?,
        };
        Ok((v["status"].as_str().ok_or("no status in the answer")?.to_string(), v["dnd_end_time"].as_i64()))
    }

    /// Whether Mattermost itself says that my session is over; None when it could not be asked. Asked of my status and not of `/users/me`,
    /// which counts as activity: an unattended app would never reach the server's idle timeout. Statuses switched off is a 404.
    pub fn session_refused(&self) -> Option<bool> {
        let ask = || -> R<bool> {
            let mut r = self.agent.get(format!("{}/api/v4/users/me/status", self.base)).config().http_status_as_error(false).timeout_global(Some(Duration::from_secs(5))).build().header("Authorization", format!("Bearer {}", self.token)).call()?;
            Ok(own_401(&r) && r.body_mut().read_json::<Value>().unwrap_or_default()["id"] == "api.context.session_expired.app_error")
        };
        ask().ok()
    }

    /// My drafts in a team (and in direct and group messages). Entries that do not check out are left out.
    pub fn drafts(&self, team: &str) -> R<Vec<ServerDraft>> {
        let v: Value = self.get(&format!("/users/me/teams/{}/drafts", safe_id(team)?))?; // `null` when there are none
        Ok(v.as_array().into_iter().flatten().take(crate::draftsync::MAX_LIST).filter_map(ServerDraft::parse).collect())
    }

    /// Write one draft, or (`None`) delete it. Returns the server's time of the stored version (0: none given).
    pub fn save_draft(&self, channel: &str, root: &str, draft: Option<&Remote>) -> R<i64> {
        let (channel, conn) = (safe_id(channel)?, self.conn.lock().map(|c| c.clone()).unwrap_or_default());
        let auth = format!("Bearer {}", self.token);
        let r = match draft {
            Some(d) => {
                let mut body = json!({"channel_id": channel, "root_id": root, "message": d.text, "file_ids": d.files});
                if d.prio.is_set() {
                    let mut meta = json!({});
                    crate::priority::SendOpts { prio: d.prio, ..Default::default() }.add_to(&mut meta);
                    body["priority"] = meta["metadata"]["priority"].take();
                }
                self.agent.post(format!("{}/api/v4/drafts", self.base)).config().http_status_as_error(false).build().header("Authorization", auth).header("Connection-Id", conn).send_json(body)?
            }
            None => {
                let thread = if root.is_empty() { String::new() } else { format!("/{}", safe_id(root)?) };
                self.agent.delete(format!("{}/api/v4/users/me/channels/{channel}/drafts{thread}", self.base)).config().http_status_as_error(false).build().header("Authorization", auth).header("Connection-Id", conn).call()?
            }
        };
        // (it is stored whatever the answer's body says)
        let v: Value = Self::explain(r)?.body_mut().read_json().unwrap_or_default();
        Ok(crate::priority::clamp_ms(v["update_at"].as_i64().unwrap_or(0)))
    }

    /// Acknowledge (or take back the acknowledgement of) a post.
    pub fn ack(&self, me: &str, post: &str, add: bool) -> R<()> {
        let path = format!("/users/{}/posts/{}/ack", safe_id(me)?, safe_id(post)?);
        self.call(if add { "POST" } else { "DELETE" }, &path, add.then(|| json!({}))).map(drop)
    }

    /// My scheduled messages of a team and of direct and group messages.
    pub fn scheduled(&self, team: &str) -> R<Value> {
        listing(self.call("GET", &format!("/posts/scheduled/team/{}?includeDirectChannels=true", safe_id(team)?), None)?)
    }

    /// Returns what the server says it stored.
    pub fn schedule(&self, body: Value) -> R<Value> {
        self.call("POST", "/posts/schedule", Some(body))
    }

    pub fn reschedule(&self, id: &str, body: Value) -> R<()> {
        self.call("PUT", &format!("/posts/schedule/{}", safe_id(id)?), Some(body)).map(drop)
    }

    pub fn unschedule(&self, id: &str) -> R<()> {
        self.call("DELETE", &format!("/posts/schedule/{}", safe_id(id)?), None).map(drop)
    }

    /// `POST /posts` with a ready body; returns the post as the server made it.
    pub fn post_raw(&self, body: Value) -> R<Value> {
        self.call("POST", "/posts", Some(body))
    }

    /// Ask the server to remind `me` of a post at `at` (unix seconds).
    pub fn remind(&self, me: &str, post: &str, at: i64) -> R<()> {
        let path = format!("/users/{}/posts/{}/reminder", safe_id(me)?, safe_id(post)?);
        self.call("POST", &path, Some(json!({"target_time": at}))).map(drop)
    }

    /// Open a burn-on-read post: the post (with its text and `expire_at`) and the server's own clock from the answer's `Date` header
    /// (milliseconds), so the time left never depends on this computer's clock.
    pub fn reveal(&self, post: &str) -> R<(Post, Option<i64>)> {
        let r = self.agent.get(format!("{}/api/v4/posts/{}/reveal", self.base, safe_id(post)?)).config().http_status_as_error(false).build().header("Authorization", format!("Bearer {}", self.token)).call()?;
        let mut r = Self::explain(r)?;
        let now = r.headers().get("date").and_then(|d| d.to_str().ok()).and_then(crate::priority::parse_http_date);
        Ok((r.body_mut().read_json()?, now))
    }

    /// Burn a post now (a reader: it expires for me; the author: it is deleted for everyone).
    pub fn burn(&self, post: &str) -> R<()> {
        self.call("DELETE", &format!("/posts/{}/burn", safe_id(post)?), None).map(drop)
    }

    /// Upload one file to a channel (the raw-body form of `POST /files`) and return its id. The caller has checked the size. The body is read
    /// from `from` as it is sent, exactly `len` bytes of it.
    pub fn upload(&self, channel: &str, name: &str, from: impl std::io::Read, len: u64) -> R<String> {
        self.upload_as(false, channel, name, from, len)
    }

    /// The same for a bookmark's file (the server keeps those apart from message files).
    pub fn upload_bookmark(&self, channel: &str, name: &str, from: impl std::io::Read, len: u64) -> R<String> {
        self.upload_as(true, channel, name, from, len)
    }

    fn upload_as(&self, bookmark: bool, channel: &str, name: &str, from: impl std::io::Read, len: u64) -> R<String> {
        let mut url = url::Url::parse_with_params(&format!("{}/api/v4/files", self.base), [("channel_id", safe_id(channel)?), ("filename", name)])?;
        if bookmark {
            url.query_pairs_mut().append_pair("bookmark", "true");
        }
        let r = self
            .agent
            .post(url.as_str())
            .config()
            .timeout_global(Some(Duration::from_secs(600)))
            .http_status_as_error(false)
            .build()
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Content-Type", "application/octet-stream")
            .header("Content-Length", len)
            .send(ureq::SendBody::from_reader(&mut Exactly { from, left: len }))?;
        let v: Value = Self::explain(r)?.body_mut().read_json()?;
        v["file_infos"][0]["id"].as_str().filter(|id| safe_id(id).is_ok()).map(str::to_string).ok_or_else(|| "the server did not accept the file".into())
    }

    /// The root post and its replies, oldest first, read `THREAD_PAGE` at a time (see `page_thread`).
    pub fn thread(&self, root: &str, cap: usize) -> R<ThreadFetch> {
        page_thread(cap, THREAD_MAX_PAGES, |from| self.thread_page(root, from))
    }

    /// One page of a thread, after the post `from` (id and time).
    pub fn thread_page(&self, root: &str, from: Option<(&str, i64)>) -> R<Vec<Post>> {
        let mut path = format!("{}/api/v4/posts/{}/thread?perPage={THREAD_PAGE}&direction=down", self.base, safe_id(root)?);
        if let Some((id, at)) = from {
            path += &format!("&fromPost={}&fromCreateAt={at}", safe_id(id)?);
        }
        let mut r = self.fetch(path, 30)?;
        oldest_first(&r.body_mut().read_to_string()?)
    }

    /// A user's profile picture, as the server stores it (at most `MAX_AVATAR_BYTES`); the caller decodes it with strict limits.
    pub fn avatar(&self, user: &str) -> R<Vec<u8>> {
        let mut r = self.fetch(format!("{}/api/v4/users/{}/image", self.base, safe_id(user)?), 30)?;
        Ok(r.body_mut().with_config().limit(crate::media::AVATAR.max_bytes).read_to_vec()?)
    }

    /// Replace my profile picture (`POST /users/{id}/image`, a multipart field called `image`). The caller has checked type and size.
    pub fn set_picture(&self, my_id: &str, bytes: &[u8]) -> R<()> {
        self.send_image(&format!("/users/{}/image", safe_id(my_id)?), bytes)
    }

    /// Replace a team's icon (`POST /teams/{id}/image`, the same field). The caller has checked type and size.
    pub fn set_team_icon(&self, team: &str, bytes: &[u8]) -> R<()> {
        self.send_image(&format!("/teams/{}/image", safe_id(team)?), bytes)
    }

    /// The server's brand image (`None`: it has none).
    pub fn brand_image(&self) -> R<Option<Vec<u8>>> {
        match self.fetch(format!("{}/api/v4/brand/image", self.base), 30) {
            Ok(mut r) => Ok(Some(r.body_mut().with_config().limit(crate::media::PICTURE.max_bytes).read_to_vec()?)),
            Err(e) if matches!(e.downcast_ref(), Some(ureq::Error::StatusCode(404))) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn set_brand_image(&self, bytes: &[u8]) -> R<()> {
        self.send_image("/brand/image", bytes)
    }

    fn send_image(&self, path: &str, bytes: &[u8]) -> R<()> {
        use std::io::Read;
        const EDGE: &str = "matterless-picture-3f9c1d7a5b8e42f6";
        // sent in three pieces: no second copy of the picture in memory
        let (head, tail) = around_image(EDGE);
        let r = self
            .agent
            .post(format!("{}/api/v4{path}", self.base))
            .config()
            .timeout_global(Some(Duration::from_secs(120)))
            .http_status_as_error(false)
            .build()
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Content-Type", &format!("multipart/form-data; boundary={EDGE}"))
            .header("Content-Length", head.len() + bytes.len() + tail.len())
            .send(ureq::SendBody::from_reader(&mut head.as_bytes().chain(bytes).chain(tail.as_bytes())))?;
        Self::explain(r)?;
        Ok(())
    }

    /// A team's icon, as the server stores it (at most `MAX_AVATAR_BYTES`); decoded with the avatar limits.
    pub fn team_icon(&self, team: &str) -> R<Vec<u8>> {
        let mut r = self.fetch(format!("{}/api/v4/teams/{}/image", self.base, safe_id(team)?), 30)?;
        Ok(r.body_mut().with_config().limit(crate::media::AVATAR.max_bytes).read_to_vec()?)
    }

    /// The server's custom emoji (names and ids): pages of `PER_PAGE` sorted by name, at most `MAX_PAGES`. A page that fails after the first
    /// only ends the list early.
    pub fn custom_emojis(&self) -> R<Vec<crate::custom_emoji::Emoji>> {
        use crate::custom_emoji::{MAX_PAGES, PER_PAGE, parse};
        let mut all = vec![];
        for page in 0..MAX_PAGES {
            let v = match self.call("GET", &format!("/emoji?page={page}&per_page={PER_PAGE}&sort=name"), None) {
                Ok(v) => v,
                // custom emoji switched off on the server (501) or no such endpoint: an empty list, not an error
                Err(e) if page == 0 && (e.to_string().starts_with("501") || e.to_string().starts_with("404")) => return Ok(vec![]),
                Err(e) if page == 0 => return Err(e),
                Err(_) => break,
            };
            all.extend(parse(&v));
            if v.as_array().map_or(0, Vec::len) < PER_PAGE {
                break;
            }
        }
        let mut seen = std::collections::HashSet::new();
        all.retain(|e| seen.insert(e.name.clone()));
        Ok(all)
    }

    /// Add a custom emoji (`POST /emoji`, multipart: the file `image` and the field `emoji` as JSON). `ext` is the picture's kind: the
    /// server reads it from the file name. The caller has checked name, type and size.
    pub fn create_emoji(&self, me: &str, name: &str, ext: &str, bytes: &[u8]) -> R<Value> {
        const EDGE: &str = "matterless-emoji-9b2e6c4f1a7d4e05";
        let emoji = json!({"name": name, "creator_id": safe_id(me)?}).to_string();
        let r = self
            .agent
            .post(format!("{}/api/v4/emoji", self.base))
            .config()
            .timeout_global(Some(Duration::from_secs(120)))
            .http_status_as_error(false)
            .build()
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Content-Type", &format!("multipart/form-data; boundary={EDGE}"))
            .send(&multipart_emoji(EDGE, &emoji, ext, bytes)[..])?;
        Ok(Self::explain(r)?.body_mut().read_json()?)
    }

    pub fn delete_emoji(&self, id: &str) -> R<()> {
        self.call("DELETE", &format!("/emoji/{}", safe_id(id)?), None).map(drop)
    }

    /// The picture of a custom emoji (at most `media::EMOJI.max_bytes`); the caller decodes it with strict limits.
    pub fn emoji_image(&self, id: &str) -> R<Vec<u8>> {
        let mut r = self.fetch(format!("{}/api/v4/emoji/{}/image", self.base, safe_id(id)?), 30)?;
        Ok(r.body_mut().with_config().limit(crate::media::EMOJI.max_bytes).read_to_vec()?)
    }

    /// The server-made preview (a JPEG, at most 1920 px wide) of an attached image; the caller decodes it with strict limits.
    pub fn file_preview(&self, file: &str) -> R<Vec<u8>> {
        let mut r = self.fetch(format!("{}/api/v4/files/{}/preview", self.base, safe_id(file)?), 30)?;
        Ok(r.body_mut().with_config().limit(crate::media::PICTURE.max_bytes).read_to_vec()?)
    }

    /// A picture from a link, fetched BY THE SERVER through its image proxy (the other site never sees us); at most `PICTURE.max_bytes`.
    /// A server with the proxy switched off answers with a redirect: reported as an error, never followed, so the token never leaves this server.
    pub fn proxied_image(&self, url: &str) -> R<Vec<u8>> {
        let variants = crate::embeds::proxy_urls(&self.base, url);
        if variants.is_empty() {
            return Err("not a web address".into());
        }
        let mut last: Option<Box<dyn Error>> = None;
        for u in variants {
            match self.proxied_image_at(&u) {
                Ok(b) => return Ok(b),
                // only this exact complaint is worth another way of writing the same request
                Err(e) if e.to_string().contains("cannot be parsed") => {
                    crate::store::debug(|| "image proxy could not parse the request: trying another way to write it".into()); // (no address: it comes from message text)
                    last = Some(e);
                }
                Err(e) => return Err(e),
            }
        }
        Err(last.unwrap_or_else(|| "the image proxy refused every form of the request".into()))
    }

    fn proxied_image_at(&self, u: &str) -> R<Vec<u8>> {
        // A server whose image proxy is switched off answers with a redirect to the original address: never followed (it would send the
        // sign-in token there, and the other site would see us), reported as its own error so the card can offer a direct load.
        let mut r = self.agent.get(u.to_string()).config().http_status_as_error(false).max_redirects_will_error(false).build().header("Authorization", format!("Bearer {}", self.token)).call()?;
        let status = r.status();
        if status.is_redirection() {
            return Err("the server's image proxy is switched off (it answered with a redirect)".into());
        }
        if status.as_u16() == 429 {
            return Err(RateLimited(retry_after(r.headers())).into());
        }
        if !status.is_success() {
            // the server's own words, if it gave any (a JSON {"message": ...} or a short text)
            let body = r.body_mut().with_config().limit(4096).read_to_string().unwrap_or_default();
            let said = serde_json::from_str::<Value>(&body).ok().and_then(|v| v["message"].as_str().map(String::from)).unwrap_or_else(|| body.trim().chars().take(160).collect());
            return Err(crate::clean_to(&format!("the server's image proxy answered {status}{}", if said.is_empty() { String::new() } else { format!(": {said}") }), ERR_MAX).into());
        }
        Ok(r.body_mut().with_config().limit(crate::media::PICTURE.max_bytes).read_to_vec()?)
    }

    /// The same sign-in on connections of its own, which `cancel` ends. What was read then may be cut short without an error: ask `is_on`.
    pub fn until(&self, cancel: &Cancel) -> Client {
        let c = Client { agent: agent(&self.base, self.refused.clone(), Some(CONNECT)), ..self.clone() };
        *cancel.agent.lock().unwrap_or_else(PoisonError::into_inner) = Some(c.agent.clone());
        if cancel.is_on() {
            cancel.cancel(); // it came before there was anything to end
        }
        c
    }

    /// The whole file, at most `max` bytes (a longer one is an error, never a truncated success).
    pub fn file_bytes(&self, file: &str, max: u64) -> R<Vec<u8>> {
        // a big file on a slow link needs more than the usual 30 s
        let mut r = self.fetch(format!("{}/api/v4/files/{}", self.base, safe_id(file)?), 120)?;
        Ok(r.body_mut().with_config().limit(max).read_to_vec()?)
    }

    /// A link to the file that works without signing in (the server must allow public links).
    pub fn public_link(&self, file: &str) -> R<String> {
        let v: Value = self.get(&format!("/files/{}/link", safe_id(file)?))?;
        v["link"].as_str().and_then(crate::preview::safe_link).ok_or_else(|| "the server did not send a usable link".into())
    }

    /// Stream a whole file into `w`, at most `max` bytes (a longer one is an error, never a truncated success); returns the bytes written.
    pub fn download_to(&self, file: &str, max: u64, w: &mut impl std::io::Write) -> R<u64> {
        self.download_seen(file, max, w, &Progress::default())
    }

    /// `download_to` that can be watched.
    pub fn download_seen(&self, file: &str, max: u64, w: &mut impl std::io::Write, seen: &Progress) -> R<u64> {
        let mut r = self.fetch(format!("{}/api/v4/files/{}", self.base, safe_id(file)?), download_secs(max))?;
        let total = r.body().content_length().unwrap_or(0);
        if total > max {
            return Err(format!("the file is larger than {} MB", max >> 20).into());
        }
        seen.total.store(total, Ordering::Relaxed);
        Ok(std::io::copy(&mut r.body_mut().with_config().limit(max).reader(), &mut Counted(w, &seen.done))?)
    }

    /// `get_value` for an answer that may be larger than ureq's 10 MB default; one over `max` bytes is an error that says so.
    /// With a `body` it is a POST, and the server may take a while (a search through its log stops after 20 s on each node).
    pub fn large(&self, path: &str, body: Option<Value>, max: u64) -> R<Value> {
        let (url, auth, wait) = (format!("{}/api/v4{path}", self.base), format!("Bearer {}", self.token), Some(Duration::from_secs(60)));
        let r = match body {
            Some(b) => self.agent.post(url).config().http_status_as_error(false).timeout_global(wait).build().header("Authorization", auth).send_json(b)?,
            None => self.agent.get(url).config().http_status_as_error(false).timeout_global(wait).build().header("Authorization", auth).call()?,
        };
        Self::explain(r)?.body_mut().with_config().limit(max).read_json().map_err(|e| format!("could not read the answer (the most read is {} MB): {e}", max >> 20).into())
    }

    /// Stream an admin download (`/logs/download`, `/system/support_packet`) into `w`, at most `max` bytes, with the server's reason on refusal.
    pub fn download_admin(&self, path: &str, max: u64, w: &mut impl std::io::Write) -> R<u64> {
        // the server builds a support packet before it answers: give it time
        let r = self.agent.get(format!("{}/api/v4{path}", self.base)).config().http_status_as_error(false).timeout_global(Some(Duration::from_secs(900))).build().header("Authorization", format!("Bearer {}", self.token)).call()?;
        let mut r = Self::explain(r)?;
        Ok(std::io::copy(&mut r.body_mut().with_config().limit(max).reader(), w)?)
    }

    /// One page of the files of a channel (newest first), from the team's file search.
    pub fn channel_files(&self, team: &str, channel: &str, channel_name: &str, page: u32) -> R<crate::files::Page> {
        let v: Value = self.post(&format!("/teams/{}/files/search", safe_id(team)?), crate::files::search_body(safe_id(channel)?, channel_name, page))?;
        Ok(crate::files::parse_page(&v, channel))
    }

    /// Turn a non-2xx answer into an error carrying the server's own explanation ("edit time limit exceeded", "no permission"...).
    fn explain(mut r: ureq::http::Response<ureq::Body>) -> R<ureq::http::Response<ureq::Body>> {
        if r.status().is_success() {
            return Ok(r);
        }
        if r.status().as_u16() == 429 {
            return Err(RateLimited(retry_after(r.headers())).into()); // the body is just "limit exceeded"
        }
        let v: Value = r.body_mut().read_json().unwrap_or_default();
        let text = crate::clean_to(&format!("{}: {}", r.status(), v["message"].as_str().unwrap_or("the server refused the request")), ERR_MAX); // the server's words: one clean line
        Err(Refusal { id: crate::clean_to(v["id"].as_str().unwrap_or(""), 200), text }.into())
    }

    /// Change the text of one of my posts.
    pub fn edit_post(&self, id: &str, message: &str) -> R<Post> {
        let r = self.agent.put(format!("{}/api/v4/posts/{}/patch", self.base, safe_id(id)?)).config().http_status_as_error(false).build().header("Authorization", format!("Bearer {}", self.token)).send_json(json!({"message": message}))?;
        Ok(Self::explain(r)?.body_mut().read_json()?)
    }

    pub fn delete_post(&self, id: &str) -> R<()> {
        let r = self.agent.delete(format!("{}/api/v4/posts/{}", self.base, safe_id(id)?)).config().http_status_as_error(false).build().header("Authorization", format!("Bearer {}", self.token)).call()?;
        Self::explain(r)?;
        Ok(())
    }

    /// Add my reaction `emoji` to a post.
    pub fn add_reaction(&self, user: &str, post: &str, emoji: &str) -> R<()> {
        if !valid_emoji_name(emoji) {
            return Err(format!("unsupported emoji name {emoji:?}").into());
        }
        let r = self.agent.post(format!("{}/api/v4/reactions", self.base)).config().http_status_as_error(false).build().header("Authorization", format!("Bearer {}", self.token)).send_json(json!({"user_id": safe_id(user)?, "post_id": safe_id(post)?, "emoji_name": emoji}))?;
        Self::explain(r)?;
        Ok(())
    }

    pub fn remove_reaction(&self, user: &str, post: &str, emoji: &str) -> R<()> {
        if !valid_emoji_name(emoji) {
            return Err(format!("unsupported emoji name {emoji:?}").into());
        }
        let r = self.agent.delete(format!("{}/api/v4{}", self.base, reaction_path(user, post, emoji)?)).config().http_status_as_error(false).build().header("Authorization", format!("Bearer {}", self.token)).call()?;
        Self::explain(r)?;
        Ok(())
    }

    /// Send a request that has (`Some`) or has no JSON body and return the JSON answer; a refusal carries the server's own reason.
    fn call(&self, method: &str, path: &str, body: Option<Value>) -> R<Value> {
        let url = format!("{}/api/v4{path}", self.base);
        let auth = format!("Bearer {}", self.token);
        let a = &self.agent;
        let r = match verb(method) {
            "POST" => a.post(url).config().http_status_as_error(false).build().header("Authorization", auth).send_json(body.unwrap_or_else(|| json!({})))?,
            "PUT" => a.put(url).config().http_status_as_error(false).build().header("Authorization", auth).send_json(body.unwrap_or_else(|| json!({})))?,
            "PATCH" => a.patch(url).config().http_status_as_error(false).build().header("Authorization", auth).send_json(body.unwrap_or_else(|| json!({})))?,
            "DELETE" => a.delete(url).config().http_status_as_error(false).build().header("Authorization", auth).call()?,
            _ => a.get(url).config().http_status_as_error(false).build().header("Authorization", auth).call()?,
        };
        Ok(Self::explain(r)?.body_mut().read_json().unwrap_or_default())
    }

    /// One page (`BROWSE_PAGE` channels, by display name, from page 0) of the public channels of a team, joined or not; or, for a
    /// non-empty `term`, the server's search (it has no paging: the caller caps what it keeps).
    pub fn browse_channels(&self, team: &str, term: &str, page: u32) -> R<Vec<Channel>> {
        let team = safe_id(team)?;
        let v = if term.is_empty() { self.call("GET", &format!("/teams/{team}/channels?page={page}&per_page={BROWSE_PAGE}"), None)? } else { self.call("POST", &format!("/teams/{team}/channels/search"), Some(json!({"term": term})))? };
        Ok(serde_json::from_value(v)?)
    }

    /// Member counts of many channels in one request (`POST /channels/stats/member_count`).
    pub fn channel_counts(&self, ids: &[String]) -> R<Vec<(String, i64)>> {
        let ids = ids.iter().map(|i| safe_id(i)).collect::<R<Vec<_>>>()?;
        let v = self.call("POST", "/channels/stats/member_count", Some(json!(ids)))?;
        Ok(v.as_object().into_iter().flatten().filter_map(|(k, n)| Some((k.clone(), n.as_i64()?.clamp(0, 1_000_000)))).collect())
    }

    pub fn join_channel(&self, channel: &str) -> R<Channel> {
        let channel = safe_id(channel)?;
        let me = self.me()?;
        self.call("POST", &format!("/channels/{channel}/members"), Some(json!({"user_id": safe_id(&me.id)?})))?;
        self.channel(channel)
    }

    pub fn create_channel(&self, team: &str, name: &str, display_name: &str, purpose: &str, private: bool) -> R<Channel> {
        let body = json!({"team_id": safe_id(team)?, "name": name, "display_name": display_name, "purpose": purpose, "type": if private { "P" } else { "O" }});
        self.channel_of(self.call("POST", "/channels", Some(body))?)
    }

    pub fn leave_channel(&self, channel: &str) -> R<()> {
        let me = self.me()?;
        self.call("DELETE", &format!("/channels/{}/members/{}", safe_id(channel)?, safe_id(&me.id)?), None)?;
        Ok(())
    }

    /// Archive (the server's "delete") a channel for everyone.
    pub fn archive_channel(&self, channel: &str) -> R<()> {
        self.call("DELETE", &format!("/channels/{}", safe_id(channel)?), None)?;
        Ok(())
    }

    /// Open (creating if needed) a group message with 2 to 7 other people.
    pub fn group_channel(&self, others: &[String]) -> R<Channel> {
        let me = self.me()?.id;
        let mut ids: Vec<&str> = vec![safe_id(&me)?];
        for o in others {
            if !ids.contains(&safe_id(o)?) {
                ids.push(o);
            }
        }
        if !(3..=8).contains(&ids.len()) {
            return Err("A group message needs 2 to 7 other people.".into());
        }
        self.channel_of(self.call("POST", "/channels/group", Some(json!(ids)))?)
    }

    /// All my preferences (the list also holds saved posts and favorites); the caller keeps only what it knows.
    pub fn preferences(&self) -> R<Vec<Value>> {
        self.get("/users/me/preferences")
    }

    /// Write some of my preferences of one category (`items` are (name, value)).
    pub fn put_preferences(&self, me: &str, cat: &str, items: &[(&str, &str)]) -> R<()> {
        let me = safe_id(me)?;
        let body: Vec<Value> = items.iter().map(|(n, v)| json!({"user_id": me, "category": cat, "name": n, "value": v})).collect();
        self.call("PUT", "/users/me/preferences", Some(Value::Array(body)))?;
        Ok(())
    }

    /// When they were last active (milliseconds; 0 when the server does not say, or when they chose not to show it: the server tells it
    /// all the same and leaves it to the app).
    pub fn last_activity(&self, id: &str) -> R<i64> {
        let id = safe_id(id)?;
        if !shows_last_active(&self.get_value(&format!("/users/{id}"))?) {
            return Ok(0);
        }
        Ok(self.call("GET", &format!("/users/{id}/status"), None)?["last_activity_at"].as_i64().unwrap_or(0))
    }

    /// One user's full profile (what the server's privacy settings allow me to see).
    pub fn user(&self, id: &str) -> R<Me> {
        Ok(serde_json::from_value(self.call("GET", &format!("/users/{}", safe_id(id)?), None)?)?)
    }

    /// Change my own profile text (`body` has only the fields to change); the server answers with the updated user or its reason.
    pub fn patch_me(&self, body: Value) -> R<Me> {
        Ok(serde_json::from_value(self.call("PUT", "/users/me/patch", Some(body))?)?)
    }

    /// One channel, as the server has it now.
    pub fn channel(&self, id: &str) -> R<Channel> {
        self.channel_of(self.call("GET", &format!("/channels/{}", safe_id(id)?), None)?)
    }

    /// One page of a channel's members (user id, channel admin, guest), and on the first page how many it has in all (else 0, or when the server does not say).
    pub fn channel_members(&self, id: &str, page: usize, per_page: usize) -> R<(Vec<ChannelRole>, i64)> {
        let id = safe_id(id)?;
        let v = self.call("GET", &format!("/channels/{id}/members?page={page}&per_page={per_page}"), None)?;
        let ids = v.as_array().into_iter().flatten().filter_map(|m| m["user_id"].as_str().map(|u| (u.to_string(), m["scheme_admin"] == true, m["scheme_guest"] == true))).collect();
        let stats = (page == 0).then(|| self.call("GET", &format!("/channels/{id}/stats"), None).ok()).flatten();
        let count = stats.and_then(|s| s["member_count"].as_i64()).unwrap_or(0);
        Ok((ids, count))
    }

    /// A channel's member count (0 when the server does not say) and the server's clock from the answer's `Date` header (milliseconds).
    pub fn member_count(&self, id: &str) -> R<(i64, Option<i64>)> {
        let r = self.agent.get(format!("{}/api/v4/channels/{}/stats", self.base, safe_id(id)?)).config().http_status_as_error(false).build().header("Authorization", format!("Bearer {}", self.token)).call()?;
        let mut r = Self::explain(r)?;
        let now = r.headers().get("date").and_then(|d| d.to_str().ok()).and_then(crate::priority::parse_http_date);
        let v: Value = r.body_mut().read_json()?;
        Ok((v["member_count"].as_i64().unwrap_or(0).clamp(0, 1_000_000), now))
    }

    /// Change a channel's header and/or purpose (`body` comes from `details::patch_body`).
    pub fn patch_channel(&self, id: &str, body: Value) -> R<Channel> {
        self.channel_of(self.call("PUT", &format!("/channels/{}/patch", safe_id(id)?), Some(body))?)
    }

    /// Make a channel private (`true`) or public (`false`); the server answers with the changed channel.
    pub fn convert_channel(&self, id: &str, private: bool) -> R<Channel> {
        let body = json!({"privacy": if private { "P" } else { "O" }});
        self.channel_of(self.call("PUT", &format!("/channels/{}/privacy", safe_id(id)?), Some(body))?)
    }

    /// Archived channels of a team that the server shows this user, and why some may be missing (see `all_pages`).
    pub fn archived_channels(&self, team: &str) -> R<(Vec<Channel>, Option<String>)> {
        let team = safe_id(team)?;
        all_pages(|page| self.get(&format!("/teams/{team}/channels/deleted?page={page}&per_page={BROWSE_PAGE}")))
    }

    pub fn restore_channel(&self, id: &str) -> R<Channel> {
        self.channel_of(self.call("POST", &format!("/channels/{}/restore", safe_id(id)?), None)?)
    }

    pub fn add_channel_member(&self, channel: &str, user: &str) -> R<()> {
        self.call("POST", &format!("/channels/{}/members", safe_id(channel)?), Some(json!({"user_id": safe_id(user)?})))?;
        Ok(())
    }

    pub fn remove_channel_member(&self, channel: &str, user: &str) -> R<()> {
        self.call("DELETE", &format!("/channels/{}/members/{}", safe_id(channel)?, safe_id(user)?), None)?;
        Ok(())
    }

    pub fn set_channel_admin(&self, channel: &str, user: &str, admin: bool) -> R<()> {
        let path = format!("/channels/{}/members/{}/schemeRoles", safe_id(channel)?, safe_id(user)?);
        self.call("PUT", &path, Some(json!({"scheme_admin": admin, "scheme_user": true})))?;
        Ok(())
    }

    /// The teams every member of a group message belongs to (where it can become a channel). Guests are refused (403).
    pub fn common_teams(&self, channel: &str) -> R<Value> {
        self.get(&format!("/channels/{}/common_teams", safe_id(channel)?))
    }

    /// Turn a group message into a private channel of `team`.
    pub fn convert_group(&self, id: &str, team: &str, name: &str, display: &str) -> R<Channel> {
        let id = safe_id(id)?;
        let body = json!({"channel_id": id, "team_id": safe_id(team)?, "name": name, "display_name": display});
        self.channel_of(self.call("POST", &format!("/channels/{id}/convert_to_channel"), Some(body))?)
    }

    pub fn users_by_ids(&self, ids: &[String]) -> R<Vec<Me>> {
        self.post("/users/ids", json!(ids))
    }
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
    /// A user object with `props` arrived (`user_updated`): the user's id and custom status.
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
    /// A channel was renamed, edited, converted or restored (`channel_updated`, `channel_converted`, `channel_restored`): refetch the list.
    ChannelChanged,
    /// The bookmarks of this channel changed.
    Bookmarks(String),
    /// My settings for a channel changed (`channel_member_updated`; muted here, by a muted category or on another device): (channel id, user id, muted).
    MemberMuted(String, String, crate::notify::ChannelProps),
    /// Somebody added a custom emoji (`emoji_added`).
    EmojiAdded(crate::custom_emoji::Emoji),
    /// I was added to or removed from a channel, or one was deleted (`user_added`, `user_removed`, `channel_deleted`): refetch the list. Carries the user and the team the event names (`None` when it names none).
    ChannelMember(Option<String>, Option<String>),
    /// A team event (`added_to_team`, `leave_team`, `update_team`, `delete_team`, `restore_team`).
    Team(crate::teams::TeamEvent),
    /// The socket dropped and came back (or came up late): anything sent in between was missed, so refetch.
    Reconnected,
    /// The token was rejected, by the server or by a gateway in front of it. `Retry` follows.
    AuthFailed,
    /// The connection is up and answering.
    Connected,
    /// I read channels, here or on another device (`multiple_channels_viewed`).
    Viewed,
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
enum Refetch {
    No,
    Now,
    /// The previous connection was very short-lived (a flapping server): wait until this one has lasted a while.
    Later,
}

const STABLE: Duration = Duration::from_secs(10);

fn refetch_policy(later: bool, previous_uptime: Duration) -> Refetch {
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
fn next_fails(prev: u32, announced: bool, uptime: Duration) -> u32 {
    if announced && uptime >= STABLE { 1 } else { prev.saturating_add(1) }
}

/// How long a read waits, which is also how often my idle time is looked at (see `away`).
const WS_TICK: Duration = Duration::from_secs(2);

/// The `user_update_active_status` action. `manual` is false, so a status I chose myself is never changed by it.
fn activity_message(seq: u64, active: bool) -> String {
    json!({"seq": seq, "action": "user_update_active_status", "data": {"user_is_active": active, "manual": false}}).to_string()
}

/// A `FAIL` reply that ends the connection: any 401, or a failed authentication (request 1). A refused later request does not.
fn ws_fatal(v: &Value) -> bool {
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
const PREFS_LIVE_MAX: usize = 100;

/// `preferences_changed` and `preferences_deleted` carry a JSON list in `data.preferences`, `preference_changed` one object in `data.preference`
/// (both as strings). Only the sidebar's (favorites too), saved posts, the emoji skin tone and my choice of collapsed reply threads are kept;
/// anything else (or an unreadable value) is ignored.
fn prefs_event(v: &Value) -> Option<WsEvent> {
    let one = v["event"] == "preference_changed";
    let text = v["data"][if one { "preference" } else { "preferences" }].as_str()?;
    let parsed: Value = serde_json::from_str(text).ok()?;
    let items = if one { vec![parsed] } else { parsed.as_array()?.iter().take(PREFS_LIVE_MAX).cloned().collect() };
    let wanted = |p: &Value| match p["category"].as_str() {
        Some("direct_channel_show" | "group_channel_show" | "favorite_channel" | "flagged_post" | "sidebar_settings" | "emoji" | "teams_order") => true,
        Some("display_settings") => p["name"] == "collapsed_reply_threads",
        _ => false,
    };
    let keep: Vec<Value> = items.into_iter().filter(wanted).collect();
    (!keep.is_empty()).then(|| WsEvent::Prefs(keep, v["event"] == "preferences_deleted"))
}

/// `post_edited` / `post_deleted` events: `data.post` is the whole post as a JSON string. Anything else (or an unreadable post) is ignored.
/// The key of a "who is typing" line: the channel, or the channel and thread root. Both, because the sender chooses `parent_id`: it must
/// never show under another channel or that channel's thread.
pub fn typing_scope(channel: &str, root: &str) -> String {
    if root.is_empty() { channel.to_string() } else { format!("{channel}/{root}") }
}

fn post_change_event(v: &Value) -> Option<WsEvent> {
    if matches!(v["event"].as_str(), Some("draft_created" | "draft_updated" | "draft_deleted")) {
        let d = serde_json::from_str::<Value>(v["data"]["draft"].as_str()?).ok()?;
        return ServerDraft::parse(&d).map(|d| WsEvent::Draft(v["event"] == "draft_deleted", Box::new(d)));
    }
    if matches!(v["event"].as_str(), Some("channel_updated" | "channel_converted" | "channel_restored")) {
        return Some(WsEvent::ChannelChanged);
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
        return Some(WsEvent::ChannelMember(key("user_id"), key("team_id")));
    }
    if matches!(v["event"].as_str(), Some("channel_bookmark_created" | "channel_bookmark_updated" | "channel_bookmark_deleted" | "channel_bookmark_sorted")) {
        let channel = v["broadcast"]["channel_id"].as_str().filter(|c| safe_id(c).is_ok())?;
        return Some(WsEvent::Bookmarks(channel.to_string()));
    }
    if v["event"] == "channel_deleted" {
        return Some(WsEvent::ChannelChanged);
    }
    if v["event"] == "multiple_channels_viewed" {
        return Some(WsEvent::Viewed);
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
        // only a user object that carries `props` says anything about the custom status (a trimmed one must not clear it)
        let u = v["data"]["user"].as_object()?;
        let (id, props) = (u.get("id")?.as_str()?, u.get("props")?);
        return (safe_id(id).is_ok() && props.is_object()).then(|| {
            let mine = u.get("notify_props").and_then(Value::as_object).is_some_and(|p| !p.is_empty());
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
fn ws_config() -> tungstenite::protocol::WebSocketConfig {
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

/// Exactly `left` bytes of a file that may change while it is sent: growth is cut off, and an early end is an error (not a short body
/// the server waits on). Other changes are caught by the caller (`attach::stamp`).
struct Exactly<R> {
    from: R,
    left: u64,
}

impl<R: std::io::Read> std::io::Read for Exactly<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let max = self.left.min(buf.len() as u64) as usize;
        let n = self.from.read(&mut buf[..max])?;
        if n == 0 && max > 0 {
            return Err(std::io::Error::other("the file changed while it was uploading"));
        }
        self.left -= n as u64;
        Ok(n)
    }
}

/// What goes before and after the picture in a `multipart/form-data` body with one file field, `image`.
fn around_image(edge: &str) -> (String, String) {
    (format!("--{edge}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"picture\"\r\nContent-Type: application/octet-stream\r\n\r\n"), format!("\r\n--{edge}--\r\n"))
}

/// The body of `POST /emoji`.
fn multipart_emoji(edge: &str, emoji: &str, ext: &str, bytes: &[u8]) -> Vec<u8> {
    let head = format!("--{edge}\r\nContent-Disposition: form-data; name=\"emoji\"\r\n\r\n{emoji}\r\n--{edge}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"emoji.{ext}\"\r\nContent-Type: application/octet-stream\r\n\r\n");
    [head.as_bytes(), bytes, format!("\r\n--{edge}--\r\n").as_bytes()].concat()
}

/// The people of one list of the server's `@` answer: at most 20, entries that do not parse and deactivated accounts are left out.
fn parse_people(v: &Value, key: &str) -> Vec<Me> {
    v.get(key).and_then(Value::as_array).map(|a| a.iter().filter_map(|u| serde_json::from_value::<Me>(u.clone()).ok()).filter(|u| u.delete_at == 0).take(20).collect()).unwrap_or_default()
}

/// The channels of the server's `~` answer. The server only lists what I may see (public channels, and private ones I am in; see spec 057);
/// still only public and private channels that are not archived are taken, at most 20.
fn parse_completable_channels(v: &Value) -> Vec<Channel> {
    v.as_array().map(|a| a.iter().filter_map(|c| serde_json::from_value::<Channel>(c.clone()).ok()).filter(|c| matches!(c.kind.as_str(), "O" | "P") && c.delete_at == 0).take(20).collect()).unwrap_or_default()
}

/// The scheduled list is an object; anything else is a cut-off or foreign answer (`call` makes it `Null`), not "nothing scheduled".
fn listing(v: Value) -> R<Value> {
    if v.is_object() { Ok(v) } else { Err("unexpected answer".into()) }
}

#[cfg(test)]
mod tls_test;

#[cfg(test)]
pub(crate) mod tests {
    #[test]
    fn an_unreadable_scheduled_list_is_an_error() {
        use super::{listing, Value};
        assert!(listing(Value::Null).is_err() && listing(serde_json::json!([])).is_err());
        assert!(listing(serde_json::json!({})).is_ok());
    }

    #[test]
    fn the_picture_is_sent_as_the_image_field() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut c = l.accept().unwrap().0;
            let (mut got, mut buf) = (Vec::new(), [0u8; 65536]);
            while !got.ends_with(b"42f6--\r\n") {
                let n = c.read(&mut buf).unwrap();
                assert!(n > 0);
                got.extend_from_slice(&buf[..n]);
            }
            c.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 2\r\n\r\n{}").unwrap();
            got
        });
        super::Client::from_token(&url, "t").unwrap().set_picture("me", &[7u8; 100_000]).unwrap();
        let got = server.join().unwrap();
        let at = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let (head, body) = (String::from_utf8_lossy(&got[..at]).to_ascii_lowercase(), &got[at..]);
        assert!(head.contains(&format!("content-length: {}\r\n", body.len())) && !head.contains("chunked"), "{head}");
        let (before, after) = super::around_image("matterless-picture-3f9c1d7a5b8e42f6");
        assert_eq!(body, [before.as_bytes(), &[7; 100_000], after.as_bytes()].concat());
        assert_eq!(super::around_image("E"), ("--E\r\nContent-Disposition: form-data; name=\"image\"; filename=\"picture\"\r\nContent-Type: application/octet-stream\r\n\r\n".into(), "\r\n--E--\r\n".into()));
    }

    #[test]
    fn the_activity_report_is_never_manual() {
        let v: serde_json::Value = serde_json::from_str(&super::activity_message(2, false)).unwrap();
        assert_eq!(v, serde_json::json!({"seq": 2, "action": "user_update_active_status", "data": {"user_is_active": false, "manual": false}}));
        assert!(super::activity_message(3, true).contains(r#""user_is_active":true"#));
    }

    #[test]
    fn only_a_lost_session_or_a_failed_sign_in_ends_the_connection() {
        let fatal = |s: &str| super::ws_fatal(&serde_json::from_str(s).unwrap());
        assert!(fatal(r#"{"status":"FAIL","seq_reply":1,"error":{"status_code":500}}"#));
        assert!(fatal(r#"{"status":"FAIL","error":{}}"#));
        assert!(fatal(r#"{"status":"FAIL","seq_reply":5,"error":{"status_code":401}}"#));
        assert!(!fatal(r#"{"status":"FAIL","seq_reply":5,"error":{"status_code":400}}"#));
        assert!(!fatal(r#"{"status":"OK","seq_reply":1}"#));
    }

    #[test]
    fn a_post_or_put_without_a_body_is_still_a_post_or_put() {
        for (method, want) in [("POST", "POST"), ("PUT", "PUT"), ("DELETE", "DELETE"), ("GET", "GET"), ("PATCH", "PATCH"), ("HEAD", "GET")] {
            assert_eq!(super::verb(method), want);
        }
    }

    fn post(i: usize) -> super::Post {
        serde_json::from_value(serde_json::json!({"id": format!("p{i}"), "create_at": i, "user_id": "u", "channel_id": "c", "message": ""})).unwrap()
    }

    /// A thread of `n` posts (0 is the root) as a well-behaved server pages it; `repeat_cursor` makes each page start with the cursor post.
    fn fake(n: usize, repeat_cursor: bool) -> impl FnMut(Option<(&str, i64)>) -> super::R<Vec<super::Post>> {
        move |from| {
            let start = from.map_or(0, |(_, at)| at as usize + usize::from(!repeat_cursor));
            Ok((start..n.min(start + super::THREAD_PAGE)).map(post).collect())
        }
    }

    fn ids(f: &super::ThreadFetch) -> Vec<&str> {
        f.posts.iter().map(|p| p.id.as_str()).collect()
    }

    #[test]
    fn a_long_thread_keeps_its_root_and_the_newest_replies() {
        let mut v: Vec<_> = (0..10).map(post).collect();
        assert!(!super::keep_newest(&mut v, 10), "exactly at the cap: nothing dropped");
        assert!(super::keep_newest(&mut v, 4));
        assert_eq!(v.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["p0", "p7", "p8", "p9"]);
    }

    #[test]
    fn a_short_thread_is_read_whole() {
        for repeat in [false, true] {
            let f = super::page_thread(1000, 50, fake(450, repeat)).unwrap();
            assert_eq!((f.posts.len(), f.cut, f.newest_missing), (450, false, false), "repeat_cursor {repeat}");
        }
    }

    #[test]
    fn a_server_that_ignores_the_paging_parameters_gives_the_thread_once() {
        let mut calls = 0;
        let f = super::page_thread(1000, 50, |_| {
            calls += 1;
            Ok((0..450).map(post).collect())
        })
        .unwrap();
        assert_eq!((f.posts.len(), calls, f.cut, f.newest_missing), (450, 2, false, false), "the second page adds nothing new and ends it");
    }

    #[test]
    fn a_page_of_only_known_posts_ends_the_read_even_when_full() {
        let f = super::page_thread(1000, 50, |_| Ok((0..super::THREAD_PAGE).map(post).collect())).unwrap();
        assert_eq!((f.posts.len(), f.newest_missing), (super::THREAD_PAGE, false));
    }

    #[test]
    fn a_thread_over_the_cap_drops_the_oldest_replies() {
        let f = super::page_thread(300, 50, fake(1000, false)).unwrap();
        assert!(f.cut && !f.newest_missing);
        assert_eq!(f.posts.len(), 300);
        assert_eq!((f.posts[0].id.as_str(), f.posts[1].id.as_str(), f.posts[299].id.as_str()), ("p0", "p701", "p999"));
    }

    #[test]
    fn a_huge_thread_stops_at_the_page_limit_and_says_the_newest_are_missing() {
        let f = super::page_thread(1000, 50, fake(12_000, true)).unwrap();
        assert!(f.newest_missing && f.cut);
        assert_eq!(f.posts.len(), 1000);
        assert_eq!(ids(&f)[0], "p0");
        let last = f.posts.last().unwrap().create_at as usize;
        assert!((9_900..12_000).contains(&last), "{last}");
    }

    #[test]
    fn a_paged_list_ends_keeps_what_it_read_and_says_what_is_missing() {
        use super::*;
        let rows = |from: usize, n: usize| (from..from + n).map(|i| serde_json::from_value(json!({"id": format!("c{i}"), "type": "O", "display_name": "", "name": ""})).unwrap()).collect::<Vec<Channel>>();
        let run = |answer: &dyn Fn(usize) -> R<Vec<Channel>>| {
            let mut asked = 0;
            let r = all_pages(|n| { asked += 1; answer(n) });
            (asked, r.map(|(l, note)| (l.len(), note.unwrap_or_default())).map_err(|e| e.to_string()))
        };
        assert_eq!(run(&|n| Ok(rows(n * BROWSE_PAGE, if n == 0 { BROWSE_PAGE } else { 1 }))), (2, Ok((BROWSE_PAGE + 1, String::new()))));
        assert_eq!(run(&|_| Ok(rows(0, BROWSE_PAGE))), (2, Ok((BROWSE_PAGE, String::new()))), "the same page again");
        assert_eq!(run(&|n| if n == 0 { Ok(rows(0, BROWSE_PAGE)) } else { Err("500".into()) }), (2, Ok((BROWSE_PAGE, "Some archived channels are missing: 500".into()))));
        assert_eq!(run(&|_| Err("403".into())), (1, Err("403".into())));
        assert_eq!(run(&|n| Ok(rows(n * BROWSE_PAGE, BROWSE_PAGE))), (25, Ok((BROWSE_MAX, "Only the first 5000 archived channels are listed.".into()))));
    }

    #[test]
    fn someone_who_hides_their_last_activity_is_left_alone() {
        use serde_json::json;
        for (props, shown) in [(json!({"show_last_active": "false"}), false), (json!({"show_last_active": false}), false), (json!({"show_last_active": "true"}), true), (json!({}), true), (json!(null), true)] {
            assert_eq!(crate::api::shows_last_active(&json!({"props": props})), shown, "{props}");
        }
    }

    #[test]
    fn completion_answers_drop_archived_channels_deactivated_people_and_other_kinds() {
        let v = serde_json::json!([
            {"id": "a", "display_name": "A", "name": "a", "type": "O"},
            {"id": "b", "display_name": "B", "name": "b", "type": "P"},
            {"id": "c", "display_name": "C", "name": "c", "type": "O", "delete_at": 5},
            {"id": "d", "display_name": "D", "name": "d", "type": "D"},
            {"id": "e", "display_name": "E", "name": "e", "type": "G"},
            "junk"
        ]);
        let names: Vec<String> = super::parse_completable_channels(&v).into_iter().map(|c| c.name).collect();
        assert_eq!(names, ["a", "b"]);
        let people = serde_json::json!({"users": [{"id": "1", "username": "al"}, {"id": "2", "username": "gone", "delete_at": 9}], "out_of_channel": [{"id": "3", "username": "bo", "delete_at": 0}]});
        assert_eq!(super::parse_people(&people, "users").len(), 1);
        assert_eq!(super::parse_people(&people, "out_of_channel").len(), 1);
        assert!(super::parse_people(&people, "missing").is_empty());
    }

    #[test]
    fn the_websocket_refuses_big_messages_and_frames() {
        let c = super::ws_config();
        assert_eq!((c.max_message_size, c.max_frame_size), (Some(4 << 20), Some(1 << 20)));
    }

    #[test]
    fn the_failure_count_restarts_only_after_a_stable_link() {
        use std::time::Duration;
        assert_eq!(super::next_fails(0, false, Duration::ZERO), 1);
        assert_eq!(super::next_fails(2, false, Duration::from_secs(99)), 3);
        assert_eq!(super::next_fails(5, true, Duration::from_secs(60)), 1);
        assert_eq!(super::next_fails(5, true, Duration::from_secs(1)), 6); // flapping: keeps counting
        assert_eq!(super::next_fails(u32::MAX, false, Duration::ZERO), u32::MAX);
    }

    #[test]
    fn thread_urls_check_their_ids() {
        assert_eq!(super::threads_url("t1", "", false).unwrap(), "/users/me/teams/t1/threads?per_page=25&extended=true&unread=false");
        assert!(super::threads_url("t1", "", true).unwrap().ends_with("&unread=true"));
        assert!(super::threads_url("t1", "p9", false).unwrap().ends_with("&before=p9"));
        assert!(super::threads_url("../x", "", false).is_err() && super::threads_url("t1", "a&b", false).is_err());
        assert_eq!(super::thread_path("t1", "r1", "/following").unwrap(), "/users/me/teams/t1/threads/r1/following");
        assert!(super::thread_path("t1", "r/1", "").is_err());
    }

    #[test]
    fn channel_events_ask_for_a_refetch() {
        for e in ["channel_updated", "channel_converted", "channel_restored", "channel_deleted"] {
            let v = serde_json::from_str::<super::Value>(&format!(r#"{{"event":"{e}","data":{{}}}}"#)).unwrap();
            assert!(matches!(super::post_change_event(&v), Some(super::WsEvent::ChannelChanged)), "{e}");
        }
    }

    #[test]
    fn membership_events_name_their_user() {
        let ev = |e: &str, d: &str| serde_json::from_str::<super::Value>(&format!(r#"{{"event":"{e}","data":{d}}}"#)).unwrap();
        assert!(matches!(super::post_change_event(&ev("user_added", r#"{"user_id":"u1"}"#)), Some(super::WsEvent::ChannelMember(Some(u), None)) if u == "u1"));
        assert!(matches!(super::post_change_event(&ev("user_added", r#"{"user_id":"u1","team_id":"t1"}"#)), Some(super::WsEvent::ChannelMember(_, Some(t))) if t == "t1"));
        // to the removed user: channel_id and remover_id, no user_id; the channel-scoped copy names the user
        assert!(matches!(super::post_change_event(&ev("user_removed", r#"{"channel_id":"c","remover_id":"r"}"#)), Some(super::WsEvent::ChannelMember(None, None))));
        assert!(matches!(super::post_change_event(&ev("user_removed", r#"{"user_id":"u2","remover_id":"r"}"#)), Some(super::WsEvent::ChannelMember(Some(u), None)) if u == "u2"));
    }

    #[test]
    fn root_counts_replace_the_plain_ones_where_the_server_sends_them() {
        let mut v = serde_json::json!({"total_msg_count": 9, "total_msg_count_root": 4, "msg_count": 7, "msg_count_root": 3, "mention_count": 2, "mention_count_root": 0, "last_viewed_at": 5});
        super::rooted(&mut v);
        assert_eq!(v, serde_json::json!({"total_msg_count": 4, "total_msg_count_root": 4, "msg_count": 3, "msg_count_root": 3, "mention_count": 0, "mention_count_root": 0, "last_viewed_at": 5}));
        let mut old = serde_json::json!({"msg_count": 7});
        super::rooted(&mut old);
        super::rooted(&mut serde_json::json!("junk"));
        assert_eq!(old, serde_json::json!({"msg_count": 7}));
    }

    #[test]
    fn a_user_reads_leniently() {
        let u: super::Me = serde_json::from_str(r#"{"id":"a","username":"b"}"#).unwrap();
        assert_eq!((u.first_name.as_str(), u.email.as_str()), ("", ""));
        let u: super::Me = serde_json::from_str(r#"{"id":"a","username":"b","first_name":null,"position":7,"nickname":"Nick","email":"x@y.z","roles":"system_user"}"#).unwrap();
        assert_eq!((u.first_name.as_str(), u.position.as_str(), u.nickname.as_str(), u.email.as_str()), ("", "", "Nick", "x@y.z"));
        let long = format!(r#"{{"id":"a","username":"b","position":"{}"}}"#, "p".repeat(5000));
        assert_eq!(serde_json::from_str::<super::Me>(&long).unwrap().position.chars().count(), 300);
    }

    #[test]
    fn a_plain_http_server_is_never_reached_through_a_proxy() {
        let env = || ureq::Proxy::new("http://proxy.example.com:3128").ok();
        for local in ["localhost:8065", "127.0.0.1:8065", "[::1]:8065"] {
            let base = super::normalize(&format!("HTTP://{local}")).unwrap();
            assert!(super::proxy_for(&base, env()).is_none(), "{base}");
        }
        assert!(super::proxy_for("https://chat.example.com", env()).is_some());
        // and the agents that sign in are built that way (whatever the environment says)
        assert!(super::Client::from_token("http://localhost:8065", "t").unwrap().agent.config().proxy().is_none());
    }

    #[test]
    fn both_connections_can_build_their_certificate_verifier() {
        assert!(super::ws_tls().is_ok());
        // ureq builds its own on the first https request: get as far as an answer that is not TLS
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("https://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            let mut c = l.accept().unwrap().0;
            // the whole hello (one record) first: closing with some of it unread resets the connection on Windows, losing the answer
            let mut head = [0; 5];
            c.read_exact(&mut head).unwrap();
            c.read_exact(&mut vec![0; u16::from_be_bytes([head[3], head[4]]).into()]).unwrap();
            c.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").unwrap();
        });
        let e = super::agent(&url, Default::default(), None).get(&url).call().unwrap_err().to_string();
        assert!(e.contains("InvalidContentType"), "{e}");
    }

    /// Needs the internet. Run with `cargo test -- --ignored`.
    /// A good certificate is accepted; self-signed, expired, wrong-host and untrusted-root ones are refused *because of the certificate*
    /// (not because the host was unreachable), over both HTTP (ureq) and the WebSocket's rustls config.
    #[test]
    #[ignore]
    fn certificates_are_verified_against_the_os_store() {
        use std::io::{Read, Write};
        let handshake = |host: &str| -> Result<(), String> {
            let cfg = super::ws_tls().map_err(|e| e.to_string())?;
            let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|e| e.to_string())?;
            let mut conn = rustls::ClientConnection::new(cfg, name).map_err(|e| e.to_string())?;
            let mut tcp = std::net::TcpStream::connect((host, 443)).map_err(|e| format!("connect: {e}"))?;
            tcp.set_read_timeout(Some(std::time::Duration::from_secs(15))).ok();
            let mut tls = rustls::Stream::new(&mut conn, &mut tcp);
            tls.write_all(format!("HEAD / HTTP/1.0\r\nHost: {host}\r\n\r\n").as_bytes()).map_err(|e| e.to_string())?;
            let mut buf = [0u8; 16];
            tls.read(&mut buf).map_err(|e| e.to_string())?;
            Ok(())
        };
        assert_eq!(handshake("github.com"), Ok(()), "the network must work for this test to mean anything");
        for bad in ["self-signed.badssl.com", "expired.badssl.com", "wrong.host.badssl.com", "untrusted-root.badssl.com"] {
            let e = handshake(bad).expect_err(bad);
            assert!(e.contains("invalid peer certificate"), "{bad}: expected a certificate error, got: {e}");
            let e = super::agent("https://github.com", Default::default(), None).get(format!("https://{bad}")).call().expect_err(bad).to_string();
            assert!(e.contains("invalid peer certificate"), "{bad} over ureq: expected a certificate error, got: {e}");
        }
        assert!(super::agent("https://github.com", Default::default(), None).get("https://github.com").call().is_ok());
    }

    #[test]
    fn retry_after_is_read_and_bounded() {
        let wait = |pairs: &[(&'static str, &str)]| {
            let h = pairs.iter().map(|(k, v)| (ureq::http::HeaderName::from_static(k), v.parse().unwrap())).collect();
            super::retry_after(&h).as_secs()
        };
        assert_eq!(wait(&[("retry-after", "7")]), 7);
        assert_eq!(wait(&[("x-ratelimit-reset", "3")]), 3);
        assert_eq!(wait(&[("retry-after", "Wed, 21 Oct 2026 07:28:09 GMT"), ("date", "Wed, 21 Oct 2026 07:28:00 GMT")]), 9);
        for (hostile, want) in [("18446744073709551615", super::RETRY_AFTER_MAX), ("0", 1), ("-3", 5), ("soon", 5)] {
            assert_eq!(wait(&[("retry-after", hostile)]), want, "{hostile}");
        }
        assert_eq!(wait(&[]), 5);
    }

    #[test]
    fn a_429_is_typed_and_a_post_is_sent_once() {
        let base = serve(b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 2\r\nContent-Length: 14\r\nConnection: close\r\n\r\nlimit exceeded".to_vec());
        let c = super::Client::from_token(&base, "t").unwrap();
        let e = c.send("abc", "", "hi", &[], &Default::default(), "p").expect_err("refused");
        assert_eq!(e.downcast_ref::<super::RateLimited>().map(|l| l.0.as_secs()), Some(2), "{e}");
        assert!(!super::is_client_error(e.as_ref()) && !super::is_unauthorized(e.as_ref()));
    }

    #[test]
    fn reconnect_waits_grow_and_stay_bounded() {
        let secs = |fails, random| super::backoff(fails, random).as_millis() / 1000;
        assert_eq!([1, 2, 3, 4, 5, 6, u32::MAX].map(|n| secs(n, 0)), [3, 6, 12, 24, 48, 60, 60]);
        assert!(super::backoff(u32::MAX, u32::MAX) < std::time::Duration::from_secs(90));
        assert_ne!(super::backoff(2, 1), super::backoff(2, 2000));
    }

    #[test]
    fn a_stopped_pause_returns_at_once() {
        assert!(!super::pause(std::time::Duration::from_secs(60), || true));
    }

    #[test]
    fn ids_are_checked_before_they_reach_a_url() {
        assert!(super::safe_id("4sx8n3kqbfgx7dhz9yk8wm5eyr").is_ok());
        for bad in ["", "a/b", "a?b=1", "a b", "../x", "a#b"] {
            assert!(super::safe_id(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn empty_and_unordered_post_lists_parse() {
        assert!(super::oldest_first(r#"{"order":[],"posts":{}}"#).unwrap().is_empty()); // start of history
        let body = r#"{"order":[],"posts":{"b":{"id":"b","user_id":"u","channel_id":"c","message":"2","create_at":2},"a":{"id":"a","user_id":"u","channel_id":"c","message":"1","create_at":1}}}"#;
        let ids: Vec<String> = super::oldest_first(body).unwrap().into_iter().map(|p| p.id).collect();
        assert_eq!(ids, ["a", "b"]);
    }

    #[test]
    fn broken_attachment_metadata_never_fails_the_page() {
        let body = r#"{"order":["a"],"posts":{"a":{"id":"a","user_id":"u","channel_id":"c","message":"m","create_at":1,
            "metadata":{"files":[{"id":"f1","name":"x.png","size":5,"mime_type":"image/png","width":10,"height":20,"has_preview_image":true},
                                 {"id":7,"name":null}, "nonsense", {"id":"f2","width":"wide"}]}}}}"#;
        let p = super::oldest_first(body).unwrap();
        assert_eq!(p[0].metadata.files.len(), 1); // only the well-formed entry survives
        assert_eq!(p[0].metadata.files[0].id, "f1");
        for weird in [r#""metadata":null"#, r#""metadata":"x""#, r#""metadata":{"files":"no"}"#, r#""metadata":{"files":null}"#] {
            let body = format!(r#"{{"order":["a"],"posts":{{"a":{{"id":"a","user_id":"u","channel_id":"c","message":"m",{weird}}}}}}}"#);
            assert!(super::oldest_first(&body).unwrap()[0].metadata.files.is_empty(), "{weird}");
        }
    }

    #[test]
    fn acknowledgement_and_burn_events_are_read_and_junk_is_ignored() {
        let ev = |name: &str, data: &str| serde_json::from_str::<serde_json::Value>(&format!(r#"{{"event":"{name}","data":{data}}}"#)).unwrap();
        let id = "abcdefghijklmnopqrstuvwxyz";
        let data = format!(r#"{{"acknowledgement":"{{\"user_id\":\"{id}\",\"post_id\":\"{id}\",\"acknowledged_at\":5}}"}}"#);
        assert!(matches!(super::post_change_event(&ev("post_acknowledgement_added", &data)), Some(super::WsEvent::Ack(true, _))));
        assert!(matches!(super::post_change_event(&ev("post_acknowledgement_removed", &data)), Some(super::WsEvent::Ack(false, _))));
        assert!(super::post_change_event(&ev("post_acknowledgement_added", r#"{"acknowledgement":"{\"user_id\":\"../x\",\"post_id\":\"p\"}"}"#)).is_none());
        assert!(matches!(super::post_change_event(&ev("post_burned", &format!(r#"{{"post_id":"{id}"}}"#))), Some(super::WsEvent::PostDeleted(p, r)) if p == id && r.is_empty()));
        assert!(super::post_change_event(&ev("post_burned", r#"{"post_id":"../x"}"#)).is_none());
        // the author hears who opened the post; the reader's own copy of the event (no recipients) and odd values are ignored
        let post = format!(r#"{{"post":"{{\"id\":\"{id}\"}}","recipients":["{id}","../x",7]}}"#);
        assert!(matches!(super::post_change_event(&ev("post_revealed", &post)), Some(super::WsEvent::BurnRead(p, who)) if p == id && who == [id.to_string()]));
        assert!(super::post_change_event(&ev("post_revealed", &format!(r#"{{"post":"{{\"id\":\"{id}\"}}"}}"#))).is_none());
        assert!(matches!(super::post_change_event(&ev("burn_on_read_all_revealed", &format!(r#"{{"post_id":"{id}","sender_expire_at":9223372036854775807}}"#))), Some(super::WsEvent::BurnAllRead(p, at)) if p == id && at == 4_102_444_800_000));
        assert!(super::post_change_event(&ev("burn_on_read_all_revealed", &format!(r#"{{"post_id":"{id}"}}"#))).is_none());
    }

    #[test]
    fn live_preference_events_keep_only_the_sidebar_ones_and_are_bounded() {
        let ev = |name: &str, key: &str, text: String| serde_json::json!({"event": name, "data": {key: text}});
        let list = r#"[{"category":"direct_channel_show","name":"u1","value":"false"},{"category":"theme","name":"","value":"x"}]"#;
        match super::post_change_event(&ev("preferences_changed", "preferences", list.into())) {
            Some(super::WsEvent::Prefs(l, false)) => assert_eq!(l.len(), 1),
            _ => panic!("changed"),
        }
        assert!(matches!(super::post_change_event(&ev("preferences_deleted", "preferences", list.into())), Some(super::WsEvent::Prefs(_, true))));
        let tone = r#"{"category":"emoji","name":"emoji_skintone","value":"1F3FB"}"#;
        assert!(matches!(super::post_change_event(&ev("preference_changed", "preference", tone.into())), Some(super::WsEvent::Prefs(l, false)) if l.len() == 1));
        let one = r#"{"category":"sidebar_settings","name":"limit_visible_dms_gms","value":"40"}"#;
        assert!(matches!(super::post_change_event(&ev("preference_changed", "preference", one.into())), Some(super::WsEvent::Prefs(l, false)) if l.len() == 1));
        assert!(super::post_change_event(&ev("preferences_changed", "preferences", r#"[{"category":"theme"}]"#.into())).is_none());
        assert!(super::post_change_event(&ev("preferences_changed", "preferences", "not json".into())).is_none());
        assert!(super::post_change_event(&ev("preferences_changed", "preferences", r#"[{"category":"favorite_channel","name":"c1","value":"true"}]"#.into())).is_some());
        let list = r#"[{"category":"flagged_post","name":"p1","value":"true"},{"category":"display_settings","name":"collapsed_reply_threads","value":"on"},{"category":"display_settings","name":"name_format","value":"username"}]"#;
        for event in ["preferences_changed", "preferences_deleted"] {
            assert!(matches!(super::post_change_event(&ev(event, "preferences", list.into())), Some(super::WsEvent::Prefs(l, d)) if l.len() == 2 && d == (event == "preferences_deleted")));
        }
        let added = |e: &str| super::post_change_event(&ev("emoji_added", "emoji", e.into()));
        assert!(matches!(added(r#"{"id":"e1","name":"party"}"#), Some(super::WsEvent::EmojiAdded(e)) if e.name == "party"));
        assert!(added(r#"{"id":"../x","name":"party"}"#).is_none() && added("nope").is_none());
        let many = format!("[{}]", vec![r#"{"category":"sidebar_settings","name":"a","value":"1"}"#; 500].join(","));
        assert!(matches!(super::post_change_event(&ev("preferences_changed", "preferences", many)), Some(super::WsEvent::Prefs(l, _)) if l.len() == super::PREFS_LIVE_MAX));
    }

    #[test]
    fn post_change_events_are_parsed_and_junk_is_ignored() {
        let post = r#"{\"id\":\"p1\",\"user_id\":\"u\",\"channel_id\":\"c\",\"message\":\"hi\",\"root_id\":\"r1\",\"edit_at\":5}"#;
        let ev = |name: &str, data: &str| serde_json::from_str::<super::Value>(&format!(r#"{{"event":"{name}","data":{data}}}"#)).unwrap();
        match super::post_change_event(&ev("post_deleted", &format!(r#"{{"post":"{post}"}}"#))) {
            Some(super::WsEvent::PostDeleted(id, root)) => assert_eq!((id.as_str(), root.as_str()), ("p1", "r1")),
            _ => panic!("expected PostDeleted"),
        }
        match super::post_change_event(&ev("post_edited", &format!(r#"{{"post":"{post}"}}"#))) {
            Some(super::WsEvent::PostEdited(p)) => assert_eq!((p.message.as_str(), p.edit_at), ("hi", 5)),
            _ => panic!("expected PostEdited"),
        }
        match super::post_change_event(&ev("reaction_added", r#"{"reaction":"{\"user_id\":\"u\",\"post_id\":\"p1\",\"emoji_name\":\"+1\"}"}"#)) {
            Some(super::WsEvent::Reaction(true, r)) => assert_eq!((r.post_id.as_str(), r.emoji_name.as_str()), ("p1", "+1")),
            _ => panic!("expected Reaction"),
        }
        assert!(matches!(super::post_change_event(&ev("reaction_removed", r#"{"reaction":"{\"user_id\":\"u\",\"post_id\":\"p1\",\"emoji_name\":\"x\"}"}"#)), Some(super::WsEvent::Reaction(false, _))));
        assert!(super::post_change_event(&ev("reaction_added", r#"{"reaction":"{}"}"#)).is_none()); // no post or emoji: ignored
        match super::post_change_event(&serde_json::from_str(r#"{"event":"typing","data":{"user_id":"u1","parent_id":""},"broadcast":{"channel_id":"c1"}}"#).unwrap()) {
            Some(super::WsEvent::Typing(c, u)) => assert_eq!((c.as_str(), u.as_str()), ("c1", "u1")),
            _ => panic!("expected Typing"),
        }
        match super::post_change_event(&serde_json::from_str(r#"{"event":"status_change","data":{"user_id":"u1","status":"dnd"}}"#).unwrap()) {
            Some(super::WsEvent::Status(u, s, e)) => assert_eq!((u.as_str(), s.as_str(), e), ("u1", "dnd", None)),
            _ => panic!("expected Status"),
        }
        assert!(super::post_change_event(&serde_json::from_str(r#"{"event":"status_change","data":{"user_id":"../","status":"away"}}"#).unwrap()).is_none());
        match super::post_change_event(&serde_json::from_str(r#"{"event":"post_unread","data":{"last_viewed_at":99,"msg_count":4,"mention_count":1},"broadcast":{"channel_id":"c1"}}"#).unwrap()) {
            Some(super::WsEvent::Unread(c, at)) => assert_eq!((c.as_str(), at.last_viewed_at, at.msg_count, at.mention_count), ("c1", 99, 4, 1)),
            _ => panic!("no unread event"),
        }
        assert!(matches!(super::post_change_event(&serde_json::from_str(r#"{"event":"open_dialog","data":{"dialog":"{\"trigger_id\":\"t\",\"url\":\"u\"}"}}"#).unwrap()), Some(super::WsEvent::Dialog(_))));
        assert!(super::post_change_event(&serde_json::from_str(r#"{"event":"post_unread","data":{},"broadcast":{"channel_id":"../x"}}"#).unwrap()).is_none());
        match super::post_change_event(&serde_json::from_str(r#"{"event":"typing","data":{"user_id":"u1","parent_id":"root1"},"broadcast":{"channel_id":"c1"}}"#).unwrap()) {
            Some(super::WsEvent::Typing(c, u)) => assert_eq!((c.as_str(), u.as_str()), ("c1/root1", "u1")),
            _ => panic!("a reply box must be keyed by its thread"),
        }
        for not_typing in [r#"{"event":"typing","data":{"user_id":"u1","parent_id":"../x"},"broadcast":{"channel_id":"c1"}}"#, r#"{"event":"typing","data":{"user_id":"u1"},"broadcast":{}}"#, r#"{"event":"typing","data":{"user_id":"../x"},"broadcast":{"channel_id":"c1"}}"#] {
            assert!(super::post_change_event(&serde_json::from_str(not_typing).unwrap()).is_none(), "{not_typing}");
        }
        for e in ["thread_updated", "thread_follow_changed", "thread_read_changed"] {
            assert!(matches!(super::post_change_event(&ev(e, r#"{}"#)), Some(super::WsEvent::Threads)), "{e}");
        }
        for e in ["scheduled_post_created", "scheduled_post_updated", "scheduled_post_deleted"] {
            assert!(matches!(super::post_change_event(&ev(e, "{}")), Some(super::WsEvent::Scheduled)), "{e}");
        }
        for e in ["sidebar_category_created", "sidebar_category_updated", "sidebar_category_deleted", "sidebar_category_order_updated"] {
            let live: serde_json::Value = serde_json::from_str(&format!(r#"{{"event":"{e}","data":{{}},"broadcast":{{"team_id":"t1"}}}}"#)).unwrap();
            assert!(matches!(super::post_change_event(&live), Some(super::WsEvent::Categories(t)) if t == "t1"), "{e}");
            let bad: serde_json::Value = serde_json::from_str(&format!(r#"{{"event":"{e}","data":{{}},"broadcast":{{"team_id":"../x"}}}}"#)).unwrap();
            assert!(super::post_change_event(&bad).is_none(), "{e}");
            assert!(matches!(super::post_change_event(&ev(e, "{}")), Some(super::WsEvent::Categories(t)) if t.is_empty()), "{e}"); // no team: every team
        }
        let eph = |id: &str| ev("ephemeral_message", &serde_json::json!({"post": serde_json::json!({"id": id, "user_id": "u", "channel_id": "c", "message": "m", "type": "system_ephemeral"}).to_string()}).to_string());
        assert!(matches!(super::post_change_event(&eph("p1")), Some(super::WsEvent::Ephemeral(p)) if p.id == "p1"));
        assert!(super::post_change_event(&eph("../x")).is_none());
        for junk in [ev("ephemeral_message", r#"{}"#), ev("post_edited", r#"{}"#), ev("post_edited", r#"{"post":"not json"}"#), ev("post_edited", r#"{"post":5}"#), ev("typing", r#"{}"#), ev("post_deleted", r#"{"post":"{}"}"#)] {
            assert!(super::post_change_event(&junk).is_none());
        }
    }

    #[test]
    fn emoji_names_are_checked_before_they_reach_a_url() {
        for ok in ["+1", "-1", "smile", "tada", "thumbsup", "flag-us", "a_b", "100"] {
            assert!(super::valid_emoji_name(ok), "{ok}");
        }
        assert!(super::valid_emoji_name("PartyParrot")); // custom emoji may use capitals
        assert_eq!(super::reaction_path("u1", "p1", "+1").unwrap(), "/users/u1/posts/p1/reactions/+1");
        assert!(super::reaction_path("u1", "p/1", "x").is_err() && super::reaction_path("u1", "p1", "a b").is_err());
        for bad in ["", "a b", "a/b", "../x", "a?b", "a#b", "😄", "a%2Fb", &"x".repeat(65)] {
            assert!(!super::valid_emoji_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn malformed_reactions_are_skipped_not_fatal() {
        let body = r#"{"order":["a"],"posts":{"a":{"id":"a","user_id":"u","channel_id":"c","message":"m","create_at":1,
            "metadata":{"reactions":[{"user_id":"u1","post_id":"a","emoji_name":"+1"},{"emoji_name":5},"junk",
              {"user_id":"u2","post_id":"a","emoji_name":"bad name\n"},{"user_id":"u3","post_id":"a","emoji_name":"PartyParrot"}]}}}}"#;
        let p = super::oldest_first(body).unwrap();
        let names: Vec<&str> = p[0].metadata.reactions.iter().map(|r| r.emoji_name.as_str()).collect();
        assert_eq!(names, ["+1", "PartyParrot"]);
    }

    #[test]
    fn refetch_policy_waits_out_a_flapping_server() {
        use super::{Refetch, refetch_policy};
        use std::time::Duration;
        assert_eq!(refetch_policy(false, Duration::ZERO), Refetch::No); // first connection: nothing was missed
        assert_eq!(refetch_policy(true, Duration::from_secs(60)), Refetch::Now);
        assert_eq!(refetch_policy(true, Duration::from_secs(1)), Refetch::Later);
    }

    #[test]
    fn normalize_accepts_https_and_rejects_the_rest() {
        let n = super::normalize;
        assert_eq!(n("chat.example.com").unwrap(), "https://chat.example.com");
        assert_eq!(n("  https://Chat.Example.com/ ").unwrap(), "https://chat.example.com");
        assert_eq!(n("https://example.com:8065/mm/").unwrap(), "https://example.com:8065/mm");
        assert_eq!(n("http://localhost:8065").unwrap(), "http://localhost:8065");
        assert!(n("http://chat.example.com").is_err()); // would send the password in the clear
        assert!(n("ftp://chat.example.com").is_err());
        assert!(n("https://user:pw@chat.example.com").is_err());
        assert!(n("https://chat.example.com/?x=1").is_err());
        assert!(n("https://chat.example.com/#f").is_err());
        assert!(n("").is_err());
    }

    #[test]
    fn pinned_and_saved_lists_are_newest_first_once_and_capped_and_flag_bodies_use_safe_ids() {
        let p = |id: &str, at: i64| format!(r#""{id}":{{"id":"{id}","channel_id":"c","user_id":"u","message":"m","create_at":{at},"is_pinned":true}}"#);
        let body = format!(r#"{{"order":["a","gone","b","a"],"posts":{{{},{}}}}}"#, p("a", 1), p("b", 5));
        let l: super::PostList = serde_json::from_str(&body).unwrap();
        let got = super::newest_of(l, 10);
        assert_eq!(got.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        assert!(got.iter().all(|x| x.is_pinned));
        let l: super::PostList = serde_json::from_str(&body).unwrap();
        assert_eq!(super::newest_of(l, 1).len(), 1);
        let v = super::flag_body("me1", "post1").unwrap();
        assert_eq!(v, serde_json::json!([{"user_id": "me1", "category": "flagged_post", "name": "post1", "value": "true"}]));
        assert!(super::flag_body("", "post1").is_err());
        assert!(super::flag_body("me1", "../x").is_err());
    }

    #[test]
    fn search_results_keep_the_servers_order_skip_unsent_posts_and_are_capped() {
        let p = |id: &str| format!(r#""{id}":{{"id":"{id}","channel_id":"c","user_id":"u","message":"m","create_at":1}}"#);
        let body = format!(r#"{{"order":["b","gone","a"],"posts":{{{},{}}}}}"#, p("a"), p("b"));
        let l: super::PostList = serde_json::from_str(&body).unwrap();
        assert_eq!(super::newest_first(l).iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        let ids: Vec<String> = (0..80).map(|i| format!("p{i}")).collect();
        let body = format!(r#"{{"order":{},"posts":{{{}}}}}"#, serde_json::to_string(&ids).unwrap(), ids.iter().map(|i| p(i)).collect::<Vec<_>>().join(","));
        assert_eq!(super::newest_first(serde_json::from_str(&body).unwrap()).len(), 50);
        assert!(super::newest_first(serde_json::from_str(r#"{"order":[],"posts":{}}"#).unwrap()).is_empty());
    }

    #[test]
    fn a_member_update_says_whether_the_channel_is_muted() {
        let ev = |m: &str| super::post_change_event(&serde_json::json!({"event": "channel_member_updated", "data": {"channelMember": m}}));
        assert!(matches!(ev(r#"{"channel_id":"c1","user_id":"u1","notify_props":{"mark_unread":"mention"}}"#), Some(super::WsEvent::MemberMuted(c, u, p)) if c == "c1" && u == "u1" && p.muted()));
        assert!(matches!(ev(r#"{"channel_id":"c1","user_id":"u1","notify_props":{"mark_unread":"all","desktop":"none"}}"#), Some(super::WsEvent::MemberMuted(_, _, p)) if p == crate::notify::ChannelProps { desktop: crate::notify::Level::Nothing, ..Default::default() }));
        assert!(ev(r#"{"channel_id":"c1","user_id":"u1"}"#).is_none(), "no settings says nothing");
        assert!(ev(r#"{"channel_id":"../x","user_id":"u1","notify_props":{}}"#).is_none());
        assert!(ev("not json").is_none());
    }

    #[test]
    fn user_updated_carries_a_custom_status_only_with_props() {
        let ev = |j: &str| super::post_change_event(&serde_json::from_str(j).unwrap());
        match ev(r#"{"event":"user_updated","data":{"user":{"id":"u1","props":{"customStatus":"{\"emoji\":\"calendar\",\"text\":\"Busy\"}"}}}}"#) {
            Some(super::WsEvent::UserProps(u, Some(c), None)) => assert_eq!((u.as_str(), c.text.as_str()), ("u1", "Busy")),
            _ => panic!("expected UserProps"),
        }
        assert!(matches!(ev(r#"{"event":"user_updated","data":{"user":{"id":"u1","props":{}}}}"#), Some(super::WsEvent::UserProps(_, None, None))), "props without a status clears it");
        let user = |p: &str| ev(&format!(r#"{{"event":"user_updated","data":{{"user":{{"id":"u1","username":"a","props":{{}},"notify_props":{p}}}}}}}"#));
        assert!(matches!(user(r#"{"desktop":"none"}"#), Some(super::WsEvent::UserProps(_, _, Some(m))) if m.notify_props.as_ref().unwrap()["desktop"] == "none"));
        assert!(matches!(user("{}"), Some(super::WsEvent::UserProps(_, _, None))) && matches!(user("null"), Some(super::WsEvent::UserProps(_, _, None))), "a trimmed copy says nothing");
        assert!(ev(r#"{"event":"user_updated","data":{"user":{"id":"u1"}}}"#).is_none(), "a trimmed user says nothing");
        assert!(ev(r#"{"event":"user_updated","data":{"user":{"id":"../","props":{}}}}"#).is_none());
        let me: super::Me = serde_json::from_str(r#"{"id":"u1","username":"a","props":{"customStatus":"{\"text\":\"x\"}"}}"#).unwrap();
        assert_eq!(me.custom_status.unwrap().text, "x");
        let odd: super::Me = serde_json::from_str(r#"{"id":"u1","username":"a","props":"junk"}"#).unwrap();
        assert!(odd.custom_status.is_none());
    }

    #[test]
    fn only_the_four_known_statuses_can_be_sent() {
        let c = super::Client::from_token("https://localhost:1", "t").unwrap();
        for bad in ["", "Online", "busy", "online\n", "dnd; drop"] {
            assert_eq!(c.set_status("abc123", bad).unwrap_err().to_string(), "unknown status", "{bad:?}");
        }
    }

    #[test]
    fn a_since_answer_tells_what_was_deleted_but_not_the_old_texts_of_edits() {
        let v = serde_json::json!({"order": ["new", "gone", "reply", "copy"], "posts": {
            "new": {"id": "new", "root_id": "", "delete_at": 0, "original_id": ""},
            "gone": {"id": "gone", "root_id": "", "delete_at": 9, "original_id": ""},
            "reply": {"id": "reply", "root_id": "new", "delete_at": 9},
            "copy": {"id": "copy", "root_id": "new", "delete_at": 9, "original_id": "new"}}});
        let mut gone = super::deleted_in(&v);
        gone.sort();
        assert_eq!(gone, [("gone", ""), ("reply", "new")].map(|(a, b)| (a.to_string(), b.to_string())));
        assert!(super::deleted_in(&serde_json::json!({"order": null, "posts": null})).is_empty());
    }

    #[test]
    fn posts_come_out_oldest_first() {
        let body = r#"{"order":["b","a"],"posts":{
            "a":{"id":"a","user_id":"u","channel_id":"c","message":"first","create_at":1},
            "b":{"id":"b","user_id":"u","channel_id":"c","message":"second"}}}"#;
        let p = super::oldest_first(body).unwrap();
        assert_eq!(p.iter().map(|p| p.message.as_str()).collect::<Vec<_>>(), ["first", "second"]);
    }

    #[test]
    fn favorite_and_mute_bodies_and_member_parsing() {
        let v = super::favorite_body("me1", "ch1").unwrap();
        assert_eq!(v, serde_json::json!([{"user_id": "me1", "category": "favorite_channel", "name": "ch1", "value": "true"}]));
        assert!(super::favorite_body("me1", "../x").is_err());
        assert!(super::favorite_body("", "ch1").is_err());
        assert_eq!(super::mute_props(true), serde_json::json!({"mark_unread": "mention"}));
        assert_eq!(super::mute_props(false), serde_json::json!({"mark_unread": "all"}));
        let m = |j: &str| serde_json::from_str::<super::Member>(j).unwrap().muted();
        assert!(m(r#"{"channel_id":"c","msg_count":1,"mention_count":0,"notify_props":{"mark_unread":"mention","desktop":"default"}}"#));
        assert!(!m(r#"{"channel_id":"c","msg_count":1,"mention_count":0,"notify_props":{"mark_unread":"all"}}"#));
        assert!(!m(r#"{"channel_id":"c","msg_count":1,"mention_count":0,"notify_props":null}"#));
        assert!(!m(r#"{"channel_id":"c","msg_count":1,"mention_count":0}"#));
        assert!(!m(r#"{"channel_id":"c","msg_count":1,"mention_count":0,"notify_props":{"mark_unread":5}}"#));
    }

    #[test]
    fn a_browser_sign_in_takes_the_token_from_the_header() {
        let reply = b"HTTP/1.1 200 OK\r\nToken: sess\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".to_vec();
        assert_eq!(super::Client::login_desktop(&serve(reply), "code").unwrap().token(), "sess");
        let refused = b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".to_vec();
        assert!(super::Client::login_desktop(&serve(refused), "code").is_err());
    }

    #[test]
    fn only_mattermosts_own_401_is_about_my_session() {
        assert_eq!(super::Client::from_token("http://127.0.0.1:1", "t").unwrap().session_refused(), None);
        let answer = |status: &str, header: &str, body: &str| format!("HTTP/1.1 {status}\r\n{header}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes();
        let (own, expired) = ("X-Version-Id: 12.2.1\r\n", r#"{"id":"api.context.session_expired.app_error"}"#);
        for (reply, noted, over) in [
            (answer("401 Unauthorized", own, expired), true, true),
            (answer("401 Unauthorized", own, r#"{"id":"api.context.mfa_required.app_error"}"#), true, false),
            (answer("401 Unauthorized", own, "no"), true, false),
            (answer("401 Unauthorized", "", expired), false, false),
            (answer("401 Unauthorized", "", "no"), false, false),
            (answer("404 Not Found", own, expired), false, false),
        ] {
            let ask = || super::Client::from_token(&serve(reply.clone()), "t").unwrap();
            assert_eq!(ask().session_refused(), Some(over));
            let c = ask();
            assert!(c.statuses(&["me".into()]).is_empty()); // (its error is swallowed)
            assert_eq!(c.clone().refused.load(super::Ordering::Relaxed), noted);
        }
    }

    /// A one-shot local server: reads the request, writes `reply`, closes.
    pub(crate) fn serve(reply: Vec<u8>) -> String {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            if let Ok((mut c, _)) = l.accept() {
                let mut buf = [0u8; 4096];
                let mut got = Vec::new();
                while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                    match c.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => got.extend_from_slice(&buf[..n]),
                    }
                }
                drop(l); // one shot: a second request must be refused, not wait in the backlog while this one drains
                let _ = c.write_all(&reply);
                // closing with the request body still unread resets the connection on Windows, losing the reply
                let _ = c.shutdown(std::net::Shutdown::Write);
                while matches!(c.read(&mut buf), Ok(1..)) {}
            }
        });
        url
    }

    /// A client of a local server that answers each path (after `/api/v4`) with what `answer` says, or 404.
    fn client_of(answer: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> super::Client {
        let base = scripted(move |what, _| {
            Some(what.strip_prefix("GET /api/v4").and_then(&answer).map_or_else(|| reply("404 Not Found", 0, "{}"), |b| reply("200 OK", 0, &b)))
        });
        super::Client::from_token(&base, "t").unwrap()
    }

    #[test]
    fn the_messages_around_one_are_a_page_before_it_and_a_page_after() {
        let page = |ids: &[&str]| {
            let posts: serde_json::Map<String, serde_json::Value> = ids.iter().map(|i| (i.to_string(), serde_json::json!({"id": i, "user_id": "u", "channel_id": "c1", "message": "m", "create_at": i[1..].parse::<i64>().unwrap()}))).collect();
            serde_json::json!({"order": ids.iter().rev().collect::<Vec<_>>(), "posts": posts}).to_string()
        };
        let c = client_of(move |path| {
            Some(match path {
                "/channels/c1/posts?per_page=60&before=p3" => page(&["p1", "p2"]),
                "/channels/c1/posts?per_page=60&after=p2" => page(&["p3", "p4"]),
                "/channels/c1/posts?per_page=60&before=p1" => page(&[]),
                "/channels/c1/posts?per_page=60&after=p1" => page(&["p2", "p3"]),
                "/posts/p1" => r#"{"id":"p1","user_id":"u","channel_id":"c1","message":"m","create_at":1}"#.to_string(),
                _ => return None,
            })
        });
        let ids = |id: &str| c.posts_around("c1", id).map(|(p, more)| (p.into_iter().map(|p| p.id).collect::<Vec<_>>().join(" "), more)).unwrap();
        assert_eq!(ids("p3"), ("p1 p2 p3 p4".into(), true));
        assert_eq!(ids("p1"), ("p1 p2 p3".into(), false));
        assert!(c.posts_around("c1", "../x").is_err());
    }

    #[test]
    fn an_old_server_says_where_a_message_is_by_its_channel() {
        use crate::permalink::Link;
        let c = client_of(|path| {
            Some(match path {
                "/posts/p1" => r#"{"id":"p1","user_id":"u","channel_id":"c1","message":"m"}"#.to_string(),
                "/channels/c1" => r#"{"id":"c1","team_id":"t2","type":"P","display_name":"Plans","name":"plans"}"#.to_string(),
                "/users/username/ann.lee" => r#"{"id":"u9","username":"ann.lee"}"#.to_string(),
                _ => return None,
            })
        });
        let p = c.locate("t1", &Link::Post("p1".into())).unwrap();
        assert!(p.team == "t2" && p.channel == "c1" && p.in_team && p.in_channel && !p.open);
        assert!(c.locate("t1", &Link::Post("p2".into())).is_err());
        assert_eq!(c.locate("t1", &Link::Person("ann.lee".into())).unwrap().channel, "u9");
        assert!(c.locate("t1", &Link::Person("../me".into())).is_err());
    }

    /// A server that begins to answer and then says nothing more, and a sign that it did.
    pub(crate) fn stuck(reply: &'static [u8]) -> (String, std::sync::mpsc::Receiver<std::net::TcpStream>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                std::io::Write::write_all(&mut c, reply).unwrap();
                if tx.send(c).is_err() {
                    break;
                }
            }
        });
        (url, rx)
    }

    /// The limit for all of it grows with the size, and does not wait for a server that went silent.
    #[test]
    fn a_large_download_may_take_long_but_not_be_silent() {
        assert_eq!((super::download_secs(0), super::download_secs(1 << 30)), (600, 4696));
        let (url, there) = stuck(b"HTTP/1.1 200 OK\r\nContent-Length: 999\r\n\r\nsome");
        let t = std::time::Instant::now();
        assert!(super::Client::from_token(&url, "t").unwrap().download_to("abc", 1 << 30, &mut vec![]).is_err());
        assert!((super::SILENCE..super::SILENCE * 10).contains(&t.elapsed()) && there.try_recv().is_ok());
    }

    #[test]
    fn a_cancelled_download_ends_at_once_even_if_the_server_is_silent() {
        use super::{Arc, Cancel, CancelOnDrop, Client, Duration};
        use std::time::Instant;
        for reply in [&b""[..], b"HTTP/1.1 200 OK\r\nContent-Length: 999\r\n\r\nsome"] {
            let (url, there) = stuck(reply);
            let cancel = Arc::new(Cancel::default());
            let c = Client::from_token(&url, "t").unwrap().until(&cancel);
            let get = std::thread::spawn(move || c.file_bytes("abc", 1000).map_err(|e| e.to_string()));
            let _open = there.recv().unwrap();
            std::thread::sleep(Duration::from_millis(100));
            assert!(!get.is_finished());
            let t = Instant::now();
            drop(CancelOnDrop(cancel.clone()));
            assert!(get.join().unwrap().is_err() && t.elapsed() < Duration::from_secs(5) && cancel.is_on());
            // too late to begin
            assert!(Client::from_token(&url, "t").unwrap().until(&cancel).file_bytes("abc", 1000).is_err());
            assert!(there.try_recv().is_err());
        }
    }

    /// A local server that hands every request, with its body, to `handle` ("POST /api/v4/posts") and writes back the whole answer it gives.
    /// None: it hangs up without a word.
    pub(crate) fn scripted(handle: impl Fn(&str, &str) -> Option<String> + Send + Sync + 'static) -> String {
        use std::io::{BufRead, BufReader, Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let handle = std::sync::Arc::new(handle);
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let handle = handle.clone();
                std::thread::spawn(move || {
                    let mut r = BufReader::new(s.try_clone().unwrap());
                    let (mut first, mut len) = (String::new(), 0);
                    r.read_line(&mut first).unwrap();
                    loop {
                        let mut line = String::new();
                        if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                            break;
                        }
                        len = line.to_lowercase().strip_prefix("content-length:").map_or(len, |n| n.trim().parse().unwrap());
                    }
                    let mut body = vec![0; len];
                    r.read_exact(&mut body).unwrap();
                    if let Some(answer) = handle(first.trim_end().trim_end_matches(" HTTP/1.1"), &String::from_utf8(body).unwrap()) {
                        let _ = s.write_all(answer.as_bytes());
                    }
                });
            }
        });
        url
    }

    /// `body` as a whole answer with `status`, and `clock` (ms) in its `Date`.
    pub(crate) fn reply(status: &str, clock: i64, body: &str) -> String {
        let date = jiff::Timestamp::from_millisecond(clock).unwrap().strftime("%a, %d %b %Y %H:%M:%S GMT");
        format!("HTTP/1.1 {status}\r\nDate: {date}\r\nX-Version-Id: 12\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    }

    /// What a posting test server was asked and holds. Its clock runs an hour ahead of this computer's.
    #[derive(Default)]
    struct Posting {
        /// The pending id of every `POST /posts`.
        tries: Vec<String>,
        posts: Vec<serde_json::Value>,
    }
    const AHEAD: i64 = 3_600_000;

    /// `lose`: what becomes of the first try's message, whose answer never comes: Some(true): it is posted.
    fn posting(posts: Vec<serde_json::Value>, lose: Option<bool>) -> (super::Client, std::sync::Arc<std::sync::Mutex<Posting>>) {
        let state = std::sync::Arc::new(std::sync::Mutex::new(Posting { posts, ..Default::default() }));
        let held = state.clone();
        let base = scripted(move |what, body| {
            let (now, mut s) = (jiff::Timestamp::now().as_millisecond() + AHEAD, held.lock().unwrap());
            if what == "POST /api/v4/posts" {
                let mut post: serde_json::Value = serde_json::from_str(body).unwrap();
                s.tries.push(post["pending_post_id"].as_str().unwrap().into());
                let first = s.tries.len() == 1;
                (post["id"], post["user_id"], post["create_at"]) = (format!("new{}", s.posts.len()).into(), "me".into(), now.into());
                if !first || lose != Some(false) {
                    s.posts.push(post.clone());
                }
                return (!first || lose.is_none()).then(|| reply("201 Created", now, &post.to_string()));
            }
            let Some(since) = what.strip_prefix("GET /api/v4/channels/c1/posts?since=") else { return Some(reply("200 OK", now, "{}")) };
            let since: i64 = since.parse().unwrap();
            // (not stored by the server: `pending_post_id`)
            let found: serde_json::Map<_, _> = s.posts.iter().filter(|p| p["create_at"].as_i64().unwrap() > since).map(|p| (p["id"].as_str().unwrap().into(), { let mut p = p.clone(); p["pending_post_id"] = "".into(); p })).collect();
            Some(reply("200 OK", now, &serde_json::json!({"order": [], "posts": found}).to_string()))
        });
        (super::Client::from_token(&base, "t").unwrap(), state)
    }

    fn say(c: &super::Client, text: &str, ago_ms: i64) -> super::R<super::Post> {
        c.send("c1", "", text, &[], &Default::default(), &format!("me:{}:1", jiff::Timestamp::now().as_millisecond() - ago_ms))
    }

    fn held(id: &str, text: &str, ago_ms: i64) -> serde_json::Value {
        serde_json::json!({"id": id, "user_id": "me", "channel_id": "c1", "root_id": "", "message": text, "create_at": jiff::Timestamp::now().as_millisecond() + AHEAD - ago_ms})
    }

    #[test]
    fn a_message_whose_answer_was_lost_is_posted_once() {
        for arrived in [true, false] {
            let (c, server) = posting(vec![held("old", "hi", 20_000)], Some(arrived));
            let p = say(&c, "hi", 0).unwrap();
            let s = server.lock().unwrap();
            assert_eq!((s.posts.len(), p.id.as_str()), (2, "new1"), "arrived: {arrived}");
            assert_eq!(s.tries.len(), if arrived { 1 } else { 2 });
            assert!(s.tries.iter().all(|t| *t == s.tries[0]), "always under the same id");
        }
    }

    #[test]
    fn a_late_retry_is_not_posted_again_when_the_first_try_arrived() {
        // the first try is a minute old: the server has forgotten its pending id
        let (c, server) = posting(vec![held("before", "hi", 90_000), held("mine", "hi", 59_000)], None);
        assert_eq!(say(&c, "hi", 60_000).unwrap().id, "mine");
        assert!(server.lock().unwrap().tries.is_empty());
        // now that one is known: the same words again are another message
        assert_eq!(say(&c, "hi", 60_000).unwrap().id, "new2");
        assert_eq!(say(&c, "something else", 60_000).unwrap().id, "new3");
        // it cannot be asked: nothing is sent
        let sent = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = sent.clone();
        let base = scripted(move |what, _| {
            seen.fetch_or(what.starts_with("POST"), super::Ordering::Relaxed);
            Some(reply("500 Internal Server Error", 0, "{}"))
        });
        assert!(say(&super::Client::from_token(&base, "t").unwrap(), "hi", 60_000).is_err() && !sent.load(super::Ordering::Relaxed));
    }

    #[test]
    fn a_first_try_is_known_again_behind_the_image_proxy_and_with_a_slightly_earlier_date() {
        let proxied = |url: &str| format!("https://chat.example/sub/api/v4/image?url={}", url::form_urlencoded::byte_serialize(url.as_bytes()).collect::<String>());
        let (a, b) = ("https://x.example/a%20b.png?s=1&t=2+3", "http://y.example/c_(1).png");
        let typed = format!("100% see ![one]({a}) and ![two](http://y.example/c_\\(1\\).png \"t\") ![mine](https://chat.example/\u{fc}.png)");
        let stored = format!("100% see ![one]({}) and ![two]({} \"t\") ![mine](https://chat.example/%C3%BC.png)", proxied(a), proxied(b));
        let (c, server) = posting(vec![held("mine", &stored, 63_000)], None);
        assert_eq!(say(&c, &typed, 60_000).unwrap().id, "mine");
        assert!(server.lock().unwrap().tries.is_empty());
        // another picture is another message
        let (c, _) = posting(vec![held("mine", &stored, 59_000)], None);
        assert_eq!(say(&c, &typed.replace("a%20b", "z"), 60_000).unwrap().id, "new1");
    }

    #[test]
    fn one_send_ends_within_its_window_however_slow_the_server_is() {
        let base = scripted(|what, _| {
            std::thread::sleep(std::time::Duration::from_secs(if what.contains("ping") { 4 } else { 20 }));
            Some(reply("200 OK", jiff::Timestamp::now().as_millisecond(), "{}"))
        });
        let started = std::time::Instant::now();
        assert!(say(&super::Client::from_token(&base, "t").unwrap(), "hi", 60_000).is_err());
        assert!(started.elapsed() < super::SEND_WINDOW + std::time::Duration::from_secs(2), "{:?}", started.elapsed());
    }

    #[test]
    fn a_refused_message_or_an_unreachable_server_fails_at_once() {
        let started = std::time::Instant::now();
        for status in ["403 Forbidden", "500 Internal Server Error"] {
            let base = scripted(move |_, _| Some(reply(status, 0, "{}")));
            assert!(say(&super::Client::from_token(&base, "t").unwrap(), "hi", 0).unwrap_err().to_string().starts_with(&status[..3]));
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(1), "no waiting");
        // (Windows takes about 2 s to say that a closed local port refuses: the system retries the connection itself)
        let started = std::time::Instant::now();
        assert!(say(&super::Client::from_token("http://127.0.0.1:1", "t").unwrap(), "hi", 0).is_err());
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "one try, no look, no second send");
        // but once an answer was lost, "I am still at it" and no connection settle nothing
        for (said, first, later) in [("500 Internal Server Error: x", false, true), ("502 Bad Gateway: x", true, true), ("403 Forbidden: x", false, false)] {
            let e: Box<dyn std::error::Error> = said.into();
            assert_eq!([false, true].map(|lost| super::answer_lost(e.as_ref(), lost)), [first, later], "{said}");
        }
        assert_eq!([false, true].map(|lost| super::answer_lost(&ureq::Error::HostNotFound, lost)), [false, true]);
        assert!(super::answer_lost(&ureq::Error::Timeout(ureq::Timeout::Global), false));
    }

    #[test]
    fn a_401_the_image_proxy_passes_on_says_nothing_about_my_session() {
        let base = scripted(|_, _| Some(reply("401 Unauthorized", 0, "")));
        let c = super::Client::from_token(&base, "t").unwrap();
        assert!(c.proxied_image("https://other.example/a.png").is_err() && !c.refused.load(super::Ordering::Relaxed));
        assert!(c.avatar("u1").is_err() && c.refused.load(super::Ordering::Relaxed), "a picture of Mattermost's own counts");
    }

    #[test]
    fn a_quiet_connection_ticks_after_connecting_and_then_every_few_seconds() {
        use super::WsEvent;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut ws = tungstenite::accept(l.accept().unwrap().0).unwrap();
            ws.send(super::Message::text(r#"{"event":"hello","data":{}}"#)).unwrap();
            while ws.read().is_ok() {} // says nothing more
        });
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (mut connected, mut ticks) = (None, Vec::new());
        super::ws_loop(super::Client::from_token(&url, "t").unwrap(), stop.clone(), |e| match e {
            WsEvent::Connected => connected = Some(std::time::Instant::now()),
            WsEvent::Tick => {
                ticks.extend(connected.map(|t| t.elapsed()));
                stop.store(ticks.len() == 3, std::sync::atomic::Ordering::Relaxed);
            }
            _ => {}
        });
        assert!(ticks[0] < std::time::Duration::from_secs(1), "{ticks:?}");
        // each read ends after WS_TICK, not after the 30 s of the handshake (as it did on Windows)
        assert!(ticks[2] < std::time::Duration::from_secs(15), "{ticks:?}");
    }

    #[test]
    fn the_emoji_form_has_the_json_field_and_the_picture() {
        assert_eq!(super::multipart_emoji("E", "{\"name\":\"a\"}", "gif", b"abc"), b"--E\r\nContent-Disposition: form-data; name=\"emoji\"\r\n\r\n{\"name\":\"a\"}\r\n--E\r\nContent-Disposition: form-data; name=\"image\"; filename=\"emoji.gif\"\r\nContent-Type: application/octet-stream\r\n\r\nabc\r\n--E--\r\n");
    }

    #[test]
    fn upload_streams_exactly_the_stated_length() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut c = l.accept().unwrap().0;
            let mut got = Vec::new();
            let mut buf = [0u8; 65536];
            while got.windows(4).position(|w| w == b"\r\n\r\n").is_none_or(|at| got.len() < at + 4 + 300_000) {
                let n = c.read(&mut buf).unwrap();
                assert!(n > 0);
                got.extend_from_slice(&buf[..n]);
            }
            let body = r#"{"file_infos":[{"id":"abc"}]}"#;
            write!(c, "HTTP/1.1 201 Created\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            got
        });
        let c = super::Client::from_token(&url, "t").unwrap();
        // the file grew after its size was taken: only the stated bytes go
        assert_eq!(c.upload("ch1", "a.bin", &[7u8; 300_010][..], 300_000).unwrap(), "abc");
        let got = server.join().unwrap();
        let at = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&got[..at]).to_ascii_lowercase();
        assert!(head.contains("content-length: 300000") && !head.contains("chunked"), "{head}");
        assert_eq!(got.len() - at - 4, 300_000);
        // a file that shrank fails instead of leaving the server waiting
        let c = super::Client::from_token(&serve(Vec::new()), "t").unwrap();
        assert!(c.upload("ch1", "a.bin", &[7u8; 10][..], 300_000).unwrap_err().to_string().contains("changed"));
    }

    #[test]
    fn my_roles_are_asked_once_and_a_failure_is_not_kept() {
        let ok = |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes();
        let c = super::Client::from_token(&serve(ok(r#"{"roles":"system_user","email":"x"}"#)), "t").unwrap();
        let first = c.roles_kept("/users/me").unwrap();
        assert_eq!(first, serde_json::json!({"roles": "system_user"}));
        assert_eq!(c.clone().roles_kept("/users/me").unwrap(), first, "the server answers once only");
        assert!(c.roles_kept("/teams/t/members/me").is_err() && c.kept.lock().unwrap().len() == 1);
    }

    #[test]
    fn server_error_text_is_one_short_clean_line() {
        let hostile = format!("500: a\u{202e}b\nc\u{200b}d{}", "x".repeat(10_000));
        let shown = crate::clean_to(&hostile, crate::ERR_MAX);
        assert!(shown.chars().count() <= crate::ERR_MAX + 1 && shown.starts_with("500: abcd") && !shown.contains(['\n', '\u{202e}', '\u{200b}']));
    }

    fn saved_names(dir: &std::path::Path) -> Vec<String> {
        std::fs::read_dir(dir).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default()
    }

    #[test]
    fn a_download_over_the_limit_or_cut_short_is_an_error_and_leaves_nothing() {
        let dir = std::env::temp_dir().join(format!("matterless-dl-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let run = |reply: Vec<u8>, max: u64| {
            let c = super::Client::from_token(&serve(reply), "t").unwrap();
            crate::files::save_file(&dir, true, "big.bin", |f| c.download_to("abc", max, f).map(|_| ()).map_err(|e| std::io::Error::other(e.to_string())))
        };
        // no Content-Length, closes after more than the limit
        let mut big = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec();
        big.extend(std::iter::repeat_n(b'x', 5000));
        assert!(run(big, 100).is_err());
        // Content-Length says 1000 but the connection ends after 5 bytes
        assert!(run(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\nhello".to_vec(), 100).is_err());
        // Content-Length above the limit
        let mut huge = b"HTTP/1.1 200 OK\r\nContent-Length: 5000\r\n\r\n".to_vec();
        huge.extend(std::iter::repeat_n(b'x', 5000));
        assert!(run(huge, 100).is_err());
        // refused by what it says, before any of it is read (the server sends nothing more)
        let (url, _there) = stuck(b"HTTP/1.1 200 OK\r\nContent-Length: 5000\r\n\r\n");
        let e = super::Client::from_token(&url, "t").unwrap().download_to("abc", 100, &mut vec![]).unwrap_err();
        assert!(e.to_string().contains("larger than"), "{e}");
        // a refusal
        assert!(run(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec(), 100).is_err());
        assert_eq!(saved_names(&dir), Vec::<String>::new(), "nothing, not even a temp file, stays");
        // and an honest one works
        let ok = run(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello".to_vec(), 100).unwrap();
        assert_eq!(std::fs::read(&ok).unwrap(), b"hello");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod may_have_happened_tests {
    #[test]
    fn a_failing_server_or_gateway_leaves_the_outcome_unknown() {
        let lost: Box<dyn std::error::Error> = Box::new(ureq::Error::ConnectionFailed);
        assert!(super::may_have_happened(lost.as_ref()));
        for (said, unknown) in [("500 Internal Server Error: x", true), ("502 Bad Gateway: x", true), ("503 Service Unavailable: x", true), ("504 Gateway Timeout: x", true), ("400 Bad Request: x", false), ("403 Forbidden: x", false), ("501 Not Implemented: x", false)] {
            let e: Box<dyn std::error::Error> = said.into();
            assert_eq!(super::may_have_happened(e.as_ref()), unknown, "{said}");
        }
    }
}
