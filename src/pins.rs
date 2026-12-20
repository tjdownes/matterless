// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Pinned and saved messages (spec 025). The pure rules are at the top, with tests; the windows and handlers are `impl App` blocks (this
//! module is a child of the crate root, so it can reach `App`'s private fields).

use super::*;

/// The first line of a message for a list: at most 400 characters read, whitespace collapsed, cleaned, 160 characters shown. Never markdown.
pub fn one_line(message: &str) -> String {
    clean_to(&message.chars().take(400).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" "), 160)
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

/// A list window (pinned messages of a channel, or my saved messages).
pub struct ListDlg {
    /// The channel (pinned) or team (saved) the answer must be for.
    key: String,
    title: String,
    rows: Option<Result<Vec<SearchRow>, String>>,
}

/// Everything about pinned and saved messages that lives for one session.
#[derive(Default)]
pub struct PinState {
    /// Ids of the posts I saved (at most `FLAGS_MAX`).
    pub flags: HashSet<String>,
    /// Posts I saved or unsaved myself this session: a late copy of the server's list must not undo them.
    touched: HashSet<String>,
    flags_asked: bool,
    flags_loaded: bool,
    /// Requests in flight, "pin:<id>" and "save:<id>": a second click on the same message waits for the first answer.
    busy: HashSet<String>,
    pinned: Option<ListDlg>,
    pub(crate) saved: Option<ListDlg>,
}

impl PinState {
    pub fn close_lists(&mut self) {
        self.pinned = None;
        self.saved = None;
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

    fn set_pinned_everywhere(&mut self, id: &str, pinned: bool) {
        let in_channel = apply_pinned(&mut self.posts, id, pinned);
        let in_thread = self.thread.as_mut().is_some_and(|t| apply_pinned(&mut t.posts, id, pinned));
        if in_channel || in_thread {
            self.row_heights.remove(id);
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
        let key = format!("save:{id}");
        let me = self.my_id().to_string();
        if me.is_empty() || self.pins.busy.contains(&key) || safe_id(&id).is_err() {
            return;
        }
        let on = !self.pins.flags.contains(&id);
        self.pins.busy.insert(key);
        self.pins.touched.insert(id.clone());
        if on {
            self.pins.flags.insert(id.clone());
        } else {
            self.pins.flags.remove(&id);
        }
        self.row_heights.remove(&id);
        self.cmd(Cmd::Flag { me, id, on });
    }

    pub fn on_flag_result(&mut self, id: String, on: bool, error: Option<String>) {
        if !self.pins.busy.remove(&format!("save:{id}")) {
            return;
        }
        self.row_heights.remove(&id);
        match error {
            Some(e) => {
                if on {
                    self.pins.flags.remove(&id);
                } else {
                    self.pins.flags.insert(id);
                }
                self.status = format!("Could not {} the message: {}", if on { "save" } else { "unsave" }, clean_to(&e, 200));
            }
            None if !on => {
                if let Some(Ok(rows)) = self.pins.saved.as_mut().and_then(|d| d.rows.as_mut()) {
                    rows.retain(|r| r.post_id != id); // gone from the open list too
                }
            }
            None => {}
        }
    }

    pub fn on_flags(&mut self, result: Result<Vec<String>, String>) {
        if !std::mem::take(&mut self.pins.flags_asked) {
            return; // an answer for a session that ended
        }
        if let Ok(ids) = result {
            self.pins.flags_loaded = true;
            merge_flags(&mut self.pins.flags, &self.pins.touched, ids);
            self.row_heights.clear(); // markers may have appeared
        }
    }

    /// A list row from a post, prepared once when the answer arrives.
    fn list_row(&self, p: Post) -> SearchRow {
        SearchRow {
            channel: self.channels.iter().find(|c| c.id == p.channel_id).map(|c| clean_name(&self.label(c))),
            when: when(p.create_at).map(|d| crate::settings::format_date_time(&d, self.settings.is_12h(&self.lang), true)).unwrap_or_default(),
            text: one_line(&p.message),
            marks: Vec::new(),
            post_id: p.id,
            user_id: p.user_id,
        }
    }

    fn list_rows(&mut self, posts: Vec<Post>) -> Vec<SearchRow> {
        let rows: Vec<SearchRow> = posts.into_iter().map(|p| self.list_row(p)).collect();
        for id in rows.iter().map(|r| r.user_id.clone()).collect::<Vec<_>>() {
            self.lookup(&id);
        }
        rows
    }

    /// The pinned messages of the current channel (button in the channel's top bar).
    pub fn open_pinned(&mut self) {
        let Some(channel) = self.current.clone() else { return };
        let title = self.channels.iter().find(|c| c.id == channel).map_or_else(|| "this channel".to_string(), |c| clean_name(&self.label(c)));
        self.pins.pinned = Some(ListDlg { key: channel.clone(), title: format!("Pinned in {title}"), rows: None });
        self.cmd(Cmd::PinnedList(channel));
    }

    /// My saved messages (sidebar button, Ctrl/Cmd+Shift+S).
    pub fn open_saved(&mut self) {
        let Some(team) = self.team_id().map(str::to_string) else { return };
        self.pins.saved = Some(ListDlg { key: team.clone(), title: "Saved messages".into(), rows: None });
        self.load_flags();
        self.cmd(Cmd::SavedList(team));
    }

    pub fn on_pinned_list(&mut self, channel: String, result: Result<Vec<Post>, String>) {
        if !self.pins.pinned.as_ref().is_some_and(|d| d.key == channel) {
            return; // another channel, or the window was closed
        }
        let rows = result.map(|p| self.list_rows(p)).map_err(|e| clean_to(&e, 200));
        if let Some(d) = self.pins.pinned.as_mut() {
            d.rows = Some(rows);
        }
    }

    pub fn on_saved_list(&mut self, team: String, result: Result<Vec<Post>, String>) {
        if !self.pins.saved.as_ref().is_some_and(|d| d.key == team) {
            return;
        }
        if let Ok(posts) = &result {
            merge_flags(&mut self.pins.flags, &self.pins.touched, posts.iter().map(|p| p.id.clone())); // so the markers agree with this list
        }
        let rows = result.map(|p| self.list_rows(p)).map_err(|e| clean_to(&e, 200));
        if let Some(d) = self.pins.saved.as_mut() {
            d.rows = Some(rows);
        }
    }

    /// Draw the pinned and saved windows. A click on a message jumps to it in its channel and closes the window.
    pub fn pins_ui(&mut self, ui: &mut egui::Ui) {
        for saved in [false, true] {
            let Some(dlg) = (if saved { self.pins.saved.take() } else { self.pins.pinned.take() }) else { continue };
            let mut open: Option<String> = None;
            let resp = egui::Modal::new(ui.make_persistent_id(if saved { "saved-list" } else { "pinned-list" }))
                .frame(egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border_strong)).corner_radius(12).inner_margin(Margin::same(12)))
                .show(ui.ctx(), |ui| {
                    ui.set_width(620.0);
                    let title = match &dlg.rows {
                        Some(Ok(r)) if !saved => format!("{} ({})", dlg.title, r.len()),
                        _ => dlg.title.clone(),
                    };
                    ui.label(RichText::new(title).strong().size(15.0));
                    ui.separator();
                    match &dlg.rows {
                        None => {
                            ui.label(RichText::new("Loading…").color(pal().faint));
                        }
                        Some(Err(e)) => {
                            ui.label(RichText::new(format!("Could not load the list: {e}")).color(pal().error_soft));
                        }
                        Some(Ok(rows)) if rows.is_empty() => {
                            ui.label(RichText::new(if saved { "No saved messages. Hover a message and click Save." } else { "No pinned messages in this channel." }).color(pal().faint));
                        }
                        Some(Ok(rows)) => {
                            egui::ScrollArea::vertical().max_height(420.0).auto_shrink([false, true]).show(ui, |ui| {
                                for p in rows {
                                    let who = self.names.get(&p.user_id).map_or_else(|| "…".to_string(), |n| clean_name(n));
                                    let head = format!("{}  ·  {who}  ·  {}", p.channel.as_deref().unwrap_or("another channel"), p.when);
                                    let r = ui.scope(|ui| {
                                        ui.label(RichText::new(&head).size(11.5).color(pal().faint));
                                        ui.label(RichText::new(&p.text).size(13.5).color(pal().text));
                                    });
                                    let r = ui.interact(r.response.rect, ui.make_persistent_id(("list-hit", saved, &p.post_id)), Sense::click());
                                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}: {}", clean_to(&head, 120), clean_to(&p.text, 160))));
                                    if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && p.channel.is_some() {
                                        open = Some(p.post_id.clone());
                                    }
                                    ui.separator();
                                }
                            });
                        }
                    }
                    ui.label(RichText::new("Click a message to jump to it, Esc to close").size(12.0).color(pal().faint));
                });
            match open {
                Some(id) => self.jump_to(id), // closes the window too: it was taken out above
                None if !resp.should_close() => {
                    if saved {
                        self.pins.saved = Some(dlg);
                    } else {
                        self.pins.pinned = Some(dlg);
                    }
                }
                None => {}
            }
        }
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
