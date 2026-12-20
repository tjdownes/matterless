// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Sidebar categories (spec 046): the server's own grouping of my channels (Favorites, Channels, Direct messages and custom ones). The pure
//! rules are at the top, with tests; the requests, the sidebar drawing and the name dialog are `impl App` blocks (this module is a child of
//! the crate root, so it can reach `App`'s private fields). Everything the server sends here is untrusted: counts and lengths are bounded,
//! ids must be URL-safe, unknown channel ids are ignored when drawing.

use super::*;
use serde_json::{Value, json};

/// Most categories kept from one answer, and the longest category name kept for display / typed by me (the server allows 40).
const MAX_CATS: usize = 64;
const NAME_SHOW: usize = 64;
const NAME_INPUT: usize = 40;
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

fn category_json(c: &Category, me: &str, team: &str) -> Value {
    json!({"id": c.id, "user_id": me, "team_id": team, "type": c.kind.wire(), "display_name": c.raw_name, "sorting": c.sort.wire(), "muted": c.muted, "collapsed": c.collapsed, "channel_ids": c.ids})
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

/// `PUT .../categories` body for the categories at `changed`.
pub fn update_body(cats: &[Category], changed: &[usize], me: &str, team: &str) -> Value {
    Value::Array(changed.iter().filter_map(|&i| cats.get(i)).map(|c| category_json(c, me, team)).collect())
}

/// Everything about categories that lives for one session and one team.
#[derive(Default)]
pub struct CatState {
    /// The server's categories; empty = not loaded (or unsupported): the sidebar falls back to its own grouping.
    pub list: Vec<Category>,
    fetching: bool,
    /// Something changed while a fetch or a write was in flight: ask again when it ends.
    stale: bool,
    /// Writes in flight: an older copy of the server's list must not undo them.
    busy: u32,
    pub dialog: Option<CatDlg>,
}

impl CatState {
    pub fn active(&self) -> bool {
        !self.list.is_empty()
    }

    /// Whether to send a fetch now (false: one is in flight or a write is, and this one is remembered for when it ends).
    pub fn request(&mut self) -> bool {
        if self.busy > 0 || self.fetching {
            self.stale = true;
            false
        } else {
            self.fetching = true;
            true
        }
    }

    /// A fetch answered. True if another is due. A failed answer leaves the list as it was; an answer made out of date by a write or a
    /// newer event is dropped.
    pub fn on_fetched(&mut self, result: Result<Vec<Category>, String>) -> bool {
        self.fetching = false;
        if self.busy > 0 {
            return false; // the write's end asks again
        }
        let stale = std::mem::take(&mut self.stale);
        if let (Ok(l), false) = (result, stale) {
            self.list = l;
        }
        stale
    }

    pub fn begin_write(&mut self) {
        self.busy += 1;
    }

    /// A write ended; true when the last one has, so the caller fetches the truth (also how a refused change is undone on screen).
    pub fn end_write(&mut self) -> bool {
        self.busy = self.busy.saturating_sub(1);
        if self.busy == 0 {
            self.stale = false;
        }
        self.busy == 0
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
}

pub enum CatAct {
    Collapse(String),
    Sort(String, Sort),
    New,
    Rename(String),
    Delete(String),
    MoveCat(String, i32),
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
        let (Some(team), me) = (self.team_id().map(String::from), self.my_id().to_string()) else { return };
        if !me.is_empty() && self.cats.request() {
            self.cmd(Cmd::Cats { me, team });
        }
    }

    pub fn on_cats(&mut self, team: String, result: Result<Vec<Category>, String>) {
        if self.team_id() != Some(team.as_str()) {
            return; // another team's (or a session that ended)
        }
        if self.cats.on_fetched(result) {
            self.cats_request();
        }
        self.sync_favs();
    }

    pub fn on_cat_done(&mut self, team: String, error: Option<String>) {
        if self.team_id() != Some(team.as_str()) {
            return;
        }
        if let Some(e) = error {
            self.status = format!("Could not change the sidebar: {}", clean_to(&e, 200));
        }
        if self.cats.end_write() {
            self.cats_request();
        }
    }

    /// The favorites the server's category holds are the favorites (one source of truth when categories are in use).
    pub fn sync_favs(&mut self) {
        if let Some(f) = self.cats.list.iter().find(|c| c.kind == Kind::Favorites) {
            self.fav.favs = f.ids.iter().cloned().collect();
        }
    }

    fn cats_send(&mut self, op: CatOp) {
        let (Some(team), me) = (self.team_id().map(String::from), self.my_id().to_string()) else { return };
        self.cats.begin_write();
        self.cmd(Cmd::CatWrite { me, team, op });
    }

    /// Save the categories at `changed` (already changed here, shown at once).
    fn cats_save(&mut self, changed: Vec<usize>) {
        let (Some(team), me) = (self.team_id().map(String::from), self.my_id().to_string()) else { return };
        if !changed.is_empty() {
            self.sync_favs();
            let body = update_body(&self.cats.list, &changed, &me, &team);
            self.cats_send(CatOp::Update(body));
        }
    }

    fn cat_index(&self, id: &str) -> Option<usize> {
        self.cats.list.iter().position(|c| c.id == id)
    }

    /// Move a channel into a category (also how favoriting works while categories are in use).
    pub fn cats_move(&mut self, channel: &str, to: &str) {
        if safe_id(channel).is_err() || !self.channels.iter().any(|c| c.id == channel) {
            return;
        }
        let changed = move_to(&mut self.cats.list, channel, to);
        self.cats_save(changed);
    }

    /// Favorite or unfavorite through the categories. False if they are not in use (the caller uses the preference).
    pub fn cats_toggle_favorite(&mut self, id: &str) -> bool {
        let Some(kind) = self.channels.iter().find(|c| c.id == id).map(|c| c.kind.clone()) else { return false };
        let Some(fav) = self.cats.list.iter().find(|c| c.kind == Kind::Favorites).map(|c| c.id.clone()) else { return false };
        let target = if self.fav.favs.contains(id) { home_id(&self.cats.list, &kind).map(String::from) } else { Some(fav) };
        if let Some(t) = target {
            self.cats_move(id, &t);
        }
        true
    }

    fn cat_rows(&self) -> Vec<Vec<(String, &Channel)>> {
        let labels: Vec<String> = self.channels.iter().map(|c| self.label(c)).collect();
        let chans: Vec<Chan> = self.channels.iter().zip(&labels).map(|(c, l)| Chan { id: &c.id, kind: &c.kind, key: l.to_lowercase(), recent: c.last_post_at }).collect();
        layout(&self.cats.list, &chans).into_iter().map(|m| m.into_iter().map(|i| (labels[i].clone(), &self.channels[i])).collect()).collect()
    }

    pub fn cats_apply(&mut self, a: CatAct) {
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
                    let ids = self.cats.list.iter().map(|c| c.id.clone()).collect();
                    self.cats_send(CatOp::Order(ids));
                }
            }
            CatAct::MoveChan { channel, to } => self.cats_move(&channel, &to),
            CatAct::Shift { cat, channel, delta } => {
                let Some(i) = self.cat_index(&cat) else { return };
                let shown: Vec<String> = self.cat_rows().get(i).map(|r| r.iter().map(|(_, c)| c.id.clone()).collect()).unwrap_or_default();
                if reorder(&mut self.cats.list[i], &shown, &channel, delta) {
                    self.cats_save(vec![i]);
                }
            }
        }
    }

    fn cats_dialog(&mut self, kind: DlgKind, name: String, text: String) {
        if !self.other_windows() {
            self.cats.dialog = Some(CatDlg { kind, name, text, focus: true });
        }
    }

    fn cats_confirm(&mut self, d: CatDlg) {
        let name = clean_to(d.text.trim(), NAME_INPUT);
        match d.kind {
            DlgKind::New if !name.is_empty() => self.cats_send(CatOp::Create(name)),
            DlgKind::Rename(id) if !name.is_empty() => {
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
                    self.cats.list.remove(i); // its channels show in their home categories at once
                    self.cats_send(CatOp::Delete(id));
                    self.sync_favs();
                }
            }
            _ => {}
        }
    }

    pub fn show_cat_dialog(&mut self, ui: &mut egui::Ui) {
        let Some(mut d) = self.cats.dialog.take() else { return };
        let mut decision = None;
        egui::Modal::new(ui.make_persistent_id("cat_dialog"))
            .frame(egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border)).corner_radius(12).inner_margin(Margin::same(16)))
            .show(ui.ctx(), |ui| {
                ui.set_width(320.0);
                if let DlgKind::Delete(_) = d.kind {
                    ui.label(RichText::new("Delete category").strong().size(16.0));
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(RichText::new(format!("Delete \"{}\"? Its channels move back to Channels or Direct messages. Nothing else is deleted.", d.name)).color(pal().muted)).wrap());
                } else {
                    ui.label(RichText::new(if matches!(d.kind, DlgKind::New) { "New category" } else { "Rename category" }).strong().size(16.0));
                    ui.add_space(6.0);
                    let r = ui.add(egui::TextEdit::singleline(&mut d.text).char_limit(NAME_INPUT).hint_text("Category name").desired_width(f32::INFINITY));
                    if std::mem::take(&mut d.focus) {
                        r.request_focus();
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        decision = Some(true);
                    }
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        decision = Some(false);
                    }
                    let (label, ok) = match d.kind {
                        DlgKind::Delete(_) => ("Delete", true),
                        DlgKind::New => ("Create", !d.text.trim().is_empty()),
                        DlgKind::Rename(_) => ("Rename", !d.text.trim().is_empty()),
                    };
                    if ui.add_enabled(ok, egui::Button::new(RichText::new(label).color(pal().on_accent).strong()).fill(pal().accent)).clicked() {
                        decision = Some(true);
                    }
                });
            });
        match decision {
            Some(true) => self.cats_confirm(d),
            Some(false) => {}
            None if ui.input(|i| i.key_pressed(egui::Key::Escape)) => {}
            None => self.cats.dialog = Some(d),
        }
    }

    /// The sidebar list while categories are in use: a header per category (click to fold, right-click for sorting and more), its channels below.
    pub fn cats_sidebar(&self, ui: &mut egui::Ui, acts: &mut SideActs) {
        let rows = self.cat_rows();
        let names: Vec<(&str, &str)> = self.cats.list.iter().map(|c| (c.id.as_str(), c.name.as_str())).collect();
        for (i, (cat, list)) in self.cats.list.iter().zip(&rows).enumerate() {
            let r = cat_header(ui, &cat.name, cat.collapsed);
            if r.clicked() {
                acts.cat = Some(CatAct::Collapse(cat.id.clone()));
            }
            r.context_menu(|ui| {
                for (s, text) in [(Sort::Alpha, "Sort alphabetically"), (Sort::Recent, "Sort by recent activity"), (Sort::Manual, "Sort manually")] {
                    if ui.radio(cat.sort == s, text).clicked() {
                        acts.cat = Some(CatAct::Sort(cat.id.clone(), s));
                        ui.close();
                    }
                }
                ui.separator();
                if ui.add_enabled(i > 0, egui::Button::new("Move category up")).clicked() {
                    acts.cat = Some(CatAct::MoveCat(cat.id.clone(), -1));
                    ui.close();
                }
                if ui.add_enabled(i + 1 < self.cats.list.len(), egui::Button::new("Move category down")).clicked() {
                    acts.cat = Some(CatAct::MoveCat(cat.id.clone(), 1));
                    ui.close();
                }
                ui.separator();
                if ui.button("New category…").clicked() {
                    acts.cat = Some(CatAct::New);
                    ui.close();
                }
                if cat.kind == Kind::Custom {
                    if ui.button("Rename…").clicked() {
                        acts.cat = Some(CatAct::Rename(cat.id.clone()));
                        ui.close();
                    }
                    if ui.button("Delete…").clicked() {
                        acts.cat = Some(CatAct::Delete(cat.id.clone()));
                        ui.close();
                    }
                }
            });
            for (label, c) in list {
                let unread = self.unread.contains_key(&c.id);
                if is_shown(cat.collapsed, unread, self.current.as_deref() == Some(&c.id)) {
                    self.chan_row(ui, label, c, Some((cat.id.as_str(), names.as_slice())), acts);
                }
            }
        }
    }
}

/// A category title row: a small triangle (drawn, so no font is needed) and the name. Clicking folds or unfolds.
fn cat_header(ui: &mut egui::Ui, title: &str, collapsed: bool) -> egui::Response {
    ui.add_space(8.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
    let c = rect.left_center() + vec2(18.0, 0.0);
    let pts = if collapsed { vec![c + vec2(-2.0, -4.0), c + vec2(-2.0, 4.0), c + vec2(3.0, 0.0)] } else { vec![c + vec2(-4.0, -2.0), c + vec2(4.0, -2.0), c + vec2(0.0, 3.0)] };
    ui.painter().add(egui::Shape::convex_polygon(pts, pal().faint, Stroke::NONE));
    ui.painter().text(rect.left_center() + vec2(30.0, 0.0), Align2::LEFT_CENTER, title.to_uppercase(), FontId::proportional(11.0), if resp.hovered() { pal().muted } else { pal().faint });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Click to fold or unfold. Right-click for sorting and more.")
}

impl App {
    /// One channel row of the sidebar with its right-click menu. `cat` is (category id, all categories as (id, name)) while categories are in use.
    pub fn chan_row(&self, ui: &mut egui::Ui, label: &str, c: &Channel, cat: Option<(&str, &[(&str, &str)])>, acts: &mut SideActs) {
        let g = match c.kind.as_str() {
            "P" => Glyph::Ring,
            "O" => Glyph::Hash,
            "D" => dm_other(&c.name, self.my_id()).map_or(Glyph::Dot, |u| Glyph::Person(self.presence.get(u).copied().unwrap_or(Presence::Offline))),
            _ => Glyph::Dot,
        };
        let (n, m) = self.unread.get(&c.id).copied().unwrap_or_default();
        let r = sidebar_row(ui, label, g, self.current.as_deref() == Some(&c.id), n > 0, m, self.fav.muted.contains(&c.id));
        if r.clicked() {
            acts.pick = Some(c.id.clone());
        }
        r.context_menu(|ui| {
            let (f, mu) = self.fav_menu(ui, &c.id);
            if f {
                acts.toggle_fav = Some(c.id.clone());
            }
            if mu {
                acts.toggle_muted = Some(c.id.clone());
            }
            let np = ui.button("Notification preferences…").clicked();
            if np {
                acts.open_notif = Some(c.id.clone());
            }
            let mut close = f || mu || np;
            if let Some((here, all)) = cat {
                ui.menu_button("Move to…", |ui| {
                    for (id, name) in all.iter().filter(|(id, _)| *id != here) {
                        if ui.button(*name).clicked() {
                            acts.cat = Some(CatAct::MoveChan { channel: c.id.clone(), to: id.to_string() });
                            ui.close();
                        }
                    }
                });
                for (text, delta) in [("Move up", -1), ("Move down", 1)] {
                    if ui.button(text).on_hover_text("Puts this category in manual order").clicked() {
                        acts.cat = Some(CatAct::Shift { cat: here.to_string(), channel: c.id.clone(), delta });
                        close = true;
                    }
                }
            }
            if close {
                ui.close();
            }
        });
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
        assert_eq!(l[0].name, "\u{2764} Team"); // the display copy is cleaned
        let body = update_body(&l, &[0], "me", "t");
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
        let b = update_body(&cats, &[1, 0, 7], "me", "t");
        let b = b.as_array().unwrap();
        assert_eq!(b.len(), 2); // an index that is gone is skipped
        assert_eq!(b[0]["id"], "chs");
        assert_eq!((b[0]["collapsed"].clone(), b[0]["sorting"].clone(), b[0]["type"].clone()), (json!(true), json!("alpha"), json!("channels")));
        assert_eq!((b[1]["channel_ids"].clone(), b[1]["team_id"].clone(), b[1]["user_id"].clone()), (json!(["a"]), json!("t"), json!("me")));
    }

    #[test]
    fn events_while_busy_become_one_fresh_fetch() {
        let mut s = CatState::default();
        assert!(!s.active());
        assert!(s.request()); // first fetch goes out
        assert!(!s.request()); // an event meanwhile: remembered
        assert!(s.on_fetched(Ok(vec![cat("a", Kind::Channels, Sort::Alpha, &[])]))); // answer is out of date: another fetch is due...
        assert!(!s.active()); // ...and it was not applied
        assert!(s.request());
        assert!(!s.on_fetched(Ok(vec![cat("a", Kind::Channels, Sort::Alpha, &[])])));
        assert!(s.active());
    }

    #[test]
    fn a_write_in_flight_keeps_older_answers_from_undoing_it() {
        let mut s = CatState { list: vec![cat("a", Kind::Channels, Sort::Alpha, &[])], ..Default::default() };
        assert!(s.request());
        s.begin_write(); // I change something while the fetch is out
        assert!(!s.on_fetched(Ok(vec![]))); // its answer predates my change: dropped, no refetch yet
        assert!(s.active());
        s.begin_write();
        assert!(!s.end_write()); // one of two writes ended
        assert!(s.end_write()); // the last one: fetch the truth
        assert!(s.request());
        assert!(!s.on_fetched(Ok(vec![cat("b", Kind::Channels, Sort::Alpha, &[])])));
        assert_eq!(s.list[0].id, "b");
        assert!(s.end_write()); // an end nobody began (a reset session) cannot underflow
    }

    #[test]
    fn a_failed_fetch_keeps_what_was_there() {
        let mut s = CatState { list: vec![cat("a", Kind::Channels, Sort::Alpha, &[])], ..Default::default() };
        assert!(s.request());
        assert!(!s.on_fetched(Err("404".into())));
        assert!(s.active());
        assert!(s.request()); // and can be asked again
    }
}
