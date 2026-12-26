// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! What the server sends (teams, channels, people, posts), read leniently, and lists of posts put in order.

use super::*;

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
    #[serde(default)]
    pub timezone: crate::profile::Zone,
    /// A system administrator (from `roles`).
    #[serde(default, rename = "roles", deserialize_with = "admin")]
    pub admin: bool,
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
pub(super) fn reaction_path(user: &str, post: &str, emoji: &str) -> R<String> {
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
    /// When anything about it changed (milliseconds): for a thread's first message also when a reply is added, edited or deleted.
    #[serde(default)]
    pub update_at: i64,
    /// Read from the saved copy (spec 078), not from the server: nothing is fetched for it.
    #[serde(skip)]
    pub saved_copy: bool,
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
pub(super) fn shows_last_active(user: &Value) -> bool {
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
pub(super) struct PostList {
    pub(super) order: Vec<String>,
    pub(super) posts: HashMap<String, Post>,
}

/// The listed posts (each once; the ones listed but not sent are skipped), in the server's order.
fn listed(mut l: PostList) -> Vec<Post> {
    l.order.iter().filter_map(|id| l.posts.remove(id)).collect()
}

/// The posts of a search answer in the server's order (newest first), at most 50.
pub(super) fn newest_first(l: PostList) -> Vec<Post> {
    let mut out = listed(l);
    out.truncate(crate::searchq::PER_PAGE as usize);
    out
}

/// Listed posts newest first by their own time (the lists of pinned and saved posts), at most `cap`.
pub(super) fn newest_of(l: PostList, cap: usize) -> Vec<Post> {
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
pub(super) fn page_thread(cap: usize, max_pages: usize, mut fetch: impl FnMut(Option<(&str, i64)>) -> R<Vec<Post>>) -> R<ThreadFetch> {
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
pub(super) fn keep_newest(posts: &mut Vec<Post>, cap: usize) -> bool {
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
pub(super) fn deleted_in(v: &Value) -> Vec<(String, String)> {
    let gone = |p: &&Value| p["delete_at"].as_i64().unwrap_or(0) > 0 && p["original_id"].as_str().unwrap_or("").is_empty();
    v["posts"].as_object().into_iter().flat_map(|m| m.values()).filter(gone).filter_map(|p| Some((p["id"].as_str()?.to_string(), p["root_id"].as_str().unwrap_or("").to_string()))).collect()
}
