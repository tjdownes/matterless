// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Pinned and saved messages (spec 025). The pure rules are at the top, with tests; the windows and handlers are `impl App` blocks (this
//! module is a child of the crate root, so it can reach `App`'s private fields).

use super::*;
use crate::{posts::thread_root, view_of};
use crate::savedlist::{self, Age, Filters, KEEP_MAX, PAGE, QUERY_CHARS, Sort};

/// The first line of a message for a list: at most 160 characters. Never markdown.
pub fn one_line(message: &str) -> String {
    crate::text::one_line(message, 160)
}

/// Set the pinned flag of one post. Returns whether the post is in the list.
fn apply_pinned(posts: &mut [Post], id: &str, pinned: bool) -> bool {
    posts.iter_mut().find(|p| p.id == id).map(|p| p.is_pinned = pinned).is_some()
}

/// Remember a save or unsave unless my own request for that post is the last word (`touched`), within `FLAGS_MAX`. Returns whether it changed.
fn merge_flags(flags: &mut HashSet<String>, touched: &HashSet<String>, ids: impl IntoIterator<Item = String>) -> bool {
    let before = flags.len();
    for id in ids {
        if flags.len() < FLAGS_MAX && !touched.contains(&id) {
            flags.insert(id);
        }
    }
    flags.len() != before
}

enum Load {
    Loading,
    Failed(String),
    Ready,
}

/// One cached filter answer: the inputs it was made for, the rows (indexes into `posts`) and what the pickers offer.
struct Cache {
    key: (Filters, u64, usize),
    rows: Vec<usize>,
    /// Posts that belong in the window at all (before the filters), for "12 of 47".
    total: usize,
    channels: Vec<(String, String)>,
    people: Vec<(String, String)>,
}

/// A list window (pinned messages of a channel, or my saved messages): the loaded posts, the filters and what the list remembers between frames.
pub struct ListDlg {
    /// The channel (pinned) or team (saved) the answer must be for.
    key: String,
    title: String,
    saved: bool,
    posts: Vec<Post>,
    load: Load,
    /// The next page to ask for, whether a request is in flight, whether the server has more, and the last paging problem.
    next_page: u32,
    asking: bool,
    /// A message was saved elsewhere while a request was in flight: the first page is read again after it.
    stale: bool,
    more: bool,
    note: String,
    f: Filters,
    /// Changes when `posts` does (a filter answer older than this is redone).
    rev: u64,
    cache: Option<Cache>,
    sel: Option<String>,
    scroll_to: bool,
    /// Measured row heights by post id (rows differ in height, and only the ones in view are drawn), for the width they were measured at.
    heights: HashMap<String, f32>,
    width: f32,
    offset: f32,
    view_h: f32,
    focus_search: bool,
    /// The message I just unsaved here, so one click brings it back.
    undo: Option<String>,
    /// The list (not the search box) has the keys: set by choosing or clicking a message.
    list_focus: bool,
    /// Tells this opening of the window from an earlier one (the scroll position is not carried over), and a filter change scrolls to the top.
    salt: u64,
    reset_scroll: bool,
}

impl ListDlg {
    fn new(key: String, title: String, saved: bool, salt: u64) -> Self {
        ListDlg { key, title, saved, posts: vec![], load: Load::Loading, next_page: 0, asking: true, stale: false, more: false, note: String::new(), f: Filters::default(), rev: 0, cache: None, sel: None, scroll_to: false, heights: HashMap::new(), width: 0.0, offset: 0.0, view_h: 0.0, focus_search: true, undo: None, list_focus: false, salt, reset_scroll: false }
    }
}

/// What the window asked for this frame.
enum Act {
    Jump(String),
    /// Open the thread of this post (its id, channel, root).
    Thread(String, String, String),
    Unsave(String),
    Undo,
    More,
    Retry,
}

#[derive(Default)]
struct Out {
    act: Option<Act>,
    actions: Vec<PostAction>,
    ask: Vec<String>,
    status: Option<&'static str>,
}

/// Row height before it has been measured, the gap between rows, and the width of the pickers' labels.
const EST_ROW: f32 = 130.0;

/// Everything about pinned and saved messages that lives for one session.
#[derive(Default)]
pub struct PinState {
    /// Ids of the posts I saved (at most `FLAGS_MAX`).
    pub flags: HashSet<String>,
    /// Posts saved or unsaved (here or elsewhere) since the ids were last asked for: a late copy of the server's list must not undo them.
    touched: HashSet<String>,
    flags_asked: bool,
    flags_loaded: bool,
    /// Requests in flight, "pin:<id>" and "save:<id>": a second click on the same message waits for the first answer.
    busy: HashSet<String>,
    pinned: Option<ListDlg>,
    pub(crate) saved: Option<ListDlg>,
    /// Changes when a saved mark does (the Saved window shows only posts that are still marked).
    rev: u64,
    /// Windows opened so far.
    opens: u64,
}

impl PinState {
    fn next_open(&mut self) -> u64 {
        self.opens += 1;
        self.opens
    }

    pub fn close_lists(&mut self) {
        self.pinned = None;
        self.saved = None;
    }

    /// A live edit: the open windows show the new text (and a post unpinned elsewhere leaves the Pinned window).
    pub fn live_edit(&mut self, p: &Post) {
        let locked = self.busy.contains(&format!("pin:{}", p.id));
        for d in [self.pinned.as_mut(), self.saved.as_mut()].into_iter().flatten() {
            let was_pinned = d.posts.iter().find(|x| x.id == p.id).is_some_and(|x| x.is_pinned);
            if apply_edit(&mut d.posts, p, locked) {
                if !d.saved && was_pinned && !p.is_pinned && !locked {
                    d.posts.retain(|x| x.id != p.id);
                }
                d.rev += 1;
                d.heights.remove(&p.id);
            }
        }
    }

    pub fn live_delete(&mut self, ids: &HashSet<String>) {
        for d in [self.pinned.as_mut(), self.saved.as_mut()].into_iter().flatten() {
            for id in ids {
                d.heights.remove(id);
            }
            if apply_delete(&mut d.posts, ids) {
                d.rev += 1;
            }
        }
    }
}

impl App {
    pub fn pins_modal(&self) -> bool {
        self.pins.pinned.is_some() || self.pins.saved.is_some()
    }

    /// Ask for my saved ids once per session (the sign-in does it; opening the saved window tries again after a failure).
    pub fn load_flags(&mut self) {
        if !self.pins.flags_loaded && !self.pins.flags_asked {
            self.pins.flags_asked = true;
            self.cmd(Cmd::Flags);
        }
    }

    /// The connection was down: read the saved ids again. The answer replaces them, except what changes from now on.
    pub fn flags_resync(&mut self) {
        let pins = &mut self.pins;
        if !pins.flags_asked {
            pins.touched.retain(|id| pins.busy.contains(&format!("save:{id}")));
            pins.flags_loaded = false;
            self.load_flags();
        }
    }

    /// A post was saved (`on`) or unsaved on another device; a click of mine that is still on its way has the last word. Returns whether the
    /// open Saved window lacks the post.
    pub fn on_flag_live(&mut self, id: &str, on: bool) -> bool {
        if safe_id(id).is_err() || self.pins.busy.contains(&format!("save:{id}")) {
            return false;
        }
        // capped both ways: a server that keeps inventing posts cannot grow these without end
        if self.pins.touched.len() < FLAGS_MAX {
            self.pins.touched.insert(id.to_string()); // a late copy of the list must not undo it
        }
        let changed = if on { self.pins.flags.len() < FLAGS_MAX && self.pins.flags.insert(id.to_string()) } else { self.pins.flags.remove(id) };
        if changed {
            self.list.heights.remove(id);
            self.pins.rev += 1;
        }
        changed && on && self.pins.saved.as_ref().is_some_and(|d| d.posts.iter().all(|p| p.id != id))
    }

    /// Read the first page of the open Saved window again and add what is new, one request at a time.
    /// shortcut: with more than one page, an old message saved elsewhere shows when the window is opened again.
    pub(crate) fn refresh_saved(&mut self) {
        let Some(d) = self.pins.saved.as_mut() else { return };
        d.stale = d.asking;
        if !d.asking && d.next_page > 0 {
            d.asking = true;
            let team = d.key.clone();
            self.cmd(Cmd::SavedList { team, page: 0 });
        }
    }

    fn set_pinned_everywhere(&mut self, id: &str, pinned: bool) {
        let in_channel = apply_pinned(&mut self.posts, id, pinned);
        let in_thread = self.thread.as_mut().is_some_and(|t| apply_pinned(&mut t.posts, id, pinned));
        if in_channel || in_thread {
            self.list.heights.remove(id);
        }
    }

    /// Whether a pin request for this post is in flight (its live echo must not undo the click).
    pub fn pin_busy(&self, id: &str) -> bool {
        self.pins.busy.contains(&format!("pin:{id}"))
    }

    /// Pin the message, or unpin it if it is pinned. Shown at once, undone if the server refuses.
    pub fn toggle_pin(&mut self, id: String) {
        let key = format!("pin:{id}");
        let Some(now) = self.posts.iter().chain(self.thread.iter().flat_map(|t| t.posts.iter())).find(|p| p.id == id).map(|p| p.is_pinned) else { return };
        if self.pins.busy.contains(&key) || safe_id(&id).is_err() {
            return;
        }
        self.pins.busy.insert(key);
        self.set_pinned_everywhere(&id, !now);
        self.cmd(Cmd::Pin { id, pin: !now });
    }

    pub fn on_pin_result(&mut self, id: String, pin: bool, error: Option<String>) {
        if !self.pins.busy.remove(&format!("pin:{id}")) {
            return; // not ours (a session that ended)
        }
        if let Some(e) = error {
            self.set_pinned_everywhere(&id, !pin);
            self.status = format!("Could not {} the message: {}", if pin { "pin" } else { "unpin" }, clean_to(&e, 200));
        }
    }

    /// Save the message for myself, or take it back. Shown at once, undone if the server refuses.
    pub fn toggle_save(&mut self, id: String) {
        let on = !self.pins.flags.contains(&id);
        self.save_to(id, on);
    }

    /// Make the message saved (`on`) or not. Returns whether a request was sent: false when it already is so, or a request for it is in flight.
    fn save_to(&mut self, id: String, on: bool) -> bool {
        let key = format!("save:{id}");
        let me = self.my_id().to_string();
        if me.is_empty() || self.pins.busy.contains(&key) || safe_id(&id).is_err() || self.pins.flags.contains(&id) == on {
            return false;
        }
        self.pins.busy.insert(key);
        self.pins.touched.insert(id.clone());
        if on {
            self.pins.flags.insert(id.clone());
        } else {
            self.pins.flags.remove(&id);
        }
        self.list.heights.remove(&id);
        self.pins.rev += 1;
        self.cmd(Cmd::Flag { me, id, on });
        true
    }

    pub fn on_flag_result(&mut self, id: String, on: bool, error: Option<String>) {
        if !self.pins.busy.remove(&format!("save:{id}")) {
            return;
        }
        self.list.heights.remove(&id);
        self.pins.rev += 1;
        if let Some(e) = error {
            if on {
                self.pins.flags.remove(&id);
            } else {
                self.pins.flags.insert(id);
            }
            self.status = format!("Could not {} the message: {}", if on { "save" } else { "unsave" }, clean_to(&e, 200));
        }
    }

    pub fn on_flags(&mut self, result: Result<Vec<String>, String>) {
        if !std::mem::take(&mut self.pins.flags_asked) {
            return; // an answer for a session that ended
        }
        if let Ok(ids) = result {
            self.pins.flags_loaded = true;
            let mut flags: HashSet<String> = self.pins.flags.intersection(&self.pins.touched).cloned().collect();
            merge_flags(&mut flags, &self.pins.touched, ids);
            if flags != self.pins.flags {
                self.pins.flags = flags;
                self.pins.rev += 1;
                self.list.heights.clear(); // markers may have changed
            }
        }
    }

    /// The pinned messages of the current channel (button in the channel's top bar).
    pub fn open_pinned(&mut self) {
        let Some(channel) = self.current.clone() else { return };
        let title = self.channels.iter().find(|c| c.id == channel).map_or_else(|| "this channel".to_string(), |c| clean_name(&self.label(c)));
        self.pins.pinned = Some(ListDlg::new(channel.clone(), format!("Pinned in {title}"), false, self.pins.next_open()));
        self.cmd(Cmd::PinnedList(channel));
    }

    /// My saved messages (sidebar button, Ctrl/Cmd+Shift+S).
    pub fn open_saved(&mut self) {
        let Some(team) = self.team_id().map(str::to_string) else { return };
        self.pins.saved = Some(ListDlg::new(team.clone(), "Saved messages".into(), true, self.pins.next_open()));
        self.load_flags();
        self.cmd(Cmd::SavedList { team, page: 0 });
    }

    /// Ask again for the first page (after a failure), or for the next one.
    fn ask_more(&mut self, saved: bool) {
        let Some(d) = (if saved { self.pins.saved.as_mut() } else { self.pins.pinned.as_mut() }) else { return };
        if d.asking {
            return;
        }
        d.asking = true;
        d.note.clear();
        if matches!(d.load, Load::Failed(_)) {
            d.load = Load::Loading;
        }
        let (key, page) = (d.key.clone(), d.next_page);
        self.cmd(if saved { Cmd::SavedList { team: key, page } } else { Cmd::PinnedList(key) });
    }

    pub fn on_pinned_list(&mut self, channel: String, result: Result<Vec<Post>, String>) {
        let Some(d) = self.pins.pinned.as_mut().filter(|d| d.key == channel && d.asking) else { return };
        d.asking = false;
        match result {
            Ok(posts) => {
                savedlist::append(&mut d.posts, posts);
                d.load = Load::Ready;
                d.rev += 1;
            }
            Err(e) => d.load = Load::Failed(clean_to(&e, 200)),
        }
    }

    pub fn on_saved_list(&mut self, team: String, page: u32, result: Result<Vec<Post>, String>) {
        let Some(d) = self.pins.saved.as_mut().filter(|d| d.key == team && d.asking && (d.next_page == page || page == 0)) else { return };
        d.asking = false;
        let again = page < d.next_page; // `refresh_saved`: paging stays where it is
        match result {
            Err(_) if again => {}
            Ok(posts) => {
                let (full, before) = (posts.len() >= PAGE, d.posts.len());
                let added = savedlist::append(&mut d.posts, posts);
                // so the markers agree with this list
                merge_flags(&mut self.pins.flags, &self.pins.touched, d.posts[before..].iter().map(|p| p.id.clone()));
                if !again {
                    d.next_page += 1;
                    d.more = full && added > 0 && d.posts.len() < KEEP_MAX;
                }
                d.load = Load::Ready;
                d.rev += 1;
            }
            Err(e) if page == 0 => d.load = Load::Failed(clean_to(&e, 200)),
            Err(e) => d.note = format!("Could not load more: {}", clean_to(&e, 200)),
        }
        if d.stale {
            self.refresh_saved();
        }
    }

    /// Bring the filtered rows up to date. Redone only when the filters, the posts, the saved marks or the known names changed.
    fn refresh(&self, d: &mut ListDlg) {
        let key = (d.f.clone(), d.rev.wrapping_add(self.pins.rev), self.names.len());
        if d.cache.as_ref().is_some_and(|c| c.key == key) {
            return;
        }
        d.reset_scroll |= d.cache.as_ref().is_some_and(|c| c.key.0 != key.0);
        let chans: HashMap<&str, String> = self.channels.iter().map(|c| (c.id.as_str(), clean_name(&self.label(c)))).collect();
        let author = |p: &Post| self.names.get(&p.user_id).map(|n| clean_name(n)).unwrap_or_default();
        let channel = |p: &Post| chans.get(p.channel_id.as_str()).cloned().unwrap_or_default();
        let (saved, flags) = (d.saved, &self.pins.flags);
        let keep = |p: &Post| !saved || flags.contains(&p.id);
        let rows = savedlist::select(&d.posts, &d.f, jiff::Timestamp::now().as_millisecond(), |p| (author(p), channel(p)), keep);
        let mut channels = std::collections::BTreeMap::new();
        let mut people = std::collections::BTreeMap::new();
        let mut total = 0;
        for p in d.posts.iter().filter(|p| keep(p)) {
            total += 1;
            if channels.len() < 100 {
                channels.entry((channel(p).to_lowercase(), p.channel_id.clone())).or_insert_with(|| channel(p));
            }
            if people.len() < 100 && self.names.contains_key(&p.user_id) {
                people.entry((author(p).to_lowercase(), p.user_id.clone())).or_insert_with(|| author(p));
            }
        }
        let list = |m: std::collections::BTreeMap<(String, String), String>, other: &str| m.into_iter().map(|((_, id), l)| (id, if l.is_empty() { other.to_string() } else { l })).collect();
        d.cache = Some(Cache { key, rows, total, channels: list(channels, "another channel"), people: list(people, "someone") });
    }

    /// The view the messages are drawn with (the same as the main list, without in-place video and with the keys left to the window).
    fn list_view(&self) -> PostView<'_> {
        PostView { lean: true, ..view_of!(self, false, false, None) }
    }

    /// Draw the pinned and saved windows. Returns the picture and the video a click asked to open (the caller shows them above this window).
    pub fn pins_ui(&mut self, ui: &mut egui::Ui) -> (Option<FileInfo>, Option<FileInfo>) {
        let mut media = (None, None);
        // the keys belong to this window only while nothing that is drawn above it is open
        let top = !(self.windows_over_lists() || self.media.yt.is_some() || self.switcher.is_some() || self.find.open.is_some());
        let both = self.pins.pinned.is_some() && self.pins.saved.is_some();
        for saved in [false, true] {
            let Some(mut d) = (if saved { self.pins.saved.take() } else { self.pins.pinned.take() }) else { continue };
            self.refresh(&mut d);
            if d.undo.as_ref().is_some_and(|id| self.pins.flags.contains(id)) {
                d.undo = None; // saved again (here, elsewhere, or the unsave was refused)
            }
            let mut out = Out::default();
            let title = d.title.clone();
            let (closed, _) = settings::shell_sized(ui, if saved { "saved-list" } else { "pinned-list" }, &title, crate::dialog::Size::Xl, |ui, _| self.panel(ui, &mut d, top && !(both && !saved), &mut out));
            for id in std::mem::take(&mut out.ask) {
                self.lookup(&id);
            }
            if let Some(s) = out.status {
                self.notice(s);
            }
            let mut keep_open = !closed;
            let act = out.act.take();
            for a in out.actions {
                if a.image.is_some() || a.video.is_some() {
                    media = (a.image, a.video);
                }
                if let Some((id, name, open)) = a.file {
                    self.file_action(&id, &name, open);
                }
                if let Some((id, name)) = a.save_as {
                    self.save_as(&id, &name);
                }
                if let Some(id) = a.link {
                    self.copy_public_link(&id);
                }
                if let Some(id) = a.save {
                    let was = self.pins.flags.contains(&id);
                    if self.save_to(id.clone(), !was) && saved && was {
                        d.undo = Some(id);
                    }
                }
                if let Some(id) = a.profile {
                    self.open_profile(id);
                }
            }
            match act {
                Some(Act::Jump(id)) => {
                    keep_open = false;
                    self.jump_to(id);
                }
                Some(Act::Thread(post, channel, root)) => {
                    keep_open = false;
                    if self.current.as_deref() == Some(channel.as_str()) {
                        self.open_thread(root);
                    } else {
                        self.jump_to(post); // another channel: show the message there
                    }
                }
                Some(Act::Unsave(id)) => {
                    if self.save_to(id.clone(), false) {
                        d.undo = Some(id);
                    }
                }
                Some(Act::Undo) => {
                    // kept while the request for this message is still in flight, so the click is not lost
                    if let Some(id) = d.undo.clone()
                        && (self.pins.flags.contains(&id) || self.save_to(id, true))
                    {
                        d.undo = None;
                    }
                }
                Some(Act::More | Act::Retry) if keep_open => {
                    let slot = if saved { &mut self.pins.saved } else { &mut self.pins.pinned };
                    *slot = Some(d);
                    self.ask_more(saved);
                    continue;
                }
                Some(Act::More | Act::Retry) => {}
                None => {}
            }
            if keep_open {
                if saved { self.pins.saved = Some(d) } else { self.pins.pinned = Some(d) }
            }
        }
        media
    }

    /// The inside of one window: search and filters on top, the messages, then the hints and paging.
    fn panel(&self, ui: &mut egui::Ui, d: &mut ListDlg, top: bool, out: &mut Out) {
        let search_id = ui.make_persistent_id("list-search");
        let focused = ui.memory(|m| m.focused());
        let nothing_focused = focused.is_none();
        let keys_free = top && (nothing_focused || focused == Some(search_id));
        let cmd_f = top && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F));
        let Some(cache) = d.cache.take() else { return };
        let rows = cache.rows.clone();
        let ready = matches!(d.load, Load::Ready);
        // keys: Up and Down choose, Enter jumps, Delete takes a message out of Saved
        if ready && keys_free && !rows.is_empty() {
            let (dn, up, go, del) = ui.input_mut(|i| (i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown), i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp), i.consume_key(egui::Modifiers::NONE, egui::Key::Enter), nothing_focused && d.list_focus && i.consume_key(egui::Modifiers::NONE, egui::Key::Delete)));
            let pos = d.sel.as_ref().and_then(|s| rows.iter().position(|&i| d.posts[i].id == *s));
            let step = dn as i32 - up as i32;
            if step != 0 {
                let to = pos.map_or(0, |p| (p as i32 + step).clamp(0, rows.len() as i32 - 1) as usize);
                if pos != Some(to) {
                    d.sel = Some(d.posts[rows[to]].id.clone());
                    d.scroll_to = true;
                    d.list_focus = true;
                }
            }
            if let Some(id) = pos.map(|p| d.posts[rows[p]].id.clone()) {
                if go {
                    out.act = Some(Act::Jump(id));
                } else if del && d.saved {
                    out.act = Some(Act::Unsave(id));
                }
            }
        }
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                let more = if d.more { "+" } else { "" };
                let count = format!("{} of {}{more}", rows.len(), cache.total);
                let w = (ui.available_width() - 110.0).max(120.0);
                let r = ui.add(egui::TextEdit::singleline(&mut d.f.query).id(search_id).hint_text("Search text, people, channels, file names").char_limit(QUERY_CHARS).desired_width(w));
                crate::a11y::name(&r, "Search text, people, channels, file names");
                if std::mem::take(&mut d.focus_search) || cmd_f {
                    r.request_focus();
                }
                if r.has_focus() {
                    d.list_focus = false;
                }
                ui.label(RichText::new(count).color(pal().faint));
            });
            ui.horizontal_wrapped(|ui| {
                let pick = |ui: &mut egui::Ui, name: &str, any: &str, cur: &mut String, opts: &[(String, String)]| {
                    let shown = opts.iter().find(|o| o.0 == *cur).map_or(any, |o| o.1.as_str());
                    let r = egui::ComboBox::from_id_salt(name).selected_text(format!("{name}: {}", clean_to(shown, 24))).show_ui(ui, |ui| {
                        ui.selectable_value(cur, String::new(), any);
                        for (id, label) in opts {
                            ui.selectable_value(cur, id.clone(), clean_to(label, 40));
                        }
                    });
                    crate::a11y::name(&r.response, name);
                };
                if d.saved {
                    pick(ui, "Channel", "Any channel", &mut d.f.channel, &cache.channels);
                }
                pick(ui, "From", "Anyone", &mut d.f.author, &cache.people);
                for (name, flag) in [("Files", &mut d.f.file), ("Pictures", &mut d.f.image), ("Videos", &mut d.f.video), ("Links", &mut d.f.link)] {
                    if ui.selectable_label(*flag, name).on_hover_text(format!("Only messages with {}", name.to_lowercase())).clicked() {
                        *flag = !*flag;
                    }
                }
                let date = egui::ComboBox::from_id_salt("Date").selected_text(Age::ALL.iter().find(|a| a.0 == d.f.age).map_or("", |a| a.1)).show_ui(ui, |ui| {
                    for (age, name) in Age::ALL {
                        ui.selectable_value(&mut d.f.age, age, name);
                    }
                });
                crate::a11y::name(&date.response, "Date");
                let sort = egui::ComboBox::from_id_salt("Sort").selected_text(if d.f.sort == Sort::Newest { "Newest first" } else { "Oldest first" }).show_ui(ui, |ui| {
                    ui.selectable_value(&mut d.f.sort, Sort::Newest, "Newest first");
                    ui.selectable_value(&mut d.f.sort, Sort::Oldest, "Oldest first");
                });
                crate::a11y::name(&sort.response, "Order");
                if d.f.active() && ui.button("Clear filters").clicked() {
                    d.f.clear();
                }
            });
            ui.separator();
            let list_h = (ui.available_height() - 26.0).max(60.0);
            match &d.load {
                Load::Loading => {
                    ui.label(RichText::new("Loading…").color(pal().faint));
                }
                Load::Failed(e) => {
                    ui.label(RichText::new(format!("Could not load the list: {e}")).color(pal().error_soft));
                    if ui.button("Try again").clicked() {
                        out.act = Some(Act::Retry);
                    }
                }
                Load::Ready if cache.total == 0 && d.more => {
                    ui.label(RichText::new("No saved messages loaded yet. Use Load more below.").color(pal().faint));
                }
                Load::Ready if cache.total == 0 => {
                    ui.label(RichText::new(if d.saved { "No saved messages. Hover a message and click Save." } else { "No pinned messages in this channel." }).color(pal().faint));
                }
                Load::Ready if rows.is_empty() => {
                    let q = d.f.query.trim();
                    ui.label(RichText::new(if q.is_empty() { "No messages match these filters.".to_string() } else { format!("No matches for \u{201c}{}\u{201d}.", clean_to(q, 60)) }).color(pal().faint));
                    if d.more {
                        ui.label(RichText::new("Only the messages loaded so far are searched. Use Load more below.").size(12.0).color(pal().faint));
                    }
                    if ui.button("Clear filters").clicked() {
                        d.f.clear();
                    }
                }
                Load::Ready => self.list(ui, list_h, d, &rows, out),
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let hint = if d.saved { "Up/Down choose, Enter jump, Delete unsave, Cmd+F search, Esc close" } else { "Up/Down choose, Enter jump, Cmd+F search, Esc close" };
                ui.label(RichText::new(hint).size(12.0).color(pal().faint));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if d.more && ui.add_enabled(!d.asking, egui::Button::new("Load more")).clicked() {
                        out.act = Some(Act::More);
                    }
                    if d.posts.len() >= KEEP_MAX {
                        ui.label(RichText::new(format!("Newest {KEEP_MAX} only")).size(12.0).color(pal().faint));
                    }
                    if !d.note.is_empty() {
                        ui.label(RichText::new(&d.note).size(12.0).color(pal().error_soft));
                    }
                    if d.undo.is_some() && ui.button("Unsaved. Undo").clicked() {
                        out.act = Some(Act::Undo);
                    }
                });
            });
        });
        d.cache = Some(cache);
    }

    /// The scrolling list. Rows have different heights, so each one's height is remembered once drawn (a guess until then) and only the
    /// rows in view are drawn: the cost of a frame does not grow with the number of saved messages.
    fn list(&self, ui: &mut egui::Ui, height: f32, d: &mut ListDlg, rows: &[usize], out: &mut Out) {
        let width = ui.available_width();
        if (d.width - width).abs() > 1.0 {
            d.heights.clear();
            d.width = width;
        }
        let mut tops = Vec::with_capacity(rows.len() + 1);
        let mut y = 0.0;
        for &i in rows {
            tops.push(y);
            y += d.heights.get(&d.posts[i].id).copied().unwrap_or(EST_ROW);
        }
        tops.push(y);
        let mut area = egui::ScrollArea::vertical().id_salt(("list-scroll", d.salt)).auto_shrink([false, false]).max_height(height);
        if std::mem::take(&mut d.reset_scroll) {
            area = area.vertical_scroll_offset(0.0);
            d.offset = 0.0;
        } else if std::mem::take(&mut d.scroll_to)
            && let Some(at) = d.sel.as_ref().and_then(|s| rows.iter().position(|&i| d.posts[i].id == *s))
        {
            let (top, bottom) = (tops[at], tops[at + 1]);
            if top < d.offset {
                area = area.vertical_scroll_offset(top);
            } else if bottom > d.offset + d.view_h {
                area = area.vertical_scroll_offset((bottom - d.view_h).max(0.0));
            }
        }
        let view = self.list_view();
        let res = area.show_viewport(ui, |ui, vp| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let first = tops.partition_point(|&t| t <= vp.min.y).saturating_sub(1);
            let end = tops.partition_point(|&t| t < vp.max.y).clamp(first, rows.len());
            ui.add_space(tops[first.min(rows.len())]);
            for &i in &rows[first..end] {
                let p = &d.posts[i];
                let selected = d.sel.as_deref() == Some(p.id.as_str());
                let y0 = ui.cursor().top();
                let rect = self.post_row(ui, p, &view, selected, d.saved, out);
                if ui.input(|i| i.pointer.primary_clicked()) && ui.rect_contains_pointer(rect) {
                    d.sel = Some(p.id.clone());
                    d.list_focus = true;
                }
                let h = ui.cursor().top() - y0;
                match d.heights.get_mut(&p.id) {
                    Some(old) => *old = h,
                    None => {
                        d.heights.insert(p.id.clone(), h);
                    }
                }
            }
            crate::a11y::reveal(ui);
            ui.add_space((tops[rows.len()] - tops[end]).max(0.0));
        });
        d.offset = res.state.clamped_offset().y;
        d.view_h = res.inner_rect.height();
        if d.heights.len() > 4 * KEEP_MAX {
            d.heights.clear(); // only ever holds posts that were drawn; this just bounds a long session
        }
    }

    /// One message with where it is from and what can be done with it. Returns its rectangle.
    fn post_row(&self, ui: &mut egui::Ui, p: &Post, view: &PostView, selected: bool, saved: bool, out: &mut Out) -> egui::Rect {
        let (fill, stroke) = if selected { (pal().raised, Stroke::new(1.5, pal().accent)) } else { (pal().panel, Stroke::new(1.0, pal().border)) };
        let r = egui::Frame::new().fill(fill).stroke(stroke).corner_radius(8).inner_margin(Margin::same(8)).outer_margin(Margin::symmetric(0, 3)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let chan = self.channels.iter().find(|c| c.id == p.channel_id).map_or_else(|| "another channel".to_string(), |c| clean_name(&self.label(c)));
            let time = when(p.create_at).map(|d| settings::format_date_time(&d, self.settings.is_12h(&self.lang), true)).unwrap_or_default();
            ui.label(RichText::new(format!("{chan}  ·  {time}")).size(11.5).color(pal().faint));
            let mut a = ui.push_id(("list-post", &p.id), |ui| draw_post(ui, p, false, view, &mut out.ask, true)).inner;
            if let Some(root) = a.thread.take() {
                out.act = Some(Act::Thread(p.id.clone(), p.channel_id.clone(), root)); // this message's own thread
            }
            out.actions.push(a);
            ui.horizontal(|ui| {
                let link = |ui: &mut egui::Ui, text: &str, tip: &str| {
                    let r = ui.add(egui::Button::new(RichText::new(text).size(12.0).color(pal().accent)).frame(false)).on_hover_text(tip);
                    crate::a11y::name_with(&r, || format!("{text}, {chan}, {time}")); // (every row has the same words)
                    crate::kit::focus_ring(ui, &r);
                    r.clicked()
                };
                if link(ui, "Jump to message", "Show it in its channel") {
                    out.act = Some(Act::Jump(p.id.clone()));
                }
                if (p.reply_count > 0 || !p.root_id.is_empty()) && link(ui, "Open thread", "Open its thread") {
                    out.act = Some(Act::Thread(p.id.clone(), p.channel_id.clone(), thread_root(p).to_string()));
                }
                if let Some(url) = view.permalink.and_then(|(server, team)| permalink::link(server, team, &p.id))
                    && link(ui, "Copy link", "Copy the link to this message")
                {
                    ui.ctx().copy_text(url);
                    out.status = Some("Link copied.");
                }
                if saved && link(ui, "Unsave", "Take it out of your saved messages") {
                    out.act = Some(Act::Unsave(p.id.clone()));
                }
            });
        });
        r.response.rect
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(id: &str) -> Post {
        serde_json::from_value(serde_json::json!({"id": id, "user_id": "u", "channel_id": "c", "message": id})).unwrap()
    }

    #[test]
    fn list_text_is_one_clean_capped_line() {
        assert_eq!(one_line("  hello\n\n  **world**\t!  "), "hello **world** !");
        assert_eq!(one_line("a\u{202E}b\u{0}c"), "abc");
        let long = one_line(&"word ".repeat(500));
        assert!(long.chars().count() <= 161 && long.ends_with('…'));
        assert_eq!(one_line(""), "");
    }

    #[test]
    fn pinned_flag_is_set_where_the_post_is() {
        let mut posts = vec![post("a"), post("b")];
        assert!(apply_pinned(&mut posts, "b", true));
        assert_eq!((posts[0].is_pinned, posts[1].is_pinned), (false, true));
        assert!(apply_pinned(&mut posts, "b", true)); // twice: same result
        assert!(!apply_pinned(&mut posts, "zzz", true));
        assert!(apply_pinned(&mut posts, "b", false));
        assert!(!posts[1].is_pinned);
    }

    #[test]
    fn saved_ids_merge_without_undoing_my_own_clicks_and_stay_bounded() {
        let mut flags: HashSet<String> = ["a".to_string()].into();
        let touched: HashSet<String> = ["b".to_string()].into();
        assert!(merge_flags(&mut flags, &touched, ["a".to_string(), "b".to_string(), "c".to_string()]));
        let mut got: Vec<_> = flags.iter().cloned().collect();
        got.sort();
        assert_eq!(got, ["a", "c"]); // "b" was unsaved by me meanwhile: the older list does not bring it back
        assert!(!merge_flags(&mut flags, &touched, ["a".to_string()]));
        let mut many = HashSet::new();
        merge_flags(&mut many, &HashSet::new(), (0..FLAGS_MAX + 50).map(|i| format!("p{i}")));
        assert_eq!(many.len(), FLAGS_MAX);
    }

    #[test]
    fn a_save_on_another_device_shows_here_and_my_own_click_wins() {
        let mut app = crate::demo::app(&egui::Context::default(), "main");
        app.teams = crate::demo::teams();
        app.me = Some(serde_json::from_value(serde_json::json!({"id": "me", "username": "me"})).unwrap());
        app.pins = PinState::default();
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        let pref = |id: &str, v: &str| vec![serde_json::json!({"category": "flagged_post", "name": id, "value": v})];
        app.load_flags();
        app.on_prefs_live(pref("a", "true"), false);
        app.on_prefs_live(pref("../x", "true"), false);
        app.on_prefs_live(pref("b", "true"), true);
        app.on_flags(Ok(vec!["b".into(), "c".into()])); // asked before the two events
        let has = |app: &App, ids: &[&str]| app.pins.flags == ids.iter().map(|s| s.to_string()).collect::<HashSet<_>>();
        assert!(has(&app, &["a", "c"]));
        app.toggle_save("c".into());
        app.on_prefs_live(pref("c", "true"), false); // an older echo: my unsave is still on its way
        assert!(has(&app, &["a"]));
        app.on_flag_result("c".into(), false, None);
        // after a dropped connection the server's list replaces mine, also what I changed before the drop
        app.flags_resync();
        app.on_prefs_live(pref("d", "true"), false);
        app.on_flags(Ok(vec!["c".into()]));
        assert!(has(&app, &["c", "d"]));
        for i in 0..FLAGS_MAX + 9 {
            app.on_flag_live(&format!("p{i}"), true);
        }
        assert!(app.pins.flags.len() == FLAGS_MAX && app.pins.touched.len() == FLAGS_MAX);
        drop(rx);
    }

    #[test]
    fn the_open_saved_window_gets_a_message_saved_elsewhere() {
        let mut app = crate::demo::app(&egui::Context::default(), "main");
        app.teams = crate::demo::teams();
        app.pins = PinState::default();
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        app.open_saved();
        let team = app.team_id().unwrap().to_string();
        let asked = || rx.try_iter().filter(|c| matches!(c, Cmd::SavedList { page: 0, .. })).count();
        assert_eq!(asked(), 1);
        let pref = |id: &str| vec![serde_json::json!({"category": "flagged_post", "name": id, "value": "true"})];
        app.on_prefs_live(pref("b"), false);
        assert_eq!(asked(), 0, "one request at a time");
        app.on_saved_list(team.clone(), 0, Ok(vec![post("a")]));
        assert_eq!(asked(), 1);
        app.on_saved_list(team.clone(), 0, Ok(vec![post("b"), post("a")]));
        app.on_prefs_live(pref("a"), false);
        assert_eq!(asked(), 0, "already there");
        app.on_prefs_live(pref("c"), false);
        assert_eq!(asked(), 1);
        app.on_saved_list(team, 0, Err("offline".into()));
        let d = app.pins.saved.as_ref().unwrap();
        assert!(d.posts.len() == 2 && d.next_page == 1 && !d.asking && matches!(d.load, Load::Ready), "a failed refresh changes nothing");
    }

    #[test]
    fn a_pin_arrives_as_an_edit_of_the_same_text_and_is_not_an_edit() {
        let mut posts = vec![post("a")];
        let mut ev = post("a");
        ev.is_pinned = true;
        ev.edit_at = 777; // even if a server stamped it
        assert!(apply_edit(&mut posts, &ev, false));
        assert_eq!((posts[0].is_pinned, posts[0].edit_at), (true, 0));
        // while my own pin request is in flight the live echo changes nothing
        let mut unpinned = post("a");
        unpinned.edit_at = 5;
        assert!(apply_edit(&mut posts, &unpinned, true));
        assert_eq!((posts[0].is_pinned, posts[0].edit_at), (true, 0));
        // a real edit still takes the new text and time (and the pin state that came with it)
        let mut real = post("a");
        real.message = "new".into();
        real.edit_at = 9;
        real.is_pinned = true;
        assert!(apply_edit(&mut posts, &real, false));
        assert_eq!((posts[0].message.as_str(), posts[0].edit_at, posts[0].is_pinned), ("new", 9, true));
        // a late copy without an edit time does not clear "(edited)"
        let mut late = post("a");
        late.message = "new".into();
        late.is_pinned = true;
        assert!(apply_edit(&mut posts, &late, false));
        assert_eq!(posts[0].edit_at, 9);
    }
}
