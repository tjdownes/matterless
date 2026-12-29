// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The menus of the sidebar (spec 069): the one every channel, direct and group row has (hover "…" button and right-click), and the one on
//! the title of a section (Mark as read, sort, how many direct messages to show). The pure rules are at the top, with tests; the handlers
//! are an `impl App` block (this module is a child of the crate root, so it can reach `App`'s private fields).

use super::*;
use crate::categories::{CatAct, CatMenu, SideActs};
use crate::icons::Icon;
use crate::kit;
use crate::settings::DM_LIMITS;
use std::collections::{HashMap, VecDeque};

/// Most channels one "Mark category as read" touches, and the count above which it asks first.
const READ_MAX: usize = 200;
const READ_ASK: usize = 20;
/// The queue of read marks is sent a few at a time, so a long list never floods the one ordered worker.
const READ_BURST: usize = 4;
const READ_EVERY: std::time::Duration = std::time::Duration::from_millis(150);

/// One line of a row menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Item {
    Read,
    Unread,
    /// Carries whether the channel is a favorite now (the line says what a click does).
    Favorite(bool),
    Mute(bool),
    Notif,
    MoveTo,
    CopyLink,
    AddMembers,
    Profile,
    Sep,
    Close,
    Leave,
}

/// What decides the lines of a row menu.
pub struct Facts<'a> {
    pub kind: &'a str,
    pub name: &'a str,
    pub fav: bool,
    pub muted: bool,
    pub unread: bool,
    /// The server's categories are in use (so "Move to" makes sense).
    pub move_to: bool,
    pub link: bool,
}

/// The lines for one row: channels may be left (not the default channel, which the server refuses) and get members added; direct and
/// group messages can be closed instead.
pub fn items(f: &Facts) -> Vec<Item> {
    let channel = matches!(f.kind, "O" | "P");
    let mut v = vec![if f.unread { Item::Read } else { Item::Unread }, Item::Favorite(f.fav), Item::Mute(f.muted), Item::Notif];
    v.extend(f.move_to.then_some(Item::MoveTo));
    v.extend(f.link.then_some(Item::CopyLink));
    v.extend(channel.then_some(Item::AddMembers));
    v.extend((f.kind == "D").then_some(Item::Profile));
    v.push(Item::Sep);
    if channel {
        v.extend((f.kind != "O" || f.name != "town-square").then_some(Item::Leave));
    } else {
        v.push(Item::Close);
    }
    if v.last() == Some(&Item::Sep) {
        v.pop();
    }
    v
}

/// The key a closed conversation is stored under: the other person's id for a direct message, the channel's id for a group message.
pub fn closed_key<'a>(kind: &str, name: &'a str, id: &'a str, me: &'a str) -> Option<&'a str> {
    match kind {
        "D" => dm_other(name, me),
        "G" => Some(id),
        _ => None,
    }
}

/// The preference category that shows or hides the conversation.
fn show_pref(kind: &str) -> &'static str {
    if kind == "G" { "group_channel_show" } else { "direct_channel_show" }
}

/// Sort a section: by name, or the most recently active first (ties by name).
pub fn order(rows: &mut crate::sidebar::Rows<'_>, recent: bool) {
    if recent {
        rows.sort_by_cached_key(|(l, c)| (std::cmp::Reverse(c.last_post_at), l.to_lowercase()));
    } else {
        rows.sort_by_cached_key(|(l, _)| l.to_lowercase());
    }
}

/// Keep the `n` most recently active rows, and any row for which `keep` is true (unread or open).
pub fn limit_recent(rows: &mut crate::sidebar::Rows<'_>, n: usize, keep: impl Fn(&Channel) -> bool) {
    if rows.len() <= n {
        return;
    }
    let mut by_recent: Vec<i64> = rows.iter().map(|(_, c)| c.last_post_at).collect();
    by_recent.sort_unstable_by(|a, b| b.cmp(a));
    let cut = by_recent[n - 1]; // rows as recent as the n-th stay; a tie at the edge may show one more
    rows.retain(|(_, c)| c.last_post_at >= cut || keep(c));
}

/// The channels a "Mark category as read" sends: usable ids only, each once, at most `READ_MAX`.
pub fn read_batch<'a>(ids: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut seen = HashSet::new();
    ids.into_iter().filter(|i| safe_id(i).is_ok() && seen.insert(*i)).take(READ_MAX).map(String::from).collect()
}

/// The status line after a "Mark category as read": `n` were sent of `total` unread (the cap leaves the rest for another click).
pub fn read_status(n: usize, total: usize) -> String {
    if total > n {
        format!("Marked {n} of {total} channels as read; run it again for the rest")
    } else {
        format!("Marked {n} channel{} as read", if n == 1 { "" } else { "s" })
    }
}

/// Whether marking this many channels read asks first.
pub fn read_needs_ask(n: usize) -> bool {
    n > READ_ASK
}

/// Everything the sidebar's menus keep for the session.
#[derive(Default)]
pub struct RowState {
    /// Conversations I closed (see `closed_key`).
    pub closed: crate::sidebar::Tracked<HashSet<String>>,
    /// My own changes the server has not confirmed: key -> (closed, write number, when). They win over what the server says meanwhile.
    want: HashMap<String, (bool, u64, std::time::Instant)>,
    /// Channels still to mark read, and when the last burst went.
    queue: VecDeque<String>,
    sent_at: Option<std::time::Instant>,
    /// "Mark category as read" waits for a yes: (section title, channels).
    pub confirm_read: Option<(String, Vec<String>, usize)>,
    /// Shift+Esc asked "mark all as read?" in this team.
    pub confirm_all: Option<String>,
}

/// Write numbers never repeat in a run, also across sign-outs, so a late answer of an earlier session cannot match a new write.
static WRITE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// How long my unconfirmed change outranks the server's word (a lost answer must not pin the state for good).
// shortcut: a timer, not "the first list requested after the write"; a list (read at sign-in and after a reconnect) that was asked for before the
// write and arrives later than this would undo it; tie the change to the request if that happens.
const WANT_FOR: std::time::Duration = std::time::Duration::from_secs(60);

impl RowState {
    /// Close or show a conversation here; the number of the write (its answer carries it back).
    fn set(&mut self, key: &str, closed: bool) -> u64 {
        let seq = WRITE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        if closed { self.closed.insert(key.to_string()) } else { self.closed.remove(key) };
        self.want.insert(key.to_string(), (closed, seq, std::time::Instant::now()));
        seq
    }

    /// Forget changes nobody answered for `WANT_FOR`; how many.
    fn expire(&mut self, after: std::time::Duration) -> usize {
        let before = self.want.len();
        self.want.retain(|_, (_, _, at)| at.elapsed() < after);
        before - self.want.len()
    }

    /// The write number of my unconfirmed change to a conversation, if any.
    #[cfg(test)]
    pub fn pending(&self, key: &str) -> Option<u64> {
        self.want.get(key).map(|w| w.1)
    }

    /// Take the server's list of closed conversations; what I changed and the server has not confirmed yet stays as I set it.
    pub fn adopt(&mut self, server: HashSet<String>) -> usize {
        let lost = self.expire(WANT_FOR);
        *self.closed = server;
        self.keep_wanted();
        lost
    }

    /// Take one conversation's state from the server (a live event), unless my own change to it is still on its way.
    pub fn adopt_one(&mut self, key: &str, closed: bool) -> usize {
        let lost = self.expire(WANT_FOR);
        if !self.want.contains_key(key) {
            if closed && self.closed.len() >= crate::api::FLAGS_MAX && !self.closed.contains(key) {
                return lost; // a server that keeps inventing conversations cannot grow this without end
            }
            if closed { self.closed.insert(key.to_string()) } else { self.closed.remove(key) };
        }
        lost
    }

    fn keep_wanted(&mut self) {
        for (k, (closed, ..)) in &self.want {
            if *closed { self.closed.insert(k.clone()) } else { self.closed.remove(k) };
        }
    }

    /// A write ended. An older write's answer changes nothing; the newest one's refusal puts the old state back.
    fn done(&mut self, key: &str, seq: u64, failed: bool) -> bool {
        let Some(&(closed, n, _)) = self.want.get(key) else { return false };
        if n != seq {
            return false;
        }
        self.want.remove(key);
        if failed {
            if closed { self.closed.remove(key) } else { self.closed.insert(key.to_string()) };
        }
        failed
    }
}

/// What a row's menu asks for (applied after the frame).
pub enum RowAct {
    Read(String),
    Unread(String),
    CopyLink(String),
    AddMembers(String),
    /// The card of the other person in a direct message (their user id).
    Profile(String),
    Close(String),
    Leave { id: String, name: String, private: bool },
}

/// What a section title's menu asks for.
pub enum SecAct {
    /// (section title, the channels to send, how many were unread in all)
    MarkRead(String, Vec<String>, usize),
    /// (the section's fold bit, most recent first)
    Sort(u8, bool),
    DmLimit(u8),
}

/// The "…" at the right end of a row or title: drawn by the caller only while it is `hot`. `name` is what a screen reader says it belongs to.
pub fn more_button(ui: &mut egui::Ui, owner: &egui::Response, center: egui::Pos2, name: &str, bg: Color32) -> egui::Response {
    let b = egui::Rect::from_center_size(center, vec2(22.0, 22.0));
    let r = ui.interact(b, crate::sidebar::more_id(owner.id), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("More actions for {name}")));
    #[cfg(test)]
    crate::icons::SEEN.with(|s| s.borrow_mut().push((format!("more {name}"), b)));
    let h = crate::motion::hover(ui.ctx(), "row_more", r.id, r.hovered() || r.has_focus());
    ui.painter().rect_filled(b, 5.0, bg); // hides what the row painted under it
    ui.painter().rect_filled(b, 5.0, pal().border.gamma_multiply(h));
    if r.has_focus() {
        ui.painter().rect_stroke(b, 5.0, Stroke::new(2.0, pal().accent), egui::StrokeKind::Inside);
    }
    crate::icons::paint(ui.painter(), b.shrink(3.0), Icon::More, if r.hovered() { pal().text } else { pal().muted });
    r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("More actions")
}

/// Shift+F10 or the Menu key on the focused row or title opens its menu.
pub fn key_opens(ui: &egui::Ui, owner: &egui::Response) -> bool {
    let open = owner.has_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::F10) || i.consume_key(egui::Modifiers::NONE, egui::Key::Menu));
    if open {
        egui::Popup::open_id(ui.ctx(), crate::sidebar::menu_id(owner.id));
    }
    open
}

impl App {
    /// The link a row's "Copy link" puts on the clipboard (channels and direct messages; the group message has none).
    fn row_link(&self, c: &Channel) -> Option<String> {
        let team = self.teams.get(self.team)?;
        match c.kind.as_str() {
            "O" | "P" => crate::permalink::channel_link(&self.server, &team.name, &c.name),
            "D" => crate::permalink::dm_link(&self.server, &team.name, self.names.get(dm_other(&c.name, self.my_id())?)?),
            _ => None,
        }
    }

    /// A closed conversation stays out of the sidebar, unless it is open or has something unread.
    pub fn dm_hidden(&self, c: &Channel) -> bool {
        closed_key(&c.kind, &c.name, &c.id, self.my_id()).is_some_and(|k| self.rows.closed.contains(k)) && self.current.as_deref() != Some(c.id.as_str()) && !self.unread.contains_key(&c.id)
    }

    /// Out of the sidebar: a closed conversation, or (with "Filter by unread" on) anything that is neither unread nor open.
    pub fn row_hidden(&self, c: &Channel) -> bool {
        self.dm_hidden(c) || (self.unread_only && !favorites::filter_keeps(self.unread.contains_key(&c.id), self.current.as_deref() == Some(c.id.as_str())))
    }

    /// A window is open: rows and titles show no "…" and open no menu under it.
    pub fn menus_blocked(&self) -> bool {
        self.any_modal()
    }

    /// The lines of a row's menu.
    pub fn row_menu(&self, ui: &mut egui::Ui, c: &Channel, label: &str, cat: Option<CatMenu>, acts: &mut SideActs) {
        let facts = Facts { kind: &c.kind, name: &c.name, fav: self.fav.favs.contains(&c.id), muted: self.fav.muted.contains(&c.id), unread: self.unread.contains_key(&c.id), move_to: cat.is_some(), link: self.row_link(c).is_some() };
        let id = c.id.clone();
        kit::menu(ui);
        for it in items(&facts) {
            let (text, act): (&str, Option<RowAct>) = match it {
                Item::Sep => {
                    kit::menu_separator(ui);
                    continue;
                }
                Item::Read => ("Mark as read", Some(RowAct::Read(id.clone()))),
                Item::Unread => ("Mark as unread", Some(RowAct::Unread(id.clone()))),
                Item::Favorite(on) => {
                    if kit::menu_item(ui, if on { "Unfavorite" } else { "Favorite" }) {
                        acts.toggle_fav = Some(id.clone());
                    }
                    continue;
                }
                Item::Mute(on) => {
                    if kit::menu_item(ui, if on { "Unmute" } else { "Mute" }) {
                        acts.toggle_muted = Some(id.clone());
                    }
                    continue;
                }
                Item::Notif => {
                    if kit::menu_item(ui, "Notification preferences…") {
                        acts.open_notif = Some(id.clone());
                    }
                    continue;
                }
                Item::MoveTo => {
                    if let Some((here, all)) = cat {
                        // a click closes only outside: inside, the lines close it themselves and the scroll bar stays usable
                        let stays = egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
                        egui::containers::menu::SubMenuButton::new("Move to…").config(stays).ui(ui, |ui| {
                            kit::menu(ui);
                            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                                for (to, name, _) in all.iter().filter(|(to, _, k)| *to != here && crate::categories::can_move_to(*k, &c.kind)) {
                                    if kit::menu_item(ui, *name) {
                                        acts.cat = Some(CatAct::MoveChan { channel: id.clone(), to: to.to_string() });
                                    }
                                }
                            });
                            kit::menu_separator(ui);
                            if kit::menu_item(ui, "New category…") {
                                acts.cat = Some(CatAct::New);
                            }
                        });
                        for (text, delta) in [("Move up", -1), ("Move down", 1)] {
                            if ui.button(text).on_hover_text("Puts this category in manual order").clicked() {
                                acts.cat = Some(CatAct::Shift { cat: here.to_string(), channel: id.clone(), delta });
                                ui.close();
                            }
                        }
                    }
                    continue;
                }
                Item::CopyLink => ("Copy link", self.row_link(c).map(RowAct::CopyLink)),
                Item::AddMembers => ("Add members…", Some(RowAct::AddMembers(id.clone()))),
                Item::Profile => ("View profile", dm_other(&c.name, self.my_id()).map(|u| RowAct::Profile(u.to_string()))),
                Item::Close => {
                    if kit::menu_danger(ui, "Close conversation") {
                        acts.row = Some(RowAct::Close(id.clone()));
                    }
                    continue;
                }
                Item::Leave => {
                    if kit::menu_danger(ui, "Leave channel…") {
                        acts.row = Some(RowAct::Leave { id: id.clone(), name: clean_name(label), private: c.kind == "P" });
                    }
                    continue;
                }
            };
            if kit::menu_item(ui, text) {
                acts.row = act;
            }
        }
    }

    /// The lines of a section title's menu in the app's own grouping. `rows` are the section's channels; `bit` is its fold bit.
    pub fn section_menu(&self, ui: &mut egui::Ui, title: &str, bit: u8, rows: &crate::sidebar::Rows<'_>, acts: &mut SideActs) {
        kit::menu(ui);
        let all: Vec<&str> = rows.iter().filter(|(_, c)| self.unread.contains_key(&c.id)).map(|(_, c)| c.id.as_str()).collect();
        let unread = read_batch(all.iter().copied());
        if ui.add_enabled(!unread.is_empty(), egui::Button::new("Mark category as read")).on_disabled_hover_text("Nothing here is unread").clicked() {
            acts.sec = Some(SecAct::MarkRead(title.to_string(), unread, all.len()));
            ui.close();
        }
        let direct = bit == settings::FOLD_DIRECT;
        if direct || bit == settings::FOLD_CHANNELS {
            let recent = if direct { self.settings.sort_dms_recent } else { self.settings.sort_channels_recent };
            kit::menu_separator(ui);
            for (text, r) in [("Sort alphabetically", false), ("Sort by recent activity", true)] {
                if crate::kit::outlined(ui, |ui| ui.radio(recent == r, text)).clicked() {
                    acts.sec = Some(SecAct::Sort(bit, r));
                    ui.close();
                }
            }
        }
        if direct {
            self.limit_menu(ui, acts);
        }
    }

    /// How many direct messages the sidebar lists: in the menu of their title, whoever grouped the channels.
    pub(crate) fn limit_menu(&self, ui: &mut egui::Ui, acts: &mut SideActs) {
        kit::menu_separator(ui);
        ui.menu_button("Show…", |ui| {
            kit::menu(ui);
            for n in DM_LIMITS {
                if crate::kit::outlined(ui, |ui| ui.radio(self.settings.dm_shown() == n as usize, format!("{n} conversations"))).clicked() {
                    acts.sec = Some(SecAct::DmLimit(n));
                    ui.close();
                }
            }
        });
    }

    pub fn row_apply(&mut self, ctx: &egui::Context, a: RowAct) {
        match a {
            RowAct::Read(id) if safe_id(&id).is_ok() => {
                self.unread.remove(&id);
                self.cmd(Cmd::Read(id));
            }
            RowAct::Unread(id) => self.mark_channel_unread(id),
            RowAct::CopyLink(url) => {
                ctx.copy_text(url);
                self.notice("Link copied");
            }
            RowAct::AddMembers(id) => {
                if self.current.as_deref() != Some(id.as_str()) {
                    self.open_channel(id);
                }
                self.open_details();
            }
            RowAct::Profile(user) => self.open_profile(user),
            RowAct::Close(id) => self.close_conversation(&id),
            RowAct::Leave { id, name, private } => self.ask_leave(id, name, private, false),
            RowAct::Read(_) => {}
        }
    }

    /// The open channel marks its newest loaded post; any other asks the worker to find the newest one.
    fn mark_channel_unread(&mut self, channel: String) {
        let me = self.my_id().to_string();
        if me.is_empty() || safe_id(&channel).is_err() {
            return;
        }
        let newest = (self.current.as_deref() == Some(channel.as_str()) && self.list.window.is_none()).then(|| self.posts.iter().rev().find(|p| p.channel_id == channel && !p.is_system()).map(|p| p.id.clone())).flatten();
        match newest {
            Some(post) => self.mark_unread(post),
            None if self.unread_state.busy.insert(format!("last:{channel}")) => self.cmd(Cmd::SetUnreadLast { me, channel }),
            None => {}
        }
    }

    /// Hide a direct or group message from the sidebar, as the web app's "Close conversation" does (no question; opening it again shows it).
    pub fn close_conversation(&mut self, id: &str) {
        let me = self.my_id().to_string();
        let Some(c) = self.channels.iter().find(|c| c.id == id) else { return };
        let Some(key) = closed_key(&c.kind, &c.name, &c.id, &me).filter(|k| safe_id(k).is_ok()).map(String::from) else { return };
        let cat = show_pref(&c.kind);
        if me.is_empty() || self.rows.closed.contains(&key) {
            return;
        }
        let seq = self.rows.set(&key, true);
        self.cmd(Cmd::ConvShow { me, cat, name: key, show: false, seq });
        if self.current.as_deref() == Some(id) && let Some(home) = self.channels.iter().find(|c| c.kind == "O" && c.name == "town-square").map(|c| c.id.clone()) {
            self.open_channel(home); // the row of the open conversation would stay; move away so it goes
        }
    }

    /// Opening a closed conversation (switcher, window, unread row) shows it again.
    pub fn reopen_conversation(&mut self, id: &str) {
        let me = self.my_id().to_string();
        let Some(c) = self.channels.iter().find(|c| c.id == id) else { return };
        let Some(key) = closed_key(&c.kind, &c.name, &c.id, &me).map(String::from) else { return };
        if !me.is_empty() && self.rows.closed.contains(&key) {
            let cat = show_pref(&c.kind);
            let seq = self.rows.set(&key, false);
            self.cmd(Cmd::ConvShow { me, cat, name: key, show: true, seq });
        }
    }

    pub fn on_conv_show(&mut self, name: String, show: bool, seq: u64, error: Option<String>) {
        if self.rows.done(&name, seq, error.is_some())
            && let Some(e) = error
        {
            self.status = format!("Could not {} the conversation: {}", if show { "show" } else { "close" }, clean_to(&e, 200));
        }
    }

    /// Say so when a change of mine was never answered and the server's state took over.
    pub fn note_lost(&mut self, lost: usize) {
        if lost > 0 {
            self.status = "The server never confirmed closing or opening a conversation; showing what it has.".into();
        }
    }

    /// A preference changed elsewhere (`preferences_changed`, `preference_changed`; `deleted` for `preferences_deleted`): conversations I
    /// closed or opened on another device, favorites, saved posts, the sidebar settings, my theme and the emoji skin tone. My own unconfirmed changes win.
    pub fn on_prefs_live(&mut self, list: Vec<serde_json::Value>, deleted: bool) {
        let (mut lost, mut saved) = (0, false);
        for p in &list {
            if p["category"] == "display_settings" && p["name"] == "collapsed_reply_threads" && let Some(default) = self.caps.crt_default {
                self.crt_changed(if deleted { default } else { p["value"] == "on" });
                continue;
            }
            if p["category"] == "teams_order" {
                // deleted: back to alphabetical
                self.team_order_changed(if deleted { String::new() } else { teams::order_value(&serde_json::json!([p])) });
                continue;
            }
            self.cstat.note_recent(p, deleted);
            if serverprefs::is_theme(p) {
                self.sp.note_theme(p, deleted);
                continue;
            }
            if p["category"] == "favorite_channel" {
                self.on_favorite_live(p["name"].as_str().unwrap_or(""), !deleted && p["value"] == "true");
                continue;
            }
            if p["category"] == "flagged_post" {
                saved |= self.on_flag_live(p["name"].as_str().unwrap_or(""), !deleted && p["value"] == "true");
                continue;
            }
            if let Some((name, closed)) = serverprefs::conversation_pref(p) {
                lost += self.rows.adopt_one(name, closed && !deleted);
            }
        }
        self.note_lost(lost);
        if saved {
            self.refresh_saved();
        }
        if !deleted {
            let skip = serverprefs::inflight(&self.sp);
            let new = serverprefs::merged(&self.settings, &list, &skip);
            if new != self.settings {
                self.settings = new;
                self.prefs_dirty = true; // written by `flush_prefs`, at most once in 2 s
            }
        }
    }

    pub fn sec_apply(&mut self, a: SecAct) {
        match a {
            SecAct::MarkRead(title, ids, total) if read_needs_ask(ids.len()) => self.rows.confirm_read = Some((title, ids, total)),
            SecAct::MarkRead(_, ids, total) => self.mark_all_read(ids, total),
            SecAct::Sort(bit, recent) => {
                if bit == settings::FOLD_DIRECT {
                    self.settings.sort_dms_recent = recent;
                } else {
                    self.settings.sort_channels_recent = recent;
                }
                self.save_settings();
            }
            SecAct::DmLimit(n) => {
                let old = self.settings.clone();
                self.settings.dm_limit = n;
                self.write_prefs(serverprefs::diff(&old, &self.settings));
                self.save_settings();
            }
        }
    }

    pub(crate) fn mark_all_read(&mut self, ids: Vec<String>, total: usize) {
        for id in &ids {
            self.unread.remove(id);
        }
        self.notice(read_status(ids.len(), total));
        self.rows.queue.extend(ids);
    }

    /// Send the waiting read marks a few at a time (once per frame).
    pub fn drain_reads(&mut self, ctx: &egui::Context) {
        if self.rows.queue.is_empty() {
            return;
        }
        if self.rows.sent_at.is_none_or(|t| t.elapsed() >= READ_EVERY) {
            for _ in 0..READ_BURST {
                let Some(id) = self.rows.queue.pop_front() else { break };
                self.cmd(Cmd::Read(id));
            }
            self.rows.sent_at = Some(std::time::Instant::now());
        }
        ctx.request_repaint_after(READ_EVERY);
    }

    fn read_all_confirm_ui(&mut self, ui: &mut egui::Ui) {
        let Some(team) = self.rows.confirm_all.take() else { return };
        let answer = kit::confirm(ui, dialog::Dialog::new("confirm_all", "Mark all messages as read?").no_default(), "Mark all read", false, |ui| {
            ui.label(kit::muted("Channels, threads and direct messages of this team lose their unread marks."));
            true
        });
        match answer {
            Some(true) => self.read_all(&team),
            Some(false) => {}
            None => self.rows.confirm_all = Some(team),
        }
    }

    /// The question before marking more than 20 channels read.
    pub fn read_confirm_ui(&mut self, ui: &mut egui::Ui) {
        self.read_all_confirm_ui(ui);
        let Some((title, ids, total)) = self.rows.confirm_read.take() else { return };
        let answer = kit::confirm(ui, dialog::Dialog::new("confirm_read", &format!("Mark {} channels as read?", ids.len())).no_default(), "Mark as read", false, |ui| {
            ui.label(kit::muted(&format!("Every unread channel in {} loses its unread mark. You can mark one unread again from its menu.", clean_to(&title, 40))));
            true
        });
        match answer {
            Some(true) => self.mark_all_read(ids, total),
            Some(false) => {}
            None => self.rows.confirm_read = Some((title, ids, total)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts<'a>(kind: &'a str, name: &'a str) -> Facts<'a> {
        Facts { kind, name, fav: false, muted: false, unread: false, move_to: false, link: true }
    }

    #[test]
    fn a_channel_row_can_add_members_and_leave_but_not_close() {
        let v = items(&facts("O", "dev"));
        assert_eq!(v, [Item::Unread, Item::Favorite(false), Item::Mute(false), Item::Notif, Item::CopyLink, Item::AddMembers, Item::Sep, Item::Leave]);
    }

    #[test]
    fn the_default_channel_cannot_be_left() {
        let v = items(&facts("O", "town-square"));
        assert!(!v.contains(&Item::Leave) && v.last() == Some(&Item::AddMembers), "no dangling separator: {v:?}");
        assert!(items(&facts("P", "town-square")).contains(&Item::Leave), "only the public default channel is special");
    }

    #[test]
    fn direct_and_group_rows_close_instead_of_leave_or_add() {
        for kind in ["D", "G"] {
            let v = items(&facts(kind, "x"));
            assert!(v.contains(&Item::Close) && !v.contains(&Item::Leave) && !v.contains(&Item::AddMembers), "{kind}: {v:?}");
        }
    }

    #[test]
    fn only_a_direct_message_row_can_show_a_profile() {
        assert!(items(&facts("D", "a__b")).contains(&Item::Profile));
        for kind in ["G", "O", "P"] {
            assert!(!items(&facts(kind, "x")).contains(&Item::Profile), "{kind}");
        }
    }

    #[test]
    fn the_lines_follow_the_state() {
        let v = items(&Facts { fav: true, muted: true, unread: true, move_to: true, link: false, ..facts("O", "dev") });
        assert_eq!(&v[..4], [Item::Read, Item::Favorite(true), Item::Mute(true), Item::Notif]);
        assert!(v.contains(&Item::MoveTo) && !v.contains(&Item::CopyLink));
        assert!(!items(&facts("O", "dev")).contains(&Item::MoveTo), "the default grouping has nothing to move to");
    }

    #[test]
    fn closed_key_is_the_other_person_or_the_group_channel() {
        assert_eq!(closed_key("D", "me__you", "c1", "me"), Some("you"));
        assert_eq!(closed_key("D", "you__me", "c1", "me"), Some("you"));
        assert_eq!(closed_key("G", "hash", "c1", "me"), Some("c1"));
        assert_eq!(closed_key("O", "dev", "c1", "me"), None);
    }

    fn ch(id: &str, last: i64) -> Channel {
        serde_json::from_value(serde_json::json!({"id": id, "display_name": id, "name": id, "type": "D", "last_post_at": last})).unwrap()
    }

    #[test]
    fn sort_by_name_or_by_recent_activity() {
        let cs = [ch("b", 5), ch("a", 1), ch("c", 5), ch("d", 9)];
        let mut rows: crate::sidebar::Rows = cs.iter().map(|c| (c.id.as_str().into(), c)).collect();
        order(&mut rows, false);
        assert_eq!(rows.iter().map(|r| &*r.0).collect::<String>(), "abcd");
        order(&mut rows, true);
        assert_eq!(rows.iter().map(|r| &*r.0).collect::<String>(), "dbca", "newest first, equal times by name");
    }

    #[test]
    fn the_limit_keeps_the_most_recent_and_the_unread() {
        let cs: Vec<Channel> = (0..6).map(|i| ch(&format!("c{i}"), i * 10)).collect();
        let mut rows: crate::sidebar::Rows = cs.iter().map(|c| (c.id.as_str().into(), c)).collect();
        limit_recent(&mut rows, 2, |c| c.id == "c0");
        assert_eq!(rows.iter().map(|r| &*r.0).collect::<Vec<_>>(), ["c0", "c4", "c5"]);
        limit_recent(&mut rows, 10, |_| false);
        assert_eq!(rows.len(), 3, "under the limit nothing goes");
    }

    #[test]
    fn mark_read_batches_are_clean_unique_and_capped() {
        let good = "a".repeat(26);
        let many: Vec<String> = (0..300).map(|i| format!("{i:026}")).collect();
        assert_eq!(read_batch([good.as_str(), good.as_str(), "../x", "", "a b"]), [good]);
        assert_eq!(read_batch(many.iter().map(String::as_str)).len(), READ_MAX);
        assert!(!read_needs_ask(20) && read_needs_ask(21));
    }

    #[test]
    fn my_unconfirmed_change_beats_the_server_and_only_the_newest_answer_counts() {
        let mut s = RowState::default();
        let a = s.set("u1", true); // closed here
        s.adopt(HashSet::new()); // the first list of preferences, read before the write landed
        assert!(s.closed.contains("u1"));
        s.adopt_one("u1", false); // a live event of the old state
        assert!(s.closed.contains("u1"));
        let b = s.set("u1", false); // opened again before the first answer
        assert!(!s.done("u1", a, true), "a late refusal of the older write changes nothing");
        assert!(!s.closed.contains("u1"));
        assert!(s.done("u1", b, true), "the newest write's refusal puts the old state back");
        assert!(s.closed.contains("u1"));
        s.adopt_one("u1", false); // nothing pending: the server's word counts
        assert!(!s.closed.contains("u1"));
    }

    #[test]
    fn live_events_cannot_grow_the_closed_set_without_end() {
        let mut s = RowState::default();
        for i in 0..crate::api::FLAGS_MAX + 50 {
            s.adopt_one(&format!("k{i}"), true);
        }
        assert_eq!(s.closed.len(), crate::api::FLAGS_MAX);
        s.adopt_one("k0", false); // opening one still works at the cap
        assert!(!s.closed.contains("k0") && s.closed.len() == crate::api::FLAGS_MAX - 1);
    }

    #[test]
    fn live_setting_changes_are_written_at_most_every_two_seconds() {
        let mut app = crate::demo::app(&egui::Context::default(), "main");
        let limit = |v: &str| vec![serde_json::json!({"category": "sidebar_settings", "name": "limit_visible_dms_gms", "value": v})];
        app.now = 10.0;
        app.on_prefs_live(limit("40"), false);
        assert!(app.prefs_dirty, "a real change waits for the flush");
        app.flush_prefs(false);
        assert!(!app.prefs_dirty && app.prefs_saved_at == 10.0);
        app.now = 11.0;
        app.on_prefs_live(limit("15"), false);
        app.flush_prefs(false);
        assert!(app.prefs_dirty, "a second change inside 2 s waits");
        app.now = 12.5;
        app.flush_prefs(false);
        assert!(!app.prefs_dirty);
        app.on_prefs_live(limit("15"), false); // the same value again: nothing to write
        assert!(!app.prefs_dirty);
        app.on_prefs_live(limit("10"), false);
        app.flush_prefs(true); // sign-out and exit write at once
        assert!(!app.prefs_dirty);
    }

    #[test]
    fn an_unanswered_change_stops_outranking_the_server_after_a_while() {
        let mut s = RowState::default();
        s.set("u1", true);
        assert_eq!(s.expire(std::time::Duration::from_secs(60)), 0);
        s.adopt(HashSet::new());
        assert!(s.closed.contains("u1"));
        assert_eq!(s.expire(std::time::Duration::ZERO), 1, "dropped once old enough");
        assert_eq!(s.adopt(HashSet::new()), 0);
        assert!(!s.closed.contains("u1"), "the server's list now rules");
    }

    #[test]
    fn a_click_on_the_move_to_scroll_bar_keeps_the_list_open_and_a_line_still_picks() {
        let ctx = egui::Context::default();
        let app = crate::demo::app(&ctx, "main");
        let c = ch("c1", 0);
        let all: Vec<(&str, &str, crate::categories::Kind)> = (0..30).map(|_| ("to", "Somewhere", crate::categories::Kind::Custom)).collect();
        let mut acts = SideActs::default();
        let frame = |events, acts: &mut SideActs| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 800.0))), events, ..Default::default() };
            crate::icons::SEEN.with(|s| s.borrow_mut().clear());
            let mut out = ctx.run_ui(input, |ui| {
                let r = ui.button("row");
                egui::Popup::menu(&r).open(true).show(|ui| app.row_menu(ui, &c, "c1", Some(("here", &all)), acts));
            });
            out.textures_delta.clear();
            crate::icons::SEEN.with(|s| s.borrow().iter().filter(|(n, _)| n == "menu item").map(|(_, r)| *r).collect::<Vec<_>>())
        };
        let click = |pos| [true, false].map(|pressed| vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }]);
        (0..3).for_each(|_| { frame(vec![], &mut acts); });
        let main = frame(vec![], &mut acts);
        // "Move to…" is the line under the fourth ("Notification preferences…")
        let move_to = main[3].center() + vec2(0.0, kit::CONTROL_H);
        (0..3).for_each(|_| { frame(vec![egui::Event::PointerMoved(move_to)], &mut acts); });
        let open = frame(vec![], &mut acts);
        let first = *open.iter().find(|r| r.left() > main[0].right()).expect("the submenu is open");
        for events in click(egui::pos2(first.right() - 2.0, first.center().y + 60.0)) {
            frame(events, &mut acts);
        }
        let after = frame(vec![], &mut acts);
        assert!(after.iter().any(|r| r.left() > main[0].right()), "a click on the scroll bar closed the list");
        for events in click(first.center()) {
            frame(events, &mut acts);
        }
        assert!(matches!(acts.cat, Some(CatAct::MoveChan { .. })));
    }

    #[test]
    fn write_numbers_never_repeat_across_a_reset() {
        let mut s = RowState::default();
        let a = s.set("u1", true);
        s = RowState::default();
        assert_ne!(s.set("u1", true), a);
    }

    #[test]
    fn the_status_says_when_the_cap_left_some_unread() {
        assert_eq!(read_status(1, 1), "Marked 1 channel as read");
        assert_eq!(read_status(200, 300), "Marked 200 of 300 channels as read; run it again for the rest");
    }

    #[test]
    fn the_dm_limit_is_one_of_the_offered_numbers() {
        let mut s = crate::settings::Settings::default();
        assert_eq!(s.dm_shown(), 20);
        for n in DM_LIMITS {
            s.dm_limit = n;
            assert_eq!(s.dm_shown(), n as usize);
        }
        s.dm_limit = 7;
        assert_eq!(s.dm_shown(), 20, "a hand-edited value falls back");
        assert_eq!(serverprefs::render(&s, "limit_visible_dms_gms"), Some("20"));
    }
}
