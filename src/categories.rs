// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Sidebar categories (spec 050): the server's own grouping of my channels (Favorites, Channels, Direct messages and custom ones). The pure
//! rules are at the top, with tests; the requests, the sidebar drawing and the name dialog are `impl App` blocks (this module is a child of
//! the crate root, so it can reach `App`'s private fields). Everything the server sends here is untrusted: counts and lengths are bounded,
//! ids must be URL-safe, unknown channel ids are ignored when drawing.

use super::*;
use serde_json::{Value, json};

/// Most categories kept from one answer, and the longest category name kept for display / typed by me (the server allows 40).
const MAX_CATS: usize = 64;
const NAME_SHOW: usize = 64;
/// Longest order list kept (ids the app did not parse are kept so the order PUT stays complete).
const ORDER_MAX: usize = 256;
/// Mattermost's SidebarCategoryDisplayNameMaxRunes: names longer than this are refused by the server.
pub const NAME_INPUT: usize = 22;
/// Original names are kept (capped) so a category I did not rename goes back to the server byte for byte (emoji selectors and all).
const NAME_RAW: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Favorites,
    Channels,
    Direct,
    Custom,
}

impl Kind {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "favorites" => Self::Favorites,
            "channels" => Self::Channels,
            "direct_messages" => Self::Direct,
            "custom" => Self::Custom,
            _ => return None,
        })
    }

    fn wire(self) -> &'static str {
        match self {
            Self::Favorites => "favorites",
            Self::Channels => "channels",
            Self::Direct => "direct_messages",
            Self::Custom => "custom",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Favorites => "Favorites",
            Self::Channels => "Channels",
            Self::Direct => "Direct messages",
            Self::Custom => "Untitled",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Alpha,
    Recent,
    Manual,
}

impl Sort {
    fn wire(self) -> &'static str {
        match self {
            Self::Alpha => "alpha",
            Self::Recent => "recent",
            Self::Manual => "manual",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Category {
    pub id: String,
    pub kind: Kind,
    /// Cleaned for display.
    pub name: String,
    /// The name as the server sent it (capped), for sending back unchanged.
    raw_name: String,
    pub sort: Sort,
    pub muted: bool,
    pub collapsed: bool,
    /// Channel ids, in the server's (manual) order. May hold ids I do not know (other teams' leftovers, archived channels): kept, never drawn.
    pub ids: Vec<String>,
}

/// The server's answer as categories in the server's order. Accepts `{"order": [...], "categories": [...]}` or a bare array. Categories with an
/// unusable id or an unknown type are dropped, ids are deduplicated, everything is bounded. An empty result means "do not use categories".
pub fn parse(v: &Value) -> Vec<Category> {
    let list = v.get("categories").unwrap_or(v).as_array().map_or(&[][..], |a| a.as_slice());
    let mut cats: Vec<Category> = vec![];
    for c in list {
        let (Some(id), Some(kind)) = (c["id"].as_str(), c["type"].as_str().and_then(Kind::parse)) else { continue };
        if safe_id(id).is_err() || cats.iter().any(|x| x.id == id) {
            continue;
        }
        let raw = c["display_name"].as_str().unwrap_or("");
        let name = clean_to(raw.trim(), NAME_SHOW);
        let sort = match c["sorting"].as_str() {
            Some("alpha") => Sort::Alpha,
            Some("recent") => Sort::Recent,
            Some("manual") => Sort::Manual,
            _ if kind == Kind::Direct => Sort::Recent,
            _ => Sort::Alpha,
        };
        let mut seen = HashSet::new();
        let ids = c["channel_ids"].as_array().into_iter().flatten().filter_map(|i| i.as_str()).filter(|i| safe_id(i).is_ok() && seen.insert(*i)).take(FLAGS_MAX).map(String::from).collect();
        cats.push(Category {
            id: id.to_string(),
            kind,
            name: if name.is_empty() { kind.title().to_string() } else { name },
            raw_name: raw.chars().take(NAME_RAW).collect(),
            sort,
            muted: c["muted"].as_bool().unwrap_or(false),
            collapsed: c["collapsed"].as_bool().unwrap_or(false),
            ids,
        });
        if cats.len() >= MAX_CATS {
            break;
        }
    }
    // the server's order list first (ids it does not know about are ignored), then whatever it did not mention in the order received
    let order: Vec<&str> = v["order"].as_array().into_iter().flatten().filter_map(|i| i.as_str()).collect();
    cats.sort_by_key(|c| order.iter().position(|o| *o == c.id).unwrap_or(usize::MAX)); // stable: the rest keep their received order
    cats
}

/// The server's whole `order` list (ids that pass `safe_id`, deduplicated, bounded), including ids `parse` dropped.
pub fn parse_order(v: &Value) -> Vec<String> {
    let mut seen = HashSet::new();
    v["order"].as_array().into_iter().flatten().filter_map(|i| i.as_str()).filter(|i| safe_id(i).is_ok() && seen.insert(*i)).take(ORDER_MAX).map(String::from).collect()
}

/// An answer parsed: the categories and the server's full order.
pub type Fetched = (Vec<Category>, Vec<String>);

pub fn parse_all(v: &Value) -> Fetched {
    (parse(v), parse_order(v))
}

/// The order to PUT after the local categories were reordered: the server's full list with my known categories put in their new order in the
/// slots they held, ids I do not know kept where they were, and known ones the server did not list appended. The `order` PUT must hold every id.
pub fn order_ids(cats: &[Category], full: &[String]) -> Vec<String> {
    let known: HashSet<&str> = cats.iter().map(|c| c.id.as_str()).collect();
    let mut mine = cats.iter().map(|c| c.id.clone());
    let mut out: Vec<String> = vec![];
    for id in full {
        if known.contains(id.as_str()) {
            out.extend(mine.next());
        } else {
            out.push(id.clone());
        }
    }
    out.extend(mine.filter(|id| !out.contains(id)).collect::<Vec<_>>());
    out
}

/// Whether the server accepts a channel of this type in this kind of category: Favorites and custom ones take any; Channels only public and
/// private channels, Direct messages only direct and group messages.
pub fn can_move_to(cat: Kind, channel_kind: &str) -> bool {
    let dm = matches!(channel_kind, "D" | "G");
    match cat {
        Kind::Favorites | Kind::Custom => true,
        Kind::Channels => !dm,
        Kind::Direct => dm,
    }
}

/// Why a category name cannot be used (None = fine): empty, longer than the server's limit in characters, or the same as another category
/// (compared without case). `own` is the category being renamed.
pub fn name_error(text: &str, cats: &[Category], own: Option<&str>, pending: &[String]) -> Option<&'static str> {
    let t = text.trim();
    if t.is_empty() {
        return Some("Type a name.");
    }
    if t.chars().count() > NAME_INPUT {
        return Some("Too long.");
    }
    let low = t.to_lowercase();
    if pending.iter().any(|n| n.trim().to_lowercase() == low) || cats.iter().any(|c| Some(c.id.as_str()) != own && (c.name.to_lowercase() == low || c.raw_name.trim().to_lowercase() == low)) {
        return Some("A category with this name exists.");
    }
    None
}

/// A custom category was deleted: its channels go to their home categories (the server does the same), so a later update of those does
/// not drop them. Ids that are no channel of mine are dropped with it.
pub fn fold_into_homes(cats: &mut [Category], removed: Category, kind_of: impl Fn(&str) -> Option<String>) {
    for id in removed.ids {
        let Some(kind) = kind_of(&id) else { continue };
        if cats.iter().any(|c| c.ids.contains(&id)) {
            continue;
        }
        if let Some(h) = home(cats, &kind) {
            cats[h].ids.push(id);
        }
    }
}

/// A channel as the layout needs it.
pub struct Chan<'a> {
    pub id: &'a str,
    pub kind: &'a str,
    /// Lowercased label, the alphabetical key.
    pub key: String,
    /// Time of the last post (ms), for "recent".
    pub recent: i64,
}

/// The category an unlisted channel goes to: Channels for public and private channels, Direct messages for the others; if the server has no
/// such category, the last one (a channel must never vanish).
fn home(cats: &[Category], channel_kind: &str) -> Option<usize> {
    let want = if matches!(channel_kind, "D" | "G") { Kind::Direct } else { Kind::Channels };
    cats.iter().position(|c| c.kind == want).or(cats.len().checked_sub(1))
}

/// Where a channel goes when taken out of Favorites: its home category.
pub fn home_id<'a>(cats: &'a [Category], channel_kind: &str) -> Option<&'a str> {
    home(cats, channel_kind).map(|i| cats[i].id.as_str())
}

/// Per category, the indices into `chans` in display order. A channel is shown once (the first category that lists it wins); a channel no
/// category lists (the server has not caught up) is placed in its home category; ids no channel has are skipped.
pub fn layout(cats: &[Category], chans: &[Chan]) -> Vec<Vec<usize>> {
    let mut by_id: HashMap<&str, usize> = HashMap::new();
    for (i, c) in chans.iter().enumerate() {
        by_id.entry(c.id).or_insert(i);
    }
    let mut placed: HashSet<&str> = HashSet::new();
    let mut members: Vec<Vec<(usize, usize)>> = vec![vec![]; cats.len()];
    for (ci, cat) in cats.iter().enumerate() {
        for (pos, id) in cat.ids.iter().enumerate() {
            if let Some(&i) = by_id.get(id.as_str())
                && placed.insert(chans[i].id)
            {
                members[ci].push((i, pos));
            }
        }
    }
    for (i, c) in chans.iter().enumerate() {
        if by_id.get(c.id) == Some(&i)
            && !placed.contains(c.id)
            && let Some(ci) = home(cats, c.kind)
        {
            members[ci].push((i, usize::MAX));
        }
    }
    for (m, cat) in members.iter_mut().zip(cats) {
        let key = |i: usize| (chans[i].key.as_str(), chans[i].id);
        match cat.sort {
            Sort::Alpha => m.sort_by(|a, b| key(a.0).cmp(&key(b.0))),
            Sort::Recent => m.sort_by(|a, b| chans[b.0].recent.cmp(&chans[a.0].recent).then_with(|| key(a.0).cmp(&key(b.0)))),
            Sort::Manual => m.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| key(a.0).cmp(&key(b.0)))),
        }
    }
    members.into_iter().map(|m| m.into_iter().map(|(i, _)| i).collect()).collect()
}

/// A collapsed category still shows its unread channels and the open one (as Mattermost does).
pub fn is_shown(collapsed: bool, unread: bool, current: bool) -> bool {
    !collapsed || unread || current
}

/// Put a channel at the top of category `target`, taking it out of every other one. Returns the indices of the categories that changed
/// (empty if the target does not exist or already has it first and nothing else lists it).
pub fn move_to(cats: &mut [Category], channel: &str, target: &str) -> Vec<usize> {
    let Some(t) = cats.iter().position(|c| c.id == target) else { return vec![] };
    if cats[t].ids.first().map(String::as_str) == Some(channel) && cats.iter().filter(|c| c.ids.iter().any(|i| i == channel)).count() == 1 {
        return vec![];
    }
    let mut changed = vec![];
    for (i, c) in cats.iter_mut().enumerate() {
        let before = c.ids.len();
        c.ids.retain(|x| x != channel);
        if c.ids.len() != before {
            changed.push(i);
        }
    }
    cats[t].ids.insert(0, channel.to_string());
    if !changed.contains(&t) {
        changed.push(t);
    }
    changed
}

/// Move one channel a step up (`delta` -1) or down (+1) among `shown` (the category's channel ids as drawn). The category turns to manual
/// order with the drawn order frozen, so what the user sees stays and then moves. False if it cannot move.
pub fn reorder(cat: &mut Category, shown: &[String], channel: &str, delta: i32) -> bool {
    let Some(p) = shown.iter().position(|x| x == channel) else { return false };
    let q = p as i64 + i64::from(delta);
    if q < 0 || q >= shown.len() as i64 {
        return false;
    }
    let mut order = shown.to_vec();
    order.swap(p, q as usize);
    let have: HashSet<&String> = shown.iter().collect();
    let rest: Vec<String> = cat.ids.iter().filter(|x| !have.contains(x)).cloned().collect();
    cat.ids = order.into_iter().chain(rest).collect();
    cat.sort = Sort::Manual;
    true
}

/// Swap category `i` with its neighbour. False at the ends.
pub fn shift_category(cats: &mut [Category], i: usize, delta: i32) -> bool {
    let j = i as i64 + i64::from(delta);
    if i >= cats.len() || j < 0 || j >= cats.len() as i64 {
        return false;
    }
    cats.swap(i, j as usize);
    true
}

/// Drop `channel` into category `to` so it lands at slot `at` of the rows drawn there (`shown`: per category, the channel ids as drawn). It
/// leaves every other category, and `to` turns to manual order with the drawn order frozen (ids not drawn stay after). Direct messages keep
/// no order on the server, so a drop there is only a move. Returns the indices of the categories that changed (empty: nothing to save).
pub fn drop_channel(cats: &mut [Category], shown: &[Vec<String>], channel: &str, to: usize, at: usize) -> Vec<usize> {
    let (Some(cat), Some(rows)) = (cats.get(to), shown.get(to)) else { return vec![] };
    let from = rows.iter().position(|x| x == channel);
    if cat.kind == Kind::Direct {
        let id = cat.id.clone();
        return if from.is_some() { vec![] } else { move_to(cats, channel, &id) };
    }
    let mut order: Vec<String> = rows.iter().filter(|x| *x != channel).cloned().collect();
    let at = if from.is_some_and(|p| p < at) { at - 1 } else { at };
    order.insert(at.min(order.len()), channel.to_string());
    if (from.is_some() && order == *rows) || (from.is_none() && cat.ids.iter().any(|x| x == channel)) {
        return vec![]; // dropped where it was (or back into the category that lists it while it is filtered out of the drawn rows)
    }
    let mut changed = vec![to];
    for (i, c) in cats.iter_mut().enumerate() {
        let before = c.ids.len();
        c.ids.retain(|x| x != channel);
        if i != to && c.ids.len() != before {
            changed.push(i);
        }
    }
    let rest: Vec<String> = cats[to].ids.iter().filter(|x| !rows.contains(x)).cloned().collect();
    cats[to].ids = order.into_iter().chain(rest).collect();
    cats[to].sort = Sort::Manual;
    changed
}

/// Move category `i` to sit before the one at `slot` (`cats.len()` = last). False when that leaves it where it is.
pub fn drop_category(cats: &mut [Category], i: usize, slot: usize) -> bool {
    let t = if slot > i { slot - 1 } else { slot };
    if i >= cats.len() || t >= cats.len() || t == i {
        return false;
    }
    if t < i { cats[t..=i].rotate_right(1) } else { cats[i..=t].rotate_left(1) }
    true
}

fn category_json(c: &Category, me: &str, team: &str, gone: &HashSet<String>) -> Value {
    let ids: Vec<&String> = c.ids.iter().filter(|i| !gone.contains(*i)).collect();
    json!({"id": c.id, "user_id": me, "team_id": team, "type": c.kind.wire(), "display_name": c.raw_name, "sorting": c.sort.wire(), "muted": c.muted, "collapsed": c.collapsed, "channel_ids": ids})
}

/// One change to the server's categories.
#[derive(Clone, Debug, PartialEq)]
pub enum CatOp {
    /// Save these categories (the whole objects, as `PUT .../categories` wants).
    Update(Value),
    /// A new custom category with this name.
    Create(String),
    Delete(String),
    /// The ids in their new order.
    Order(Vec<String>),
}

impl CatOp {
    /// (method, path, body) of the request. Ids are checked before they go in the path.
    pub fn request(&self, me: &str, team: &str) -> Result<(&'static str, String, Option<Value>), String> {
        let (me, team) = (safe_id(me).map_err(|e| e.to_string())?, safe_id(team).map_err(|e| e.to_string())?);
        let base = format!("/users/{me}/teams/{team}/channels/categories");
        Ok(match self {
            Self::Update(body) => ("PUT", base, Some(body.clone())),
            Self::Create(name) => ("POST", base, Some(json!({"user_id": me, "team_id": team, "type": "custom", "display_name": name, "sorting": "manual", "channel_ids": []}))),
            Self::Delete(id) => ("DELETE", format!("{base}/{}", safe_id(id).map_err(|e| e.to_string())?), None),
            Self::Order(ids) => ("PUT", format!("{base}/order"), Some(json!(ids))),
        })
    }
}

pub fn list_request(me: &str, team: &str) -> Result<String, String> {
    Ok(format!("/users/{}/teams/{}/channels/categories", safe_id(me).map_err(|e| e.to_string())?, safe_id(team).map_err(|e| e.to_string())?))
}

/// `PUT .../categories` body for the categories at `changed`. Ids I do not know are sent back as they are; ids in `gone` (channels I have
/// left this session) are not.
pub fn update_body(cats: &[Category], changed: &[usize], me: &str, team: &str, gone: &HashSet<String>) -> Value {
    Value::Array(changed.iter().filter_map(|&i| cats.get(i)).map(|c| category_json(c, me, team, gone)).collect())
}

/// A write waiting its turn. It names what changed, not a copy of it: the body is built from the latest local state when it is sent.
#[derive(Clone, Debug, PartialEq)]
pub enum Pending {
    Update(String),
    Order,
    Create(String),
    Delete(String),
}

/// Everything about categories that lives for one session and one team.
#[derive(Default)]
pub struct CatState {
    /// The server's categories; empty = not loaded (or unsupported): the sidebar falls back to its own grouping.
    pub list: crate::sidebar::Tracked<Vec<Category>>,
    /// The server's full category order, including ids that were not parsed.
    pub order: Vec<String>,
    fetching: bool,
    /// Something changed while a fetch or a write was in flight: ask again when it ends.
    stale: bool,
    /// One write at a time, in the order asked: the next one is built when the one before has been answered.
    inflight: bool,
    queue: std::collections::VecDeque<Pending>,
    /// Bumped at every reset: a request or answer of an earlier life is dropped.
    pub life: u64,
    /// Channels that left my channel list this session: never sent back.
    pub gone: HashSet<String>,
    /// The stamp of `App::channels` when the channel set was last compared.
    pub seen_at: u64,
    /// The name of a Create that is in flight (the list does not have it until the next fetch).
    creating: Option<String>,
    /// The channel ids last seen (to notice a change of the set).
    seen: HashSet<String>,
    pub dialog: Option<CatDlg>,
}

impl CatState {
    /// Forget everything (team switch, the option turned off); the generation moves on.
    pub fn reset(&mut self) {
        *self = Self { life: self.life + 1, ..Default::default() };
    }

    pub fn active(&self) -> bool {
        !self.list.is_empty()
    }

    /// A write is in flight or waiting.
    pub fn busy(&self) -> bool {
        self.inflight || !self.queue.is_empty()
    }

    /// The list is known to be behind (an event came while a fetch was out): an edit now could be built from old data. A fetch merely in
    /// flight is fine: its answer is dropped if an edit is made meanwhile.
    pub fn unsettled(&self) -> bool {
        !self.busy() && self.stale
    }

    pub fn favorites_id(&self) -> Option<&str> {
        self.list.iter().find(|c| c.kind == Kind::Favorites).map(|c| c.id.as_str())
    }

    /// Whether to send a fetch now (false: one is in flight or a write is, and this one is remembered for when it ends).
    pub fn request(&mut self) -> bool {
        if self.busy() || self.fetching {
            self.stale = true;
            false
        } else {
            self.fetching = true;
            true
        }
    }

    /// A fetch answered. True if another is due. A failed answer leaves the list as it was; an answer made out of date by a write or a
    /// newer event is dropped.
    pub fn on_fetched(&mut self, result: Result<Fetched, String>) -> bool {
        self.fetching = false;
        if self.busy() {
            return false; // the write's end asks again
        }
        let stale = std::mem::take(&mut self.stale);
        if let (Ok((l, o)), false) = (result, stale) {
            *self.list = l;
            self.order = o;
        }
        stale
    }

    /// Queue a write (the same pending update or order is not queued twice).
    pub fn enqueue(&mut self, p: Pending) {
        if matches!(p, Pending::Update(_) | Pending::Order) && self.queue.contains(&p) {
            return;
        }
        // an order built before the new category is known would leave it out, and the order PUT must hold every id
        if p == Pending::Order && (self.creating.is_some() || self.queue.iter().any(|q| matches!(q, Pending::Create(_)))) {
            return;
        }
        self.queue.push_back(p);
    }

    /// The next request to send, built now from the current state; None while one is in flight or nothing is waiting. Consecutive updates
    /// are sent as one body.
    pub fn next_op(&mut self, me: &str, team: &str) -> Option<CatOp> {
        if self.inflight {
            return None;
        }
        while let Some(p) = self.queue.pop_front() {
            let op = match p {
                Pending::Update(id) => {
                    let mut ids = vec![id];
                    while let Some(Pending::Update(n)) = self.queue.front() {
                        if !ids.contains(n) {
                            ids.push(n.clone());
                        }
                        self.queue.pop_front();
                    }
                    let at: Vec<usize> = ids.iter().filter_map(|i| self.list.iter().position(|c| c.id == *i)).collect();
                    if at.is_empty() {
                        continue; // the category is gone
                    }
                    CatOp::Update(update_body(&self.list, &at, me, team, &self.gone))
                }
                Pending::Order => {
                    self.order = order_ids(&self.list, &self.order);
                    CatOp::Order(self.order.clone())
                }
                Pending::Create(n) => {
                    self.creating = Some(n.clone());
                    CatOp::Create(n)
                }
                Pending::Delete(id) => {
                    self.order.retain(|o| *o != id);
                    CatOp::Delete(id)
                }
            };
            self.inflight = true;
            return Some(op);
        }
        None
    }

    /// The write in flight ended. Afterwards call `next_op`; when nothing is busy any more fetch the truth (also how a refused change is
    /// undone on screen).
    pub fn end_write(&mut self) {
        self.inflight = false;
        self.creating = None;
        if self.queue.is_empty() {
            self.stale = false;
        }
    }

    /// The write in flight was refused or failed: what was queued after it was built on the assumption that it worked, so it is dropped; the
    /// caller fetches the truth at once (which also rolls back the optimistic edits on screen).
    pub fn fail(&mut self) {
        self.inflight = false;
        self.creating = None;
        self.queue.clear();
        self.stale = false;
    }

    /// Names of categories being created (queued or in flight), for the duplicate check.
    pub fn pending_names(&self) -> Vec<String> {
        self.queue.iter().filter_map(|q| if let Pending::Create(n) = q { Some(n.clone()) } else { None }).chain(self.creating.clone()).collect()
    }

    /// Note the channel ids I now have. Returns true when the set changed since the last call (the lists on the server may have moved too).
    /// Ids that went away are remembered in `gone` (and forgotten again if they come back).
    pub fn note_channels<'a>(&mut self, ids: impl Iterator<Item = &'a str>) -> bool {
        let now: HashSet<String> = ids.map(String::from).collect();
        if now == self.seen {
            return false;
        }
        let first = self.seen.is_empty();
        self.gone.extend(self.seen.difference(&now).cloned());
        self.gone.retain(|g| !now.contains(g));
        self.seen = now;
        !first
    }
}

pub enum DlgKind {
    New,
    Rename(String),
    Delete(String),
}

pub struct CatDlg {
    kind: DlgKind,
    /// Cleaned display name of the category (the delete question).
    name: String,
    text: String,
    focus: bool,
}

/// What the sidebar asks for during a frame (applied after drawing).
#[derive(Default)]
pub struct SideActs {
    pub pick: Option<String>,
    pub toggle_fav: Option<String>,
    pub toggle_muted: Option<String>,
    pub open_notif: Option<String>,
    pub cat: Option<CatAct>,
    pub row: Option<crate::rowmenu::RowAct>,
    pub sec: Option<crate::rowmenu::SecAct>,
    /// The "+" on the Direct messages title was clicked.
    pub open_dm: bool,
    /// A line of the "+" menu or the Add Channels menu was chosen.
    pub plus: Option<crate::channels::Plus>,
}

/// What a sidebar drag carries (egui keeps it until the pointer is released or Escape is pressed).
#[derive(Clone)]
pub enum Dragged {
    Chan { id: String, kind: String, label: String },
    Cat { id: String, name: String },
}

/// Where a drag would drop: a slot among a category's drawn rows, or before a category (`cats.len()` = last).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Target {
    Rows { cat: usize, at: usize },
    Before(usize),
}

pub enum CatAct {
    /// A channel dropped into category `to` at slot `at` of its drawn rows.
    DropChan { channel: String, to: String, at: usize },
    /// A category dropped before `before` (None = last).
    DropCat { id: String, before: Option<String> },
    Collapse(String),
    Sort(String, Sort),
    New,
    Rename(String),
    Delete(String),
    MoveCat(String, i32),
    /// Mute or unmute the whole category (its `muted` flag).
    Mute(String),
    MoveChan { channel: String, to: String },
    Shift { cat: String, channel: String, delta: i32 },
}

impl App {
    /// A write or a dialog is the sidebar's business: the name dialog counts as a window for the keyboard guards (see `chan_modal`).
    pub fn cats_modal(&self) -> bool {
        self.cats.dialog.is_some()
    }

    /// Ask for the categories of the current team (once at a time).
    pub fn cats_request(&mut self) {
        if !self.settings.categories_on() || self.demo.is_some() {
            return; // the option is off: no category request of any kind (and demo mode sends nothing, so none would be answered)
        }
        let (Some(team), me) = (self.team_id().map(String::from), self.my_id().to_string()) else { return };
        if !me.is_empty() && self.cats.request() {
            self.cmd(Cmd::Cats { me, team, life: self.cats.life });
        }
    }

    pub fn on_cats(&mut self, team: String, life: u64, result: Result<Fetched, String>) {
        if self.team_id() != Some(team.as_str()) || life != self.cats.life || !self.settings.categories_on() {
            return; // another team's, an earlier life's, or the option was turned off meanwhile
        }
        if self.cats.on_fetched(result) {
            self.cats_request();
        }
        self.sync_favs();
    }

    pub fn on_cat_done(&mut self, team: String, life: u64, error: Option<String>) {
        if self.team_id() != Some(team.as_str()) || life != self.cats.life {
            return;
        }
        if let Some(e) = error {
            self.status = format!("Could not change the sidebar: {}", clean_to(&e, 200));
            self.cats.fail(); // later writes assumed this one worked
        } else {
            self.cats.end_write();
        }
        self.cats_pump();
        if !self.cats.busy() {
            self.cats_request();
        }
    }

    /// Notice a change of my channel set (join, leave, new direct message, archive): the server moved channels between categories too.
    /// Called every frame while categories are in use; free unless the channel list was touched.
    pub fn cats_watch_channels(&mut self) {
        if self.cats.seen_at == self.channels.stamp() {
            return;
        }
        self.cats.seen_at = self.channels.stamp();
        if self.cats.note_channels(self.channels.iter().map(|c| c.id.as_str())) {
            self.cats_request();
        }
    }

    /// An edit may be built only from a list that is not known to be behind. Says so in the status line when not.
    fn cats_edit_ok(&mut self) -> bool {
        if self.cats.unsettled() {
            self.status = "The sidebar is refreshing from the server. Try again in a moment.".into();
            return false;
        }
        true
    }

    /// Send the next waiting write, if none is in flight.
    fn cats_pump(&mut self) {
        let (Some(team), me) = (self.team_id().map(String::from), self.my_id().to_string()) else { return };
        if let Some(op) = self.cats.next_op(&me, &team) {
            self.cmd(Cmd::CatWrite { me, team, op, life: self.cats.life });
        }
    }

    /// The favorites the server's category holds are the favorites (one source of truth when categories are in use).
    pub fn sync_favs(&mut self) {
        if let Some(f) = self.cats.list.iter().find(|c| c.kind == Kind::Favorites) {
            *self.fav.favs = f.ids.iter().cloned().collect();
        }
    }

    fn cats_send(&mut self, p: Pending) {
        self.cats.enqueue(p);
        self.cats_pump();
    }

    /// Save the categories at `changed` (already changed here, shown at once).
    fn cats_save(&mut self, changed: Vec<usize>) {
        if !changed.is_empty() {
            self.sync_favs();
            for i in changed {
                if let Some(c) = self.cats.list.get(i) {
                    self.cats.enqueue(Pending::Update(c.id.clone()));
                }
            }
            self.cats_pump();
        }
    }

    fn cat_index(&self, id: &str) -> Option<usize> {
        self.cats.list.iter().position(|c| c.id == id)
    }

    /// Move a channel into a category (also how favoriting works while categories are in use).
    pub fn cats_move(&mut self, channel: &str, to: &str) {
        let Some(kind) = self.channels.iter().find(|c| c.id == channel).map(|c| c.kind.clone()) else { return };
        if safe_id(channel).is_err() || !self.cats.list.iter().any(|c| c.id == to && can_move_to(c.kind, &kind)) || !self.cats_edit_ok() {
            return;
        }
        let changed = move_to(&mut self.cats.list, channel, to);
        self.cats_save(changed);
    }

    /// Favorite or unfavorite through the categories. False if they are not in use (the caller uses the preference).
    pub fn cats_toggle_favorite(&mut self, id: &str) -> bool {
        let Some(kind) = self.channels.iter().find(|c| c.id == id).map(|c| c.kind.clone()) else { return false };
        let Some(fav) = self.cats.favorites_id().map(String::from) else { return false };
        let target = if self.fav.favs.contains(id) { home_id(&self.cats.list, &kind).map(String::from) } else { Some(fav) };
        if let Some(t) = target {
            self.cats_move(id, &t);
        }
        true
    }

    /// Alt+Up / Alt+Down while categories are in use: the channels as the sidebar lists them (folded categories show only unread and the open one).
    pub fn cats_step_ids(&self) -> Vec<(String, bool)> {
        let mut out = vec![];
        for (cat, list) in self.cats.list.iter().zip(self.cat_rows()) {
            for (_, c) in list {
                let unread = self.unread.contains_key(&c.id);
                if is_shown(cat.collapsed, unread, self.current.as_deref() == Some(&c.id)) {
                    out.push((c.id.clone(), unread));
                }
            }
        }
        out
    }

    fn cat_rows(&self) -> Vec<crate::sidebar::Rows<'_>> {
        self.cached_rows(|| self.build_cat_rows())
    }

    fn build_cat_rows(&self) -> Vec<crate::sidebar::Rows<'_>> {
        let labels: Vec<String> = self.channels.iter().map(|c| self.label(c)).collect();
        let chans: Vec<Chan> = self.channels.iter().zip(&labels).map(|(c, l)| Chan { id: &c.id, kind: &c.kind, key: l.to_lowercase(), recent: c.last_post_at }).collect();
        let (cur, shown) = (self.current.as_deref(), self.settings.dm_shown());
        let keep = |c: &Channel| cur == Some(c.id.as_str()) || self.unread.contains_key(&c.id);
        layout(&self.cats.list, &chans)
            .into_iter()
            .zip(self.cats.list.iter())
            .map(|(m, cat)| {
                // closed conversations and the "Show N" limit apply here too
                let mut rows: crate::sidebar::Rows = m.into_iter().filter(|&i| !self.row_hidden(&self.channels[i])).map(|i| (labels[i].as_str().into(), &self.channels[i])).collect();
                if cat.kind == Kind::Direct {
                    crate::rowmenu::limit_recent(&mut rows, shown, keep);
                }
                rows
            })
            .collect()
    }

    pub fn cats_apply(&mut self, a: CatAct) {
        if !self.cats_edit_ok() {
            return;
        }
        match a {
            CatAct::Collapse(id) => {
                if let Some(i) = self.cat_index(&id) {
                    self.cats.list[i].collapsed = !self.cats.list[i].collapsed;
                    self.cats_save(vec![i]);
                }
            }
            CatAct::Sort(id, s) => {
                if let Some(i) = self.cat_index(&id)
                    && self.cats.list[i].sort != s
                {
                    self.cats.list[i].sort = s;
                    self.cats_save(vec![i]);
                }
            }
            CatAct::Mute(id) => {
                if let Some(i) = self.cat_index(&id) {
                    self.cats.list[i].muted = !self.cats.list[i].muted;
                    self.cats_save(vec![i]);
                }
            }
            CatAct::New => self.cats_dialog(DlgKind::New, String::new(), String::new()),
            CatAct::Rename(id) => {
                if let Some(c) = self.cats.list.iter().find(|c| c.id == id && c.kind == Kind::Custom) {
                    let (name, text) = (c.name.clone(), c.name.clone());
                    self.cats_dialog(DlgKind::Rename(id), name, text);
                }
            }
            CatAct::Delete(id) => {
                if let Some(c) = self.cats.list.iter().find(|c| c.id == id && c.kind == Kind::Custom) {
                    let name = c.name.clone();
                    self.cats_dialog(DlgKind::Delete(id), name, String::new());
                }
            }
            CatAct::MoveCat(id, delta) => {
                if let Some(i) = self.cat_index(&id)
                    && shift_category(&mut self.cats.list, i, delta)
                {
                    self.cats_send(Pending::Order);
                }
            }
            CatAct::MoveChan { channel, to } => self.cats_move(&channel, &to),
            CatAct::DropChan { channel, to, at } => {
                let (Some(kind), Some(t)) = (self.channels.iter().find(|c| c.id == channel).map(|c| c.kind.clone()), self.cat_index(&to)) else { return };
                if safe_id(&channel).is_err() || !can_move_to(self.cats.list[t].kind, &kind) {
                    return;
                }
                let shown: Vec<Vec<String>> = self.cat_rows().iter().map(|r| r.iter().map(|(_, c)| c.id.clone()).collect()).collect();
                let changed = drop_channel(&mut self.cats.list, &shown, &channel, t, at);
                if !changed.is_empty() {
                    self.cats.list[t].collapsed = false; // so that what was dropped is seen; saved with the move
                }
                self.cats_save(changed);
            }
            CatAct::DropCat { id, before } => {
                let slot = before.map_or(Some(self.cats.list.len()), |b| self.cat_index(&b));
                if let (Some(i), Some(slot)) = (self.cat_index(&id), slot)
                    && drop_category(&mut self.cats.list, i, slot)
                {
                    self.cats_send(Pending::Order);
                }
            }
            CatAct::Shift { cat, channel, delta } => {
                let Some(i) = self.cat_index(&cat) else { return };
                let shown: Vec<String> = self.cat_rows().get(i).map(|r| r.iter().map(|(_, c)| c.id.clone()).collect()).unwrap_or_default();
                if reorder(&mut self.cats.list[i], &shown, &channel, delta) {
                    self.cats_save(vec![i]);
                }
            }
        }
    }

    #[cfg(any(test, feature = "demo"))]
    pub(crate) fn demo_cat(&mut self, delete: bool) {
        self.cats_dialog(if delete { DlgKind::Delete("c1".into()) } else { DlgKind::New }, "Projects".into(), if delete { String::new() } else { "Projects".into() });
    }

    fn cats_dialog(&mut self, kind: DlgKind, name: String, text: String) {
        if !self.other_windows() {
            self.cats.dialog = Some(CatDlg { kind, name, text, focus: true });
        }
    }

    fn cats_confirm(&mut self, d: CatDlg) {
        let name = d.text.trim().to_string();
        if !self.cats_edit_ok() {
            return;
        }
        let bad = match &d.kind {
            DlgKind::New => name_error(&name, &self.cats.list, None, &self.cats.pending_names()),
            DlgKind::Rename(id) => name_error(&name, &self.cats.list, Some(id), &self.cats.pending_names()),
            DlgKind::Delete(_) => None,
        };
        if bad.is_some() {
            return;
        }
        match d.kind {
            DlgKind::New => self.cats_send(Pending::Create(name)),
            DlgKind::Rename(id) => {
                if let Some(i) = self.cat_index(&id)
                    && self.cats.list[i].kind == Kind::Custom
                    && self.cats.list[i].name != name
                {
                    self.cats.list[i].name = name.clone();
                    self.cats.list[i].raw_name = name;
                    self.cats_save(vec![i]);
                }
            }
            DlgKind::Delete(id) => {
                if let Some(i) = self.cat_index(&id)
                    && self.cats.list[i].kind == Kind::Custom
                {
                    let gone = self.cats.list.remove(i); // its channels show in their home categories at once
                    let kinds: HashMap<&str, &str> = self.channels.iter().map(|c| (c.id.as_str(), c.kind.as_str())).collect();
                    fold_into_homes(&mut self.cats.list, gone, |id| kinds.get(id).map(|k| k.to_string()));
                    self.cats.order.retain(|o| *o != id);
                    self.cats_send(Pending::Delete(id));
                    self.sync_favs();
                }
            }
        }
    }

    pub fn show_cat_dialog(&mut self, ui: &mut egui::Ui) {
        let Some(mut d) = self.cats.dialog.take() else { return };
        let mut decision = None;
        let mut problem: Option<&'static str> = None;
        let title = match d.kind {
            DlgKind::Delete(_) => "Delete category",
            DlgKind::New => "New category",
            DlgKind::Rename(_) => "Rename category",
        };
        let dirty = match d.kind {
            DlgKind::New => !d.text.trim().is_empty(),
            DlgKind::Rename(_) => d.text.trim() != d.name.trim(),
            DlgKind::Delete(_) => false,
        };
        let out = crate::dialog::Dialog::new("cat_dialog", title).keep_on_backdrop().dirty(dirty).actions().show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| {
                if let DlgKind::Delete(_) = d.kind {
                    ui.add(egui::Label::new(crate::kit::muted(&format!("Delete \"{}\"? Its channels move back to Channels or Direct messages. Nothing else is deleted.", d.name))).wrap());
                } else {
                    let own = if let DlgKind::Rename(id) = &d.kind { Some(id.as_str()) } else { None };
                    problem = name_error(&d.text, &self.cats.list, own, &self.cats.pending_names());
                    let note = if d.text.trim().is_empty() { String::new() } else { problem.map_or_else(|| format!("{}/{NAME_INPUT}", d.text.trim().chars().count()), String::from) };
                    let shown = problem.filter(|_| !d.text.trim().is_empty()).unwrap_or("");
                    let r = crate::kit::Field::new("Category name", &mut d.text).max(NAME_INPUT).hint("Category name").help(&note).error(shown).show(ui);
                    problem = name_error(&d.text, &self.cats.list, own, &self.cats.pending_names()); // again: the text of this frame decides Enter and the button
                    if std::mem::take(&mut d.focus) {
                        r.request_focus();
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && problem.is_none() {
                        decision = Some(true);
                    }
                }
            });
            dlg.footer(ui, |ui| {
                let (label, ok) = match d.kind {
                    DlgKind::Delete(_) => ("Delete", true),
                    DlgKind::New => ("Create", problem.is_none()),
                    DlgKind::Rename(_) => ("Rename", problem.is_none()),
                };
                let go = if matches!(d.kind, DlgKind::Delete(_)) { crate::kit::danger(ui, label, ok) } else { crate::kit::primary(ui, label, ok) };
                if go {
                    decision = Some(true);
                }
                if crate::kit::secondary(ui, "Cancel", true) {
                    decision = Some(false);
                }
            });
        });
        match decision {
            Some(true) if !self.cats_edit_ok() => self.cats.dialog = Some(d), // keep what was typed
            Some(true) => self.cats_confirm(d),
            Some(false) => {}
            None if out.close => {}
            None => self.cats.dialog = Some(d),
        }
    }

    /// The sidebar list while categories are in use: a header per category (click to fold, right-click for sorting and more), its channels below.
    pub fn cats_sidebar(&self, ui: &mut egui::Ui, acts: &mut SideActs) {
        let rows = self.cat_rows();
        if self.unread_only && !self.channels.is_empty() && !self.teams.is_empty() && rows.iter().all(Vec::is_empty) {
            ui.add_space(10.0);
            ui.label(RichText::new("  No unread channels").size(12.0).color(pal().muted));
        }
        let names: Vec<(&str, &str, Kind)> = self.cats.list.iter().map(|c| (c.id.as_str(), c.name.as_str(), c.kind)).collect();
        // a drag in progress (one plugin lookup per frame when there is none)
        let drag = egui::DragAndDrop::payload::<Dragged>(ui.ctx());
        let ptr = drag.as_ref().and_then(|_| ui.ctx().pointer_hover_pos()).filter(|p| ui.clip_rect().contains(*p)); // (rows scrolled out of view are not targets)
        let mut hit: Option<(Target, f32)> = None; // where a drop would land, and the y of its insertion line (NaN: the end of the category being drawn)
        if let Some(p) = ptr {
            edge_scroll(ui, p);
        }
        for (i, (cat, list)) in self.cats.list.iter().zip(&rows).enumerate() {
            if self.unread_only && list.is_empty() {
                continue;
            }
            let title = if cat.muted { format!("{} (muted)", cat.name) } else { cat.name.clone() };
            let (r, open_t, plus, more) = cat_header_plus(ui, &title, cat.collapsed, 0, (cat.kind == Kind::Direct).then_some(DM_PLUS), !self.menus_blocked(), !self.menus_blocked());
            acts.open_dm |= plus;
            let run_id = r.id;
            if !self.menus_blocked() {
                r.dnd_set_drag_payload(Dragged::Cat { id: cat.id.clone(), name: cat.name.clone() });
            }
            if let (Some(p), Some(d)) = (ptr, &drag)
                && r.rect.contains(p)
            {
                let upper = p.y < r.rect.center().y;
                hit = match &**d {
                    Dragged::Chan { kind, .. } if can_move_to(cat.kind, kind) => Some((Target::Rows { cat: i, at: 0 }, r.rect.bottom())),
                    Dragged::Cat { .. } => Some((Target::Before(i + !upper as usize), if upper { r.rect.top() } else { f32::NAN })),
                    Dragged::Chan { .. } => None,
                };
            }
            let head_bottom = r.rect.bottom();
            if r.clicked() {
                acts.cat = Some(CatAct::Collapse(cat.id.clone()));
            }
            let mut menu = |ui: &mut egui::Ui| {
                crate::kit::menu(ui);
                let all: Vec<&str> = list.iter().filter(|(_, c)| self.unread.contains_key(&c.id)).map(|(_, c)| c.id.as_str()).collect();
                let unread = crate::rowmenu::read_batch(all.iter().copied());
                if ui.add_enabled(!unread.is_empty(), egui::Button::new("Mark category as read")).on_disabled_hover_text("Nothing here is unread").clicked() {
                    acts.sec = Some(crate::rowmenu::SecAct::MarkRead(cat.name.clone(), unread, all.len()));
                    ui.close();
                }
                if crate::kit::menu_item(ui, if cat.muted { "Unmute category" } else { "Mute category" }) {
                    acts.cat = Some(CatAct::Mute(cat.id.clone()));
                }
                crate::kit::menu_separator(ui);
                for (s, text) in [(Sort::Alpha, "Sort alphabetically"), (Sort::Recent, "Sort by recent activity"), (Sort::Manual, "Sort manually")] {
                    if crate::kit::outlined(ui, |ui| ui.radio(cat.sort == s, text)).clicked() {
                        acts.cat = Some(CatAct::Sort(cat.id.clone(), s));
                        ui.close();
                    }
                }
                if cat.kind == Kind::Direct {
                    self.limit_menu(ui, acts);
                }
                crate::kit::menu_separator(ui);
                if ui.add_enabled(i > 0, egui::Button::new("Move category up")).clicked() {
                    acts.cat = Some(CatAct::MoveCat(cat.id.clone(), -1));
                    ui.close();
                }
                if ui.add_enabled(i + 1 < self.cats.list.len(), egui::Button::new("Move category down")).clicked() {
                    acts.cat = Some(CatAct::MoveCat(cat.id.clone(), 1));
                    ui.close();
                }
                crate::kit::menu_separator(ui);
                if crate::kit::menu_item(ui, "New category…") {
                    acts.cat = Some(CatAct::New);
                }
                if cat.kind == Kind::Custom {
                    if crate::kit::menu_item(ui, "Rename…") {
                        acts.cat = Some(CatAct::Rename(cat.id.clone()));
                    }
                    if crate::kit::menu_danger(ui, "Delete…") {
                        acts.cat = Some(CatAct::Delete(cat.id.clone()));
                    }
                }
            };
            if let Some(b) = more {
                egui::Popup::menu(&b).id(crate::sidebar::menu_id(r.id)).show(&mut menu);
            }
            if !self.menus_blocked() {
                crate::rowmenu::key_opens(ui, &r);
                r.context_menu(&mut menu);
            }
            let current = self.current.as_deref();
            fold_list(ui, run_id, open_t, list, |(_, c)| self.unread.contains_key(&c.id) || current == Some(&c.id), |(_, c)| &c.id, |ui, (label, c)| {
                let top = ui.cursor().top();
                self.chan_row(ui, label, c, Some((cat.id.as_str(), names.as_slice())), acts);
                if let (Some(p), Some(d)) = (ptr, &drag)
                    && p.y >= top
                    && p.y < ui.cursor().top()
                    && ui.max_rect().x_range().contains(p.x)
                {
                    let (upper, k) = (p.y < top + crate::sidebar::ROW_H / 2.0, list.iter().position(|(_, x)| x.id == c.id).unwrap_or(0));
                    hit = match &**d {
                        // the server keeps no order in Direct messages: the line stays under the title
                        Dragged::Chan { kind, .. } if can_move_to(cat.kind, kind) && cat.kind == Kind::Direct => Some((Target::Rows { cat: i, at: 0 }, head_bottom)),
                        Dragged::Chan { kind, .. } if can_move_to(cat.kind, kind) => Some((Target::Rows { cat: i, at: k + !upper as usize }, if upper { top } else { ui.cursor().top() - ui.spacing().item_spacing.y })),
                        Dragged::Cat { .. } => Some((Target::Before(i + 1), f32::NAN)),
                        Dragged::Chan { .. } => None,
                    };
                }
            });
            if cat.kind == Kind::Channels && !cat.collapsed && !self.unread_only {
                self.add_channels_row(ui, acts);
            }
            if let Some((_, y)) = hit.as_mut()
                && y.is_nan()
            {
                *y = ui.cursor().top();
            }
        }
        if let (Some(d), Some(p)) = (&drag, ptr) {
            self.paint_drag(ui, d, p, hit, acts);
        }
    }
}

/// Scroll the list a little while a drag is held near its top or bottom edge.
fn edge_scroll(ui: &egui::Ui, p: egui::Pos2) {
    let clip = ui.clip_rect();
    let d = if p.y < clip.top() + 24.0 { 8.0 } else if p.y > clip.bottom() - 24.0 { -8.0 } else { return };
    ui.scroll_with_delta(vec2(0.0, d));
    ui.ctx().request_repaint();
}

impl App {
    /// While a drag is held: the insertion line at the drop target and the dragged name by the pointer; on release over a target, ask for the drop.
    fn paint_drag(&self, ui: &egui::Ui, d: &Dragged, p: egui::Pos2, hit: Option<(Target, f32)>, acts: &mut SideActs) {
        if let Some((t, y)) = hit {
            if ui.input(|i| i.pointer.any_released()) {
                let list = &self.cats.list;
                acts.cat = match (t, d) {
                    (Target::Rows { cat, at }, Dragged::Chan { id, .. }) => list.get(cat).map(|c| CatAct::DropChan { channel: id.clone(), to: c.id.clone(), at }),
                    (Target::Before(s), Dragged::Cat { id, .. }) => Some(CatAct::DropCat { id: id.clone(), before: list.get(s).map(|c| c.id.clone()) }),
                    _ => None,
                };
            } else if y.is_finite() {
                ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(2.0, pal().accent));
            }
        }
        let name = match d {
            Dragged::Chan { label, .. } => label,
            Dragged::Cat { name, .. } => name,
        };
        let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::NULL.with("sidebar_drag"));
        let painter = ui.ctx().layer_painter(layer);
        let g = painter.layout_no_wrap(name.to_string(), FontId::proportional(13.0), pal().text);
        let at = p + vec2(14.0, 10.0);
        painter.rect_filled(egui::Rect::from_min_size(at, g.size()).expand(3.0), 4.0, pal().panel); // the name may hang over the content
        painter.galley(at, g, pal().text);
    }
}

/// Draw `rows` in order. Rows for which `always` is true are drawn as they are; each run of the others folds with `open_t` (0 folded, 1 open)
/// by height (`motion::collapse`), its remembered height keyed by `base` and the run's first row (`key`). No allocation.
pub fn fold_list<T>(ui: &mut egui::Ui, base: egui::Id, open_t: f32, rows: &[T], always: impl Fn(&T) -> bool, key: impl Fn(&T) -> &str, mut draw: impl FnMut(&mut egui::Ui, &T)) {
    let mut start = None;
    for i in 0..=rows.len() {
        let keep = rows.get(i).map(&always);
        if keep == Some(false) {
            start.get_or_insert(i);
            continue;
        }
        if let Some(a) = start.take() {
            crate::motion::collapse(ui, base.with(key(&rows[a])), open_t, |ui| rows[a..i].iter().for_each(|r| draw(ui, r)));
        }
        if keep == Some(true) {
            draw(ui, &rows[i]);
        }
    }
}

/// Tooltip of the "+" on the Direct messages title.
pub const DM_PLUS: &str = "Create a direct message (Cmd+Shift+K)";

/// A category title row, and how open the category is (0 folded, 1 open, between while it moves) for the rows below it, with an optional "+" button at the right (shown while the title is hovered); true when it was clicked. `plus` is its tooltip.
pub fn cat_header_plus(ui: &mut egui::Ui, title: &str, collapsed: bool, mentions: i64, plus: Option<&str>, menu: bool, drag: bool) -> (egui::Response, f32, bool, Option<egui::Response>) {
    ui.add_space(8.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), if drag { Sense::click_and_drag() } else { Sense::click() });
    let c = rect.left_center() + vec2(18.0, 0.0);
    // the triangle turns between pointing right (folded) and down (open)
    let t = crate::motion::fade(ui.ctx(), resp.id.with("fold"), !collapsed, crate::motion::BASE);
    let (a, b) = ([vec2(-2.0, -4.0), vec2(-2.0, 4.0), vec2(3.0, 0.0)], [vec2(-4.0, -2.0), vec2(4.0, -2.0), vec2(0.0, 3.0)]);
    let pts: Vec<_> = a.iter().zip(&b).map(|(p, q)| c + vec2(crate::motion::lerp(p.x, q.x, t), crate::motion::lerp(p.y, q.y, t))).collect();
    ui.painter().add(egui::Shape::convex_polygon(pts, pal().faint, Stroke::NONE));
    ui.painter().text(rect.left_center() + vec2(30.0, 0.0), Align2::LEFT_CENTER, title.to_uppercase(), FontId::proportional(11.0), if resp.hovered() { pal().muted } else { pal().faint });
    // a folded section keeps its mentions in view
    let label = if collapsed && mentions > 0 {
        let text = if mentions > 99 { "99+".to_string() } else { mentions.to_string() };
        let pill = egui::Rect::from_center_size(rect.right_center() - vec2(22.0 + 24.0 * (plus.is_some() as u8 + menu as u8) as f32, 0.0), vec2(26.0, 16.0));
        ui.painter().rect_filled(pill, 8.0, pal().badge_bg);
        ui.painter().text(pill.center(), Align2::CENTER_CENTER, text, FontId::proportional(10.5), pal().on_badge);
        format!("{title}, collapsed, {mentions} mentions")
    } else {
        format!("{title}, {}", if collapsed { "collapsed" } else { "expanded" })
    };
    let drag_note = if drag { ", draggable: drag to reorder, or use the menu" } else { "" };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{label}{drag_note}")));
    crate::kit::focus_ring_in(ui, &resp);
    // both buttons show while the pointer is anywhere on the row (a button over the title takes the hover from `resp`, so `resp.hovered()`
    // alone would hide the "+" the moment the pointer reaches the "…"), or one has the focus, or the menu is open
    let hot = crate::sidebar::row_hot(ui, &resp) || ui.memory(|m| m.has_focus(resp.id.with("plus"))); // (the "+" keeps the "…" alive so Tab reaches it)
    #[cfg(test)]
    crate::icons::SEEN.with(|s| s.borrow_mut().push((format!("header {title}"), rect)));
    let mut plus_clicked = false;
    if let Some(tip) = plus {
        // a later widget over the header takes the click, so the title still folds everywhere else
        let b = egui::Rect::from_center_size(rect.right_center() - vec2(20.0, 0.0), vec2(22.0, 22.0));
        let pr = ui.interact(b, resp.id.with("plus"), Sense::click());
        pr.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
        let h = crate::motion::hover(ui.ctx(), "cat_plus", pr.id, pr.hovered());
        if hot {
            #[cfg(test)]
            crate::icons::SEEN.with(|s| {
                s.borrow_mut().push((format!("plus {title}"), b));
                if pr.has_focus() {
                    s.borrow_mut().push((format!("focused plus {title}"), b));
                }
            });
            ui.painter().rect_filled(b, 5.0, pal().raised.gamma_multiply(0.3 + 0.7 * h));
            ui.painter().text(b.center(), Align2::CENTER_CENTER, "+", FontId::proportional(16.0), if pr.hovered() { pal().text } else { pal().muted });
        }
        crate::kit::focus_ring_in(ui, &pr);
        plus_clicked = pr.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip).clicked();
    }
    // the "…" sits left of the "+"; it is a later widget too, so the title folds everywhere else
    let more = (menu && hot).then(|| crate::rowmenu::more_button(ui, &resp, rect.right_center() - vec2(if plus.is_some() { 44.0 } else { 20.0 }, 0.0), title, pal().panel));
    (resp, t, plus_clicked, more)
}

/// (this category's id, every category as (id, name, kind)) for a channel's menu.
pub type CatMenu<'a> = (&'a str, &'a [(&'a str, &'a str, Kind)]);

impl App {
    /// One channel row of the sidebar with its right-click menu. `cat` is (category id, all categories as (id, name)) while categories are in use.
    pub fn chan_row(&self, ui: &mut egui::Ui, label: &str, c: &Channel, cat: Option<CatMenu>, acts: &mut SideActs) {
        // Rows have one fixed height, so a row well outside the visible part of the list is only a gap (one allocation, like the real row).
        let (top, clip) = (ui.cursor().top(), ui.clip_rect());
        let cull = self.channels.len() >= crate::a11y::KEEP_ALL_ROWS || !crate::a11y::tree_on(ui.ctx()); // a screen reader needs the labelled rows
        if cull && (top + crate::sidebar::ROW_H < clip.top() - crate::sidebar::ROW_H || top > clip.bottom() + crate::sidebar::ROW_H) {
            ui.allocate_space(vec2(ui.available_width(), crate::sidebar::ROW_H)); // no widget to hit-test
            return;
        }
        let g = match c.kind.as_str() {
            "P" => Glyph::Ring,
            "O" => Glyph::Hash,
            "D" => dm_other(&c.name, self.my_id()).map_or(Glyph::Dot, |u| Glyph::Person(self.who.presence.get(u).copied().unwrap_or(Presence::Offline))),
            _ => Glyph::Dot,
        };
        let (n, m) = self.unread.get(&c.id).copied().unwrap_or_default();
        let lead = if self.settings.plain_sidebar { None } else { icons::lead(&c.kind, c.delete_at > 0, label, self.me.as_ref().map_or("", |m| m.username.as_str())) };
        let person = if lead == Some(icons::Lead::Person) { dm_other(&c.name, self.my_id()) } else { None };
        let art = lead.map(|lead| RowArt {
            lead,
            pic: person.and_then(|u| avatar_texture(&self.pics.avatars, u)).map(|t| t.id()),
            color: avatar_color(person.unwrap_or("")),
            presence: person.and_then(|u| self.who.presence.get(u).copied()).unwrap_or(Presence::Offline),
        });
        let blocked = self.menus_blocked();
        let status = dm_other(&c.name, self.my_id()).filter(|_| c.kind == "D").and_then(|u| if u == self.my_id() { self.my_custom() } else { self.custom_of(u) });
        let in_view = crate::custom_status::row_in_view(ui); // (with a screen reader, rows out of view are drawn too)
        let status_pic = status.and_then(|s| crate::custom_status::row_picture(ui, &s.emoji, 15.0, &self.custom, in_view));
        let (r, hot) = crate::sidebar::sidebar_row_hot(ui, label, g, self.current.as_deref() == Some(&c.id), n > 0, m, RowFlags { muted: self.fav.muted.contains(&c.id), draft: self.current.as_deref() != Some(c.id.as_str()) && (self.drafts.others.get(&c.id).is_some_and(|d| !d.trim().is_empty()) || self.has_failed(&c.id)), art, more: !blocked, drag: cat.is_some() && !blocked, status: match status {
            // the row's spoken name keeps a custom emoji whose picture is not asked for
            Some(s) if status_pic.is_some() || !in_view && self.custom.id(&s.emoji).is_some() => &s.emoji,
            s => s.map_or("", |s| crate::custom_status::glyph(&s.emoji)),
        }, status_pic });
        let r = match status {
            Some(s) => r.on_hover_ui(|ui| crate::custom_status::show_line(ui, &s.emoji, &s.text, 14.0, &self.custom)),
            None => r,
        };
        if let Some(u) = person
            && ui.is_rect_visible(r.rect)
        {
            self.pics.avatars_drawn.borrow_mut().insert(u.to_string(), self.frame);
            if !self.pics.avatars.contains_key(u) {
                self.pics.want_avatars.borrow_mut().push(u.to_string()); // only rows on screen ask, so only the people shown are fetched
            }
        }
        if r.clicked() {
            acts.pick = Some(c.id.clone());
        }
        if cat.is_some() && !blocked {
            r.dnd_set_drag_payload(Dragged::Chan { id: c.id.clone(), kind: c.kind.clone(), label: label.to_string() });
        }
        if (self.demo_opens("rowmenu") && c.id == "c-design") || (self.demo_opens("dmmenu") && c.id == "d-ann") {
            egui::Popup::open_id(ui.ctx(), crate::sidebar::menu_id(r.id)); // (a screenshot scene)
        }
        let mut menu = |ui: &mut egui::Ui| self.row_menu(ui, c, label, cat, acts);
        if blocked {
            return;
        }
        crate::rowmenu::key_opens(ui, &r);
        if hot {
            let bg = if self.current.as_deref() == Some(&c.id) { pal().raised } else { pal().panel.blend(pal().raised.gamma_multiply(0.5)) };
            let b = crate::rowmenu::more_button(ui, &r, r.rect.right_center() - vec2(16.0, 0.0), label, bg);
            egui::Popup::menu(&b).id(crate::sidebar::menu_id(r.id)).show(&mut menu);
        }
        r.context_menu(&mut menu);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cat(id: &str, kind: Kind, sort: Sort, ids: &[&str]) -> Category {
        Category { id: id.into(), kind, name: id.into(), raw_name: id.into(), sort, muted: false, collapsed: false, ids: ids.iter().map(|s| s.to_string()).collect() }
    }

    fn ch<'a>(id: &'a str, kind: &'a str, key: &str, recent: i64) -> Chan<'a> {
        Chan { id, kind, key: key.into(), recent }
    }

    fn standard() -> Vec<Category> {
        vec![cat("fav", Kind::Favorites, Sort::Alpha, &[]), cat("chs", Kind::Channels, Sort::Alpha, &[]), cat("dms", Kind::Direct, Sort::Recent, &[])]
    }

    fn names(l: &[Vec<usize>], chans: &[Chan], i: usize) -> Vec<String> {
        l[i].iter().map(|&j| chans[j].id.to_string()).collect()
    }

    #[test]
    fn the_direct_category_hides_closed_conversations_and_obeys_the_limit_but_a_custom_one_does_not() {
        let ctx = egui::Context::default();
        let mut app = crate::demo::app(&ctx, "main");
        let me = crate::demo::me();
        app.me = Some(me.clone());
        let dm = |i: usize| -> crate::api::Channel { serde_json::from_value(json!({"id": format!("d{i:02}"), "display_name": "", "name": format!("{}__u{i}", me.id), "type": "D", "last_post_at": i + 1})).unwrap() };
        *app.channels = (0..28).map(dm).collect();
        let ids = |r: std::ops::Range<usize>| -> Vec<String> { r.map(|i| format!("d{i:02}")).collect() };
        let direct = ids(0..25);
        let mine = ids(25..28);
        *app.cats.list = vec![cat("dms", Kind::Direct, Sort::Recent, &direct.iter().map(String::as_str).collect::<Vec<_>>()), cat("mine", Kind::Custom, Sort::Alpha, &mine.iter().map(String::as_str).collect::<Vec<_>>())];
        app.current = Some("d00".into()); // the oldest: open, so exempt
        app.unread.insert("d01".into(), (1, 0)); // unread, so exempt
        app.close_conversation("d24"); // the newest, closed
        let rows = app.cat_rows();
        let got: Vec<&str> = rows[0].iter().map(|(_, c)| c.id.as_str()).collect();
        assert!(!got.contains(&"d24"), "closed");
        assert!(got.contains(&"d00") && got.contains(&"d01"), "open and unread stay");
        assert!(!got.contains(&"d02") && !got.contains(&"d03"), "older than the 20 most recent: {got:?}");
        assert_eq!(got.len(), 22);
        assert_eq!(rows[1].len(), 3, "a custom category is not limited");
    }

    #[test]
    fn the_unread_filter_keeps_an_unread_channel_of_a_folded_category_and_never_changes_stepping() {
        let ctx = egui::Context::default();
        let mut app = crate::demo::app(&ctx, "main");
        let me = crate::demo::me();
        let dm = |i: usize| -> crate::api::Channel { serde_json::from_value(json!({"id": format!("d{i}"), "display_name": "", "name": format!("{}__u{i}", me.id), "type": "D", "last_post_at": i + 1})).unwrap() };
        app.me = Some(me.clone());
        *app.channels = (0..3).map(dm).collect();
        let mut folded = cat("mine", Kind::Custom, Sort::Alpha, &["d0", "d1", "d2"]);
        folded.collapsed = true;
        *app.cats.list = vec![folded];
        app.current = Some("d0".into());
        app.unread.insert("d1".into(), (1, 0));
        app.unread_only = true;
        let ids = |a: &crate::App| a.cat_rows()[0].iter().map(|(_, c)| c.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&app), ["d0", "d1"], "open and unread stay, the quiet one goes");
        app.unread_only = false;
        assert_eq!(ids(&app), ["d0", "d1", "d2"]);
        assert_eq!(app.cats_step_ids().len(), 2, "folded: the open and the unread one");
    }

    #[test]
    fn parse_reads_the_servers_answer_in_its_order() {
        let v = json!({"order": ["b", "a"], "categories": [
            {"id": "a", "type": "channels", "display_name": "Channels", "sorting": "alpha", "channel_ids": ["x", "y", "x"], "collapsed": true},
            {"id": "b", "type": "favorites", "display_name": "Favorites", "sorting": "manual", "muted": true, "channel_ids": ["z"]},
            {"id": "c", "type": "direct_messages", "display_name": "", "channel_ids": []},
        ]});
        let l = parse(&v);
        assert_eq!(l.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["b", "a", "c"]); // listed order first, the rest after
        assert_eq!(l[1].ids, ["x", "y"]); // deduplicated
        assert!(l[1].collapsed && !l[0].collapsed && l[0].muted);
        assert_eq!((l[0].sort, l[1].sort, l[2].sort), (Sort::Manual, Sort::Alpha, Sort::Recent)); // a DM category with no sorting defaults to recent
        assert_eq!(l[2].name, "Direct messages"); // an empty name gets the standard one
    }

    #[test]
    fn parse_accepts_a_bare_array_and_survives_nonsense() {
        assert_eq!(parse(&json!([{"id": "a", "type": "custom", "display_name": "Mine"}])).len(), 1);
        for bad in [json!(null), json!("x"), json!({"categories": 5}), json!({"categories": [1, null, {"id": 3}]}), json!([])] {
            assert!(parse(&bad).is_empty());
        }
    }

    #[test]
    fn parse_is_hostile_proof() {
        let many: Vec<Value> = (0..200).map(|i| json!({"id": format!("c{i}"), "type": "custom", "display_name": "n"})).collect();
        assert_eq!(parse(&Value::Array(many)).len(), MAX_CATS);
        let long = "x".repeat(10_000);
        let ids: Vec<String> = (0..FLAGS_MAX + 50).map(|i| format!("id{i}")).collect();
        let l = parse(&json!([
            {"id": "a/../b", "type": "custom", "display_name": "bad id"},
            {"id": "a", "type": "weird", "display_name": "bad type"},
            {"id": "ok", "type": "custom", "display_name": long, "channel_ids": ids},
            {"id": "ok", "type": "custom", "display_name": "dup"},
            {"id": "ctl", "type": "custom", "display_name": "\u{202E}ev\u{0}il\n", "channel_ids": ["../x", "", "fine"]},
        ]));
        assert_eq!(l.len(), 2);
        assert!(l[0].name.chars().count() <= NAME_SHOW + 1 && l[0].raw_name.chars().count() <= NAME_RAW);
        assert_eq!(l[0].ids.len(), FLAGS_MAX);
        assert_eq!((l[1].name.as_str(), l[1].ids.as_slice()), ("evil", &["fine".to_string()][..]));
    }

    #[test]
    fn an_unrenamed_name_goes_back_unchanged() {
        let l = parse(&json!([{"id": "a", "type": "custom", "display_name": "\u{2764}\u{FE0F} Team"}]));
        let body = update_body(&l, &[0], "me", "t", &HashSet::new());
        assert_eq!(body[0]["display_name"], "\u{2764}\u{FE0F} Team"); // the saved one is not
    }

    #[test]
    fn layout_sorts_each_category_its_own_way() {
        let chans = [ch("a", "O", "bravo", 5), ch("b", "O", "alpha", 9), ch("c", "O", "charlie", 1), ch("d", "D", "dan", 7), ch("e", "D", "eve", 8)];
        let mut cats = standard();
        cats[1].ids = vec!["a".into(), "b".into(), "c".into()];
        cats[2].ids = vec!["d".into(), "e".into()];
        let l = layout(&cats, &chans);
        assert_eq!(names(&l, &chans, 1), ["b", "a", "c"]); // alphabetical
        assert_eq!(names(&l, &chans, 2), ["e", "d"]); // most recent first
        cats[1].sort = Sort::Manual;
        cats[1].ids = vec!["c".into(), "a".into()]; // b is unlisted: after the listed ones
        let l = layout(&cats, &chans);
        assert_eq!(names(&l, &chans, 1), ["c", "a", "b"]);
    }

    #[test]
    fn layout_places_every_channel_exactly_once() {
        let chans = [ch("a", "O", "a", 0), ch("p", "P", "p", 0), ch("d", "D", "d", 0), ch("g", "G", "g", 0), ch("x", "O", "x", 0)];
        let mut cats = standard();
        cats[0].ids = vec!["a".into(), "ghost".into()]; // an id no channel has is skipped
        cats[1].ids = vec!["a".into(), "x".into()]; // a is already in Favorites: first wins
        let l = layout(&cats, &chans);
        assert_eq!(names(&l, &chans, 0), ["a"]);
        assert_eq!(names(&l, &chans, 1), ["p", "x"]); // p is unlisted: home is Channels
        assert_eq!(names(&l, &chans, 2), ["d", "g"]); // so are D and G: Direct messages
        let total: usize = l.iter().map(Vec::len).sum();
        assert_eq!(total, chans.len());
    }

    #[test]
    fn layout_never_loses_a_channel_when_the_defaults_are_missing() {
        let chans = [ch("a", "O", "a", 0), ch("d", "D", "d", 0)];
        let cats = vec![cat("mine", Kind::Custom, Sort::Manual, &[])];
        assert_eq!(layout(&cats, &chans)[0].len(), 2);
        assert!(layout(&[], &chans).is_empty()); // no categories: nothing to place (the caller does not use them)
        // the same channel twice in the list is drawn once
        let dup = [ch("a", "O", "a", 0), ch("a", "O", "a", 0)];
        assert_eq!(layout(&standard(), &dup).iter().map(Vec::len).sum::<usize>(), 1);
    }

    #[test]
    fn folded_categories_still_show_unread_and_the_open_channel() {
        assert!(is_shown(false, false, false));
        assert!(!is_shown(true, false, false));
        assert!(is_shown(true, true, false));
        assert!(is_shown(true, false, true));
    }

    #[test]
    fn moving_a_channel_takes_it_out_of_the_old_category() {
        let mut cats = standard();
        cats[1].ids = vec!["a".into(), "b".into()];
        cats[0].ids = vec!["z".into()];
        let ch = move_to(&mut cats, "a", "fav");
        assert_eq!(ch, [1, 0]);
        assert_eq!(cats[0].ids, ["a", "z"]);
        assert_eq!(cats[1].ids, ["b"]);
        assert!(move_to(&mut cats, "a", "fav").is_empty()); // already first and alone there
        assert!(move_to(&mut cats, "a", "nope").is_empty());
        let ch = move_to(&mut cats, "q", "chs"); // an unlisted channel is just added
        assert_eq!((ch, cats[1].ids.clone()), (vec![1], vec!["q".to_string(), "b".to_string()]));
    }

    #[test]
    fn a_channel_listed_twice_ends_up_in_one_place() {
        let mut cats = standard();
        cats[0].ids = vec!["a".into()];
        cats[1].ids = vec!["a".into()];
        move_to(&mut cats, "a", "dms");
        assert_eq!(cats.iter().filter(|c| c.ids.contains(&"a".to_string())).count(), 1);
    }

    #[test]
    fn reorder_freezes_the_drawn_order_then_moves_one_step() {
        let mut c = cat("c", Kind::Custom, Sort::Alpha, &["a", "hidden"]);
        let shown: Vec<String> = ["a", "b", "c"].map(String::from).into();
        assert!(reorder(&mut c, &shown, "c", -1));
        assert_eq!(c.sort, Sort::Manual);
        assert_eq!(c.ids, ["a", "c", "b", "hidden"]); // ids I do not know stay, at the end
        assert!(!reorder(&mut c, &shown, "a", -1)); // already first
        assert!(!reorder(&mut c, &shown, "c", 1)); // already last
        assert!(!reorder(&mut c, &shown, "nope", 1));
    }

    #[test]
    fn categories_swap_with_their_neighbour() {
        let mut cats = standard();
        assert!(shift_category(&mut cats, 2, -1));
        assert_eq!(cats.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["fav", "dms", "chs"]);
        assert!(!shift_category(&mut cats, 0, -1));
        assert!(!shift_category(&mut cats, 2, 1));
        assert!(!shift_category(&mut cats, 9, -1));
    }

    #[test]
    fn requests_have_the_servers_shapes_and_check_ids() {
        let (m, p, b) = CatOp::Create("Work".into()).request("me", "t").unwrap();
        assert_eq!((m, p.as_str()), ("POST", "/users/me/teams/t/channels/categories"));
        let b = b.unwrap();
        assert_eq!((b["type"].as_str(), b["display_name"].as_str(), b["user_id"].as_str()), (Some("custom"), Some("Work"), Some("me")));
        assert_eq!(CatOp::Delete("c1".into()).request("me", "t").unwrap(), ("DELETE", "/users/me/teams/t/channels/categories/c1".into(), None));
        let (m, p, b) = CatOp::Order(vec!["a".into(), "b".into()]).request("me", "t").unwrap();
        assert_eq!((m, p.as_str(), b), ("PUT", "/users/me/teams/t/channels/categories/order", Some(json!(["a", "b"]))));
        assert!(CatOp::Delete("../x".into()).request("me", "t").is_err());
        assert!(CatOp::Update(json!([])).request("me/..", "t").is_err());
        assert!(CatOp::Update(json!([])).request("me", "").is_err());
    }

    #[test]
    fn the_update_body_holds_whole_objects_for_the_changed_categories_only() {
        let mut cats = standard();
        cats[0].ids = vec!["a".into()];
        cats[1].collapsed = true;
        let b = update_body(&cats, &[1, 0, 7], "me", "t", &HashSet::new());
        let b = b.as_array().unwrap();
        assert_eq!(b.len(), 2); // an index that is gone is skipped
        assert_eq!(b[0]["id"], "chs");
        assert_eq!((b[0]["collapsed"].clone(), b[0]["sorting"].clone(), b[0]["type"].clone()), (json!(true), json!("alpha"), json!("channels")));
        assert_eq!((b[1]["channel_ids"].clone(), b[1]["team_id"].clone(), b[1]["user_id"].clone()), (json!(["a"]), json!("t"), json!("me")));
    }

    fn fetched(id: &str) -> Result<Fetched, String> {
        Ok((vec![cat(id, Kind::Channels, Sort::Alpha, &[])], vec![id.to_string()]))
    }

    #[test]
    fn events_while_busy_become_one_fresh_fetch() {
        let mut s = CatState::default();
        assert!(!s.active());
        assert!(s.request()); // first fetch goes out
        assert!(!s.request()); // an event meanwhile: remembered
        assert!(s.on_fetched(fetched("a"))); // answer is out of date: another fetch is due...
        assert!(!s.active()); // ...and it was not applied
        assert!(s.request());
        assert!(!s.on_fetched(fetched("a")));
        assert!(s.active());
    }

    #[test]
    fn a_write_in_flight_keeps_older_answers_from_undoing_it() {
        let mut s = CatState { list: vec![cat("a", Kind::Channels, Sort::Alpha, &[])].into(), ..Default::default() };
        assert!(s.request());
        s.enqueue(Pending::Update("a".into())); // I change something while the fetch is out
        assert!(s.next_op("me", "t").is_some());
        assert!(!s.on_fetched(Ok((vec![], vec![])))); // its answer predates my change: dropped, no refetch yet
        assert!(s.active());
        assert!(s.busy() && !s.request()); // no fetch while a write is out
        s.end_write();
        assert!(!s.busy());
        assert!(s.request());
        assert!(!s.on_fetched(fetched("b")));
        assert_eq!(s.list[0].id, "b");
        s.end_write(); // an end nobody began (a reset session) changes nothing
        assert!(!s.busy());
    }

    #[test]
    fn writes_go_out_one_at_a_time_in_the_order_asked_and_are_built_late() {
        let mut s = CatState { list: standard().into(), order: vec!["fav".into(), "chs".into(), "dms".into()], ..Default::default() };
        s.enqueue(Pending::Update("chs".into()));
        s.enqueue(Pending::Order);
        s.enqueue(Pending::Order); // not queued twice
        s.enqueue(Pending::Create("Work".into()));
        s.enqueue(Pending::Update("fav".into()));
        let first = s.next_op("me", "t").unwrap();
        assert!(matches!(&first, CatOp::Update(b) if b[0]["id"] == "chs" && b[0]["collapsed"] == false));
        s.list[1].collapsed = true; // changed after the first went out, before the next is built
        assert!(s.next_op("me", "t").is_none()); // one in flight: nothing else leaves
        s.end_write();
        s.list.swap(0, 1); // a move made while the update was in flight is in the order sent after it
        assert_eq!(s.next_op("me", "t"), Some(CatOp::Order(vec!["chs".into(), "fav".into(), "dms".into()])));
        s.end_write();
        assert_eq!(s.next_op("me", "t"), Some(CatOp::Create("Work".into())));
        s.end_write();
        s.list.iter_mut().find(|c| c.id == "fav").unwrap().ids = vec!["late".into()];
        assert!(matches!(s.next_op("me", "t"), Some(CatOp::Update(b)) if b[0]["id"] == "fav" && b[0]["channel_ids"] == json!(["late"])));
        s.end_write();
        assert!(s.next_op("me", "t").is_none() && !s.busy());
    }

    #[test]
    fn neighbouring_updates_share_one_body_and_a_deleted_category_is_skipped() {
        let mut s = CatState { list: standard().into(), ..Default::default() };
        for id in ["fav", "chs", "fav", "gone"] {
            s.queue.push_back(Pending::Update(id.into()));
        }
        let Some(CatOp::Update(b)) = s.next_op("me", "t") else { panic!("no update") };
        assert_eq!(b.as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect::<Vec<_>>(), ["fav", "chs"]);
        let mut s = CatState { list: standard().into(), ..Default::default() };
        s.enqueue(Pending::Update("gone".into()));
        assert!(s.next_op("me", "t").is_none() && !s.busy()); // nothing to send, nothing stuck
    }

    #[test]
    fn the_update_body_keeps_unknown_ids_and_drops_channels_i_left() {
        let mut cats = standard();
        cats[1].ids = vec!["known".into(), "other-team-or-archived".into(), "left".into()];
        let gone: HashSet<String> = ["left".to_string()].into();
        let b = update_body(&cats, &[1], "me", "t", &gone);
        assert_eq!(b[0]["channel_ids"], json!(["known", "other-team-or-archived"]));
    }

    #[test]
    fn leaving_a_channel_is_noticed_and_remembered() {
        let mut s = CatState::default();
        assert!(!s.note_channels(["a", "b"].into_iter())); // the first list is not a change
        assert!(!s.note_channels(["b", "a"].into_iter()));
        assert!(s.note_channels(["a"].into_iter()));
        assert!(s.gone.contains("b"));
        assert!(s.note_channels(["a", "b", "c"].into_iter())); // back again (and a new one)
        assert!(s.gone.is_empty());
    }

    #[test]
    fn a_reset_moves_the_life_on_and_forgets_everything() {
        let mut s = CatState { list: standard().into(), ..Default::default() };
        s.enqueue(Pending::Order);
        let before = s.life;
        s.reset();
        assert_eq!(s.life, before + 1);
        assert!(!s.active() && !s.busy());
    }

    /// The ids the server gives its built-in categories: `{type}_{user}_{team}`, the longest is 69 characters.
    #[test]
    fn the_built_in_categories_of_the_server_are_all_known() {
        let (me, team) = ("u".repeat(26), "t".repeat(26));
        let ids = ["favorites", "channels", "direct_messages"].map(|k| format!("{k}_{me}_{team}"));
        let list: Vec<Value> = ids.iter().zip(["favorites", "channels", "direct_messages"]).map(|(id, k)| json!({"id": id, "type": k, "display_name": k, "channel_ids": []})).collect();
        let (mut cats, order) = parse_all(&json!({"categories": list, "order": ids}));
        assert_eq!(cats.iter().map(|c| c.kind).collect::<Vec<_>>(), [Kind::Favorites, Kind::Channels, Kind::Direct]);
        assert!(shift_category(&mut cats, 2, -1));
        assert_eq!(order_ids(&cats, &order), [0, 2, 1].map(|i| ids[i].clone())); // the server refuses an order that leaves one out
    }

    #[test]
    fn a_failed_write_drops_what_was_queued_behind_it() {
        let mut s = CatState { list: standard().into(), ..Default::default() };
        s.enqueue(Pending::Update("fav".into()));
        s.enqueue(Pending::Order);
        assert!(s.next_op("me", "t").is_some());
        s.fail();
        assert!(!s.busy() && s.next_op("me", "t").is_none());
        assert!(s.request()); // the caller fetches the truth at once
    }

    #[test]
    fn an_order_is_not_built_around_a_category_that_is_still_being_created() {
        let mut s = CatState { list: standard().into(), ..Default::default() };
        s.enqueue(Pending::Create("Work".into()));
        s.enqueue(Pending::Order); // refused: a Create is ahead
        assert_eq!(s.pending_names(), ["Work"]);
        assert_eq!(s.next_op("me", "t"), Some(CatOp::Create("Work".into())));
        s.enqueue(Pending::Order); // still refused while the create is in flight
        assert_eq!(s.pending_names(), ["Work"]);
        s.end_write();
        assert!(s.next_op("me", "t").is_none() && s.pending_names().is_empty());
        s.enqueue(Pending::Order);
        assert!(matches!(s.next_op("me", "t"), Some(CatOp::Order(_))));
    }

    #[test]
    fn an_edit_during_a_plain_fetch_is_allowed_but_not_when_known_stale() {
        let mut s = CatState { list: standard().into(), ..Default::default() };
        assert!(s.request());
        assert!(!s.unsettled()); // only fetching
        assert!(!s.request()); // an event: now the list is known to be behind
        assert!(s.unsettled());
    }

    #[test]
    fn deleting_a_category_hands_its_channels_to_their_homes() {
        let mut cats = standard();
        let mine = cat("mine", Kind::Custom, Sort::Manual, &["a", "d", "x", "fav-already", "unknown"]);
        cats[0].ids = vec!["fav-already".into()];
        let kinds = |id: &str| match id {
            "a" | "fav-already" => Some("O".to_string()),
            "d" => Some("D".to_string()),
            "x" => Some("P".to_string()),
            _ => None,
        };
        fold_into_homes(&mut cats, mine, kinds);
        assert_eq!(cats[1].ids, ["a", "x"]);
        assert_eq!(cats[2].ids, ["d"]);
        assert_eq!(cats[0].ids, ["fav-already"]); // already listed elsewhere: not duplicated
    }

    #[test]
    fn a_failed_fetch_keeps_what_was_there() {
        let mut s = CatState { list: vec![cat("a", Kind::Channels, Sort::Alpha, &[])].into(), ..Default::default() };
        assert!(s.request());
        assert!(!s.on_fetched(Err("404".into())));
        assert!(s.active());
        assert!(s.request()); // and can be asked again
    }

    #[test]
    fn the_order_put_keeps_every_id_the_server_listed() {
        let v = json!({"order": ["a", "weird", "b", "c", "a/../x"], "categories": [
            {"id": "a", "type": "favorites", "display_name": "F"}, {"id": "b", "type": "channels", "display_name": "C"},
            {"id": "c", "type": "direct_messages", "display_name": "D"}, {"id": "weird", "type": "future_kind", "display_name": "?"}]});
        let (mut cats, order) = parse_all(&v);
        assert_eq!(order, ["a", "weird", "b", "c"]); // the unsafe id is not kept, the unparsed one is
        assert_eq!(cats.len(), 3);
        shift_category(&mut cats, 2, -1); // c above b
        assert_eq!(order_ids(&cats, &order), ["a", "weird", "c", "b"]); // weird stays in its slot
        assert_eq!(order_ids(&cats, &[]), ["a", "c", "b"]); // no order known: mine
        assert_eq!(order_ids(&cats, &["a".into()]), ["a", "c", "b"]); // known ones the server did not list are appended
    }

    #[test]
    fn moves_respect_what_the_server_accepts() {
        assert!(can_move_to(Kind::Favorites, "D") && can_move_to(Kind::Custom, "G") && can_move_to(Kind::Custom, "O"));
        assert!(can_move_to(Kind::Channels, "O") && can_move_to(Kind::Channels, "P") && !can_move_to(Kind::Channels, "D") && !can_move_to(Kind::Channels, "G"));
        assert!(can_move_to(Kind::Direct, "D") && can_move_to(Kind::Direct, "G") && !can_move_to(Kind::Direct, "O"));
    }

    #[test]
    fn names_are_checked_like_the_server_does() {
        let cats = standard();
        assert_eq!(name_error("  ", &cats, None, &[]), Some("Type a name."));
        assert_eq!(name_error(&"x".repeat(23), &cats, None, &[]), Some("Too long."));
        assert_eq!(name_error(&"\u{e9}".repeat(22), &cats, None, &[]), None); // runes, not bytes
        assert_eq!(name_error("CHS", &cats, None, &[]), Some("A category with this name exists."));
        assert_eq!(name_error("chs", &cats, Some("chs"), &[]), None); // my own name is fine when renaming
        assert_eq!(name_error("Work", &cats, None, &[]), None);
        assert_eq!(name_error("work", &cats, None, &["Work".to_string()]), Some("A category with this name exists.")); // one still being created
    }

    #[test]
    fn dropping_a_channel_puts_it_at_the_slot_in_manual_order() {
        let mut cats = standard();
        cats[1].ids = vec!["a".into(), "b".into(), "c".into(), "hid".into()];
        cats[0].ids = vec!["z".into()];
        let shown: Vec<Vec<String>> = vec![vec!["z".into()], ["a", "b", "c"].map(String::from).into(), vec![]];
        let mut c = cats.clone();
        assert_eq!(drop_channel(&mut c, &shown, "z", 1, 1), [1, 0]); // between a and b, from Favorites
        assert_eq!((c[1].ids.clone(), c[1].sort, c[0].ids.clone()), (["a", "z", "b", "c", "hid"].map(String::from).into(), Sort::Manual, vec![]));
        let mut c = cats.clone();
        assert_eq!(drop_channel(&mut c, &shown, "a", 1, 3), [1]); // to the end: slot after c, earlier rows shift up
        assert_eq!(c[1].ids, ["b", "c", "a", "hid"]); // the hidden id stays after the drawn ones
        let mut c = cats.clone();
        drop_channel(&mut c, &shown, "c", 1, 0); // first
        assert_eq!(c[1].ids, ["c", "a", "b", "hid"]);
    }

    #[test]
    fn dropping_a_channel_where_it_is_changes_nothing() {
        let mut cats = standard();
        cats[1].ids = vec!["a".into(), "b".into()];
        let shown: Vec<Vec<String>> = vec![vec![], ["a", "b"].map(String::from).into(), vec![]];
        for at in [0, 1] {
            assert!(drop_channel(&mut cats, &shown, "a", 1, at).is_empty()); // before itself, and after itself
        }
        assert!(drop_channel(&mut cats, &shown, "b", 1, 2).is_empty());
        assert_eq!(cats[1].sort, Sort::Alpha, "a no-op must not turn the sort to manual");
        assert!(drop_channel(&mut cats, &shown, "a", 9, 0).is_empty()); // no such category
    }

    #[test]
    fn dropping_into_an_empty_category_and_into_direct_messages() {
        let mut cats = standard();
        cats.push(cat("mine", Kind::Custom, Sort::Alpha, &[]));
        cats[1].ids = vec!["a".into()];
        cats[2].ids = vec!["d1".into()];
        let shown: Vec<Vec<String>> = vec![vec![], vec!["a".into()], vec!["d1".into()], vec![]];
        assert_eq!(drop_channel(&mut cats, &shown, "a", 3, 0), [3, 1]);
        assert_eq!((cats[3].ids.clone(), cats[1].ids.is_empty()), (vec!["a".to_string()], true));
        cats[0].ids = vec!["d2".into()];
        let shown: Vec<Vec<String>> = vec![vec!["d2".into()], vec![], vec!["d1".into()], vec![]];
        assert!(drop_channel(&mut cats, &shown, "d1", 2, 0).is_empty()); // already there: the server keeps no order
        assert_eq!(drop_channel(&mut cats, &shown, "d2", 2, 0), [0, 2]); // out of Favorites: a plain move
        assert_eq!(cats[2].sort, Sort::Recent);
    }

    #[test]
    fn dropping_a_category_moves_it_before_the_slot() {
        let ids = |c: &[Category]| c.iter().map(|c| c.id.clone()).collect::<Vec<_>>().join(",");
        let mut cats = standard();
        assert!(drop_category(&mut cats, 2, 0));
        assert_eq!(ids(&cats), "dms,fav,chs");
        assert!(drop_category(&mut cats, 0, 3)); // to the end
        assert_eq!(ids(&cats), "fav,chs,dms");
        assert!(!drop_category(&mut cats, 1, 1) && !drop_category(&mut cats, 1, 2)); // onto itself: before or after it
        assert!(!drop_category(&mut cats, 5, 0) && !drop_category(&mut cats, 0, 9));
        assert_eq!(ids(&cats), "fav,chs,dms");
    }

    #[test]
    fn a_dropped_order_goes_out_whole() {
        let mut cats = standard();
        let full: Vec<String> = ["fav", "unknown", "chs", "dms"].map(String::from).into();
        drop_category(&mut cats, 2, 0);
        assert_eq!(order_ids(&cats, &full), ["dms", "unknown", "fav", "chs"]); // every id, the unknown one in its slot
    }

    #[test]
    fn a_drop_saves_what_the_menu_saves_and_leaves_filtered_rows_in_place() {
        let mut app = crate::demo::app(&egui::Context::default(), "main");
        let chan = |id: &str, kind: &str| -> crate::api::Channel { serde_json::from_value(json!({"id": id, "display_name": id, "name": id, "type": kind})).unwrap() };
        *app.channels = vec![chan("c1", "O"), chan("c2", "O"), chan("c3", "O"), chan("d1", "D")];
        *app.cats.list = vec![cat("fav", Kind::Favorites, Sort::Alpha, &[]), cat("mine", Kind::Custom, Sort::Alpha, &["c1", "c2", "c3"]), cat("chs", Kind::Channels, Sort::Alpha, &[])];
        app.current = None;
        app.unread_only = true;
        app.unread.insert("c1".into(), (1, 0));
        app.unread.insert("c3".into(), (1, 0)); // c2 is filtered out of the drawn rows
        app.cats.list[1].collapsed = true;
        app.cats_apply(CatAct::DropChan { channel: "c3".into(), to: "mine".into(), at: 0 });
        assert!(!app.cats.list[1].collapsed, "a folded category opens for what is dropped on it");
        assert_eq!(app.cats.list[1].ids, ["c3", "c1", "c2"]);
        assert_eq!(app.cats.list[1].sort, Sort::Manual);
        assert!(app.cats.queue.contains(&Pending::Update("mine".into())) || app.cats.inflight, "saved through the same write the menu uses");
        app.cats_apply(CatAct::DropChan { channel: "d1".into(), to: "chs".into(), at: 0 }); // a direct message may not go to Channels
        assert!(!app.cats.list[2].ids.contains(&"d1".to_string()));
        app.cats_apply(CatAct::DropCat { id: "mine".into(), before: Some("fav".into()) });
        assert_eq!(app.cats.list[0].id, "mine");
        app.cats_apply(CatAct::DropCat { id: "nope".into(), before: None });
        assert_eq!(app.cats.list.len(), 3);
    }

    /// One frame at 1280x800 with these pointer events (the sidebar's header rects are read from `icons::SEEN`).
    fn frame(app: &mut crate::App, ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
        crate::icons::SEEN.with(|s| s.borrow_mut().clear());
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        let time = Some(START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64());
        let input = egui::RawInput { time, events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), ..Default::default() };
        ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
        crate::icons::SEEN.with(|s| s.borrow().clone())
    }

    #[test]
    fn the_menu_of_direct_messages_sets_how_many_are_listed() {
        let ctx = egui::Context::default();
        let mut app = crate::demo::app(&ctx, "main");
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
            app.demo_tick(&ctx);
        }
        *app.cats.list = vec![cat("dms", Kind::Direct, Sort::Alpha, &[]), cat("chs", Kind::Channels, Sort::Alpha, &[])];
        let title = |seen: Vec<(String, egui::Rect)>, n: &str| seen.iter().find(|(l, _)| l == n).unwrap_or_else(|| panic!("{n} not drawn")).1.center();
        let seen = frame(&mut app, &ctx, vec![]);
        let (dms, chs) = (title(seen.clone(), "header dms"), title(seen, "header chs"));
        // where this text stands after these events, a few frames later (menus fade in)
        let find = |app: &mut App, events: Vec<egui::Event>, text: &str| {
            let mut events = Some(events);
            (0..8).fold(None, |_, _| {
                let input = egui::RawInput { events: events.take().unwrap_or_default(), screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), ..Default::default() };
                let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
                out.textures_delta.clear();
                out.shapes.iter().find_map(|s| if let egui::Shape::Text(t) = &s.shape { t.galley.text().starts_with(text).then(|| t.visual_bounding_rect().center()) } else { None })
            })
        };
        let press = |pos, button| [true, false].map(|pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() });
        let click = |pos, button| std::iter::once(egui::Event::PointerMoved(pos)).chain(press(pos, button)).collect::<Vec<_>>();
        let (left, right) = (egui::PointerButton::Primary, egui::PointerButton::Secondary);
        assert!(find(&mut app, click(chs, right), "Move category up").is_some() && find(&mut app, vec![], "Show…").is_none(), "not in the others");
        find(&mut app, vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }], "");
        let show = find(&mut app, click(dms, right), "Show…").expect("Show…");
        let forty = find(&mut app, click(show, left), "40 conversations").expect("the numbers");
        find(&mut app, click(forty, left), "");
        assert_eq!(app.settings.dm_limit, 40);
    }

    #[test]
    fn dragging_a_category_header_onto_another_reorders_and_escape_cancels() {
        let ctx = egui::Context::default();
        let mut app = crate::demo::app(&ctx, "main");
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
            app.demo_tick(&ctx);
        }
        *app.cats.list = vec![cat("fav", Kind::Favorites, Sort::Alpha, &[]), cat("mine", Kind::Custom, Sort::Alpha, &[]), cat("chs", Kind::Channels, Sort::Alpha, &[])]; // (Channels, long with the demo's channels, goes last: off screen)
        let seen = frame(&mut app, &ctx, vec![]);
        let rect = |seen: &[(String, egui::Rect)], n: &str| seen.iter().find(|(l, _)| l == n).map(|(_, r)| *r).unwrap_or_else(|| panic!("{n} not drawn"));
        let (from, to) = (rect(&seen, "header mine").center(), rect(&seen, "header fav"));
        let ptr = |p: egui::Pos2| egui::Event::PointerMoved(p);
        let button = |p: egui::Pos2, pressed: bool| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let above = to.center_top() + vec2(0.0, 3.0);
        frame(&mut app, &ctx, vec![ptr(from), button(from, true)]);
        frame(&mut app, &ctx, vec![ptr(from + vec2(0.0, -12.0))]);
        frame(&mut app, &ctx, vec![ptr(above)]);
        assert!(egui::DragAndDrop::has_payload_of_type::<Dragged>(&ctx), "the drag started");
        frame(&mut app, &ctx, vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        assert!(!egui::DragAndDrop::has_any_payload(&ctx), "Escape cancels");
        frame(&mut app, &ctx, vec![button(above, false)]);
        assert_eq!(app.cats.list[0].id, "fav", "nothing was dropped");
        // again, and let go over the upper half of the first header
        frame(&mut app, &ctx, vec![ptr(from), button(from, true)]);
        frame(&mut app, &ctx, vec![ptr(from + vec2(0.0, -12.0))]);
        frame(&mut app, &ctx, vec![ptr(above)]);
        frame(&mut app, &ctx, vec![button(above, false)]);
        assert_eq!(app.cats.list.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["mine", "fav", "chs"]);
        assert!(app.cats.queue.contains(&Pending::Order) || app.cats.inflight, "the same order write as Move category up");
    }
}
