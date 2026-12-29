// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Channel bookmarks (`/channels/{id}/bookmarks`): the bar under the channel header, adding, editing, moving and deleting. The server needs a
//! license for every one of these calls and answers 501 without it; then nothing of this is shown for the rest of the sign-in.
//! The list is kept per channel and read again after a change, ours or a live one (the events only say that something changed).

use super::*;
use crate::api::{Client, safe_id};
use serde_json::{Value, json};
use std::{collections::HashMap, path::PathBuf};

/// The server's own limits: bookmarks per channel, characters of a name and of an address.
const MAX: usize = 50;
const NAME_MAX: usize = 64;
const LINK_MAX: usize = 1024;
/// A file takes a while, and a channel without bookmarks shows no bar to say so.
const UPLOADING: &str = "Uploading the file for the bookmark…";

/// Permission bits (`history::Rights::bm_public` and `bm_private`).
pub const ADD: u8 = 1;
pub const EDIT: u8 = 2;
pub const DELETE: u8 = 4;
pub const ORDER: u8 = 8;

/// One bookmark, already bounded and cleaned.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub id: String,
    pub name: String,
    /// The emoji chosen as its icon, if it is one of the standard ones.
    pub glyph: Option<String>,
    /// That emoji's name as the server has it (also one of the server's own, which has no glyph here).
    pub emoji: String,
    /// A link bookmark's address, "" when it is not one we would open.
    pub link: String,
    /// A file bookmark's file ("" for a link) and that file's name, as the server wrote it.
    pub file: String,
    pub file_name: String,
}

/// The answer of the list request, in the server's order (a move is told as a place in this list, so nothing live is left out).
/// `None` for an answer that is not a list: that must not pass for "no bookmarks".
fn parse(v: &Value) -> Option<Vec<Mark>> {
    let live = v.as_array()?.iter().filter(|b| b["delete_at"].as_i64().unwrap_or(0) == 0);
    let marks = live.filter_map(|b| {
        let text = |k: &str| b[k].as_str().unwrap_or("");
        let id = safe_id(text("id")).ok()?.to_string();
        let is_file = text("type") == "file";
        let file = if is_file { safe_id(text("file_id")).unwrap_or("").to_string() } else { String::new() };
        let link = text("link_url");
        let plain = !is_file && link.chars().count() <= LINK_MAX && !link.chars().any(char::is_control) && markdown::safe_url(link);
        let link = if plain { link.to_string() } else { String::new() };
        let name: String = text("display_name").chars().take(NAME_MAX).collect();
        let file_name: String = b["file"]["name"].as_str().unwrap_or("").chars().take(300).collect();
        Some(Mark { id, name: clean_name(&name).to_string(), glyph: emoji::lookup(text("emoji")).map(|e| e.glyph.clone()), emoji: clean_to(text("emoji"), 64), link, file, file_name })
    })
    .take(MAX)
    .collect();
    Some(marks)
}

/// An address as typed: "example.com" gets https. `None` unless it ends up a plain web address the server takes.
pub fn typed_link(s: &str) -> Option<String> {
    let s = s.trim();
    let s = if s.contains("://") { s.to_string() } else { format!("https://{s}") };
    (s.chars().count() <= LINK_MAX && markdown::safe_url(&s)).then_some(s)
}

pub enum Req {
    List,
    /// `emoji`: the name of a standard emoji, "" for none.
    AddLink { name: String, link: String, emoji: String },
    AddFile { name: String, path: PathBuf, emoji: String },
    /// Only what I changed, so that someone else's change to the other fields stays.
    Edit { id: String, change: Change },
    Delete { id: String },
    Move { id: String, to: usize },
}

#[derive(Default, Debug, PartialEq)]
pub struct Change {
    pub name: Option<String>,
    pub link: Option<String>,
    pub emoji: Option<String>,
    /// A file to upload in place of the bookmark's.
    pub file: Option<PathBuf>,
}

/// The body of the change; `file_id`: the uploaded replacement.
fn patch(ch: Change, file_id: Option<String>) -> Value {
    let picture = ch.link.is_some().then(String::new); // the old address's picture does not belong to the new one
    let fields = [("display_name", ch.name), ("link_url", ch.link), ("image_url", picture), ("emoji", ch.emoji), ("file_id", file_id)];
    fields.into_iter().filter_map(|(k, v)| Some((k.to_string(), Value::from(v?)))).collect::<serde_json::Map<_, _>>().into()
}

impl Req {
    pub fn uploads(&self) -> bool {
        matches!(self, Req::AddFile { .. } | Req::Edit { change: Change { file: Some(_), .. }, .. })
    }
}

pub enum Ans {
    Listed(Result<Vec<Mark>, String>),
    Wrote(Result<(), String>),
}

impl Ans {
    pub fn failed(list: bool, e: String) -> Ans {
        if list { Ans::Listed(Err(e)) } else { Ans::Wrote(Err(e)) }
    }
}

/// Runs on a worker thread (a file upload on its own).
pub fn perform(c: &Client, channel: &str, req: Req) -> Ans {
    let list = matches!(req, Req::List);
    let run = || -> Result<Vec<Mark>, String> {
        let base = format!("/channels/{}/bookmarks", safe_id(channel).map_err(|e| e.to_string())?);
        let one = |id: &str| safe_id(id).map(|id| format!("{base}/{id}")).map_err(|e| e.to_string());
        let send = |method: &str, path: &str, body: Option<Value>| c.raw(method, path, body).map_err(|e| e.to_string());
        let upload = |path: &PathBuf| -> Result<String, String> {
            let (file, len) = attach::open_file(path)?;
            let before = attach::stamp(&file);
            let id = c.upload_bookmark(channel, &upload_name(path), &file, len).map_err(|e| e.to_string())?;
            if attach::stamp(&file) == before { Ok(id) } else { Err("the file changed while it was uploading".into()) }
        };
        match req {
            Req::List => return parse(&send("GET", &base, None)?).ok_or_else(|| "the server's list of bookmarks could not be read".to_string()),
            Req::AddLink { name, link, emoji } => send("POST", &base, Some(json!({"display_name": name, "link_url": link, "emoji": emoji, "type": "link"})))?,
            Req::AddFile { name, path, emoji } => send("POST", &base, Some(json!({"display_name": name, "file_id": upload(&path)?, "emoji": emoji, "type": "file"})))?,
            Req::Edit { id, change } => {
                let path = one(&id)?;
                let file = change.file.as_ref().map(upload).transpose()?;
                send("PATCH", &path, Some(patch(change, file)))?
            }
            Req::Delete { id } => send("DELETE", &one(&id)?, None)?,
            Req::Move { id, to } => send("POST", &format!("{}/sort_order", one(&id)?), Some(json!(to)))?,
        };
        Ok(Vec::new())
    };
    let r = run();
    if list { Ans::Listed(r) } else { Ans::Wrote(r.map(drop)) }
}

#[derive(Default)]
struct Entry {
    marks: Vec<Mark>,
    /// The server has answered once (so the channel does offer bookmarks).
    ready: bool,
    /// Something changed since `marks` was asked for.
    stale: bool,
    /// A list request is out: at most one per channel, so an older answer can never follow a newer one.
    loading: bool,
    /// A change of mine is on its way: one at a time, so a move is never worked out from a list that is about to change.
    busy: bool,
}

/// The open dialog. `channel` is the one it was opened in: it closes when another is shown.
struct Dlg {
    channel: String,
    what: What,
    name: String,
    link: String,
    /// The chosen emoji's name, "" for none.
    emoji: String,
    error: &'static str,
}

impl Dlg {
    fn new(channel: String, what: What, name: String) -> Dlg {
        Dlg { channel, what, name, link: String::new(), emoji: String::new(), error: "" }
    }
}

enum What {
    AddLink,
    AddFile(PathBuf),
    /// The bookmark as it was, and the file chosen to replace its own.
    Edit(Mark, Option<PathBuf>),
    Delete { id: String },
}

#[derive(Default)]
pub struct State {
    channels: HashMap<String, Entry>,
    /// The server has no license for bookmarks: nothing is asked or shown.
    off: bool,
    dlg: Option<Dlg>,
}

impl State {
    pub fn modal(&self) -> bool {
        self.dlg.is_some()
    }
}

enum Act {
    Open(usize),
    Save(usize),
    Copy(usize),
    Edit(usize),
    Move(usize, usize),
    Delete(usize),
    Add(bool),
}

impl App {
    /// What I may do with the bookmarks of the open channel: permission bits, 0 until the channel's list and my roles are known.
    pub(crate) fn bookmark_rights(&self) -> u8 {
        let Some(c) = self.current.as_ref().and_then(|id| self.channels.iter().find(|c| &c.id == id)) else { return 0 };
        if c.delete_at != 0 || self.bm.off || !self.bm.channels.get(&c.id).is_some_and(|e| e.ready) {
            return 0;
        }
        let Some((_, r)) = self.history.rights.get(&c.id).filter(|(_, r)| r.known) else { return 0 };
        match c.kind.as_str() {
            "O" => r.bm_public,
            "P" => r.bm_private,
            "D" | "G" if !r.guest => ADD | EDIT | DELETE | ORDER, // any member of a conversation but a guest
            _ => 0,
        }
    }

    /// Adding is allowed and the open channel has room (the server takes 50).
    pub(crate) fn can_add_bookmark(&self) -> bool {
        self.bookmark_rights() & ADD != 0 && self.current.as_ref().and_then(|c| self.bm.channels.get(c)).is_some_and(|e| e.marks.len() < MAX)
    }

    /// The channel is being shown: ask for its bookmarks unless what is kept is still good.
    pub(crate) fn load_bookmarks(&mut self, channel: &str) {
        if !self.bm.off && self.bm.channels.get(channel).is_none_or(|e| !e.ready || e.stale) {
            self.ask_bookmarks(channel);
        }
    }

    fn ask_bookmarks(&mut self, channel: &str) {
        let e = self.bm.channels.entry(channel.to_string()).or_default();
        e.stale = e.loading; // while one is out, remember to ask once more
        if !e.loading {
            e.loading = true;
            self.cmd(Cmd::Bookmarks { channel: channel.to_string(), req: Req::List });
        }
    }

    /// A live event: read the open channel's list again now, any other when it is next shown.
    pub(crate) fn on_bookmarks_stale(&mut self, channel: &str) {
        if self.current.as_deref() == Some(channel) && !self.bm.off {
            self.ask_bookmarks(channel);
        } else if let Some(e) = self.bm.channels.get_mut(channel) {
            e.stale = true;
        }
    }

    /// Events may have been missed.
    pub(crate) fn bookmarks_resync(&mut self) {
        for e in self.bm.channels.values_mut() {
            e.stale = true;
        }
        if let Some(c) = self.current.clone() {
            self.load_bookmarks(&c);
        }
    }

    pub(crate) fn on_bookmarks(&mut self, channel: String, ans: Ans) {
        let unlicensed = |e: &str| crate::api::status(e) == Some(501);
        let current = self.current.as_deref() == Some(&channel);
        let Some(entry) = self.bm.channels.get_mut(&channel) else { return };
        match ans {
            Ans::Listed(r) => {
                entry.loading = false;
                match r {
                    Ok(marks) => {
                        (entry.marks, entry.ready) = (marks, true);
                        if entry.stale && current {
                            self.ask_bookmarks(&channel);
                        }
                    }
                    Err(e) => {
                        entry.stale = true; // the next visit asks again
                        self.bm.off |= unlicensed(&e);
                    }
                }
            }
            Ans::Wrote(r) => {
                entry.busy = false;
                if self.status == UPLOADING {
                    self.status.clear();
                }
                if let Err(e) = r {
                    self.bm.off |= unlicensed(&e);
                    self.status = format!("Could not change the bookmarks: {}", clean_to(&e, 200));
                }
                self.on_bookmarks_stale(&channel);
            }
        }
    }

    fn write_bookmarks(&mut self, channel: String, req: Req) {
        if let Some(e) = self.bm.channels.get_mut(&channel).filter(|e| !e.busy) {
            e.busy = true;
            if req.uploads() {
                self.notice(UPLOADING);
            }
            self.cmd(Cmd::Bookmarks { channel, req });
        }
    }

    /// "Add … bookmark": a link opens the dialog, a file the picker first (`bookmark_file`).
    pub(crate) fn add_bookmark(&mut self, ctx: &egui::Context, file: bool) {
        let Some(channel) = self.current.clone() else { return };
        if file {
            self.attach.pickers += 1;
            attach::pick(ctx, &self.attach_tx, Dest::Bookmark(channel));
        } else {
            self.bm.dlg = Some(Dlg::new(channel, What::AddLink, String::new()));
        }
    }

    /// The emoji picker's answer.
    pub(crate) fn bookmark_emoji_picked(&mut self, name: String) {
        if let Some(d) = &mut self.bm.dlg {
            // shortcut: the bar draws text only, so the server's own emoji are not offered; draw them with `custom_status::picture` to allow them
            (d.emoji, d.error) = if emoji::lookup(&name).is_some() { (name, "") } else { (std::mem::take(&mut d.emoji), "Only standard emoji can be used for a bookmark here.") };
        }
    }

    /// The file picker's answer: for the bookmark being edited, else for a new one.
    pub(crate) fn bookmark_file(&mut self, channel: String, path: PathBuf) {
        if let Some(Dlg { channel: open, what: What::Edit(m, new), .. }) = &mut self.bm.dlg {
            if *open == channel && !m.file.is_empty() {
                *new = Some(path);
            }
            return;
        }
        if self.current.as_ref() == Some(&channel) {
            let name = upload_name(&path).chars().take(NAME_MAX).collect();
            self.bm.dlg = Some(Dlg::new(channel, What::AddFile(path), name));
        }
    }

    fn open_bookmark(&mut self, ctx: &egui::Context, m: &Mark) {
        if !m.file.is_empty() {
            self.file_action(&m.file, &m.file_name, files::can_open(&m.file_name));
        } else if let Some(l) = permalink::parse(&self.server, &m.link) {
            self.open_link(l);
        } else if markdown::disguises(&m.name, &m.link) {
            self.links.ask = Some((m.name.clone(), m.link.clone()));
        } else if !m.link.is_empty() {
            ctx.open_url(egui::OpenUrl::new_tab(m.link.clone())); // checked again by `markdown::filter_open_url`
        }
    }

    /// The bar under the channel header; nothing when the channel has no bookmarks.
    pub(crate) fn bookmarks_bar(&mut self, ui: &mut egui::Ui) {
        let rights = self.bookmark_rights();
        let Some(channel) = self.current.clone() else { return };
        let Some(e) = self.bm.channels.get(&channel).filter(|e| !self.bm.off && !e.marks.is_empty()) else { return };
        // a move is told as a place in the list, so it waits until the list is the server's latest
        let (n, busy, fresh) = (e.marks.len(), e.busy, !e.busy && !e.loading && !e.stale);
        let blocked = self.menus_blocked();
        let mut act = None;
        egui::Panel::top("bookmarks").frame(egui::Frame::new().fill(pal().ground).inner_margin(Margin::symmetric(20, 4))).show(ui, |ui| {
            egui::ScrollArea::horizontal().id_salt("bookmarks").show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (i, m) in e.marks.iter().enumerate() {
                        let icon = m.glyph.as_deref().unwrap_or(if m.file.is_empty() { "🔗" } else { "📄" });
                        let r = ui.push_id(&m.id, |ui| ui.button(format!("{icon} {}", crate::kit::middle(&m.name, 32)))).inner;
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Bookmark: {}", m.name)));
                        let target = if m.file.is_empty() { &m.link } else { &m.file_name };
                        let mut menu = |ui: &mut egui::Ui| {
                            crate::kit::menu(ui);
                            let mut item = |ui: &mut egui::Ui, show: bool, on: bool, label: &str, a: Act| {
                                if show && ui.add_enabled(on, egui::Button::new(label)).clicked() {
                                    act = Some(a);
                                }
                            };
                            let file = !m.file.is_empty();
                            item(ui, true, file || !m.link.is_empty(), "Open", Act::Open(i));
                            item(ui, file, true, "Save to Downloads", Act::Save(i));
                            item(ui, !file, !m.link.is_empty(), "Copy link", Act::Copy(i));
                            item(ui, rights & EDIT != 0, !busy, "Edit…", Act::Edit(i));
                            item(ui, rights & ORDER != 0, fresh && i > 0, "Move left", Act::Move(i, i.saturating_sub(1)));
                            item(ui, rights & ORDER != 0, fresh && i + 1 < n, "Move right", Act::Move(i, i + 1));
                            if rights & DELETE != 0 && crate::kit::menu_danger(ui, "Delete…") {
                                act = Some(Act::Delete(i));
                            }
                        };
                        if !blocked {
                            rowmenu::key_opens(ui, &r);
                            r.context_menu(&mut menu);
                            // the keyboard's copy of the same menu, under the bookmark (a click must not open it)
                            egui::Popup::menu(&r).id(sidebar::menu_id(r.id)).open_memory(None).show(&mut menu);
                        }
                        let r = r.on_hover_ui(|ui| {
                            ui.label(&m.name);
                            ui.label(clean_to(target, 200));
                        });
                        if r.clicked() {
                            act = Some(Act::Open(i));
                        }
                    }
                    if rights & ADD != 0 {
                        let r = ui.menu_button("+", |ui| {
                            crate::kit::menu(ui);
                            for (label, file) in [("Add link bookmark…", false), ("Add file bookmark…", true)] {
                                if ui.add_enabled(!busy && n < MAX, egui::Button::new(label)).clicked() {
                                    act = Some(Act::Add(file));
                                }
                            }
                        })
                        .response
                        .on_hover_text("Add a bookmark");
                        crate::a11y::name(&r, "Add a bookmark");
                    }
                });
            });
        });
        let mark = |i: usize| self.bm.channels.get(&channel).and_then(|e| e.marks.get(i)).cloned();
        match act {
            None => {}
            Some(Act::Add(file)) => self.add_bookmark(ui.ctx(), file),
            Some(Act::Open(i)) => {
                if let Some(m) = mark(i) {
                    self.open_bookmark(ui.ctx(), &m);
                }
            }
            Some(Act::Save(i)) => {
                if let Some(m) = mark(i) {
                    self.file_action(&m.file, &m.file_name, false);
                }
            }
            Some(Act::Copy(i)) => {
                if let Some(m) = mark(i) {
                    ui.ctx().copy_text(m.link);
                }
            }
            Some(Act::Move(i, to)) => {
                if let Some(m) = mark(i) {
                    self.write_bookmarks(channel, Req::Move { id: m.id, to });
                }
            }
            Some(Act::Edit(i)) => {
                if let Some(m) = mark(i) {
                    let (name, link, emoji) = (m.name.clone(), m.link.clone(), m.emoji.clone());
                    self.bm.dlg = Some(Dlg { link, emoji, ..Dlg::new(channel, What::Edit(m, None), name) });
                }
            }
            Some(Act::Delete(i)) => {
                if let Some(m) = mark(i) {
                    self.bm.dlg = Some(Dlg::new(channel, What::Delete { id: m.id }, m.name));
                }
            }
        }
    }

    /// The `bookmarks` screenshot scene: a few bookmarks in the open channel, and the right to manage them. `edit` (`bookmarkedit`): the file
    /// bookmark is being edited, with another file chosen.
    #[cfg(any(test, feature = "demo"))]
    pub(crate) fn demo_bookmarks(&mut self, edit: bool) {
        let Some(channel) = self.current.clone() else { return };
        self.history.rights.insert(channel.clone(), (self.now, history::Rights { known: true, bm_public: ADD | EDIT | DELETE | ORDER, ..Default::default() }));
        let v = json!([
            {"id": "b1", "type": "link", "display_name": "Team handbook", "link_url": "https://example.com/handbook", "emoji": "book"},
            {"id": "b2", "type": "file", "display_name": "Release plan", "file_id": "f1", "file": {"name": "plan.pdf"}},
            {"id": "b3", "type": "link", "display_name": "Status page", "link_url": "https://status.example.com"},
        ]);
        self.bm.channels.entry(channel.clone()).or_default();
        let marks = parse(&v).unwrap_or_default();
        if edit {
            let m = marks[1].clone();
            let name = m.name.clone();
            self.bm.dlg = Some(Dlg { emoji: "rocket".into(), ..Dlg::new(channel.clone(), What::Edit(m, Some("plan-v2.pdf".into())), name) });
        }
        self.on_bookmarks(channel, Ans::Listed(Ok(marks)));
    }

    pub(crate) fn bookmark_dialog(&mut self, ui: &mut egui::Ui) {
        let Some(mut d) = self.bm.dlg.take() else { return };
        if self.current.as_ref() != Some(&d.channel) {
            return; // another channel is shown now
        }
        let delete = matches!(d.what, What::Delete { .. });
        let has_link = matches!(&d.what, What::AddLink) || matches!(&d.what, What::Edit(m, _) if !m.link.is_empty());
        let title = match d.what {
            What::AddLink => "Add link bookmark",
            What::AddFile(_) => "Add file bookmark",
            What::Edit(..) => "Edit bookmark",
            What::Delete { .. } => "Delete bookmark?",
        };
        let link = typed_link(&d.link);
        // a link without a name is called after its address
        let name = match d.name.trim() {
            "" if matches!(d.what, What::AddLink) => link.as_deref().unwrap_or("").chars().take(NAME_MAX).collect(),
            n => n.to_string(),
        };
        let busy = self.bm.channels.get(&d.channel).is_some_and(|e| e.busy);
        let ok = !busy && (delete || (!name.is_empty() && (!has_link || link.is_some())));
        let (mut go, mut cancel, mut pick_emoji, mut pick_file) = (false, false, false, false);
        let picking = self.picker.is_some(); // Esc then closes the picker only
        let out = dialog::Dialog::new("bookmark", title).keep_on_backdrop().actions().show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| {
                if delete {
                    ui.label(format!("“{}” will be removed from this channel for everyone.", d.name));
                    return;
                }
                if has_link {
                    let bad = if !d.link.trim().is_empty() && link.is_none() { "Enter a web address (http or https)." } else { "" };
                    let r = crate::kit::Field::new("Link", &mut d.link).max(LINK_MAX).hint("https://example.com").error(bad).show(ui);
                    go |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)); // before `focus_open`, which takes the focus back
                    crate::kit::focus_open(ui, &r, dlg.first_frame);
                }
                let r = crate::kit::Field::new("Name", &mut d.name).max(NAME_MAX).show(ui);
                go |= crate::kit::entered_keep(ui, &r);
                crate::kit::focus_open(ui, &r, dlg.first_frame && !has_link);
                ui.label(crate::kit::caption("Icon"));
                ui.horizontal(|ui| {
                    let label = match emoji::lookup(&d.emoji) {
                        Some(e) => format!("{}  Change emoji…", e.glyph),
                        None if d.emoji.is_empty() => "Choose an emoji…".into(),
                        None => format!(":{}:  Change emoji…", d.emoji),
                    };
                    pick_emoji = crate::kit::secondary(ui, &label, true);
                    if !d.emoji.is_empty() && crate::kit::secondary(ui, "No emoji", true) {
                        d.emoji.clear();
                    }
                });
                if let What::Edit(m, new) = &d.what && !m.file.is_empty() {
                    ui.label(crate::kit::caption("File"));
                    ui.horizontal(|ui| {
                        pick_file = crate::kit::secondary(ui, "Replace file…", !busy && self.attach.pickers == 0);
                        let shown = new.as_deref().map_or_else(|| m.file_name.clone(), upload_name);
                        ui.add(egui::Label::new(RichText::new(clean_to(&shown, 200)).color(pal().text)).truncate());
                    });
                    if new.is_some() {
                        ui.label(crate::kit::caption("Saving puts this file in place of the old one for everyone in the channel. The old one is deleted from the server."));
                    }
                }
                if !d.error.is_empty() {
                    crate::kit::banner(ui, crate::kit::Tone::Error, d.error);
                }
            });
            dlg.footer(ui, |ui| {
                go |= if delete { crate::kit::danger(ui, "Delete", ok) } else { crate::kit::primary(ui, "Save", ok) };
                cancel = crate::kit::secondary(ui, "Cancel", true);
            });
        });
        if pick_emoji {
            self.picker = Some((PickFor::Bookmark, String::new(), true));
        }
        if pick_file {
            self.attach.pickers += 1;
            attach::pick(ui.ctx(), &self.attach_tx, Dest::Bookmark(d.channel.clone()));
        }
        if go && ok && !picking {
            let emoji = d.emoji;
            let req = match d.what {
                What::AddLink => link.map(|link| Req::AddLink { name, link, emoji }),
                What::AddFile(path) => Some(Req::AddFile { name, path, emoji }),
                What::Edit(was, file) => {
                    let link = link.filter(|_| has_link && d.link != was.link);
                    let change = Change { name: (name != was.name).then_some(name), link, emoji: (emoji != was.emoji).then_some(emoji), file };
                    (change != Change::default()).then_some(Req::Edit { id: was.id, change })
                }
                What::Delete { id } => Some(Req::Delete { id }),
            };
            if let Some(req) = req {
                self.write_bookmarks(d.channel, req);
            }
        } else if !cancel && (!out.close || picking || pick_emoji) {
            self.bm.dlg = Some(d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(id: &str) -> Value {
        json!({"id": id, "type": "link", "display_name": id, "link_url": "https://example.com/"})
    }

    #[test]
    fn the_list_is_bounded_and_nothing_odd_opens() {
        let v = json!([
            {"id": "a", "type": "link", "display_name": "Docs\u{202e}", "link_url": "javascript:alert(1)", "emoji": "smile"},
            {"id": "b", "type": "file", "display_name": "x".repeat(100), "file_id": "f1", "file": {"name": "plan.pdf"}},
            {"id": "c", "type": "link", "delete_at": 5},
            {"id": "../d", "type": "link"}, 7,
        ]);
        let m = parse(&v).unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!((m[0].name.as_str(), m[0].link.as_str(), m[0].glyph.is_some()), ("Docs", "", true));
        assert_eq!((m[1].name.len(), m[1].file.as_str(), m[1].file_name.as_str(), m[1].link.as_str()), (NAME_MAX, "f1", "plan.pdf", ""));
        assert_eq!(parse(&json!((0..80).map(|i| mark(&format!("m{i}"))).collect::<Vec<_>>())).unwrap().len(), MAX);
        assert_eq!(parse(&json!([])), Some(vec![]));
        for unreadable in [Value::Null, json!({"message": "no"})] {
            assert_eq!(parse(&unreadable), None);
        }
    }

    #[test]
    fn a_change_sends_only_its_fields() {
        let ch = |name: Option<&str>, link: Option<&str>, emoji: Option<&str>| Change { name: name.map(Into::into), link: link.map(Into::into), emoji: emoji.map(Into::into), file: None };
        assert_eq!(patch(ch(Some("N"), None, None), None), json!({"display_name": "N"}));
        assert_eq!(patch(ch(None, Some("https://h"), None), None), json!({"link_url": "https://h", "image_url": ""}));
        assert_eq!(patch(ch(None, None, Some("")), Some("f2".into())), json!({"emoji": "", "file_id": "f2"}), "an empty name takes the emoji away");
        assert!(Req::Edit { id: "a".into(), change: Change { file: Some("x".into()), ..Default::default() } }.uploads());
        assert!(!Req::Edit { id: "a".into(), change: ch(Some("N"), None, None) }.uploads());
    }

    #[test]
    fn a_picked_file_replaces_the_one_of_the_bookmark_being_edited() {
        let mut app = app();
        let id = app.current.clone().unwrap();
        let m = parse(&json!([{"id": "b", "type": "file", "display_name": "Plan", "file_id": "f1", "file": {"name": "plan.pdf"}, "emoji": "book"}])).unwrap().remove(0);
        assert_eq!(m.emoji, "book");
        app.bm.dlg = Some(Dlg { emoji: m.emoji.clone(), ..Dlg::new(id.clone(), What::Edit(m, None), "Plan".into()) });
        let new = |app: &App| matches!(&app.bm.dlg, Some(Dlg { what: What::Edit(_, Some(p)), .. }) if p == std::path::Path::new("/x/new.pdf"));
        app.bookmark_file("another channel".into(), "/x/new.pdf".into());
        assert!(!new(&app));
        app.bookmark_file(id.clone(), "/x/new.pdf".into());
        assert!(new(&app));
        app.bookmark_emoji_picked("tada".into());
        app.bookmark_emoji_picked("no_such_emoji_here".into());
        let d = app.bm.dlg.as_ref().unwrap();
        assert!(d.emoji == "tada" && !d.error.is_empty(), "one that cannot be shown keeps the choice and says why");
        app.bm.dlg = None;
        app.bookmark_file(id, "/x/new.pdf".into());
        assert!(matches!(&app.bm.dlg, Some(Dlg { what: What::AddFile(_), .. })), "with no dialog it is a new bookmark");
    }

    #[test]
    fn a_typed_address_must_be_a_web_address() {
        assert_eq!(typed_link(" example.com/a ").as_deref(), Some("https://example.com/a"));
        assert_eq!(typed_link("http://h").as_deref(), Some("http://h"));
        for bad in ["", "ftp://h/x", "javascript://%0aalert(1)", "https://a@evil.example"] {
            assert_eq!(typed_link(bad), None, "{bad}");
        }
        assert_eq!(typed_link(&format!("https://h/{}", "a".repeat(LINK_MAX))), None);
    }

    fn app() -> App {
        let mut app = demo::app(&egui::Context::default(), "main");
        (app.me, *app.channels) = (Some(demo::me()), demo::channels());
        app.bm = Default::default();
        app.current = Some(app.channels[0].id.clone());
        app
    }

    #[test]
    fn one_list_request_at_a_time_and_a_change_meanwhile_asks_again() {
        let mut app = app();
        let id = app.current.clone().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        let sent = || rx.try_iter().count();
        app.load_bookmarks(&id);
        app.on_bookmarks_stale(&id);
        app.on_bookmarks_stale(&id);
        assert_eq!(sent(), 1);
        app.on_bookmarks(id.clone(), Ans::Listed(Ok(parse(&json!([mark("a")])).unwrap())));
        assert_eq!(sent(), 1, "the change that came meanwhile is read once");
        app.on_bookmarks(id.clone(), Ans::Listed(Ok(vec![])));
        app.load_bookmarks(&id);
        assert_eq!(sent(), 0, "what is kept is used");
        app.on_bookmarks_stale("elsewhere");
        app.bookmarks_resync();
        assert_eq!(sent(), 1);
        app.write_bookmarks(id.clone(), Req::Delete { id: "a".into() });
        app.write_bookmarks(id.clone(), Req::Delete { id: "a".into() });
        assert_eq!(sent(), 1, "one change at a time");
    }

    #[test]
    fn the_bar_and_its_dialog_draw_and_the_dialog_belongs_to_its_channel() {
        let mut app = app();
        let id = app.current.clone().unwrap();
        app.load_bookmarks(&id);
        app.on_bookmarks(id.clone(), Ans::Listed(Ok(parse(&json!([mark("handbook")])).unwrap())));
        let ctx = app.ctx.clone();
        let draw = |app: &mut App| {
            ctx.run_ui(Default::default(), |ui| {
                app.bookmarks_bar(ui);
                app.bookmark_dialog(ui);
            })
            .textures_delta
            .clear();
        };
        app.add_bookmark(&app.ctx.clone(), false);
        draw(&mut app);
        assert!(app.bm.modal() && app.any_modal());
        app.current = Some(app.channels[1].id.clone());
        draw(&mut app);
        assert!(!app.bm.modal(), "another channel: the dialog closes");
    }

    #[test]
    fn saving_while_busy_keeps_the_dialog_and_a_full_channel_takes_no_more() {
        let mut app = app();
        let id = app.current.clone().unwrap();
        app.channels[0].kind = "D".into();
        app.history.rights.insert(id.clone(), (0.0, history::Rights { known: true, ..Default::default() }));
        app.load_bookmarks(&id);
        app.on_bookmarks(id.clone(), Ans::Listed(Ok(vec![])));
        assert!(app.can_add_bookmark());
        app.write_bookmarks(id.clone(), Req::Delete { id: "a".into() });
        let ctx = app.ctx.clone();
        app.add_bookmark(&ctx, false);
        app.bm.dlg.as_mut().unwrap().link = "example.com".into();
        let enter = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        let mut release = enter.clone();
        if let egui::Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        let press = |app: &mut App| {
            for events in [vec![], vec![], vec![], vec![enter.clone()], vec![release.clone()]] {
                ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| app.bookmark_dialog(ui)).textures_delta.clear();
            }
        };
        press(&mut app);
        assert_eq!(app.bm.dlg.as_ref().map(|d| d.link.as_str()), Some("example.com"));
        app.bm.channels.get_mut(&id).unwrap().busy = false;
        app.bm.dlg = None;
        for _ in 0..3 {
            ctx.run_ui(Default::default(), |ui| app.bookmark_dialog(ui)).textures_delta.clear(); // closed: the next one opens afresh, with the focus
        }
        app.add_bookmark(&ctx, false);
        app.bm.dlg.as_mut().unwrap().link = "example.com".into();
        press(&mut app);
        assert!(app.bm.dlg.is_none(), "the same Enter saves once nothing is on its way");
        let full = (0..MAX).map(|i| mark(&format!("m{i}"))).collect::<Vec<_>>();
        app.on_bookmarks(id.clone(), Ans::Listed(Ok(parse(&json!(full)).unwrap())));
        assert!(!app.can_add_bookmark());
    }

    #[test]
    fn an_unlicensed_server_is_left_alone_and_rights_gate_the_actions() {
        let mut app = app();
        let id = app.current.clone().unwrap();
        app.channels[0].kind = "O".into();
        app.load_bookmarks(&id);
        app.on_bookmarks(id.clone(), Ans::Listed(Ok(vec![])));
        assert_eq!(app.bookmark_rights(), 0, "roles unknown");
        let r = history::Rights { known: true, bm_public: ADD | ORDER, ..Default::default() };
        app.history.rights.insert(id.clone(), (0.0, r));
        assert_eq!(app.bookmark_rights(), ADD | ORDER);
        app.channels[0].kind = "D".into();
        assert_eq!(app.bookmark_rights(), ADD | EDIT | DELETE | ORDER);
        app.history.rights.insert(id.clone(), (0.0, history::Rights { guest: true, ..r }));
        assert_eq!(app.bookmark_rights(), 0);
        app.on_bookmarks(id.clone(), Ans::Listed(Err("501 Not Implemented: license".into())));
        assert!(app.bm.off && app.bookmark_rights() == 0);
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        app.load_bookmarks("other");
        assert!(rx.try_recv().is_err());
    }
}
