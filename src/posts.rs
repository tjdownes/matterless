// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Pure helpers on lists of posts: merging fetched and live posts, applying live edits, deletes, reactions and replies, reaction tracking.

use crate::api::{Post, Reaction};
use std::collections::{HashMap, HashSet};

/// Id of the oldest loaded post (the list is kept sorted oldest first): where the next page of history starts.
pub(crate) fn oldest_id(posts: &[Post]) -> Option<&str> {
    posts.first().map(|p| p.id.as_str())
}

/// The thread a reply button should open for `p`: its root, or itself when it starts one.
pub(crate) fn thread_root(p: &Post) -> &str {
    if p.root_id.is_empty() { &p.id } else { &p.root_id }
}

/// The small blue text under a message: reply count on a thread's root, or a pointer on a reply whose root is not loaded.
pub(crate) fn reply_chip(p: &Post) -> Option<String> {
    match (p.root_id.is_empty(), p.reply_count) {
        (false, _) => Some("Reply in a thread".to_string()), // checked first: servers may put the thread's count on replies too
        (true, 1) => Some("1 reply".to_string()),
        (true, n) if n > 1 => Some(format!("{n} replies")),
        _ => None,
    }
}

/// Count a live reply on its root once. Returns whether the root's chip changed.
/// Only marks the reply as counted when the root is actually loaded, so a reply that races the history load is not lost.
pub(crate) fn apply_reply(posts: &mut [Post], counted: &mut HashSet<String>, reply: &Post) -> bool {
    match posts.iter_mut().find(|x| x.id == reply.root_id) {
        Some(root) if counted.insert(reply.id.clone()) => {
            root.reply_count = root.reply_count.saturating_add(1);
            true
        }
        _ => false,
    }
}

/// What the channel list shows: replies live in their thread, unless their root is not loaded (then they would be invisible). System notices
/// are always here (the thread panel skips them). With `hide_joins` (my username: join and leave messages are switched off) the join/leave
/// notices are dropped, except the ones about me, as the web app does.
pub(crate) fn channel_posts<'a>(posts: &'a [Post], hide_joins: Option<&str>) -> Vec<&'a Post> {
    let roots: HashSet<&str> = posts.iter().filter(|p| p.root_id.is_empty()).map(|p| p.id.as_str()).collect();
    let notice = |p: &Post| !crate::text::blank(&p.message, crate::post_view::NOTICE_CHARS * 2) && hide_joins.is_none_or(|me| !p.is_join_leave() || p.props.about.iter().any(|u| u == me));
    posts.iter().filter(|p| if p.is_system() { notice(p) } else { p.root_id.is_empty() || !roots.contains(p.root_id.as_str()) }).collect()
}

/// Which held posts survive a refetch of a page: a post inside the fetched time range that the server no longer returns was deleted
/// meanwhile and must go; posts older (earlier pages) or newer (arrived live after the page was cut) than the range are kept. A newer one
/// in `asked` (held when a reconnect asked for the page) did not arrive after it: it was deleted while the connection was down.
/// shortcut: a post deleted while offline that is older than the page (loaded with "Load earlier messages") stays until the channel is
/// reopened; asking the server for changes since a time (`?since=`) would find those too.
pub(crate) fn reconcile(held: Vec<Post>, fetched: &[Post], asked: &HashSet<String>) -> Vec<Post> {
    let (Some(first), Some(last)) = (fetched.first(), fetched.last()) else { return held };
    let ids: HashSet<&str> = fetched.iter().map(|p| p.id.as_str()).collect();
    let (lo, hi) = (first.create_at.min(last.create_at), first.create_at.max(last.create_at));
    held.into_iter().filter(|h| ids.contains(h.id.as_str()) || h.create_at < lo || (h.create_at > hi && !asked.contains(&h.id))).collect()
}

/// Merge freshly fetched posts with ones that arrived live in the meantime: union by id, oldest first, newest `cap` kept. My own burn-on-read
/// posts keep what live events told me (readers, the all-opened deadline) when an older answer lacks it (see `priority::keep_progress`).
pub(crate) fn merge_posts(mut fetched: Vec<Post>, live: Vec<Post>, cap: usize, me: &str) -> Vec<Post> {
    for f in fetched.iter_mut().filter(|f| f.user_id == me && crate::priority::is_burn(f)) {
        if let Some(l) = live.iter().find(|l| l.id == f.id && l.user_id == me) {
            crate::priority::keep_progress(f, l);
        }
    }
    let have: HashSet<String> = fetched.iter().map(|p| p.id.clone()).collect();
    fetched.extend(live.into_iter().filter(|x| !have.contains(&x.id)));
    fetched.sort_by_key(|x| x.create_at);
    let extra = fetched.len().saturating_sub(cap);
    fetched.drain(..extra);
    fetched
}

/// After a reconnect: if posts were missed (nothing we hold is in the fetched newest page, and we hold something older than it), the
/// held posts to KEEP: only those at least as new as the page (live ones that arrived first); anything older would leave a hole that
/// "Load earlier messages" can never fill. `None` when there is no gap.
pub(crate) fn gap_survivors(held: &[Post], fetched: &[Post]) -> Option<Vec<Post>> {
    let first = fetched.first()?;
    let overlaps = held.iter().any(|h| fetched.iter().any(|f| f.id == h.id));
    if held.is_empty() || overlaps || !held.iter().any(|h| h.create_at < first.create_at) {
        return None;
    }
    Some(held.iter().filter(|h| h.create_at >= first.create_at).cloned().collect())
}

/// Apply an edit that arrived (ours or someone else's) to a list of posts. Only the text and edit time change: the server's copy of an
/// edited post may lack things we hold (reply count). Returns whether the post is in the list. Applying twice changes nothing more.
/// A pin or unpin arrives as an edit event with the same text: it only moves the pinned flag and never the edit time (no bogus "(edited)").
/// While my own pin request for the post is in flight (`pin_locked`) the flag is left alone, so a live echo cannot undo the click.
pub(crate) fn apply_edit(posts: &mut [Post], edited: &Post, pin_locked: bool) -> bool {
    match posts.iter_mut().find(|p| p.id == edited.id) {
        Some(p) => {
            let pin_event = p.message == edited.message && (p.is_pinned != edited.is_pinned || pin_locked);
            if !pin_event {
                if p.message != edited.message {
                    p.metadata.embeds = edited.metadata.embeds.clone(); // previews belong to the text they were made for
                }
                p.message = edited.message.clone();
                p.props.cards = edited.props.cards.clone(); // a bot updates its card this way
                if edited.metadata.expire_at != 0 {
                    p.metadata.expire_at = edited.metadata.expire_at; // a burn-on-read post opened (see `priority`)
                    p.metadata.files = edited.metadata.files.clone();
                }
                p.edit_at = p.edit_at.max(edited.edit_at); // edit times only grow: a late copy without one must not clear "(edited)"
            }
            if !pin_locked {
                p.is_pinned = edited.is_pinned;
            }
            true
        }
        None => false,
    }
}

/// Remove a deleted post (and, if it was a thread root, its replies). Returns whether anything was removed.
pub(crate) fn apply_delete(posts: &mut Vec<Post>, id: &str) -> bool {
    let before = posts.len();
    posts.retain(|p| p.id != id && p.root_id != id);
    posts.len() != before
}

/// Reactions grouped for display: (emoji name, how many people, whether I am one of them), in order of first appearance.
pub(crate) fn group_reactions(reactions: &[Reaction], me: &str) -> Vec<(String, usize, bool)> {
    let mut groups: Vec<(String, usize, bool)> = vec![];
    for r in reactions {
        match groups.iter_mut().find(|g| g.0 == r.emoji_name) {
            Some(g) => {
                g.1 += 1;
                g.2 |= r.user_id == me;
            }
            None => groups.push((r.emoji_name.clone(), 1, r.user_id == me)),
        }
    }
    groups
}

/// Apply a reaction change to a list of posts. Idempotent (our own request and the live echo both arrive). Returns whether the post is here.
pub(crate) fn apply_reaction(posts: &mut [Post], r: &Reaction, add: bool) -> bool {
    let Some(p) = posts.iter_mut().find(|p| p.id == r.post_id) else { return false };
    let reactions = &mut p.metadata.reactions;
    let present = reactions.iter().any(|x| x.user_id == r.user_id && x.emoji_name == r.emoji_name);
    if add && !present {
        reactions.push(r.clone());
    } else if !add {
        reactions.retain(|x| !(x.user_id == r.user_id && x.emoji_name == r.emoji_name));
    }
    true
}

/// Apply an acknowledgement change to a list of posts (idempotent, like `apply_reaction`). Returns whether the post is here.
pub(crate) fn apply_ack(posts: &mut [Post], a: &crate::priority::Ack, add: bool) -> bool {
    let Some(p) = posts.iter_mut().find(|p| p.id == a.post_id) else { return false };
    let acks = &mut p.metadata.acks;
    let present = acks.iter().any(|x| x.user_id == a.user_id);
    if add && !present && acks.len() < crate::priority::MAX_ACKS {
        acks.push(a.clone());
    } else if !add {
        acks.retain(|x| x.user_id != a.user_id);
    }
    true
}

/// Reaction changes sent but not yet answered, per (post, emoji): a failure only undoes what the screen shows when nothing newer for the
/// same reaction is still in flight, and the server's own copy is fetched afterwards, so quick double clicks cannot leave a ghost.
#[derive(Default)]
pub(crate) struct ReactionTracker(HashMap<(String, String), u32>);

impl ReactionTracker {
    pub(crate) fn begin(&mut self, r: &Reaction) {
        *self.0.entry((r.post_id.clone(), r.emoji_name.clone())).or_default() += 1;
    }

    /// A request ended (either way). True when no request for the same reaction is left in flight.
    pub(crate) fn finish(&mut self, r: &Reaction) -> bool {
        let key = (r.post_id.clone(), r.emoji_name.clone());
        let left = self.0.get(&key).copied().unwrap_or(1).saturating_sub(1);
        if left == 0 {
            self.0.remove(&key);
        } else {
            self.0.insert(key, left);
        }
        left == 0
    }
}

/// Show new text for a post right away (before the server has confirmed it).
pub(crate) fn set_message(posts: &mut [Post], id: &str, text: &str) {
    if let Some(p) = posts.iter_mut().find(|p| p.id == id) {
        p.message = text.to_string();
    }
}

/// What to do with the editor when an edit was refused: put the user's text back only if the post is still on screen and nothing else is
/// being edited; otherwise just report it, with the text, so nothing typed is lost silently.
pub(crate) fn edit_failure_message(error: &str, text: &str, reopen: bool) -> String {
    if reopen { format!("Could not save your edit: {error}") } else { format!("Could not save your edit: {error}. Your text was: {text}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{api::valid_emoji_name, emoji};

    fn post(id: &str, root: &str, at: i64) -> Post {
        serde_json::from_value(serde_json::json!({"id": id, "user_id": "u", "channel_id": "c", "message": id, "create_at": at, "root_id": root})).unwrap()
    }

    fn reaction(user: &str, post: &str, emoji: &str) -> Reaction {
        Reaction { user_id: user.into(), post_id: post.into(), emoji_name: emoji.into() }
    }

    #[test]
    fn notices_are_listed_and_the_join_leave_switch_keeps_those_about_me() {
        let notice = |id: &str, kind: &str, message: &str, props: serde_json::Value| -> Post {
            serde_json::from_value(serde_json::json!({"id": id, "user_id": "u", "channel_id": "c", "message": message, "type": kind, "props": props})).unwrap()
        };
        let posts = vec![
            notice("join", "system_join_channel", "ann joined", serde_json::json!({"username": "ann"})),
            notice("added", "system_add_to_channel", "tj added by ann", serde_json::json!({"username": "ann", "addedUsername": "tj"})),
            notice("removed", "system_remove_from_channel", "bob removed", serde_json::json!({"removedUsername": "bob"})),
            notice("header", "system_header_change", "ann changed the header", serde_json::json!({"username": "ann"})),
            notice("blank", "system_generic", " \n ", serde_json::json!({})),
            notice("odd", "system_leave_channel", "x left", serde_json::json!({"username": 7, "addedUsername": "t j", "removedUsername": "x".repeat(1000)})),
        ];
        let ids = |hide| channel_posts(&posts, hide).iter().map(|p| p.id.as_str()).collect::<Vec<_>>();
        assert_eq!(ids(None), ["join", "added", "removed", "header", "odd"]);
        assert_eq!(ids(Some("tj")), ["added", "header"]);
        assert!(posts[5].props.about.is_empty(), "ill-formed usernames are not kept");
        let reply = serde_json::from_value::<Post>(serde_json::json!({"id": "r", "user_id": "u", "channel_id": "c", "message": "added", "type": "system_add_to_channel", "root_id": "join"})).unwrap();
        assert_eq!(channel_posts(&[posts[0].clone(), reply], None).len(), 2, "a notice made in a thread is not lost (the thread panel skips notices)");
    }

    #[test]
    fn a_notice_never_joins_a_message_group() {
        let a = post("a", "", 1);
        let mut sys = post("b", "", 2);
        sys.kind = "system_join_channel".into();
        let c = post("c", "", 3);
        assert!(crate::rowcache::grouped(Some(&a), &c));
        assert!(!crate::rowcache::grouped(Some(&a), &sys) && !crate::rowcache::grouped(Some(&sys), &c) && !crate::rowcache::grouped(None, &c));
    }

    #[test]
    fn a_notice_is_one_capped_line_without_hidden_characters() {
        let mut p = post("n", "", 1);
        p.message = format!("a\nb\u{202e}c\u{7} {}", "x".repeat(20_000));
        let text = crate::post_view::notice_text(&p);
        assert!(text.starts_with("a bc ") && text.chars().count() <= crate::post_view::NOTICE_CHARS + 1 && !text.chars().any(|c| c.is_control() || c == '\u{202e}'), "{text:?}");
    }

    #[test]
    fn a_long_header_change_still_shows_the_new_header() {
        let change = |old: &str, new: &str| -> String {
            let p: Post = serde_json::from_value(serde_json::json!({"id": "h", "user_id": "u", "channel_id": "c", "message": "server text", "type": "system_header_change", "props": {"username": "ann", "old_header": old, "new_header": new}})).unwrap();
            crate::post_view::notice_text(&p)
        };
        let text = change(&"o".repeat(5000), "fresh\n\u{202e}news");
        assert!(text.starts_with("@ann updated the channel header from: ooo") && text.ends_with("to: fresh news") && text.len() < 200, "{text}");
        assert_eq!(change("", "n"), "@ann updated the channel header to: n");
        assert_eq!(change("o", ""), "@ann removed the channel header (was: o)");
        assert_eq!(change("", ""), "server text");
    }

    #[test]
    fn an_auto_reply_is_a_message_and_an_invisible_notice_is_not_listed() {
        let mut reply = post("r", "root", 1);
        reply.kind = "system_auto_responder".into();
        let mut ghost = post("g", "", 2);
        (ghost.kind, ghost.message) = ("system_generic".into(), "\u{200b}\u{2060} \u{feff}".into());
        assert!(!reply.is_system());
        let posts = [post("root", "", 0), reply, ghost];
        assert_eq!(channel_posts(&posts, None).iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["root"], "the auto reply lives in its thread, like any reply");
    }

    #[test]
    fn replies_are_listed_in_the_channel_only_when_their_root_is_missing() {
        let posts = vec![post("a", "", 1), post("b", "a", 2), post("c", "gone", 3), post("d", "", 4)];
        let ids: Vec<&str> = channel_posts(&posts, None).iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["a", "c", "d"]); // b is shown in a's thread; c's root is not loaded so it stays visible
        assert_eq!(thread_root(&posts[1]), "a");
        assert_eq!(thread_root(&posts[0]), "a");
    }

    #[test]
    fn a_page_that_starts_after_everything_we_hold_means_posts_were_missed() {
        let held = vec![post("a", "", 1), post("b", "", 2)];
        let page = [post("x", "", 50), post("y", "", 60)];
        assert_eq!(gap_survivors(&held, &page).unwrap().len(), 0); // slept through 48 posts: start over from the page
        // a live post that arrived before the refetch answered is newer than the page's first post: it survives
        let mut with_live = held.clone();
        with_live.push(post("live", "", 70));
        let keep = gap_survivors(&with_live, &page).unwrap();
        assert_eq!(keep.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["live"]);
        assert!(gap_survivors(&held, &[post("b", "", 2), post("c", "", 3)]).is_none()); // overlap: nothing missed
        assert!(gap_survivors(&[], &page).is_none()); // first load
        assert!(gap_survivors(&held, &[]).is_none());
        assert!(gap_survivors(&[post("c", "", 100)], &[post("x", "", 50)]).is_none()); // we hold nothing older than the page
    }

    #[test]
    fn edits_and_deletes_apply_once_and_only_where_the_post_is() {
        let mut posts = vec![post("a", "", 1), post("b", "", 2), post("r", "a", 3)];
        posts[0].reply_count = 4;
        let mut edited = post("a", "", 1);
        edited.message = "changed".into();
        edited.edit_at = 99;
        edited.reply_count = 0; // the server copy may lack what we hold
        assert!(apply_edit(&mut posts, &edited, false));
        assert!(apply_edit(&mut posts, &edited, false)); // our own request and the live echo: same result
        assert_eq!((posts[0].message.as_str(), posts[0].edit_at, posts[0].reply_count), ("changed", 99, 4));
        assert!(!apply_edit(&mut posts, &post("zzz", "", 5), false)); // not in this list
        assert!(apply_delete(&mut posts, "b"));
        assert!(!apply_delete(&mut posts, "b"));
        assert!(apply_delete(&mut posts, "a")); // a deleted root takes its replies with it
        assert!(posts.is_empty());
    }

    #[test]
    fn a_refetch_drops_posts_deleted_meanwhile_but_keeps_older_and_newer_ones() {
        let held = vec![post("old", "", 1), post("gone", "", 18), post("kept", "", 15), post("live", "", 90)];
        let page = [post("kept", "", 15), post("x", "", 20), post("y", "", 30)];
        let ids: Vec<String> = reconcile(held, &page, &Default::default()).into_iter().map(|p| p.id).collect();
        assert_eq!(ids, ["old", "kept", "live"]); // "gone" sits inside the page's time range but is not in it: deleted
        assert_eq!(reconcile(vec![post("a", "", 1)], &[], &Default::default()).len(), 1); // an empty fetch says nothing
        // after a reconnect: the newest message was deleted while offline, one that arrived since the page was asked for stays
        let asked: HashSet<String> = ["kept", "last"].map(String::from).into();
        let held = vec![post("kept", "", 1), post("last", "", 2), post("live", "", 3)];
        let ids: Vec<String> = reconcile(held, &[post("kept", "", 1)], &asked).into_iter().map(|p| p.id).collect();
        assert_eq!(ids, ["kept", "live"]);
    }

    #[test]
    fn failed_edits_report_the_reason_and_never_lose_the_text() {
        assert_eq!(edit_failure_message("403: no permission", "my text", true), "Could not save your edit: 403: no permission");
        assert!(edit_failure_message("403: no permission", "my text", false).contains("my text")); // the editor could not be reopened
        let mut posts = vec![post("a", "", 1)];
        set_message(&mut posts, "a", "shown at once");
        assert_eq!(posts[0].message, "shown at once");
        set_message(&mut posts, "nobody", "ignored");
    }

    #[test]
    fn reactions_are_grouped_in_order_and_toggled_idempotently() {
        let rs = vec![reaction("a", "p", "+1"), reaction("b", "p", "heart"), reaction("me", "p", "+1"), reaction("c", "p", "+1")];
        assert_eq!(group_reactions(&rs, "me"), [("+1".to_string(), 3, true), ("heart".to_string(), 1, false)]);
        assert!(group_reactions(&[], "me").is_empty());
        let mut posts = vec![post("p", "", 1), post("q", "", 2)];
        let r = reaction("me", "p", "tada");
        assert!(apply_reaction(&mut posts, &r, true));
        assert!(apply_reaction(&mut posts, &r, true)); // our request and the live echo
        assert_eq!(posts[0].metadata.reactions.len(), 1);
        assert!(apply_reaction(&mut posts, &r, false));
        assert!(apply_reaction(&mut posts, &r, false));
        assert!(posts[0].metadata.reactions.is_empty());
        assert!(!apply_reaction(&mut posts, &reaction("me", "nobody", "x"), true)); // not in this list
        // everything the picker offers can be shown and sent
        for g in 0..emoji::GROUPS.len() {
            for e in emoji::in_group(g) {
                assert!(valid_emoji_name(&e.send), "{}", e.send);
            }
        }
    }

    #[test]
    fn acknowledgements_apply_once_and_are_bounded() {
        let mut posts: Vec<Post> = vec![serde_json::from_value(serde_json::json!({"id": "p", "user_id": "u", "channel_id": "c", "message": "m"})).unwrap()];
        let ack = |u: &str| crate::priority::Ack { user_id: u.into(), post_id: "p".into(), acknowledged_at: 1 };
        assert!(apply_ack(&mut posts, &ack("a"), true) && apply_ack(&mut posts, &ack("a"), true));
        assert_eq!(posts[0].metadata.acks.len(), 1);
        assert!(apply_ack(&mut posts, &ack("a"), false) && posts[0].metadata.acks.is_empty());
        assert!(!apply_ack(&mut posts, &crate::priority::Ack { post_id: "other".into(), ..ack("a") }, true));
        for i in 0..crate::priority::MAX_ACKS + 5 {
            apply_ack(&mut posts, &ack(&format!("user{i}")), true);
        }
        assert_eq!(posts[0].metadata.acks.len(), crate::priority::MAX_ACKS);
    }

    #[test]
    fn a_failure_undoes_the_screen_only_when_nothing_newer_is_in_flight() {
        let r = reaction("me", "p", "+1");
        let mut t = ReactionTracker::default();
        t.begin(&r); // click: add
        t.begin(&r); // quick second click: remove
        assert!(!t.finish(&r)); // the add fails, but the remove is still queued: do not guess
        assert!(t.finish(&r)); // the last one ends: now the screen may be corrected
        assert!(t.finish(&r)); // an unknown extra answer cannot underflow
        t.begin(&r);
        t.begin(&reaction("me", "p", "heart")); // other emoji are independent
        assert!(t.finish(&r));
    }

    #[test]
    fn history_starts_before_the_oldest_loaded_post() {
        assert_eq!(oldest_id(&[]), None);
        let posts = vec![post("old", "", 1), post("new", "", 2)];
        assert_eq!(oldest_id(&posts), Some("old"));
    }

    #[test]
    fn reply_chip_prefers_the_thread_pointer_on_replies() {
        let mut p = post("r", "root", 1);
        p.reply_count = 3; // servers may report the thread's count on replies too
        assert_eq!(reply_chip(&p).as_deref(), Some("Reply in a thread"));
        let mut root = post("root", "", 1);
        assert_eq!(reply_chip(&root), None);
        root.reply_count = 1;
        assert_eq!(reply_chip(&root).as_deref(), Some("1 reply"));
        root.reply_count = 4;
        assert_eq!(reply_chip(&root).as_deref(), Some("4 replies"));
    }

    #[test]
    fn a_reply_is_counted_once_and_only_when_its_root_is_loaded() {
        let mut posts = vec![post("root", "", 1)];
        let mut counted = HashSet::new();
        let reply = post("r1", "root", 2);
        assert!(apply_reply(&mut posts, &mut counted, &reply));
        assert!(!apply_reply(&mut posts, &mut counted, &reply)); // the echo of the same reply
        assert_eq!(posts[0].reply_count, 1);
        let early = post("r2", "not-loaded-yet", 3);
        assert!(!apply_reply(&mut posts, &mut counted, &early));
        assert!(!counted.contains("r2")); // not marked, so it can still be counted once the root loads
    }

    #[test]
    fn an_older_page_never_undoes_what_live_events_said_about_my_burn_post() {
        let mk = |user: &str, rec: &[&str], at: i64| -> Post { serde_json::from_value(serde_json::json!({"id": "b", "user_id": user, "channel_id": "c", "message": "x", "type": "burn_on_read", "create_at": 1, "metadata": {"recipients": rec, "expire_at": at}})).unwrap() };
        // events first (held: a, b, deadline), then the page that was cut before them (fetched: a only, no deadline)
        let held = vec![mk("me", &["a", "b", "../x"], 9_000)];
        let merged = merge_posts(vec![mk("me", &["a"], 0)], held, 10, "me");
        assert_eq!((merged[0].metadata.recipients.clone(), merged[0].metadata.expire_at), (vec!["a".to_string(), "b".into()], 9_000));
        // the server's later deadline and newer readers win too; someone else's post is left as fetched
        let merged = merge_posts(vec![mk("me", &["a", "c"], 12_000)], vec![mk("me", &["b"], 9_000)], 10, "me");
        assert_eq!((merged[0].metadata.recipients.clone(), merged[0].metadata.expire_at), (vec!["a".to_string(), "c".into(), "b".into()], 12_000));
        let merged = merge_posts(vec![mk("you", &[], 0)], vec![mk("you", &["b"], 9_000)], 10, "me");
        assert_eq!((merged[0].metadata.recipients.len(), merged[0].metadata.expire_at), (0, 0));
        // the union is capped
        let many: Vec<String> = (0..crate::priority::MAX_RECIPIENTS).map(|i| format!("u{i}")).collect();
        let held = vec![mk("me", &[], 0)];
        let mut full = mk("me", &[], 0);
        full.metadata.recipients = many;
        let merged = merge_posts(vec![full], held.into_iter().map(|mut h| { h.metadata.recipients = vec!["x".into()]; h }).collect(), 10, "me");
        assert_eq!(merged[0].metadata.recipients.len(), crate::priority::MAX_RECIPIENTS);
    }

    #[test]
    fn merge_keeps_live_posts_dedupes_sorts_and_caps() {
        let merged = merge_posts(vec![post("a", "", 1), post("b", "", 3)], vec![post("b", "", 3), post("c", "", 2)], 10, "");
        assert_eq!(merged.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["a", "c", "b"]);
        let capped = merge_posts(vec![post("a", "", 1), post("b", "", 2), post("c", "", 3)], vec![], 2, "");
        assert_eq!(capped.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["b", "c"]); // newest kept
    }
}
