// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The suggestion list of a message box, in the window: what is open, how it is drawn, its keys, and what a choice does to the draft (the
//! rules are in `complete`).

use super::*;

/// The open autocomplete list: the word, the cursor (characters), what to insert for each choice with its label, and the highlighted one.
pub struct Comp {
    pub token: complete::Token,
    /// In the thread reply box (else the channel box).
    pub thread: bool,
    /// Built with the server's answer.
    pub remote: bool,
    pub cursor: usize,
    pub items: Vec<(String, String)>,
    pub sel: usize,
}

/// The word at the cursor and the cursor (characters).
pub type Word = (complete::Token, usize);

/// What a server answer is for: kind, prefix (lower case) and channel id.
pub type RemoteKey = (complete::Kind, String, String);

pub struct Remote {
    pub key: RemoteKey,
    pub first: Vec<(String, String)>,
    pub second: Vec<(String, String)>,
}

/// Draw the rows of an open list as a floating box just above `anchor` (the text box's frame), so the layout never moves when rows come or go;
/// returns the one clicked. Screen readers hear the count and the highlighted row.
pub fn comp_list(ui: &mut egui::Ui, c: &Comp, anchor: egui::Rect) -> (Option<usize>, egui::Rect) {
    let mut hit = None;
    let area = egui::Area::new(ui.make_persistent_id(("comp_list", c.thread))).order(egui::Order::Foreground).fixed_pos(anchor.left_top() - vec2(0.0, 4.0)).pivot(Align2::LEFT_BOTTOM).show(ui.ctx(), |ui| {
        egui::Frame::new().fill(pal().raised).stroke(Stroke::new(1.0, pal().border)).corner_radius(8).inner_margin(Margin::same(6)).show(ui, |ui| {
            ui.set_min_width((anchor.width() - 14.0).max(100.0));
            ui.set_max_width((anchor.width() - 14.0).max(100.0));
            for (n, (_, label)) in c.items.iter().enumerate() {
                if ui.selectable_label(n == c.sel, label).clicked() {
                    hit = Some(n);
                }
            }
            a11y::announce(ui, &format!("{} suggestions, {}", c.items.len(), c.items.get(c.sel).map_or("", |i| i.1.as_str())));
        });
    });
    (hit, area.response.rect)
}

/// True while the pointer is pressed on, or was just released over, the open suggestion list. Pressing a row takes the focus from the
/// text box; that must not close the list before the click on the row is complete.
pub fn pointer_on_list(ctx: &egui::Context, list: Option<egui::Rect>) -> bool {
    list.is_some_and(|r| ctx.input(|i| i.pointer.latest_pos().is_some_and(|p| r.contains(p)) && (i.pointer.any_down() || i.pointer.any_released())))
}

/// The keys of an open list (call before the text box sees them): arrows move, and returns (accept, close).
pub fn comp_keys(ui: &mut egui::Ui, c: &mut Comp) -> (bool, bool) {
    // Shift+Enter stays a new line; (Tab and Esc are ours while the list is open: see the event filter on the text box)
    let (down, up, tab, esc, ent) = ui.input_mut(|i| {
        let plain = !i.modifiers.shift && !i.modifiers.alt;
        (
            i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
            i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
            plain && i.consume_key(egui::Modifiers::NONE, egui::Key::Tab),
            i.consume_key(egui::Modifiers::NONE, egui::Key::Escape),
            plain && i.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
        )
    });
    let n = c.items.len().max(1);
    if down {
        c.sel = (c.sel + 1) % n;
    }
    if up {
        c.sel = (c.sel + n - 1) % n;
    }
    (tab || ent, esc)
}

/// Autocomplete in the message boxes. It ends with the session, as every group of `App` does (`App::start_over`).
#[derive(Default)]
pub struct State {
    /// Autocomplete in the message box: the open suggestion list, and a word the user dismissed with Esc.
    pub open: Option<Comp>,
    pub dismissed: Option<complete::Token>,
    /// Server answers for the list: the last one that came, the request in flight (number, what for), and a request waiting out the pause in typing.
    pub remote: Option<Remote>,
    pub sent: Option<(u64, RemoteKey)>,
    pub due: Option<(RemoteKey, f64)>,
    pub seq: u64,
    /// A row clicked in the floating list (thread box?, row), taken by its box on the next frame.
    pub click: Option<(bool, usize)>,
    /// Where the suggestion list was drawn last (see `pointer_on_list`).
    pub rect: Option<egui::Rect>,
}

impl App {
    /// Put the choice `n` of the open list into the box (`thread`: the reply box) and give it the focus with the cursor after it.
    pub fn comp_accept(&mut self, ctx: &egui::Context, id: egui::Id, n: usize, thread: bool) {
        let Some(c) = self.comp.open.take() else { return };
        let Some((insert, _)) = c.items.get(n) else { return };
        let draft = if thread { self.thread.as_mut().map(|t| &mut t.draft) } else { Some(&mut self.draft) };
        let Some(draft) = draft else { return };
        let (text, pos) = complete::apply(draft, &c.token, c.cursor, insert);
        *draft = text;
        let mut st = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
        st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(pos))));
        st.store(ctx, id);
        ctx.memory_mut(|m| m.request_focus(id));
        ctx.request_repaint();
    }

    /// Update the open list for the word at the cursor (None: no word). The list is rebuilt only when the word changed or the server's answer came;
    /// people and channels are asked from the server once typing has paused.
    pub fn comp_refresh(&mut self, ctx: &egui::Context, token: Option<Word>, thread: bool) {
        let Some((t, c)) = token else {
            if self.comp.open.is_some() && pointer_on_list(ctx, self.comp.rect) {
                return; // a row is being clicked: the box lost the focus, the list stays until the click has landed
            }
            self.comp.dismissed = None;
            self.comp.open = None;
            self.comp.due = None;
            return;
        };
        if self.comp.dismissed.as_ref() == Some(&t) {
            self.comp.open = None;
            return;
        }
        let channel = if thread { self.thread.as_ref().map(|t| t.channel.clone()) } else { self.current.clone() };
        let key: RemoteKey = (t.kind, t.prefix.to_lowercase(), channel.clone().unwrap_or_default());
        let have = self.comp.remote.as_ref().is_some_and(|r| r.key == key);
        let team = self.team_id().map(String::from);
        if let (true, false, Some(channel), Some(team)) = (matches!(t.kind, complete::Kind::Mention | complete::Kind::Channel) && t.prefix.chars().count() <= 32, have, channel.as_ref(), team)
            && self.comp.sent.as_ref().map(|s| &s.1) != Some(&key)
        {
            match self.comp.due.take() {
                Some((k, at)) if k == key && self.now >= at => {
                    self.comp.seq += 1;
                    self.comp.sent = Some((self.comp.seq, key.clone()));
                    self.cmd(Cmd::Complete { seq: self.comp.seq, kind: t.kind, team, channel: channel.clone(), prefix: t.prefix.clone() });
                }
                Some((k, at)) if k == key => {
                    ctx.request_repaint_after(std::time::Duration::from_secs_f64((at - self.now).max(0.05)));
                    self.comp.due = Some((k, at));
                }
                _ => {
                    self.comp.due = Some((key.clone(), self.now + 0.15));
                    ctx.request_repaint_after(std::time::Duration::from_millis(160));
                }
            }
        }
        let mut keep: Option<(Vec<(String, String)>, usize)> = None;
        if let Some(mut o) = self.comp.open.take()
            && o.token == t
            && o.thread == thread
        {
            if o.remote == have {
                o.cursor = c;
                self.comp.open = Some(o);
                return;
            }
            keep = Some((o.items, o.sel)); // the server's answer came: same word, new rows, the highlight stays on the same row
        }
        let people: Vec<&str> = self.names.values().map(String::as_str).collect();
        let specials = channel.as_deref().and_then(|id| self.channels.iter().find(|c| c.id == id)).is_some_and(|c| matches!(c.kind.as_str(), "O" | "P"));
        let (first, second) = self.comp.remote.as_ref().filter(|r| have && r.key == key).map_or((&[][..], &[][..]), |r| (&r.first[..], &r.second[..]));
        let max = complete::MAX_ROWS;
        let items = match t.kind {
            complete::Kind::Command => self.cmdst.suggest(&t.prefix),
            complete::Kind::Channel => complete::append_new(self.channel_items(&t.prefix), first, max),
            complete::Kind::Emoji => {
                let std = complete::suggest(t.kind, &t.prefix, &people, specials, max);
                let custom = self.custom.suggest(&t.prefix, max);
                if custom.is_empty() { std } else { complete::merge_emoji(std, custom, &t.prefix, max) } // the standard ranking is kept when there is nothing to merge
            }
            complete::Kind::Mention => complete::mention_items(&t.prefix, specials, &people, first, second, max),
        };
        let sel = keep.map_or(0, |(old, sel)| complete::keep_selection(&old, sel, &items));
        self.comp.open = (!items.is_empty()).then_some(Comp { sel, token: t, thread, remote: have, cursor: c, items });
    }
}
