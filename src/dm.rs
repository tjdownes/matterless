// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The "Direct Messages" window (spec 069, as in the web app): search people, pick 1 (direct message) to 7 (group message), Go. With an
//! empty search box the recent conversations are listed. The pure rules are at the top, with tests; the window is an `impl App` block.

use super::*;
use std::time::Duration;

/// How long the search box must be still before the server is asked.
const DEBOUNCE: f64 = 0.3;
/// People besides me in one message, people kept from one answer, characters of a search, recent conversations listed.
const PICK_MAX: usize = 7;
const RESULTS_MAX: usize = 50;
const QUERY_MAX: usize = 64;
const RECENT_MAX: usize = 10;

/// The search text as it is asked: cleaned, trimmed, at most 64 characters.
fn norm_query(s: &str) -> String {
    clean_to(s, usize::MAX).trim().chars().take(QUERY_MAX).collect()
}

/// Is it time to ask the server? Two characters at least, not the text already asked, and the typing has paused.
fn should_ask(q: &str, asked: &str, changed_at: f64, now: f64) -> bool {
    q.chars().count() >= 2 && q != asked && now - changed_at >= DEBOUNCE
}

/// Add `u` to the chosen people, or take it out when it is there. Adding the 8th person is refused with the reason.
fn toggle(chosen: &mut Vec<Me>, u: &Me) -> Result<(), String> {
    if let Some(n) = chosen.iter().position(|c| c.id == u.id) {
        chosen.remove(n);
    } else if chosen.len() >= PICK_MAX {
        return Err(format!("A group message has room for {PICK_MAX} other people."));
    } else {
        chosen.push(u.clone());
    }
    Ok(())
}

/// The server's active people as rows, safe ids, each once, at most 50; then `gone`, the deactivated ones of my own conversations.
fn people_rows(list: Vec<Me>, gone: Vec<Me>) -> Vec<Me> {
    let mut seen = HashSet::new();
    let active = list.into_iter().filter(|u| u.delete_at == 0 && safe_id(&u.id).is_ok()).take(2 * RESULTS_MAX);
    let mut rows: Vec<Me> = active.filter(|u| seen.insert(u.id.clone())).take(RESULTS_MAX).collect();
    rows.extend(gone.into_iter().filter(|u| seen.insert(u.id.clone())).take(RECENT_MAX));
    rows
}

/// The deactivated people I have a direct message with whose username contains `term`.
/// shortcut: by username only, the app does not keep the full names of these people; ask for their records if that is missed.
fn gone_partners(channels: &[Channel], me: &str, names: &HashMap<String, String>, gone: &HashSet<String>, term: &str) -> Vec<Me> {
    let term = term.trim_start_matches('@').to_lowercase();
    let ids = channels.iter().filter(|c| c.kind == "D" && c.delete_at == 0).filter_map(|c| dm_other(&c.name, me)).filter(|id| gone.contains(*id) && safe_id(id).is_ok());
    ids.filter_map(|id| Some(Me { id: id.into(), username: names.get(id).filter(|n| n.to_lowercase().contains(&term))?.clone(), delete_at: 1, ..Default::default() })).collect()
}

/// Me (a conversation of my own) and deactivated people are never picked for a message with others: a click opens the conversation.
fn opens_alone(u: &Me, me: &str) -> bool {
    u.id == me || u.delete_at > 0
}

/// One recent conversation: a person (direct message) or a group message (opened as it is).
#[allow(clippy::large_enum_variant)] // at most 60 rows are alive
#[derive(Clone, Debug)]
enum Recent {
    Person(Me),
    Group { id: String, label: String },
}

/// My open direct and group messages, latest post first, at most 10. A direct message whose person's name is not known yet is left out.
fn recent(channels: &[Channel], me: &str, names: &HashMap<String, String>, gone: &HashSet<String>, label: impl Fn(&Channel) -> String) -> Vec<Recent> {
    let mut list: Vec<&Channel> = channels.iter().filter(|c| (c.kind == "D" || c.kind == "G") && c.delete_at == 0).collect();
    list.sort_by_key(|c| std::cmp::Reverse(c.last_post_at));
    list.into_iter()
        .filter_map(|c| {
            if c.kind == "G" {
                return Some(Recent::Group { id: c.id.clone(), label: clean_to(&label(c), 80) });
            }
            let id = dm_other(&c.name, me).filter(|id| safe_id(id).is_ok())?;
            let username = names.get(id)?.clone();
            Some(Recent::Person(Me { id: id.to_string(), username, delete_at: gone.contains(id).into(), ..Default::default() }))
        })
        .take(RECENT_MAX)
        .collect()
}

/// Full name, else the username (the shown title of a person).
pub(crate) fn title(u: &Me) -> String {
    let full = clean_to(&format!("{} {}", u.first_name, u.last_name), 129);
    let full = full.trim();
    if full.is_empty() { clean_name(&u.username).to_string() } else { full.to_string() }
}

#[derive(Default)]
pub struct DmDlg {
    query: String,
    changed_at: f64,
    /// Text of the request in flight or answered, and its number: an answer with another number is dropped.
    asked: String,
    asked_seq: u64,
    results: Option<Result<Vec<Me>, String>>,
    chosen: Vec<Me>,
    sel: usize,
    busy: bool,
    error: String,
    focus: bool,
    /// Number of this window: an open/create answer for another is dropped.
    win: u64,
    /// The rows before the chosen people are taken out, and what they were made for: (text, answers taken, number of channels). Not the stamp of
    /// `App::channels`: that moves with every new message, and the rows would change places under the pointer. `stale` is for the rest.
    base: Vec<Recent>,
    has_dm: HashSet<String>,
    key: Option<(String, u64, usize)>,
    gen_: u64,
    /// Demo scene only: the window is drawn as it is, no request is made.
    frozen: bool,
}

impl DmDlg {
    /// The rows are made again (see `App::channels_changed`).
    pub fn stale(&mut self) {
        self.key = None;
    }

    /// Keep an answer only when it is the one asked for last.
    fn take_people(&mut self, seq: u64, result: Result<Vec<Me>, String>, gone: impl FnOnce(&str) -> Vec<Me>) -> bool {
        if self.asked_seq != seq || self.asked.is_empty() {
            return false;
        }
        self.gen_ += 1;
        self.results = Some(result.map(|l| people_rows(l, gone(&self.asked))).map_err(|e| clean_to(&e, 200)));
        true
    }
}

/// The people picked so far, each a button that takes them out again: the place of the one clicked.
fn chosen_chips(ui: &mut egui::Ui, chosen: &[Me]) -> Option<usize> {
    let mut remove = None;
    if !chosen.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for (n, u) in chosen.iter().enumerate() {
                let b = egui::Button::new(RichText::new(format!("{}  ×", clean_name(&u.username))).size(12.5)).fill(pal().ground);
                let cr = ui.add(b).on_hover_text("Click to remove");
                let who = format!("Remove {}", clean_name(&u.username));
                cr.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, who.clone()));
                if cr.clicked() {
                    remove = Some(n);
                }
            }
        });
    }
    remove
}

/// The line in place of the rows when there are none to show; over the recent conversations, their title is drawn.
fn list_line(ui: &mut egui::Ui, d: &DmDlg, q: &str, fresh: bool, none: bool) -> Option<String> {
    let mut empty_text = None;
    if q.is_empty() {
        if none {
            empty_text = Some("No recent conversations. Search for someone above.".to_string());
        } else {
            crate::kit::section_header(ui, "Recent");
        }
    } else if q.chars().count() < 2 {
        empty_text = Some("Type at least 2 characters.".into());
    } else {
        match d.results.as_ref().filter(|_| fresh) {
            None => empty_text = Some("Searching…".into()),
            Some(Err(e)) => empty_text = Some(format!("Could not search: {e}")),
            Some(Ok(_)) if none => empty_text = Some(format!("No one found for \"{q}\".")),
            Some(Ok(_)) => {}
        }
    }
    empty_text
}

impl App {
    pub fn open_dm(&mut self) {
        self.open_dm_with(String::new());
    }

    /// Open the window with `query` already typed (the quick switcher hands over what it was given).
    pub fn open_dm_with(&mut self, query: String) {
        if self.teams.is_empty() || self.dm.is_some() {
            return;
        }
        self.dm = Some(DmDlg { focus: true, win: crate::channels::next_seq(), query, changed_at: f64::NEG_INFINITY, ..Default::default() });
    }

    /// Demo scenes: `found` shows a search with two people picked, otherwise the empty box (recent conversations) with an error line.
    #[cfg(any(test, feature = "demo"))]
    pub(crate) fn demo_dm(&mut self, found: bool) {
        self.open_dm();
        let person = |id: &str, first: &str, last: &str| Me { id: format!("u-{id}"), username: id.into(), first_name: first.into(), last_name: last.into(), ..Default::default() };
        let people = [person("ann", "Ann", "Archer"), person("dee", "Dee", "Dalton"), person("fay", "Fay", "Frost"), person("ivy", "Ivy", "Ames"), person("lee", "Lee", "Adams")];
        let Some(d) = self.dm.as_mut() else { return };
        d.frozen = true;
        if found {
            d.query = "an".into();
            d.chosen = people[..2].to_vec();
            d.results = Some(Ok(people[2..].to_vec()));
        } else {
            d.error = "Could not open the conversation: No user found with that id.".into();
        }
    }

    pub fn on_dm_people(&mut self, seq: u64, result: Result<Vec<Me>, String>) {
        let me = self.my_id().to_string();
        let Some(d) = self.dm.as_mut() else { return };
        if !d.take_people(seq, result, |term| gone_partners(&self.channels, &me, &self.names, &self.deactivated, term)) {
            return;
        }
        if let Some(Ok(rows)) = &d.results {
            for u in rows {
                if u.delete_at == 0 {
                    self.deactivated.remove(&u.id);
                }
            }
            let ask: Vec<String> = rows.iter().filter(|u| !self.who.presence.contains_key(&u.id)).map(|u| u.id.clone()).collect();
            for u in rows {
                self.names.entry(u.id.clone()).or_insert_with(|| u.username.clone());
            }
            if !ask.is_empty() {
                self.cmd(Cmd::Statuses(ask));
            }
        }
    }

    /// A direct or group message was opened or created (dropped unless this window asked, and is still open: closed with Esc, nobody is pulled away).
    pub fn on_dm_done(&mut self, seq: u64, result: Result<Channel, String>) {
        let Some(d) = self.dm.as_mut().filter(|d| d.win == seq) else { return };
        match result {
            Err(e) => {
                d.busy = false;
                d.error = clean_to(&format!("Could not open the conversation: {e}"), 240);
            }
            Ok(c) if safe_id(&c.id).is_err() => {
                d.busy = false;
                d.error = "The server sent an unusable channel id.".into();
            }
            Ok(c) => {
                for u in std::mem::take(&mut d.chosen) {
                    self.names.entry(u.id).or_insert(u.username);
                }
                self.dm = None;
                if !self.channels.iter().any(|x| x.id == c.id) {
                    self.channels.push(c.clone());
                }
                self.open_channel(c.id);
                if let Some(t) = self.team_id().map(String::from) {
                    self.cmd(Cmd::Channels(t)); // the server's list decides what the sidebar shows
                }
            }
        }
    }

    /// The rows and who has a conversation already, made again only when what they are made from changed.
    fn dm_rows(&self, d: &mut DmDlg, q: &str, fresh: bool, me: &str) {
        let key = (q.to_string(), if fresh { d.gen_ } else { u64::MAX }, self.channels.len());
        if d.key.as_ref() != Some(&key) {
            d.has_dm = self.channels.iter().filter(|c| c.kind == "D").filter_map(|c| dm_other(&c.name, me)).map(String::from).collect();
            // the rows: recent conversations while the box is empty, the answer for the text otherwise
            d.base = if q.is_empty() {
                recent(&self.channels, me, &self.names, &self.deactivated, |c| self.label(c))
            } else if fresh {
                d.results.as_ref().and_then(|r| r.as_ref().ok()).map(|l| l.iter().cloned().map(Recent::Person).collect()).unwrap_or_default()
            } else {
                Vec::new()
            };
            d.key = Some(key);
        }
    }

    /// One row (`on`: the chosen one, `moved`: with the keyboard, just now). True when it was clicked.
    fn dm_row(&self, ui: &mut egui::Ui, row: &Recent, (on, moved): (bool, bool), has_dm: &HashSet<String>, me: &str) -> bool {
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
        let (label, sub, hint) = match row {
            Recent::Person(u) => {
                let hint = if u.delete_at > 0 { "Deactivated" } else if has_dm.contains(u.id.as_str()) { "Conversation open" } else { "" };
                (format!("{}{}", title(u), if u.id == me { " (you)" } else { "" }), format!("@{}", clean_name(&u.username)), hint)
            }
            Recent::Group { label, .. } => (label.clone(), "Group message".to_string(), ""),
        };
        // (also for a row out of view: Tab and a screen reader come to it)
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, format!("{label}, {sub}{}", if hint.is_empty() { String::new() } else { format!(", {}", hint.to_lowercase()) })));
        if r.gained_focus() {
            r.scroll_to_me(None);
        }
        if !ui.is_rect_visible(rect) {
            return false;
        }
        if on || r.hovered() {
            ui.painter().rect_filled(rect, 6.0, if on { pal().raised } else { pal().raised.gamma_multiply(0.5) });
        }
        let av = egui::Rect::from_min_size(rect.left_top() + vec2(6.0, 6.0), vec2(28.0, 28.0));
        let x = av.right() + 10.0;
        match row {
            Recent::Person(u) => {
                avatar_at(ui, av, &u.id, &u.username, avatar_texture(&self.pics.avatars, &u.id));
                self.pics.avatars_drawn.borrow_mut().insert(u.id.clone(), self.frame);
                if !self.pics.avatars.contains_key(&u.id) {
                    self.pics.want_avatars.borrow_mut().push(u.id.clone());
                }
                if let Some(p) = self.who.presence.get(&u.id) {
                    let col = match p {
                        Presence::Online => pal().online,
                        Presence::Away => pal().away,
                        Presence::Dnd => pal().busy,
                        Presence::Offline => pal().faint,
                    };
                    ui.painter().circle(av.right_bottom() - vec2(2.0, 2.0), 5.0, col, Stroke::new(1.5, pal().panel));
                }
            }
            Recent::Group { .. } => {
                ui.painter().circle_filled(av.center(), 14.0, pal().ground);
                ui.painter().text(av.center(), Align2::CENTER_CENTER, "G", FontId::proportional(12.0), pal().muted);
            }
        }
        let name = ui.painter().layout_no_wrap(label.clone(), FontId::proportional(14.0), pal().text);
        let nw = name.size().x.min(rect.right() - x - 140.0);
        ui.painter().with_clip_rect(egui::Rect::from_min_max(rect.left_top(), egui::pos2(x + nw.max(40.0), rect.bottom()))).galley(egui::pos2(x, rect.center().y - 9.0), name, pal().text);
        ui.painter().text(egui::pos2(x + nw.max(40.0) + 8.0, rect.center().y), Align2::LEFT_CENTER, &sub, FontId::proportional(12.5), pal().faint);
        if !hint.is_empty() {
            ui.painter().text(rect.right_center() - vec2(8.0, 0.0), Align2::RIGHT_CENTER, hint, FontId::proportional(11.5), pal().faint);
        }
        crate::kit::focus_ring(ui, &r);
        if on && moved {
            r.scroll_to_me(None);
        }
        r.clicked()
    }

    /// A row was picked: a conversation opens, or the person joins the chosen ones (or leaves them). True when the window is done.
    fn dm_pick(&mut self, d: &mut DmDlg, row: &Recent, me: &str) -> bool {
        match row {
            Recent::Group { id, .. } => {
                self.open_channel(id.clone());
                return true;
            }
            Recent::Person(u) if opens_alone(u, me) => {
                if let Some(c) = self.channels.iter().find(|c| c.kind == "D" && dm_other(&c.name, me) == Some(u.id.as_str())) {
                    self.open_channel(c.id.clone());
                    return true;
                }
                if u.id == me && !d.frozen {
                    (d.busy, d.error) = (true, String::new());
                    self.cmd(Cmd::DmOpen { ids: vec![me.to_string()], seq: d.win });
                }
            }
            Recent::Person(u) => match toggle(&mut d.chosen, u) {
                Ok(()) => {
                    d.error.clear();
                    (d.query, d.focus, d.sel) = (String::new(), true, 0);
                }
                Err(e) => d.error = e,
            },
        }
        false
    }

    pub fn dm_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut d) = self.dm.take() else { return };
        let Some(team) = self.team_id().map(str::to_string) else { return };
        let (me, now) = (self.my_id().to_string(), self.now);
        let q = norm_query(&d.query);
        if !d.frozen {
            if q.chars().count() < 2 {
                (d.asked, d.results) = (String::new(), None);
            } else if should_ask(&q, &d.asked, d.changed_at, now) {
                (d.asked, d.asked_seq, d.results) = (q.clone(), crate::channels::next_seq(), None);
                self.cmd(Cmd::DmSearch { team, term: q.clone(), seq: d.asked_seq });
            } else if q != d.asked {
                ui.ctx().request_repaint_after(Duration::from_millis(350)); // wake up when the pause has passed
            }
        }
        let fresh = d.frozen || q == d.asked; // an answer for older text is not shown
        self.dm_rows(&mut d, &q, fresh, &me);
        let (base, has_dm) = (std::mem::take(&mut d.base), std::mem::take(&mut d.has_dm));
        let rows: Vec<&Recent> = base.iter().filter(|r| !matches!(r, Recent::Person(u) if d.chosen.iter().any(|c| c.id == u.id) || (!d.chosen.is_empty() && opens_alone(u, &me)))).collect();
        let (down, up, enter) = ui.input_mut(|i| (i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown), i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp), i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)));
        if down {
            d.sel += 1;
        }
        if up {
            d.sel = d.sel.saturating_sub(1);
        }
        let moved = down || up;
        d.sel = d.sel.min(rows.len().saturating_sub(1));
        let (mut pick, mut go, mut remove) = (None::<usize>, false, None::<usize>);
        if enter && !d.busy {
            if q.is_empty() && !d.chosen.is_empty() {
                go = true;
            } else if !rows.is_empty() {
                pick = Some(d.sel);
            }
        }
        let sub = format!("{} of {PICK_MAX} people picked", d.chosen.len());
        let resp = crate::dialog::Dialog::new("dm-dialog", "Direct Messages").subtitle(&sub).size(crate::dialog::Size::Medium).height(520.0).grow(true).actions().show(ui, |ui, dlg| {
            let first = dlg.first_frame;
            dlg.body(ui, |ui, _| {
                remove = chosen_chips(ui, &d.chosen);
                let r = crate::kit::search_field(ui, ui.make_persistent_id("dm-q"), &mut d.query, "Search for people", QUERY_MAX);
                if r.changed() {
                    d.changed_at = now;
                    d.sel = 0;
                }
                if std::mem::take(&mut d.focus) {
                    r.request_focus();
                }
                let left = PICK_MAX - d.chosen.len();
                let hint = if left == 0 { format!("You have picked {PICK_MAX} people: that is the most a group message holds.") } else { format!("Up/Down to browse, Enter to select. You can add {left} more {}.", if left == 1 { "person" } else { "people" }) };
                ui.label(crate::kit::caption(&hint));
                let empty_text = list_line(ui, &d, &q, fresh, rows.is_empty());
                // read out by a screen reader when it changes: the count, no one found, or the error
                let said = match (&empty_text, d.error.is_empty()) {
                    (_, false) => d.error.clone(),
                    (Some(t), _) => t.clone(),
                    _ => format!("{} {}", rows.len(), if q.is_empty() { "recent conversations" } else { "people found" }),
                };
                crate::a11y::announce(ui, &said);
                if let Some(t) = empty_text {
                    ui.label(crate::kit::muted(&t));
                }
                crate::kit::scroll_top(egui::ScrollArea::vertical().max_height(crate::kit::list_height(ui, if d.error.is_empty() { 0.0 } else { crate::kit::BANNER_H })).auto_shrink([false, true]), first).show(ui, |ui| {
                    for (n, row) in rows.iter().enumerate() {
                        let rid = match row { Recent::Person(u) => u.id.as_str(), Recent::Group { id, .. } => id.as_str() };
                        if ui.push_id(rid, |ui| self.dm_row(ui, row, (n == d.sel, moved), &has_dm, &me)).inner {
                            pick = Some(n);
                        }
                    }
                });
                if !d.error.is_empty() {
                    crate::kit::banner(ui, crate::kit::Tone::Error, &d.error);
                }
            });
            dlg.footer(ui, |ui| {
                if crate::kit::primary(ui, if d.busy { "Opening…" } else { "Go" }, !d.chosen.is_empty() && !d.busy) {
                    go = true;
                }
            });
        });
        if let Some(n) = remove {
            d.chosen.remove(n);
            d.error.clear();
        }
        if !d.busy && pick.and_then(|n| rows.get(n)).is_some_and(|row| self.dm_pick(&mut d, row, &me)) {
            return;
        }
        if go && !d.chosen.is_empty() && !d.busy && !d.frozen {
            (d.busy, d.error) = (true, String::new());
            self.cmd(Cmd::DmOpen { ids: d.chosen.iter().map(|u| u.id.clone()).collect(), seq: d.win });
        }
        (d.base, d.has_dm) = (base, has_dm);
        if !resp.close {
            self.dm = Some(d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(id: &str) -> Me {
        Me { id: id.into(), username: format!("n{id}"), ..Default::default() }
    }
    fn chan(id: &str, name: &str, kind: &str, at: i64) -> Channel {
        serde_json::from_value(serde_json::json!({"id": id, "name": name, "display_name": "", "type": kind, "last_post_at": at})).unwrap()
    }
    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbb";
    const C: &str = "cccccccccccccccccccccccccc";
    const ME: &str = "mmmmmmmmmmmmmmmmmmmmmmmmmm";

    #[test]
    fn the_query_is_cleaned_trimmed_and_cut() {
        assert_eq!(norm_query("  an\u{202E}n\n "), "ann");
        assert_eq!(norm_query(&"x".repeat(200)).chars().count(), QUERY_MAX);
        assert_eq!(norm_query("   "), "");
    }

    #[test]
    fn the_server_is_asked_after_a_pause_for_new_text_of_two_characters() {
        assert!(!should_ask("a", "", 0.0, 5.0));
        assert!(!should_ask("an", "", 4.9, 5.0)); // still typing
        assert!(should_ask("an", "", 4.6, 5.0));
        assert!(!should_ask("an", "an", 0.0, 5.0)); // already asked
    }

    #[test]
    fn picking_toggles_and_the_eighth_person_is_refused() {
        let mut ch = Vec::new();
        for i in 0..PICK_MAX {
            toggle(&mut ch, &user(&i.to_string())).unwrap();
        }
        assert!(toggle(&mut ch, &user("x")).is_err());
        assert_eq!(ch.len(), PICK_MAX);
        toggle(&mut ch, &user("3")).unwrap(); // picked again: taken out
        assert_eq!(ch.len(), PICK_MAX - 1);
        toggle(&mut ch, &user("x")).unwrap();
        assert_eq!(ch.len(), PICK_MAX);
    }

    #[test]
    fn answers_keep_safe_unique_active_people_and_add_my_deactivated_ones() {
        let gone = |id| Me { delete_at: 5, ..user(id) };
        let mut list = vec![gone(A), user(ME), user("bad id"), user(B), user(B)];
        list.extend((0..80).map(|i| user(&format!("{i:026}"))));
        let rows = people_rows(list, vec![gone(C), gone(B)]);
        assert_eq!(rows.len(), RESULTS_MAX + 1, "a full list of active people does not push mine out, nor mine them");
        assert_eq!(rows[..2].iter().map(|u| u.id.as_str()).collect::<Vec<_>>(), [ME, B]);
        assert!(rows.last().is_some_and(|u| u.id == C) && !rows.iter().any(|u| u.id == A));
        assert!(opens_alone(rows.last().unwrap(), ME) && opens_alone(&rows[0], ME) && !opens_alone(&rows[1], ME));
    }

    #[test]
    fn deactivated_people_are_found_among_my_own_conversations_only() {
        let names = HashMap::from([(A, "Anna"), (B, "bob"), (C, "hanna")].map(|(k, v)| (k.to_string(), v.to_string())));
        let cs = [chan("c1", &format!("{A}__{ME}"), "D", 1), chan("c2", &format!("{ME}__{B}"), "D", 1), chan("c3", C, "O", 1)];
        let gone = HashSet::from([A, B, C].map(String::from));
        let found = |gone: &HashSet<String>, term: &str| gone_partners(&cs, ME, &names, gone, term).into_iter().map(|u| (u.username, u.delete_at > 0)).collect::<Vec<_>>();
        assert_eq!(found(&gone, "@ANN"), [("Anna".to_string(), true)], "hanna is no partner of mine");
        assert!(found(&HashSet::new(), "ann").is_empty(), "an active partner comes from the server");
    }

    #[test]
    fn my_own_conversation_is_created_when_there_is_none() {
        let mut app = App::new(egui::Context::default(), Default::default(), None);
        app.me = Some(user(ME));
        app.teams = vec![Team { id: "t1".into(), name: "t1".into(), display_name: "One".into(), delete_at: 0, last_team_icon_update: 0 }];
        let (tx, rx) = std::sync::mpsc::channel();
        app.tx = tx;
        app.open_dm_with("nm".into());
        let d = app.dm.as_mut().unwrap();
        (d.asked, d.asked_seq) = ("nm".into(), 5);
        app.on_dm_people(5, Ok(vec![user(ME)]));
        let win = app.dm.as_ref().unwrap().win;
        let enter = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let ctx = egui::Context::default();
        for events in [vec![], vec![enter]] {
            ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| app.dm_ui(ui)).textures_delta.clear();
        }
        let asked: Vec<_> = rx.try_iter().filter_map(|c| if let Cmd::DmOpen { ids, seq } = c { Some((ids, seq)) } else { None }).collect();
        assert_eq!(asked, [(vec![ME.to_string()], win)]);
        assert!(app.dm.as_ref().unwrap().busy);
        app.on_dm_done(win, Ok(chan("mine", &format!("{ME}__{ME}"), "D", 0)));
        assert!(app.dm.is_none() && app.current.as_deref() == Some("mine"));
    }

    #[test]
    fn recent_conversations_are_newest_first_open_only_and_at_most_10() {
        let names: HashMap<String, String> = [(A, "ann"), (B, "bob")].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let mut cs = vec![chan("c1", &format!("{A}__{ME}"), "D", 10), chan("c2", &format!("{ME}__{B}"), "D", 30), chan("c3", "grp", "G", 20), chan("c4", "town", "O", 99), chan("c5", &format!("{ME}__{C}"), "D", 40)];
        let gone = HashSet::from([A.to_string()]);
        let r = recent(&cs, ME, &names, &gone, |c| c.name.clone());
        assert!(r.iter().all(|x| !matches!(x, Recent::Person(u) if (u.delete_at > 0) != (u.id == A))));
        // c5's person has no known name; the public channel is not a conversation
        assert_eq!(r.iter().map(|x| match x { Recent::Person(u) => u.username.clone(), Recent::Group { label, .. } => label.clone() }).collect::<Vec<_>>(), ["bob", "grp", "ann"]);
        cs.extend((0..20).map(|i| chan(&format!("g{i}"), "g", "G", 100 + i)));
        assert_eq!(recent(&cs, ME, &names, &gone, |c| c.name.clone()).len(), RECENT_MAX);
        let mine = [chan("me", &format!("{ME}__{ME}"), "D", 1)];
        assert!(matches!(&recent(&mine, ME, &HashMap::from([(ME.into(), "tj".into())]), &gone, |c| c.name.clone())[..], [Recent::Person(u)] if u.id == ME), "my own conversation");
    }

    #[test]
    fn only_the_latest_request_number_is_answered() {
        let mut d = DmDlg { asked: "an".into(), asked_seq: 7, ..Default::default() };
        assert!(!d.take_people(6, Ok(vec![user(A)]), |_| vec![]));
        assert!(d.results.is_none());
        assert!(d.take_people(7, Ok(vec![user(A)]), |_| vec![]));
        assert_eq!(d.results.as_ref().unwrap().as_ref().unwrap().len(), 1);
        d.asked.clear(); // the box was emptied meanwhile
        assert!(!d.take_people(7, Ok(vec![]), |_| vec![]));
    }

    #[test]
    fn a_deactivated_person_and_my_own_conversation_open_without_being_picked() {
        let mut app = App::new(egui::Context::default(), Default::default(), None);
        app.me = Some(user(ME));
        app.teams = vec![Team { id: "t1".into(), name: "t1".into(), display_name: "One".into(), delete_at: 0, last_team_icon_update: 0 }];
        app.channels = vec![chan("c1", &format!("{A}__{ME}"), "D", 10)].into();
        app.names.insert(A.into(), "ann".into());
        app.deactivated.insert(A.into());
        app.open_dm();
        let enter = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let ctx = egui::Context::default();
        for events in [vec![], vec![enter]] {
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| app.dm_ui(ui));
            out.textures_delta.clear();
        }
        assert!(app.dm.is_none() && app.current.as_deref() == Some("c1"));
    }

    #[test]
    fn a_person_is_titled_by_full_name_else_username() {
        assert_eq!(title(&Me { first_name: "Ann".into(), last_name: "Lee".into(), ..user(A) }), "Ann Lee");
        assert_eq!(title(&user(A)), format!("n{A}"));
    }

    #[test]
    fn the_rows_keep_their_places_when_a_message_comes_and_follow_the_channel_list() {
        let ctx = egui::Context::default();
        let mut app = crate::demo::app(&ctx, "main");
        let me = app.my_id().to_string();
        let list = |a, b| vec![chan("c-a", &format!("{A}__{me}"), "D", a), chan("c-b", &format!("{B}__{me}"), "D", b)];
        *app.channels = list(2, 1);
        app.names.insert(A.into(), "ann".into());
        app.names.insert(B.into(), "bob".into());
        (app.teams, app.logged_in) = (crate::demo::teams(), true);
        app.open_dm();
        let rows = |app: &mut App| {
            ctx.run_ui(Default::default(), |ui| app.dm_ui(ui)).textures_delta.clear();
            app.dm.as_ref().unwrap().base.iter().map(|r| match r { Recent::Person(u) => u.id.clone(), Recent::Group { label, .. } => label.clone() }).collect::<Vec<_>>()
        };
        assert_eq!(rows(&mut app), [A, B]);
        app.channels[1].last_post_at = 3; // a message
        assert_eq!(rows(&mut app), [A, B], "the rows moved under the pointer");
        app.on_channels(list(2, 3)); // as many channels, another order
        assert_eq!(rows(&mut app), [B, A], "a new list from the server");
        let group = |name: &str| Channel { display_name: name.into(), ..chan("c-b", "g", "G", 3) };
        app.on_channels(vec![list(2, 3).remove(0), group("old")]);
        assert_eq!(rows(&mut app), ["old", A]);
        app.on_patched("c-b".into(), 0, Ok(group("new")));
        assert_eq!(rows(&mut app), ["new", A], "renamed");
        app.channels.remove(1);
        assert_eq!(rows(&mut app), [A]);
    }
}
