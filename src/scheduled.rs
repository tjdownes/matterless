// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Scheduled messages (`mtl-9zd`): schedule what is in a message box, and list, edit, reschedule, send now or delete what waits on the
//! server. The pure rules and the server calls come first, with tests; the sidebar list and the windows are an `impl App` block.

use super::*;
use crate::api::{safe_id, Client};
use crate::forward::{reminder_time, when_field, PostDlg, MAX_POST};
use jiff::ZonedDateTime;
use serde_json::{json, Value};

/// shortcut: at most this many are listed (the soonest first); page the list if someone schedules more.
const MAX_LIST: usize = 200;

const WEEKLY: &str = "Repeat every week";

/// One waiting message. `raw` is the server's object: an edit sends it back with only the text, time and weekly repeat changed, so priority,
/// files and burn-on-read are kept.
#[derive(Clone, Debug)]
pub struct Item {
    pub(crate) id: String,
    pub(crate) channel: String,
    root: String,
    pub(crate) message: String,
    /// Milliseconds.
    at: i64,
    /// Why the server did not send it ("" = still waiting).
    error: String,
    pub(crate) raw: Value,
}

impl Item {
    fn parse(v: &Value) -> Option<Item> {
        let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        let (id, channel, root) = (s("id"), s("channel_id"), s("root_id"));
        (safe_id(&id).is_ok() && safe_id(&channel).is_ok() && (root.is_empty() || safe_id(&root).is_ok()))
            .then(|| Item { id, channel, root, message: s("message"), at: v["scheduled_at"].as_i64().unwrap_or(0), error: s("error_code"), raw: v.clone() })
    }

    /// How it repeats: "weekly", or something a newer server has. Such ones are never "sent now": that would end or fork the series (as the
    /// web app).
    fn repeats(&self) -> Option<&str> {
        self.raw["repeat_type"].as_str().filter(|r| !r.is_empty())
    }

    /// The name of its repeat switch.
    fn repeat_label(&self) -> String {
        self.repeats().filter(|r| *r != "weekly").map_or_else(|| WEEKLY.into(), |r| format!("Repeats ({})", clean_to(r, 20)))
    }

    /// May it still be edited, rescheduled or sent? Otherwise only deleted.
    fn alive(&self) -> bool {
        matches!(self.error.as_str(), "" | "unknown" | "unable_to_send")
    }

    /// The text as a list or a question shows it: burn-on-read text is not put on show.
    fn shown(&self) -> &str {
        if self.raw["type"] == "burn_on_read" { "Burn-on-read message" } else { &self.message }
    }

    fn problem(&self) -> Option<&'static str> {
        Some(match self.error.as_str() {
            "" => return None,
            "channel_archived" => "the channel is archived",
            "channel_not_found" => "the channel no longer exists",
            "no_channel_permission" | "no_channel_member" => "you may not post there any more",
            "thread_deleted" => "the thread was deleted",
            "user_deleted" | "user_missing" => "the account is deactivated",
            "restricted_dm" => "direct messages with this person are not allowed",
            _ => "the server could not send it",
        })
    }
}

/// A time (ms) as the picker's field shows it, in `now`'s zone.
pub(crate) fn stamp(ms: i64, now: &ZonedDateTime) -> String {
    jiff::Timestamp::from_millisecond(ms).map(|t| t.to_zoned_datetime(now.time_zone().clone()).strftime("%Y-%m-%d %H:%M").to_string()).unwrap_or_default()
}

/// The time (ms) an edit asks for. An untouched field keeps the original to the millisecond: the field has neither seconds nor which
/// of a repeated (daylight saving) hour was meant.
fn edit_time(field: &str, original: i64, now: &ZonedDateTime) -> Option<i64> {
    if original > now.timestamp().as_millisecond() && field == stamp(original, now) {
        Some(original)
    } else {
        reminder_time(field, now).map(|s| s * 1000)
    }
}

/// What a save changes about the repeat: nothing (None), the zone to repeat in, or "" to end it. A series whose time stays is not touched:
/// one made elsewhere may be in another zone, or repeat in a way this app does not know.
fn repeat(on: bool, item: Option<&Item>, at_ms: i64, now: &ZonedDateTime) -> Option<String> {
    let old = item.filter(|i| i.repeats().is_some());
    match (old, on) {
        (Some(_), false) => Some(String::new()),
        (None, false) => None,
        (Some(i), true) if i.at == at_ms => None,
        (_, true) => crate::dates::name(now.time_zone()).map(String::from),
    }
}

/// A 4xx answer (as `Client::explain` words it): the server refused, so nothing was posted. 408 and 499 say nothing of the kind.
pub(crate) fn refused(error: &str) -> bool {
    matches!(crate::api::status(error), Some(n @ 400..=498) if n != 408)
}

/// What the server answered that lost what `asked` (a request body) wanted: burn-on-read or priority. `got` is a post or a stored
/// scheduled message, which keeps its priority at the top level. An unreadable answer counts as lost. The weekly repeat: `lost_repeat`.
fn lost(asked: &Value, got: &Value) -> Option<String> {
    let prio = |v: &Value| priority::Prio::from_json(v).unwrap_or_default();
    let opts = priority::SendOpts { burn: asked["type"] == "burn_on_read", prio: prio(&asked["metadata"]["priority"]), ..Default::default() };
    let kept = if got["priority"].is_object() { &got["priority"] } else { &got["metadata"]["priority"] };
    priority::unapplied_to(&opts, got["type"] == "burn_on_read", prio(kept))
}

/// `asked` wanted a repeat that the stored message `got` does not have.
fn lost_repeat(asked: &Value, got: &Value) -> bool {
    asked["repeat_type"].as_str().is_some_and(|r| !r.is_empty() && got["repeat_type"] != r)
}

/// The server's `{team: [...], "directChannels": [...]}`, soonest first.
fn parse(v: &Value) -> Vec<Item> {
    let mut list: Vec<Item> = v.as_object().into_iter().flat_map(|o| o.values()).filter_map(Value::as_array).flatten().filter_map(Item::parse).collect();
    list.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
    list
}

/// The body of `POST /posts/schedule` (`repeat`: every week, in that zone). The server reads `priority` when it sends and `metadata.priority` when it checks permission.
pub(crate) fn new_body(channel: &str, root: &str, msg: &str, file_ids: &[String], opts: &priority::SendOpts, at_ms: i64, repeat: Option<&str>) -> Value {
    let mut body = json!({"channel_id": channel, "root_id": root, "message": msg, "file_ids": file_ids, "scheduled_at": at_ms});
    opts.add_to(&mut body);
    if let Some(p) = body["metadata"].get("priority").cloned() {
        body["priority"] = p;
    }
    set_repeat(&mut body, repeat);
    body
}

/// Apply what `repeat` said. An empty type ends a series (leaving it out would keep it); a type that is there stays.
fn set_repeat(body: &mut Value, repeat: Option<&str>) {
    let Some(zone) = repeat else { return };
    if zone.is_empty() {
        body["repeat_type"] = json!("");
    } else if body["repeat_type"].as_str().is_none_or(str::is_empty) {
        body["repeat_type"] = json!("weekly");
    }
    body["repeat_timezone"] = json!(zone);
}

/// The body of `PUT /posts/schedule/{id}`: the server's copy with what was changed.
fn edited(mut raw: Value, text: &str, at_ms: i64, repeat: Option<&str>) -> Value {
    (raw["message"], raw["scheduled_at"]) = (json!(text), json!(at_ms));
    set_repeat(&mut raw, repeat);
    raw
}

/// The body of `POST /posts` for "send now".
pub(crate) fn now_body(it: &Item, pending_id: &str) -> Value {
    let mut body = json!({"channel_id": it.channel, "root_id": it.root, "message": it.message, "file_ids": it.raw["file_ids"].as_array().cloned().unwrap_or_default(), "pending_post_id": pending_id});
    let prio = if it.raw["priority"].is_object() { &it.raw["priority"] } else { &it.raw["metadata"]["priority"] };
    if prio.is_object() {
        body["metadata"] = json!({"priority": prio});
    }
    if it.raw["type"] == "burn_on_read" {
        body["type"] = it.raw["type"].clone(); // never as an ordinary, permanent message
    }
    if it.raw["props"].is_object() {
        body["props"] = it.raw["props"].clone();
    }
    body
}

/// What the worker is asked to do.
pub enum Op {
    List { team: String },
    /// `repeat`, here and in `Update`: see the function `repeat`. `uids`: the box's file cards, so that exactly these leave the box when the server has the message.
    Create { channel: String, root: String, msg: String, file_ids: Vec<String>, uids: Vec<u64>, opts: priority::SendOpts, at_ms: i64, repeat: Option<String> },
    Update { team: String, item: Box<Item>, text: String, at_ms: i64, repeat: Option<String> },
    Delete { id: String },
    SendNow { me: String, team: String, item: Box<Item> },
}

/// Why nothing was changed, and the server's newer copy when that is the reason.
pub struct Refusal {
    pub(crate) why: String,
    newer: Option<Box<Item>>,
}

impl From<String> for Refusal {
    fn from(why: String) -> Self {
        Refusal { why, newer: None }
    }
}

impl Op {
    /// The answer when the request could not be made or did not finish. Every `Op` must be answered: the answer releases the box.
    pub fn failed(&self, why: &str) -> Ans {
        match self {
            Op::List { team } => Ans::List { team: team.clone(), result: Err(why.into()) },
            Op::Create { channel, root, msg, uids, at_ms, .. } => Ans::Created { channel: channel.clone(), root: root.clone(), msg: msg.clone(), uids: uids.clone(), at_ms: *at_ms, error: Some(why.into()), lost: false },
            Op::Update { .. } => Ans::Updated(Err(why.to_string().into())),
            Op::Delete { .. } => Ans::Done(Err(format!("Could not delete the scheduled message: {why}"))),
            Op::SendNow { .. } => Ans::Done(Err(format!("Could not finish sending: {why}. Check the channel: the message may have been sent."))),
        }
    }
}

/// (channel, post): a post that should have burned and can be deleted.
type TakeBack = (String, String);

pub enum Ans {
    List { team: String, result: Result<Vec<Item>, String> },
    /// `lost`: the server has it, but without its burn-on-read, priority or repeat.
    Created { channel: String, root: String, msg: String, uids: Vec<u64>, at_ms: i64, error: Option<String>, lost: bool },
    /// A save ended.
    Updated(Result<(), Refusal>),
    /// A delete or send-now ended: the line to show.
    Done(Result<&'static str, String>),
    /// Sent now, but without its burn-on-read or priority: the warning, and the (channel, post) that should have burned.
    Unapplied { warn: String, take_back: Option<TakeBack> },
}

/// Fixtures for the `scheduled` demo scene.
#[cfg(any(test, feature = "demo"))]
pub fn demo_list(team: &str) -> Ans {
    let at = store::unix_now() * 1000 + 86_400_000;
    let v = json!({"t": [
        {"id": "s1", "channel_id": "c-engineering", "message": "Stand-up moves to 10:30 from Monday.", "scheduled_at": at},
        {"id": "s2", "channel_id": "c-design", "message": "Here are the new mock-ups.", "scheduled_at": at + 3_600_000, "error_code": "unable_to_send"},
    ]});
    Ans::List { team: team.into(), result: Ok(parse(&v)) }
}

/// Runs on the ordered worker, so answers arrive in the order asked; `Op::List` alone runs in the pool (a list read before a change that ends
/// first is read again: every change makes it stale). Errors are answers: none may reach the general error path.
pub fn run(c: &Client, op: Op) -> Ans {
    let text = |e: Box<dyn std::error::Error>| e.to_string();
    match op {
        Op::List { team } => {
            let result = c.scheduled(&team).map(|v| {
                let mut list = parse(&v);
                list.truncate(MAX_LIST);
                list
            });
            let result = result.map_err(text);
            Ans::List { team, result }
        }
        Op::Create { channel, root, msg, file_ids, uids, opts, at_ms, repeat } => {
            let body = new_body(&channel, &root, &msg, &file_ids, &opts, at_ms, repeat.as_deref());
            let (error, lost) = match c.schedule(body.clone()) {
                Ok(got) => (None, lost(&body, &got).is_some() || lost_repeat(&body, &got)),
                Err(e) => (Some(text(e)), false),
            };
            Ans::Created { channel, root, msg, uids, at_ms, error, lost }
        }
        Op::Update { team, item, text, at_ms, repeat } => Ans::Updated(update(c, &team, &item, &text, at_ms, repeat.as_deref())),
        Op::Delete { id } => Ans::Done(c.unschedule(&id).map(|()| "Scheduled message deleted.").map_err(|e| format!("Could not delete the scheduled message: {e}"))),
        Op::SendNow { me, team, item } => match send_now(c, &me, &team, &item) {
            Ok(Some((warn, take_back))) => Ans::Unapplied { warn, take_back },
            done => Ans::Done(done.map(|_| "Scheduled message sent.")),
        },
    }
}

/// The server's copy of `item` as it is now, refused when it is gone or was changed since it was read: nothing is overwritten or posted
/// that the user has not seen.
fn current(c: &Client, team: &str, item: &Item) -> Result<Item, Refusal> {
    let list = c.scheduled(team).map_err(|e| e.to_string())?;
    unchanged(item, parse(&list).into_iter().find(|i| i.id == item.id))
}

fn unchanged(item: &Item, fresh: Option<Item>) -> Result<Item, Refusal> {
    let fresh = fresh.ok_or_else(|| "That message is no longer scheduled: it was already sent or deleted.".to_string())?;
    if fresh.message != item.message || fresh.raw["update_at"] != item.raw["update_at"] {
        return Err(Refusal { why: "That message was changed on another device. Look at it again.".into(), newer: Some(Box::new(fresh)) });
    }
    Ok(fresh)
}

fn update(c: &Client, team: &str, item: &Item, text: &str, at_ms: i64, repeat: Option<&str>) -> Result<(), Refusal> {
    let body = edited(current(c, team, item)?.raw, text, at_ms, repeat);
    let got = c.reschedule(&item.id, body.clone()).map_err(|e| e.to_string())?;
    if repeat.is_some() && lost_repeat(&body, &got) {
        return Err(Refusal { why: "The server saved the message without its repeat.".into(), newer: Item::parse(&got).map(Box::new) });
    }
    Ok(())
}

/// Post, then remove the scheduled copy (the web app's order: a failed post loses nothing). The list is read again first, so a message
/// the server has sent meanwhile, or one changed on another device, is not posted.
/// shortcut: the server has no atomic "send now"; its job firing between these requests posts the message twice.
fn send_now(c: &Client, me: &str, team: &str, item: &Item) -> Result<Option<(String, Option<TakeBack>)>, String> {
    let fresh = current(c, team, item).map_err(|r| format!("Not sent. {}", r.why))?;
    let body = now_body(&fresh, &format!("{me}:{}", fresh.id));
    let posted = c.post_raw(body.clone()).map_err(|e| post_failed(&e.to_string()))?;
    let posted = priority::confirmed(posted, |p| lost(&body, p).is_some(), |p| c.get_value(&format!("/posts/{}", safe_id(p["id"].as_str()?).ok()?)).ok());
    let removed = c.unschedule(&fresh.id).map_err(|e| e.to_string());
    sent(&fresh.channel, &body, &posted, removed)
}

/// What a "send now" that posted has to say: a warning when burn-on-read or priority was dropped, and whether the copy is gone.
fn sent(channel: &str, body: &Value, posted: &Value, removed: Result<(), String>) -> Result<Option<(String, Option<TakeBack>)>, String> {
    let stuck = removed.err().map(|e| format!("The message was sent, but its scheduled copy could not be removed and would be sent again: delete it ({e})."));
    let Some(warn) = lost(body, posted) else { return stuck.map_or(Ok(None), Err) };
    let burn = body["type"] == "burn_on_read" && posted["type"] != "burn_on_read";
    let take_back = posted["id"].as_str().filter(|id| burn && safe_id(id).is_ok()).map(|id| (channel.to_string(), id.to_string()));
    Ok(Some((stuck.map_or_else(|| warn.clone(), |s| format!("{s} {warn}.")), take_back)))
}

/// The line for a post that failed: without a refusal the answer may just have been lost.
fn post_failed(e: &str) -> String {
    if refused(e) {
        format!("Could not send the scheduled message: {e}")
    } else {
        format!("The message may have been sent ({e}). Check the channel; if it is there, delete the scheduled copy.")
    }
}

#[derive(Default)]
pub struct State {
    list: Vec<Item>,
    /// The team the list is for.
    team: String,
    /// The list must be asked for again.
    pub stale: bool,
    /// The list of `team` is on its way: what goes stale meanwhile is asked for once it is here.
    asking: bool,
    /// The sidebar entry is unfolded (this session only).
    open: bool,
    /// A change is on its way: the box it came from ("", "" for one made in the list).
    pub busy: Option<(String, String)>,
    /// The edit window on its way to the server; after a refusal it opens again, with what was typed.
    edit: Option<Dlg>,
}

impl State {
    pub fn pending(&self) -> bool {
        self.busy.is_some() || self.edit.is_some()
    }

    #[cfg(test)]
    pub fn list_for_test(&mut self, item: Value) {
        self.list.extend(Item::parse(&item));
    }

    /// Is this sent message one I scheduled as burn-on-read? (The server takes it off the list after it is sent.)
    pub fn burns(&self, p: &Post) -> bool {
        self.list.iter().any(|i| i.raw["type"] == "burn_on_read" && i.channel == p.channel_id && i.root == p.root_id && i.message == p.message)
    }

    /// Is this box's text being scheduled right now? Then it must not also be sent.
    pub fn holds(&self, channel: &str, root: &str) -> bool {
        self.busy.as_ref().is_some_and(|(c, r)| c == channel && r == root)
    }
}

/// What a click in the sidebar list asked for.
pub enum Side {
    Toggle,
    Edit(String),
    Send(String),
    Delete(String),
}

pub enum Dlg {
    New { channel: String, root: String, when: String, weekly: bool },
    /// `team`: whose list it is from; a refused save can come back after a team switch.
    /// `opened`: `when` as the app filled it in; equal to it, the time is untouched. `weekly`: it repeats, weekly or as it did.
    Edit { team: String, item: Box<Item>, text: String, when: String, opened: String, weekly: bool, error: Option<String> },
    Confirm { item: Box<Item>, send: bool },
}

impl Dlg {
    /// The thread root it belongs to: the window closes if that post is deleted.
    pub fn root(&self) -> &str {
        match self {
            Dlg::New { root, .. } => root,
            _ => "",
        }
    }
}

pub const BUSY: &str = "Still saving a scheduled message…";

impl App {
    /// Ask for the list when the team changes or something made it stale.
    pub(crate) fn sched_sync(&mut self) {
        // a refused save comes back as soon as no other window is open, in the team it was made in
        let here = matches!(&self.sched.edit, Some(Dlg::Edit { team, .. }) if self.team_id() == Some(team.as_str()));
        if here && self.post_dlg.is_none() && self.sched.busy.is_none() && let Some(d) = self.sched.edit.take() {
            dialog::forget_discard(&self.ctx, "sched_edit");
            self.post_dlg = Some(PostDlg::Scheduled(d));
        }
        if !self.caps.scheduled {
            self.sched.list.clear();
            self.sched.team.clear();
            return;
        }
        // nothing is allocated on the frames where nothing changed
        let Some(id) = self.team_id() else { return };
        let switched = id != self.sched.team;
        if !switched && (self.sched.asking || !self.sched.stale) {
            return;
        }
        let team = id.to_string();
        if switched {
            self.sched.list.clear();
            self.sched.team = team.clone();
        }
        (self.sched.stale, self.sched.asking) = (false, true);
        self.cmd(Cmd::Sched(Op::List { team }));
    }

    pub(crate) fn on_scheduled(&mut self, ans: Ans) {
        match ans {
            Ans::List { team, result } if team == self.sched.team => {
                self.sched.asking = false;
                match result {
                    Ok(list) => self.sched.list = list,
                    Err(e) => self.status = format!("Could not load your scheduled messages: {e}"),
                }
            }
            Ans::List { .. } => {}
            Ans::Created { channel, root, msg, uids, at_ms, error, lost } => {
                (self.sched.busy, self.sched.stale) = (None, true); // after an error too: the request may have arrived
                match error {
                    Some(e) if refused(&e) => self.status = format!("Could not schedule the message: {e}"),
                    Some(e) => self.status = format!("The message may have been scheduled ({e}). Look in Scheduled before you send or schedule it again."),
                    None => {
                        self.clear_scheduled_box(&channel, &root, &msg, &uids);
                        let when = self.sched_time(at_ms);
                        if lost {
                            self.status = format!("Scheduled for {when}, but the server did not keep its burn-on-read, priority or weekly repeat. Delete it in Scheduled if that matters.");
                        } else {
                            self.notice(format!("Message scheduled for {when}."));
                        }
                    }
                }
            }
            Ans::Updated(result) => {
                (self.sched.busy, self.sched.stale) = (None, true);
                let edit = self.sched.edit.take();
                let Err(Refusal { why, newer }) = result else {
                    self.notice("Scheduled message updated.");
                    return;
                };
                self.status = format!("Could not change the scheduled message: {why}");
                if let Some(Dlg::Edit { team, mut item, mut text, mut when, mut opened, mut weekly, .. }) = edit {
                    let mut error = why;
                    if let Some(newer) = newer {
                        let now = crate::dates::now();
                        let fresh = stamp(newer.at, &now);
                        if when == opened {
                            when = fresh.clone(); // an untouched time follows the other device
                        }
                        opened = fresh;
                        error = format!("{error} It now reads: \"{}\". Save again to replace it with yours.", notify::preview(newer.shown(), 120));
                        if text == item.message {
                            text = newer.message.clone(); // untouched text must not put the old one back
                        }
                        if weekly == item.repeats().is_some() {
                            weekly = newer.repeats().is_some();
                        }
                        item = newer;
                    }
                    self.sched.edit = Some(Dlg::Edit { team, item, text, when, opened, weekly, error: Some(error) });
                }
            }
            Ans::Done(result) => {
                (self.sched.busy, self.sched.stale) = (None, true);
                match result {
                    Ok(done) => self.notice(done),
                    Err(e) => self.status = e,
                }
            }
            Ans::Unapplied { warn, take_back } => {
                (self.sched.busy, self.sched.stale) = (None, true);
                self.status = warn;
                if take_back.is_some() {
                    self.unburned = take_back; // a priority warning must not clear an earlier offer
                }
            }
        }
    }

    /// The server has the message: it leaves its box. Text typed since stays.
    fn clear_scheduled_box(&mut self, channel: &str, root: &str, msg: &str, uids: &[u64]) {
        self.draft_sent(channel, root, msg);
        let gone = |list: &mut Vec<Att>| list.retain(|a| !uids.contains(&a.uid));
        if let Some(th) = self.thread.as_mut().filter(|t| !root.is_empty() && t.root == root) {
            if th.draft == msg {
                th.draft.clear();
            }
            gone(&mut th.attachments);
        } else if !root.is_empty() {
            if self.thread_drafts.get(root).is_some_and(|t| t == msg) {
                self.thread_drafts.remove(root);
            }
            self.thread_attach.get_mut(root).map(gone);
        } else if self.current.as_deref() == Some(channel) {
            if self.draft == msg {
                self.draft.clear();
                self.forget_undo(0);
                self.send.opts = Default::default();
            }
            gone(&mut self.attachments);
        } else {
            // (a message of files only has no saved text: its priority and burn settings still go)
            if self.drafts.get(channel).map_or("", String::as_str) == msg {
                self.drafts.remove(channel);
                self.send.kept.remove(channel);
            }
            self.attach_stash.get_mut(channel).map(gone);
        }
    }

    fn sched_time(&self, ms: i64) -> String {
        when(ms).map(|d| settings::format_date_time(&d, self.settings.is_12h(&self.lang), true)).unwrap_or_default()
    }

    /// The text and files of a box.
    fn box_of(&self, channel: &str, root: &str) -> Option<(&str, &[Att])> {
        if root.is_empty() {
            (self.current.as_deref() == Some(channel)).then_some((self.draft.as_str(), self.attachments.as_slice()))
        } else {
            self.thread.as_ref().filter(|t| t.root == root).map(|t| (t.draft.as_str(), t.attachments.as_slice()))
        }
    }

    /// Why this box cannot be scheduled: the same rules as for sending it.
    fn box_problem(&self, channel: &str, root: &str) -> Option<&'static str> {
        let Some((text, atts)) = self.box_of(channel, root) else { return Some("That message box is no longer open.") };
        if text.trim().is_empty() && atts.is_empty() {
            Some("There is nothing to schedule.")
        } else if self.cmdst.is_command(text) {
            Some("A command cannot be scheduled.")
        } else if text.chars().count() > MAX_POST {
            Some("The message is too long to schedule.")
        } else if !atts.is_empty() && attach::gate(atts) != attach::Gate::Ready {
            Some(if attach::gate(atts) == attach::Gate::Uploading { attach::STILL } else { attach::FAILED_FILE })
        } else if root.is_empty() {
            self.send.opts.missing(&self.caps)
        } else {
            None
        }
    }

    /// The clock button of a box: check, then ask when.
    pub(crate) fn open_schedule(&mut self, channel: String, root: String) {
        if self.sched.busy.is_some() {
            self.status = BUSY.into();
        } else if let Some(why) = self.box_problem(&channel, &root) {
            self.status = why.into();
        } else {
            self.post_dlg = Some(PostDlg::Scheduled(Dlg::New { channel, root, when: forward::tomorrow_morning(), weekly: false }));
        }
    }

    fn create_scheduled(&mut self, channel: &str, root: &str, at_ms: i64, repeat: Option<String>) {
        if let Some(why) = self.box_problem(channel, root) {
            self.status = why.into();
            return;
        }
        let Some((msg, atts)) = self.box_of(channel, root) else { return };
        let (msg, file_ids, uids) = (msg.to_string(), attach::ids(atts), atts.iter().map(|a| a.uid).collect());
        let opts = if root.is_empty() { self.send.opts.clone() } else { Default::default() };
        self.sched.busy = Some((channel.into(), root.into()));
        self.status = "Scheduling…".into();
        self.comp = None; // the box is read-only now: no suggestion may be put into it
        self.cmd(Cmd::Sched(Op::Create { channel: channel.into(), root: root.into(), msg, file_ids, uids, opts, at_ms, repeat }));
    }

    pub(crate) fn sched_side(&mut self, act: Side) {
        let id = match &act {
            Side::Toggle => {
                self.sched.open = !self.sched.open;
                self.sched.stale |= self.sched.open;
                return;
            }
            Side::Edit(id) | Side::Send(id) | Side::Delete(id) => id,
        };
        let Some(item) = self.sched.list.iter().find(|i| i.id == *id).cloned().map(Box::new) else { return };
        if self.sched.busy.is_some() {
            self.status = BUSY.into();
            return;
        }
        dialog::forget_discard(&self.ctx, "sched_edit");
        self.post_dlg = Some(PostDlg::Scheduled(match act {
            Side::Edit(_) => {
                let when = stamp(item.at, &crate::dates::now());
                Dlg::Edit { team: self.sched.team.clone(), text: item.message.clone(), weekly: item.repeats().is_some(), item, opened: when.clone(), when, error: None }
            }
            Side::Send(_) => Dlg::Confirm { item, send: true },
            _ => Dlg::Confirm { item, send: false },
        }));
    }

    /// May this one repeat? The server refuses files and burn-on-read in a series, and a zone without a name; it ends one whatever its switch says.
    fn may_repeat(&self, d: &Dlg) -> bool {
        let plain = match d {
            Dlg::New { channel, root, .. } => self.box_of(channel, root).is_some_and(|b| b.1.is_empty()) && !(root.is_empty() && self.send.opts.burn),
            Dlg::Edit { item, .. } if item.repeats().is_some() => return true,
            Dlg::Edit { item, .. } => item.raw["type"] != "burn_on_read" && item.raw["file_ids"].as_array().is_none_or(Vec::is_empty),
            Dlg::Confirm { .. } => false,
        };
        plain && self.caps.weekly && crate::dates::name(&crate::dates::here()).is_some()
    }

    /// Draw one of the windows; `false`: it is done.
    pub(crate) fn sched_dlg(&mut self, ui: &mut egui::Ui, d: &mut Dlg) -> bool {
        let now = crate::dates::now();
        // the zone changed while this was open: an untouched time is shown in the new one, not read in it
        if let Dlg::Edit { item, when, opened, .. } = d && when == opened {
            *opened = stamp(item.at, &now);
            when.clone_from(opened);
        }
        // milliseconds
        let at = match &*d {
            Dlg::New { when, .. } => reminder_time(when, &now).map(|s| s * 1000),
            Dlg::Edit { item, when, .. } => edit_time(when, item.at, &now),
            Dlg::Confirm { .. } => None,
        };
        let channel = match &*d {
            Dlg::New { channel, .. } => channel.as_str(),
            Dlg::Edit { item, .. } | Dlg::Confirm { item, .. } => item.channel.as_str(),
        };
        let name = self.channels.iter().find(|c| c.id == channel).map_or_else(|| "an unavailable channel".to_string(), |c| clean_to(&self.label(c), 64));
        let everyone = |text: &str| (massmention::find(text).is_some() && self.mass_channel(channel)).then_some("This mentions everyone in the channel: they are all notified when it is sent.");
        let warn = match &*d {
            Dlg::New { channel, root, .. } => everyone(self.box_of(channel, root).map_or("", |b| b.0)),
            Dlg::Edit { text, .. } => everyone(text),
            Dlg::Confirm { item, send: true } => everyone(&item.message),
            Dlg::Confirm { .. } => None,
        };
        let may_repeat = self.may_repeat(d);
        let label = if let Dlg::Edit { item, .. } = &*d { item.repeat_label() } else { WEEKLY.into() };
        let repeats = |ui: &mut egui::Ui, weekly: &mut bool| {
            if may_repeat {
                let note = if label == WEEKLY { "On the same day and at the same time, until you change or delete it." } else { "This app can only keep it or switch it off." };
                kit::switch_row(ui, &label, note, weekly);
            }
        };
        let (mut go, mut cancel) = (false, false);
        let out = match d {
            Dlg::New { when, weekly, .. } => dialog::Dialog::new("sched_new", "Schedule message").actions().show(ui, |ui, dlg| {
                let first = dlg.first_frame;
                dlg.body(ui, |ui, _| {
                    if let Some(w) = warn {
                        kit::banner(ui, kit::Tone::Info, w);
                    }
                    go = when_field(ui, when, first, at);
                    repeats(ui, weekly);
                });
                dlg.footer(ui, |ui| {
                    go |= kit::primary(ui, "Schedule", at.is_some());
                    cancel = kit::secondary(ui, "Cancel", true);
                });
            }),
            Dlg::Edit { item, text, when, weekly, error, .. } => {
                let ok = at.is_some() && (!text.trim().is_empty() || item.raw["file_ids"].as_array().is_some_and(|f| !f.is_empty()));
                dialog::Dialog::new("sched_edit", "Edit scheduled message").actions().dirty(*text != item.message || *weekly != item.repeats().is_some()).show(ui, |ui, dlg| {
                    let first = dlg.first_frame;
                    dlg.body(ui, |ui, area| {
                        ui.label(kit::caption(&format!("To: {name}")));
                        if let Some(e) = error {
                            kit::banner(ui, kit::Tone::Error, e);
                        }
                        if let Some(w) = warn {
                            kit::banner(ui, kit::Tone::Info, w);
                        }
                        egui::ScrollArea::vertical().id_salt("sched_text").max_height((area.y - if error.is_some() { 170.0 } else { 90.0 } - if may_repeat { 50.0 } else { 0.0 }).max(60.0)).show(ui, |ui| {
                            crate::a11y::name(&ui.add(egui::TextEdit::multiline(text).desired_rows(4).desired_width(f32::INFINITY).char_limit(MAX_POST)), "Message");
                        });
                        // Enter in the one-line time field saves
                        go = when_field(ui, when, first, at) && ok;
                        repeats(ui, weekly);
                    });
                    dlg.footer(ui, |ui| {
                        go |= kit::primary(ui, "Save", ok);
                        cancel = kit::secondary(ui, "Cancel", true);
                    });
                })
            }
            Dlg::Confirm { item, send } => {
                let (title, button) = if *send { ("Send now?", "Send now") } else { ("Delete scheduled message?", "Delete") };
                dialog::Dialog::new("sched_confirm", title).no_default().actions().show(ui, |ui, dlg| {
                    dlg.body(ui, |ui, _| {
                        ui.label(kit::caption(&format!("To: {name}")));
                        if let Some(w) = warn {
                            kit::banner(ui, kit::Tone::Info, w);
                        }
                        ui.label(kit::muted(&notify::preview(item.shown(), 160)));
                    });
                    dlg.footer(ui, |ui| {
                        go = if *send { kit::primary(ui, button, true) } else { kit::danger(ui, button, true) };
                        cancel = kit::secondary(ui, "Cancel", true);
                    });
                })
            }
        };
        if !go {
            return !cancel && !out.close;
        }
        match d {
            Dlg::New { channel, root, weekly, .. } => {
                if let Some(at) = at {
                    self.create_scheduled(channel, root, at, repeat(*weekly && may_repeat, None, at, &now));
                }
            }
            Dlg::Edit { team, item, text, when, opened, weekly, .. } => {
                if let Some(at_ms) = at {
                    let repeat = repeat(*weekly, Some(&**item), at_ms, &now);
                    self.sched.busy = Some(Default::default());
                    self.sched.edit = Some(Dlg::Edit { team: team.clone(), item: item.clone(), text: text.clone(), when: when.clone(), opened: opened.clone(), weekly: *weekly, error: None });
                    self.cmd(Cmd::Sched(Op::Update { team: team.clone(), item: item.clone(), text: text.clone(), at_ms, repeat }));
                }
            }
            Dlg::Confirm { item, send } => {
                let op = if *send {
                    Op::SendNow { me: self.my_id().to_string(), team: self.sched.team.clone(), item: item.clone() }
                } else {
                    Op::Delete { id: item.id.clone() }
                };
                self.sched.busy = Some(Default::default());
                self.cmd(Cmd::Sched(op));
            }
        }
        false
    }

    /// The sidebar's "Scheduled (n)" entry, above Drafts, while something waits.
    pub(crate) fn scheduled_entries(&self, ui: &mut egui::Ui, fa: &mut FrameActs) {
        let n = self.sched.list.len();
        if n == 0 {
            return;
        }
        let failed = self.sched.list.iter().filter(|i| !i.error.is_empty()).count();
        let note = if failed > 0 { format!(", {failed} not sent") } else { String::new() };
        let head = format!("Scheduled ({n}{note}) {}", if self.sched.open { "▾" } else { "▸" });
        let color = if failed > 0 { pal().error } else { pal().muted };
        if ui.horizontal(|ui| { ui.add_space(10.0); ui.selectable_label(false, RichText::new(head).size(13.0).color(color)) }).inner.on_hover_text("Messages the server will send later").clicked() {
            fa.sched = Some(Side::Toggle);
        }
        if !self.sched.open {
            return;
        }
        // Rows look alike, so one that is well out of view is a gap as high as the first. A focused row comes into view, so Tab finds the
        // next one drawn; a screen reader needs them all. One with the focus or an open menu is always drawn, or it would lose both.
        let held_id = egui::Id::NULL.with("sched-held");
        let held = ui.data(|d| d.get_temp::<Option<String>>(held_id)).flatten();
        let mut holds = None;
        let (cull, mut height) = (!a11y::tree_on(ui.ctx()), None::<f32>);
        for it in &self.sched.list {
            let top = ui.cursor().top();
            if let Some(h) = height.filter(|h| cull && held.as_ref() != Some(&it.id) && (top + h < ui.clip_rect().top() - rowcache::MARGIN_RESIZING || top > ui.clip_rect().bottom() + rowcache::MARGIN_RESIZING)) {
                ui.allocate_space(vec2(ui.available_width(), h));
                continue;
            }
            let chan = self.channels.iter().find(|c| c.id == it.channel);
            let title = chan.map_or_else(|| "Unavailable channel".to_string(), |c| clean_name(&self.label(c)));
            let open = chan.is_some_and(|c| c.delete_at == 0) && it.alive();
            let into_view = |r: &egui::Response| if r.gained_focus() { r.scroll_to_me_animation(None, egui::style::ScrollAnimation::none()) };
            let row = ui.horizontal(|ui| {
                ui.add_space(22.0);
                // the menu is placed first, from the right, so a long text can never push it out of the row
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let menu = ui.menu_button("…", |ui| {
                        crate::kit::menu(ui);
                        if ui.add_enabled(open, egui::Button::new("Edit or reschedule…")).clicked() {
                            fa.sched = Some(Side::Edit(it.id.clone()));
                        }
                        if it.repeats().is_none() && ui.add_enabled(open, egui::Button::new("Send now…")).clicked() {
                            fa.sched = Some(Side::Send(it.id.clone()));
                        }
                        if crate::kit::menu_danger(ui, "Delete…") {
                            fa.sched = Some(Side::Delete(it.id.clone()));
                        }
                    });
                    let (open_menu, menu) = (menu.inner.is_some(), menu.response);
                    menu.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Actions for the scheduled message in {title}")));
                    into_view(&menu);
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let color = if it.error.is_empty() { pal().muted } else { pal().error };
                        let text = format!("{title}  {}", drafts::preview(it.shown()));
                        let r = ui.add_enabled(open, egui::Button::new(RichText::new(text).size(12.0).color(color)).frame(false).truncate());
                        into_view(&r);
                        if open_menu || menu.has_focus() || r.has_focus() {
                            holds = Some(it.id.clone());
                        }
                        let tip = |ui: &mut egui::Ui| {
                            let weekly = it.repeats().map(|r| if r == "weekly" { ", every week".into() } else { format!(", {}", it.repeat_label().to_lowercase()) }).unwrap_or_default();
                            let failed = it.problem().map(|why| format!(". Not sent: {why}")).unwrap_or_default();
                            ui.label(format!("{title}, {}{weekly}{failed}", self.sched_time(it.at)));
                        };
                        if r.on_hover_ui(tip).on_disabled_hover_ui(tip).clicked() {
                            fa.sched = Some(Side::Edit(it.id.clone()));
                        }
                    });
                });
            });
            height.get_or_insert(row.response.rect.height());
        }
        if holds != held {
            ui.data_mut(|d| d.insert_temp(held_id, holds));
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn item(id: &str, extra: Value) -> Value {
        let mut v = json!({"id": id, "channel_id": "c-engineering", "root_id": "", "message": "hi", "scheduled_at": 2, "error_code": "", "update_at": 1});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    }

    #[test]
    fn the_list_joins_team_and_direct_drops_odd_ids_and_sorts() {
        let v = json!({"t": [item("b", json!({})), item("../x", json!({})), item("e", json!({"channel_id": ""}))], "directChannels": [item("a", json!({"scheduled_at": 1}))], "odd": 3});
        assert_eq!(parse(&v).iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert!(parse(&json!(null)).is_empty());
        let it = &parse(&json!({"t": [item("a", json!({"error_code": "channel_archived", "repeat_type": "weekly"}))]}))[0];
        assert!(!it.alive() && it.repeats() == Some("weekly") && it.problem() == Some("the channel is archived"));
    }

    #[test]
    fn priority_and_burn_go_with_a_scheduled_message_and_with_send_now() {
        let opts = priority::SendOpts { channel: "c".into(), prio: priority::Prio { level: priority::Level::Urgent, ack: true, persistent: false }, burn: true };
        let b = new_body("c", "", "m", &["f".into()], &opts, 5, None);
        assert_eq!((b["scheduled_at"].as_i64(), b["type"].as_str(), b["file_ids"][0].as_str()), (Some(5), Some("burn_on_read"), Some("f")));
        assert_eq!(b["priority"], b["metadata"]["priority"]);
        assert_eq!(b["priority"]["requested_ack"], true);
        let plain = new_body("c", "", "m", &[], &Default::default(), 5, None);
        assert!(plain.get("priority").is_none() && plain.get("repeat_type").is_none());
        let it = Item::parse(&item("a", json!({"type": "burn_on_read", "priority": b["priority"], "file_ids": ["f"]}))).unwrap();
        let p = now_body(&it, "me:a");
        assert_eq!((p["type"].as_str(), p["metadata"]["priority"]["priority"].as_str(), p["pending_post_id"].as_str(), p.get("scheduled_at")), (Some("burn_on_read"), Some("urgent"), Some("me:a"), None));
    }

    /// `n` waiting messages spread over `channels`, unfolded in the sidebar (also for `perfbench`).
    pub(crate) fn fill(app: &mut App, n: usize, channels: &[String]) {
        app.caps.scheduled = true;
        app.sched_sync();
        let list: Vec<Value> = (0..n).map(|k| json!({"id": format!("s{k:0>25}"), "channel_id": channels[k % channels.len()], "message": format!("scheduled message number {k}"), "scheduled_at": 4_000_000_000_000i64 + k as i64})).collect();
        app.on_scheduled(Ans::List { team: app.sched.team.clone(), result: Ok(parse(&json!({"t": list}))) });
        app.sched.open = true;
    }

    fn app() -> App {
        let mut app = demo::app(&egui::Context::default(), "main");
        (app.me, app.channels, app.teams, app.team) = (Some(demo::me()), demo::channels().into(), demo::teams(), 0);
        app.caps.scheduled = true;
        app.current = Some("c-engineering".into());
        app
    }

    #[test]
    fn one_list_request_is_on_its_way_and_a_change_meanwhile_asks_once_more() {
        let mut app = app();
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        let asked = || rx.try_iter().filter(|c| matches!(c, Cmd::Sched(Op::List { .. }))).count();
        let team = app.team_id().unwrap().to_string();
        app.sched_sync();
        assert_eq!(asked(), 1);
        for _ in 0..5 {
            app.sched.stale = true; // what a live event does
            app.sched_sync();
        }
        assert_eq!(asked(), 0);
        app.on_scheduled(Ans::List { team: "another".into(), result: Ok(vec![]) });
        app.sched_sync();
        assert_eq!(asked(), 0, "not the answer it waits for");
        for (n, answer) in [Err("offline".into()), Ok(vec![])].into_iter().enumerate() {
            app.on_scheduled(Ans::List { team: team.clone(), result: answer });
            app.sched_sync();
            app.sched_sync();
            assert_eq!(asked(), 1 - n, "the five changes ask once more");
        }
        app.sched.asking = true;
        app.teams.push(serde_json::from_value(json!({"id": "t2", "name": "t2", "display_name": "T2"})).unwrap());
        app.team = app.teams.len() - 1;
        app.sched_sync();
        assert_eq!(asked(), 1, "another team's list does not wait");
    }

    #[test]
    fn a_box_keeps_its_text_until_the_server_has_it() {
        let mut app = app();
        app.draft = "later".into();
        app.open_schedule("c-engineering".into(), String::new());
        assert!(matches!(app.post_dlg, Some(PostDlg::Scheduled(Dlg::New { .. }))));
        app.create_scheduled("c-engineering", "", 9_000, None);
        assert!(app.sched.holds("c-engineering", "") && app.draft == "later");
        let done = |msg: &str, error: Option<&str>| Ans::Created { channel: "c-engineering".into(), root: String::new(), msg: msg.into(), uids: vec![], at_ms: 9_000, error: error.map(str::to_string), lost: false };
        app.on_scheduled(done("later", Some("403 Forbidden: no")));
        assert!(app.status.starts_with("Could not schedule"));
        app.on_scheduled(done("later", Some("timeout")));
        assert!(app.status.contains("may have been scheduled"));
        assert!(app.draft == "later" && app.sched.busy.is_none() && app.sched.stale);
        app.draft = "typed since".into();
        app.on_scheduled(done("later", None));
        assert_eq!(app.draft, "typed since");
        app.on_scheduled(done("typed since", None));
        assert!(app.draft.is_empty() && app.status.starts_with("Message scheduled for"));
        // answered after a channel switch: the stashed draft goes
        app.drafts.insert("c-engineering".into(), "gone".into());
        app.current = Some("c-design".into());
        app.draft = "gone".into();
        app.on_scheduled(done("gone", None));
        assert!(app.drafts.is_empty() && app.draft == "gone");
    }

    #[test]
    fn what_cannot_be_sent_cannot_be_scheduled() {
        let mut app = app();
        for (draft, burn) in [("", false), ("secret", true)] {
            (app.draft, app.send.opts.burn) = (draft.into(), burn);
            app.open_schedule("c-engineering".into(), String::new());
            assert!(app.post_dlg.is_none() && !app.status.is_empty(), "{draft:?}");
        }
    }

    #[test]
    fn every_window_and_the_list_draw() {
        let mut app = app();
        app.sched_sync();
        let team = app.sched.team.clone();
        app.on_scheduled(Ans::List { team: "other".into(), result: Ok(parse(&json!({"t": [item("x", json!({}))]}))) });
        assert!(app.sched.list.is_empty(), "another team's answer");
        app.on_scheduled(Ans::List { team, result: Ok(parse(&json!({"t": [item("a", json!({})), item("b", json!({"error_code": "unknown"}))]}))) });
        app.sched_side(Side::Toggle);
        assert!(app.sched.open && app.sched.stale);
        for act in [Side::Edit("a".into()), Side::Send("a".into()), Side::Delete("b".into())] {
            app.sched_side(act);
            let ctx = app.ctx.clone();
            ctx.run_ui(Default::default(), |ui| {
                app.show_post_dlg(ui);
                app.scheduled_entries(ui, &mut FrameActs::default());
            })
            .textures_delta
            .clear();
            assert!(app.post_dlg.take().is_some());
        }
    }

    /// Rows out of view are gaps: the list is as long as with all of them drawn (as for a screen reader), what is in view looks the same, and
    /// Tab, pressed in every frame, still stops at both buttons of every row, both ways, in view.
    #[test]
    fn rows_out_of_view_are_gaps_that_tab_still_reaches() {
        let run = |all: bool| {
            let mut app = app();
            let channels: Vec<String> = app.channels.iter().take(3).map(|c| c.id.clone()).collect();
            fill(&mut app, 60, &channels);
            let ctx = egui::Context::default();
            if all {
                ctx.enable_accesskit();
            }
            let frame = |events: Vec<egui::Event>, offset: Option<f32>| {
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(260.0, 200.0))), events, ..Default::default() };
                let mut size = 0.0;
                let mut out = ctx.run_ui(input, |ui| {
                    let mut area = egui::ScrollArea::vertical();
                    if let Some(y) = offset {
                        area = area.vertical_scroll_offset(y);
                    }
                    size = area.show(ui, |ui| app.scheduled_entries(ui, &mut FrameActs::default())).content_size.y;
                });
                out.textures_delta.clear();
                let mut texts: Vec<(String, i32)> = out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some((t.galley.text().to_string(), t.pos.y.round() as i32)) } else { None }).filter(|t| (0..200).contains(&t.1)).collect();
                texts.sort();
                (size, texts, ctx.viewport(|v| v.prev_pass.widgets.layers().map(|(_, w)| w.len()).sum::<usize>()))
            };
            for _ in 0..3 {
                frame(vec![], None);
            }
            let views: Vec<_> = [0.0, 333.0, 700.0].into_iter().map(|y| { frame(vec![], Some(y)); frame(vec![], None) }).collect();
            frame(vec![], Some(0.0));
            let mut seen = [HashSet::new(), HashSet::new()];
            for (back, seen) in seen.iter_mut().enumerate() {
                for _ in 0..121 {
                    let modifiers = if back == 1 { egui::Modifiers::SHIFT } else { Default::default() };
                    frame(vec![egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers }], None);
                    seen.extend(ctx.memory(|m| m.focused()));
                }
                let at = ctx.memory(|m| m.focused()).and_then(|f| ctx.read_response(f)).expect("a focused button").rect;
                frame(vec![], None);
                assert!(at.top() > -60.0 && at.bottom() < 260.0, "out of view: {at:?}");
            }
            (views, seen)
        };
        let ((few, tabbed), (all, _)) = (run(false), run(true));
        for (f, a) in few.iter().zip(&all) {
            assert_eq!((f.0, &f.1), (a.0, &a.1));
            assert!(f.1.len() > 8 && f.2 * 2 < a.2, "{} texts in view, {} widgets, {} with all rows", f.1.len(), f.2, a.2);
        }
        assert_eq!(tabbed[0].len(), 121, "the title and two buttons in each of 60 rows");
        assert!(tabbed[1].len() >= 120, "{}", tabbed[1].len());
    }

    #[test]
    fn a_row_with_the_focus_or_an_open_menu_stays_when_it_is_scrolled_away() {
        let mut app = app();
        fill(&mut app, 60, &["c-engineering".into()]);
        let ctx = egui::Context::default();
        let frame = |events: Vec<egui::Event>, offset: Option<f32>| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(260.0, 200.0))), events, ..Default::default() };
            let mut area = egui::ScrollArea::vertical();
            if let Some(y) = offset {
                area = area.vertical_scroll_offset(y);
            }
            ctx.run_ui(input, |ui| { area.clone().show(ui, |ui| app.scheduled_entries(ui, &mut FrameActs::default())); }).textures_delta.clear();
        };
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        (0..3).for_each(|_| frame(vec![], None));
        (0..4).for_each(|_| frame(vec![key(egui::Key::Tab)], None)); // the title, the first row's two buttons, the second row's menu
        let focus = ctx.memory(|m| m.focused());
        assert!(focus.is_some());
        (0..4).for_each(|_| frame(vec![], Some(900.0)));
        assert_eq!(ctx.memory(|m| m.focused()), focus);
        frame(vec![], Some(0.0));
        frame(vec![key(egui::Key::Enter)], None);
        (0..2).for_each(|_| frame(vec![], None));
        assert!(egui::Popup::is_any_open(&ctx), "the menu is open");
        ctx.memory_mut(|m| m.surrender_focus(focus.unwrap()));
        (0..4).for_each(|_| frame(vec![], Some(900.0)));
        assert!(egui::Popup::is_any_open(&ctx));
    }

    #[test]
    fn an_untouched_time_is_kept_exactly() {
        let now = "2027-11-01T00:00[America/New_York]".parse().unwrap();
        // 01:30 on 7 November 2027 happens twice: the first one, with seconds, must stay as it is
        let first = "2027-11-07T01:30:42-04:00".parse::<jiff::Timestamp>().unwrap().as_millisecond() + 5;
        assert_eq!(edit_time("2027-11-07 01:30", first, &now), Some(first));
        assert_ne!(edit_time("2027-11-07 01:31", first, &now), Some(first));
        assert_eq!(edit_time(&stamp(1_000, &now), 1_000, &now), None, "an overdue one needs a new time");
    }

    #[test]
    fn a_weekly_repeat_is_set_kept_and_ended() {
        let now: ZonedDateTime = "2027-11-01T00:00[America/New_York]".parse().unwrap();
        let berlin = Item::parse(&item("a", json!({"repeat_type": "weekly", "repeat_timezone": "Europe/Berlin"}))).unwrap();
        assert_eq!(repeat(true, None, 5, &now).as_deref(), Some("America/New_York"));
        assert_eq!(repeat(true, Some(&berlin), berlin.at, &now), None, "only the text changed");
        assert_eq!(repeat(true, Some(&berlin), 5, &now).as_deref(), Some("America/New_York"), "the time was typed in this zone");
        assert_eq!((repeat(false, Some(&berlin), berlin.at, &now).as_deref(), repeat(false, None, 5, &now)), (Some(""), None));
        let fields = |b: &Value| [b.get("repeat_type").cloned(), b.get("repeat_timezone").cloned()];
        let body = new_body("c", "", "m", &[], &Default::default(), 5, Some("Europe/Paris"));
        assert_eq!(fields(&body), [Some(json!("weekly")), Some(json!("Europe/Paris"))]);
        assert_eq!(fields(&edited(body.clone(), "m", 5, Some(""))), [Some(json!("")), Some(json!(""))], "left out, the server would go on");
        // a text edit changes nothing else: neither a repeat this app does not know, nor a message of a server that has none
        for extra in [json!({"repeat_type": "daily", "repeat_timezone": "Europe/Berlin"}), json!({}), json!({"repeat_type": "", "repeat_timezone": ""})] {
            let it = Item::parse(&item("a", extra)).unwrap();
            let new = edited(it.raw.clone(), "new", it.at, repeat(it.repeats().is_some(), Some(&it), it.at, &now).as_deref());
            assert_eq!((fields(&new), &new["message"]), (fields(&it.raw), &json!("new")));
        }
        let daily = Item::parse(&item("a", json!({"repeat_type": "daily", "repeat_timezone": "Europe/Berlin"}))).unwrap();
        let moved = edited(daily.raw.clone(), "hi", 5, repeat(true, Some(&daily), 5, &now).as_deref());
        assert_eq!(fields(&moved), [Some(json!("daily")), Some(json!("America/New_York"))], "a new time, still daily");
        assert_eq!((daily.repeat_label().as_str(), berlin.repeat_label().as_str()), ("Repeats (daily)", WEEKLY));
        // the server's answer
        assert!(lost_repeat(&body, &json!({"id": "a"})) && lost_repeat(&body, &json!({"repeat_type": ""})) && lost_repeat(&body, &Value::Null));
        assert!(!lost_repeat(&body, &body) && !lost_repeat(&json!({"repeat_type": ""}), &Value::Null) && !lost_repeat(&json!({}), &Value::Null));
    }

    #[test]
    fn an_untouched_time_stays_when_the_zone_changes_under_the_window() {
        let mut app = app();
        let it = Item::parse(&item("a", json!({"scheduled_at": 4_000_000_000_000i64}))).unwrap();
        let draw = |app: &mut App, zone: &str, d: &mut Dlg| {
            crate::dates::choose(crate::dates::zone(zone).as_ref());
            app.ctx.clone().run_ui(Default::default(), |ui| { app.sched_dlg(ui, d); }).textures_delta.clear();
            let Dlg::Edit { item, when, .. } = d else { unreachable!() };
            (when.clone(), edit_time(when, item.at, &crate::dates::now()))
        };
        let mut d = Dlg::Edit { team: String::new(), item: Box::new(it.clone()), text: "hi".into(), when: "x".into(), opened: "x".into(), weekly: false, error: None };
        let paris = draw(&mut app, "Europe/Paris", &mut d);
        let tokyo = draw(&mut app, "Asia/Tokyo", &mut d);
        assert_eq!((paris.1, tokyo.1), (Some(it.at), Some(it.at)));
        assert_ne!(paris.0, tokyo.0, "shown in the new zone");
        if let Dlg::Edit { when, .. } = &mut d { *when = "2099-01-01 10:00".into() }
        assert_eq!(draw(&mut app, "Europe/Paris", &mut d).0, "2099-01-01 10:00", "what was typed stays");
        crate::dates::choose(None);
    }

    #[test]
    fn a_repeat_is_offered_where_the_server_takes_it_and_can_always_be_ended() {
        let mut app = app();
        app.draft = "later".into();
        let new = || Dlg::New { channel: "c-engineering".into(), root: String::new(), when: String::new(), weekly: false };
        let edit = |extra: Value| { let item = Box::new(Item::parse(&item("a", extra)).unwrap()); Dlg::Edit { team: String::new(), text: String::new(), when: String::new(), opened: String::new(), weekly: item.repeats().is_some(), item, error: None } };
        crate::dates::choose(crate::dates::zone("Europe/Paris").as_ref()); // the system's may have no name
        assert!(!app.may_repeat(&new()) && !app.may_repeat(&edit(json!({}))), "the server has it switched off");
        assert!(app.may_repeat(&edit(json!({"repeat_type": "weekly"}))));
        app.caps.weekly = true;
        assert!(app.may_repeat(&new()) && app.may_repeat(&edit(json!({}))));
        assert!(!app.may_repeat(&edit(json!({"type": "burn_on_read"}))) && !app.may_repeat(&edit(json!({"file_ids": ["f"]}))));
        app.send.opts.burn = true;
        assert!(!app.may_repeat(&new()));
        crate::dates::choose(None);
    }

    #[test]
    fn a_reply_without_burn_or_priority_is_reported() {
        let burn = json!({"type": "burn_on_read"});
        let urgent = json!({"metadata": {"priority": {"priority": "urgent", "requested_ack": false}}});
        assert!(lost(&burn, &json!({"id": "p", "type": ""})).unwrap().contains("burn-on-read"));
        assert!(lost(&burn, &Value::Null).is_some(), "an unreadable reply proves nothing");
        assert!(lost(&burn, &json!({"type": "burn_on_read"})).is_none());
        assert!(lost(&urgent, &json!({"type": ""})).unwrap().contains("urgent"));
        assert!(lost(&urgent, &json!({"priority": urgent["metadata"]["priority"]})).is_none(), "a scheduled message");
        assert!(lost(&urgent, &urgent).is_none(), "a post");
        assert!(lost(&json!({}), &Value::Null).is_none(), "nothing was asked for");
    }

    #[test]
    fn a_send_now_that_did_not_burn_offers_to_take_it_back() {
        let mut app = app();
        app.sched.busy = Some(Default::default());
        app.on_scheduled(Ans::Unapplied { warn: "not burned".into(), take_back: Some(("c-engineering".into(), "p1".into())) });
        assert!(app.sched.busy.is_none() && app.status == "not burned" && app.unburned.is_some());
        app.on_scheduled(Ans::Unapplied { warn: "no priority".into(), take_back: None });
        assert!(app.status == "no priority" && app.unburned.is_some());
    }

    #[test]
    fn a_stuck_scheduled_copy_keeps_the_take_back() {
        let body = json!({"type": "burn_on_read"});
        let plain = json!({"id": "p1", "type": ""});
        let (warn, take_back) = sent("c", &body, &plain, Err("500".into())).unwrap().unwrap();
        assert!(warn.contains("delete it (500)") && warn.contains("did not apply burn-on-read"));
        assert_eq!(take_back, Some(("c".into(), "p1".into())));
        assert!(sent("c", &json!({}), &plain, Err("500".into())).is_err());
        assert_eq!(sent("c", &json!({}), &plain, Ok(())), Ok(None));
    }

    #[test]
    fn only_a_refusal_says_nothing_was_posted() {
        for e in ["400 Bad Request: no", "403 Forbidden: no", "429 Too Many Requests: busy"] {
            assert!(post_failed(e).starts_with("Could not send"), "{e}");
        }
        for e in ["408 Request Timeout: x", "502 Bad Gateway: x", "timeout: global", "io: connection reset", ""] {
            assert!(post_failed(e).contains("may have been sent"), "{e}");
        }
    }

    #[test]
    fn only_its_own_answer_releases_a_box() {
        let mut app = app();
        app.draft = "later".into();
        app.create_scheduled("c-engineering", "", 9_000, None);
        app.on_err("something else failed".into());
        assert!(app.sched.holds("c-engineering", ""), "or it could be sent now and again later");
        let op = Op::Create { channel: "c-engineering".into(), root: String::new(), msg: "later".into(), file_ids: vec![], uids: vec![], opts: Default::default(), at_ms: 9_000, repeat: None };
        app.on_scheduled(op.failed("not signed in"));
        assert!(app.sched.busy.is_none() && app.draft == "later");
    }

    #[test]
    fn a_refused_save_opens_again_with_what_was_typed() {
        let mut app = app();
        let old = Item::parse(&item("a", json!({}))).unwrap();
        let theirs = Item::parse(&item("a", json!({"message": "theirs", "update_at": 2}))).unwrap();
        assert!(unchanged(&old, Some(old.clone())).is_ok() && unchanged(&old, None).is_err());
        let refusal = unchanged(&old, Some(theirs)).unwrap_err();
        let here = app.team_id().unwrap().to_string();
        app.sched.edit = Some(Dlg::Edit { team: "elsewhere".into(), item: Box::new(old.clone()), text: "hi".into(), when: "2030-01-01 10:00".into(), opened: String::new(), weekly: false, error: None });
        app.sched.busy = Some(Default::default());
        let newer = || Refusal { why: "changed".into(), newer: Some(Box::new(Item::parse(&item("a", json!({"message": "theirs", "update_at": 2}))).unwrap())) };
        app.on_scheduled(Ans::Updated(Err(newer())));
        app.sched_sync();
        assert!(app.post_dlg.is_none(), "not in another team");
        let Some(Dlg::Edit { text, .. }) = app.sched.edit.take() else { panic!("kept") };
        assert_eq!(text, "theirs", "untouched text follows the newer copy, or Save again would put the old one back");
        app.sched.edit = Some(Dlg::Edit { team: here, item: Box::new(old), text: "mine".into(), when: "2030-01-01 10:00".into(), opened: String::new(), weekly: false, error: None });
        app.sched.busy = Some(Default::default());
        app.on_scheduled(Ans::Updated(Err(refusal)));
        app.sched_sync();
        let Some(PostDlg::Scheduled(Dlg::Edit { team, item, text, when, opened, weekly, error: Some(error) })) = app.post_dlg.take() else { panic!("the window is back") };
        assert_eq!((item.message.as_str(), text.as_str(), when.as_str()), ("theirs", "mine", "2030-01-01 10:00"));
        assert!(error.contains("theirs"), "{error}");
        app.sched.edit = Some(Dlg::Edit { team, item, text, when, opened, weekly, error: None });
        app.on_scheduled(Ans::Updated(Ok(())));
        app.sched_sync();
        assert!(app.post_dlg.is_none() && app.sched.edit.is_none());
    }
}
