// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The channel header and the message list of `App::main_ui`.

use super::*;
use crate::post_view::{markdown_body, markdown_line};

/// The server allows 1024 characters in a header (250 in a purpose): a longer one from a hostile server is not laid out.
fn capped(s: &str) -> &str {
    s.char_indices().nth(details::HEADER_MAX).map_or(s, |(i, _)| &s[..i])
}

/// The header and purpose of a channel as Markdown, whichever it has.
fn channel_texts(ui: &mut egui::Ui, c: &Channel, view: &PostView) {
    for (name, text) in [("Header", &c.header), ("Purpose", &c.purpose)] {
        if !text.trim().is_empty() {
            crate::kit::section_header(ui, name);
            // its own id scope: two Markdown texts in one place must not share widget ids
            ui.push_id(name, |ui| markdown_body(ui, &format!("{name}:{}", c.id), capped(text.trim()), &[], view));
        }
    }
}

/// The most the header and purpose take above the oldest message.
const INTRO_TEXT_H: f32 = 260.0;

// shortcut: laid out every frame even when scrolled out of view (the texts are capped), cull it like a row if it shows in a profile.
/// What is above the oldest message of a channel: where it begins, its header and purpose, and "Add people". True when that was clicked.
fn channel_intro(ui: &mut egui::Ui, c: &Channel, name: &str, view: &PostView) -> bool {
    let (title, about) = match c.kind.as_str() {
        "D" => (format!("@ {name}"), format!("This is the start of your conversation with @{name}.")),
        "G" => (name.to_string(), "This is the start of this group message.".to_string()),
        k => (format!("Beginning of # {name}"), format!("This is the start of the {} channel.", if k == "P" { "private" } else { "public" })),
    };
    ui.add_space(8.0);
    ui.add(egui::Label::new(RichText::new(title).size(20.0).strong().color(pal().text)).wrap());
    ui.add(egui::Label::new(RichText::new(about).color(pal().muted)).wrap());
    // (1024 characters can be 1024 lines: they scroll in a box of their own instead of pushing the first message far down)
    egui::ScrollArea::vertical().id_salt("intro").max_height(INTRO_TEXT_H).auto_shrink([false, true]).show(ui, |ui| channel_texts(ui, c, view));
    let add = (c.kind == "O" || c.kind == "P") && c.delete_at == 0 && {
        ui.add_space(8.0);
        crate::kit::secondary(ui, "Add people", true)
    };
    ui.add_space(8.0);
    add
}

/// The member count button beside the title (a people icon and the number, once known).
// shortcut: the number is up to 5 minutes old (`BurnState`), drop it on `WsEvent::ChannelMember` if that matters.
fn member_button(ui: &mut egui::Ui, count: &str, width: f32) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(vec2(width, HEADER_BTN), Sense::click());
    let label = if count.is_empty() { "Members".to_string() } else { format!("{count} members") };
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
    #[cfg(test)]
    icons::SEEN.with(|s| s.borrow_mut().push(("Members".into(), rect)));
    let p = ui.painter();
    if r.hovered() {
        p.rect_filled(rect, 6, pal().strong.gamma_multiply(0.10));
    }
    if r.has_focus() {
        p.rect_stroke(rect.shrink(1.0), 6, Stroke::new(2.0, pal().accent), egui::StrokeKind::Inside);
    }
    let color = if r.hovered() { pal().text } else { pal().muted };
    icons::paint(p, egui::Rect::from_center_size(egui::pos2(rect.left() + 12.0, rect.center().y), vec2(16.0, 16.0)), Icon::People, color);
    p.text(egui::pos2(rect.left() + 23.0, rect.center().y), egui::Align2::LEFT_CENTER, count, FontId::proportional(13.0), color);
    r.on_hover_text(format!("{label}: show the people of this channel"))
}

impl App {
    /// The bar above the message list: title, member count, header or purpose (a click shows both in full) and the icon buttons (the ones that do not fit go into the "..." menu).
    pub(crate) fn channel_header(&mut self, ui: &mut egui::Ui, fa: &mut FrameActs) {
        // (no count is drawn for a direct message)
        if self.logged_in && let Some(id) = self.current.clone().filter(|id| self.channels.iter().any(|c| &c.id == id && c.kind != "D")) {
            self.want_burn_info(&id); // the member count of the open channel (asked at most every few minutes)
        }
        let can_mark = self.can_add_bookmark();
        let cur = self.current.as_ref().and_then(|id| self.channels.iter().find(|c| &c.id == id));
        let title = cur.map(|c| format!("{} {}", if c.kind == "D" { "@" } else { "#" }, self.label(c)));
        let (purpose, is_header) = cur.map(details::top_text).unwrap_or_default();
        // the other person of a direct message (me, in a note to self): their picture and name open the profile card
        let person = cur.filter(|c| c.kind == "D").and_then(|c| dm_other(&c.name, self.my_id())).filter(|id| api::safe_id(id).is_ok()).map(String::from);
        // public and private channels can be left or archived (never direct or group messages)
        let leavable = cur.filter(|c| c.kind == "O" || c.kind == "P").map(|c| (c.id.clone(), clean_name(&self.label(c)), c.kind == "P"));

        egui::Panel::top("chead")
            .exact_size(56.0)
            .frame(egui::Frame::new().fill(pal().ground).inner_margin(Margin::symmetric(24, 0)))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    // The title is never overlapped (it is cut with an ellipsis only when it alone fills the bar); the icons take what is left
                    // beside a minimum of room for the purpose, and the ones that do not fit go into the "..." menu, the leftmost first.
                    let full = ui.available_width();
                    let shown_title = title.as_deref().unwrap_or("matterless");
                    let title_w = ui.painter().layout_no_wrap(shown_title.to_string(), FontId::proportional(16.0), pal().text).size().x.ceil() + 2.0;
                    let title_w = title_w.min((full - 44.0).max(24.0));
                    if let (Some(id), Some(c)) = (&person, cur) {
                        if !self.pics.avatars.contains_key(id) {
                            self.pics.want_avatars.borrow_mut().push(id.clone());
                        }
                        let (rect, pic) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::CLICK); // (no Tab stop: the name is one)
                        avatar_at(ui, rect, id, &self.label(c), avatar_texture(&self.pics.avatars, id));
                        self.pics.avatars_drawn.borrow_mut().insert(id.clone(), self.frame); // (on screen: keep it from being evicted)
                        #[cfg(test)]
                        icons::SEEN.with(|s| s.borrow_mut().push(("title-avatar".into(), rect)));
                        if pic.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("View profile").clicked() {
                            fa.open_profile = Some(id.clone());
                        }
                        ui.add_space(6.0);
                    }
                    let title_w = title_w.min(ui.available_width()); // (the picture took its share of a very narrow bar)
                    ui.allocate_ui_with_layout(vec2(title_w, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let sense = if person.is_some() { Sense::click() } else { Sense::hover() };
                        let r = ui.add(egui::Label::new(RichText::new(shown_title).size(16.0).strong()).truncate().sense(sense));
                        #[cfg(test)]
                        icons::SEEN.with(|s| s.borrow_mut().push(("title".into(), r.rect)));
                        let Some(id) = &person else {
                            r.on_hover_text(shown_title);
                            return;
                        };
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{shown_title}: view profile")));
                        if r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("{shown_title}: view profile")).clicked() {
                            fa.open_profile = Some(id.clone());
                        }
                    });
                    ui.add_space(8.0);
                    // direct messages have two people: no button
                    let mut counted = 0.0;
                    if let Some(c) = cur.filter(|c| c.kind != "D") {
                        let count = self.burn.members.get(&c.id).map(i64::to_string).unwrap_or_default();
                        let width = if count.is_empty() { 24.0 } else { 27.0 + ui.painter().layout_no_wrap(count.clone(), FontId::proportional(13.0), pal().muted).size().x.ceil() };
                        // in a narrow bar the text and the icons come first ("Details" lists the people too)
                        if ui.available_width() - width >= HEADER_PURPOSE_MIN + HEADER_BTN {
                            if member_button(ui, &count, width).clicked() {
                                fa.open_details = true;
                            }
                            ui.add_space(8.0);
                            counted = width + 8.0;
                        }
                    }
                    // (the header text gives way to the count button before an icon does)
                    let room = ui.available_width() - if purpose.is_empty() { 0.0 } else { (HEADER_PURPOSE_MIN - counted).max(60.0) };
                    let slots = ((room + 2.0) / (HEADER_BTN + 2.0)).floor().max(0.0) as usize;
                    let (fav, muted) = self.current.as_deref().map_or((false, false), |id| (self.fav.favs.contains(id), self.fav.muted.contains(id)));
                    // left to right; the code says what a click does. The names are the same in every state (the state is in `on`).
                    struct Item {
                        icon: Icon,
                        name: &'static str,
                        menu: &'static str,
                        tip: &'static str,
                        on: bool,
                        toggle: bool,
                        code: u8,
                    }
                    let it = |icon, name, menu, tip, on, toggle, code| Item { icon, name, menu, tip, on, toggle, code };
                    let prim: Vec<Item> = if cur.is_some() {
                        vec![
                            it(Icon::BellDot, "Notifications", "Notifications…", "Desktop notifications and unread marks for this channel", false, false, 2),
                            it(Icon::BellOff, "Mute", if muted { "Unmute" } else { "Mute" }, if muted { "Muted: only mentions mark it unread and nothing notifies. Click to unmute" } else { "Muted channels only show unread marks for mentions and send no desktop notifications" }, muted, true, 1),
                            it(if fav { Icon::StarFill } else { Icon::Star }, "Favorite", if fav { "Unfavorite" } else { "Favorite" }, if fav { "A favorite: listed at the top of the sidebar. Click to remove" } else { "Favorites are listed at the top of the sidebar" }, fav, true, 0),
                            it(Icon::Pin, "Pinned messages", "Pinned messages", "Pinned messages in this channel", false, false, 5),
                            it(Icon::File, "Files", "Files", "Files shared in this channel", false, false, 6),
                            it(Icon::Info, "Details", "Channel details", "Header, purpose and members of this channel", false, false, 7),
                        ]
                    } else {
                        vec![]
                    };
                    let extra: Vec<(&str, u8)> = if leavable.is_some() { vec![("Leave channel", 3), ("Archive channel", 4)] } else { vec![] };
                    // (the bar has its own "+", but it is only there once a channel has a bookmark)
                    let marks: &[(&str, u8)] = if can_mark { &[("Add link bookmark…", 8), ("Add file bookmark…", 9)] } else { &[] };
                    let more = !extra.is_empty() || !marks.is_empty();
                    let shown_n = if slots >= prim.len() + usize::from(more) { prim.len() } else { prim.len().min(slots.saturating_sub(1)) };
                    let hidden = &prim[..prim.len() - shown_n];
                    let has_menu = !hidden.is_empty() || more;
                    let n_btn = (shown_n + usize::from(has_menu)) as f32;
                    let group_w = (n_btn * (HEADER_BTN + 2.0) - 2.0).max(0.0);
                    let mut picked = None;
                    // The purpose first (it takes what the icons leave), then the icons left to right, so that Tab follows the picture.
                    let purpose_w = (ui.available_width() - group_w - 8.0).max(0.0);
                    ui.allocate_ui_with_layout(vec2(purpose_w, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_min_width(purpose_w); // else the box shrinks to its text and the icons would not sit at the right edge
                        let Some(c) = cur.filter(|_| !purpose.is_empty()) else { return };
                        // a click beside the links of the text is one on all of it
                        let r = ui.scope_builder(egui::UiBuilder::new().id_salt("purpose").sense(Sense::click()), |ui| {
                            if is_header {
                                markdown_line(ui, &format!("Bar:{}", c.id), capped(&c.header), &crate::view_of!(self, false, false, None));
                            } else {
                                ui.add(egui::Label::new(RichText::new(&purpose).size(13.0).color(pal().faint)).truncate().selectable(false));
                            }
                        });
                        let r = r.response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Show the whole header and purpose");
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &purpose));
                        kit::focus_ring(ui, &r);
                        #[cfg(test)]
                        icons::SEEN.with(|s| s.borrow_mut().push(("purpose".into(), r.rect)));
                        egui::Popup::from_toggle_button_response(&r).id(egui::Id::NULL.with(("chead_text", &c.id))).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).width(440.0).show(|ui| {
                            let view = crate::view_of!(self, false, false, None);
                            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                                ui.set_width(440.0);
                                channel_texts(ui, c, &view);
                            });
                        });
                    });
                    // the icons sit in a group of their own at the bar's right edge (exact, whatever the spacing before them)
                    let bar = ui.max_rect();
                    let group = egui::Rect::from_min_size(egui::pos2(bar.right() - group_w, bar.center().y - HEADER_BTN / 2.0), vec2(group_w, HEADER_BTN));
                    let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(group).layout(egui::Layout::left_to_right(egui::Align::Center)));
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for item in &prim[prim.len() - shown_n..] {
                        let tip = format!("{}: {}", item.name, item.tip);
                        let r = if item.toggle { icons::toggle(ui, item.icon, item.name, &tip, item.on, egui::Role::Button) } else { icons::action(ui, item.icon, item.name, &tip) };
                        if r.clicked() {
                            picked = Some(item.code);
                        }
                    }
                    if has_menu {
                        let id = ui.make_persistent_id("chead_more");
                        let r = icons::toggle(ui, Icon::More, "More actions", "More actions", egui::Popup::is_id_open(ui.ctx(), id.with("p")), egui::Role::Button);
                        egui::Popup::menu(&r).id(id.with("p")).show(|ui| {
                            crate::kit::menu(ui);
                            for item in hidden {
                                if ui.button(item.menu).on_hover_text(item.tip).clicked() {
                                    picked = Some(item.code);
                                }
                            }
                            for (label, code) in marks {
                                if ui.button(*label).clicked() {
                                    picked = Some(*code);
                                }
                            }
                            if (!hidden.is_empty() || !marks.is_empty()) && !extra.is_empty() {
                                crate::kit::menu_separator(ui);
                            }
                            for (label, code) in &extra {
                                // the two extras leave or archive the channel
                                if crate::kit::menu_danger(ui, label) {
                                    picked = Some(*code);
                                }
                            }
                        });
                    }
                    let id = self.current.clone().unwrap_or_default();
                    match picked {
                        Some(0) => fa.toggle_fav = Some(id),
                        Some(1) => fa.toggle_muted = Some(id),
                        Some(2) => fa.open_notif = Some(id),
                        Some(3) => fa.ask_leave = Some(false),
                        Some(4) => fa.ask_leave = Some(true),
                        Some(5) => fa.open_pinned = true,
                        Some(6) => fa.open_files = true,
                        Some(7) => fa.open_details = true,
                        Some(n @ (8 | 9)) => fa.add_bookmark = Some(n == 9),
                        _ => {}
                    }
                });
            });
        fa.title = title;
        fa.leavable = leavable;
    }

    /// The message list: the unread line, the rows near the view, scroll anchoring and the "Jump to latest" button.
    pub(crate) fn center_panel(&mut self, ui: &mut egui::Ui, fa: &mut FrameActs) {
        let slot = self.media.inline.as_ref().map(youtube::Slot::new);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(pal().ground).inner_margin(Margin::symmetric(24, 12))).show(ui, |ui| {
            if self.current.is_none() {
                ui.centered_and_justified(|ui| ui.label(RichText::new("Pick a channel to start").size(18.0).color(pal().muted)));
                return;
            }
            let view = crate::view_of!(self, self.any_modal(), true, slot.as_ref()); // live: a picker may have opened since the frame began
            let me_line = self.my_id().to_string();
            let line = self.unread_state.line;
            let my_name = self.me.as_ref().map_or("", |m| m.username.as_str()).to_string();
            let shown = channel_posts(&self.posts, self.settings.hide_join_leave.then_some(my_name.as_str()));
            let now = jiff::Timestamp::now().to_zoned_datetime(dates::here());
            self.list.heights.filter(self.settings.hide_join_leave, now.time_zone());
            // "Today" and "Yesterday" change at midnight, also in a window nobody touches
            if !shown.is_empty() {
                ui.ctx().request_repaint_after(settings::until_midnight(&now));
            }
            let line_at = line.and_then(|l| unread::line_index(&shown, &me_line, l.boundary, l.mine));
            let line_id = line_at.map(|n| shown[n].id.clone());
            if line_id != self.unread_state.line_id {
                // the line is part of its row's height: only the two rows it leaves and joins are measured again
                for old in [self.unread_state.line_id.take(), line_id.clone()].into_iter().flatten() {
                    self.list.heights.remove(&old);
                }
                self.unread_state.line_id = line_id;
            }
            // Switching channel fades the list in (opacity only: no layout moves, so the unread jump and stick-to-bottom are untouched).
            ui.multiply_opacity(motion::enter(ui.ctx(), egui::Id::NULL.with("m_chan"), motion::key(&(&self.current, !self.posts.is_empty())), motion::SWITCH));
            let mut area = egui::ScrollArea::vertical().id_salt("channel_scroll").stick_to_bottom(!self.in_past()).auto_shrink(false);
            if line_at.is_none() && !shown.is_empty() {
                self.unread_state.scroll = false; // no line to seek (it went away): the in-frame correction must not stay off
            }
            if self.unread_state.scroll && line_at.is_some() {
                ui.multiply_opacity(0.0); // the list is not shown while it searches for the unread line (a few frames): it would jump about
            }
            if let Some(y) = self.list.anchor.fix.take() {
                area = area.vertical_scroll_offset(y); // rows above the first visible one were re-measured last frame: put it back
            }
            let (mut shift, mut jumped, mut comp) = (0.0f32, false, 0.0f32);
            let mut line_at_y: Option<(f32, f32)> = None; // (where the unread line was drawn, where the content starts), to scroll there
            // the newest page is in and nothing older is left: this is where the channel begins
            let begins = self.current.as_ref().filter(|_| self.list.known && !self.list.more).and_then(|id| self.channels.iter().find(|c| &c.id == id)).map(|c| (c, clean_to(&self.label(c), 64)));
            let arrived = std::mem::take(&mut self.list.anchor.arrived);
            let scroll = area.show(ui, |ui| {
                let origin = ui.cursor().top();
                if let Some((c, name)) = &begins {
                    fa.open_details |= channel_intro(ui, c, name, &view);
                }
                if self.list.more {
                    ui.vertical_centered(|ui| {
                        if self.list.loading_older.is_some() {
                            ui.label(RichText::new("Loading…").color(pal().faint));
                        } else if self.posts.len() >= HISTORY_MAX {
                            ui.label(RichText::new("Older messages are loaded. Open the channel again to start from the latest.").color(pal().faint));
                        } else if ui.button("Load earlier messages").clicked() {
                            fa.load_older = true;
                        }
                    });
                }
                let mut prev: Option<&Post> = None;
                // Laying out formatted text is not free: rows well outside the visible area are replaced by a gap of their last known height.
                let mut clip = ui.clip_rect();
                let width = ui.available_width();
                // A cold list that sticks to the bottom (a channel just opened) starts from its newest rows, with the rest estimated.
                let cold = self.list.heights.is_empty() && self.list.at_bottom && !shown.is_empty(); // an empty or loading channel has nothing to lay out
                if cold {
                    clip = rowcache::bottom_window(clip, ui.cursor().top(), shown.iter().copied(), width);
                    ui.ctx().request_repaint(); // this frame was laid out before the scroll area went to the bottom: the next one follows at once
                }
                // A width change keeps the old heights as estimates: only rows near the view are measured again (see `rowcache`).
                let named = shown.len() < a11y::KEEP_ALL_ROWS && a11y::tree_on(ui.ctx());
                let margin = if self.list.heights.begin(ui.available_width()) { rowcache::MARGIN_RESIZING } else { rowcache::MARGIN };
                #[cfg(test)]
                ui.ctx().data_mut(|d| d.remove::<Vec<(String, f32)>>(egui::Id::NULL.with("t_rows"))); // one pass's rows only
                let mut first_visible: Option<(String, f32)> = None;
                let asked = a11y::asked_for(ui.ctx());
                let mut tops = Vec::with_capacity(shown.len()); // where each row starts, from the top of the content
                let scroll_to = self.jump.as_ref().and_then(|j| j.scroll(self.now));
                let ids = (shown.last().map(|p| p.id.as_str()), shown.len().checked_sub(2).map(|i| shown[i].id.as_str()));
                self.list.fresh.see(self.current.as_deref().unwrap_or(""), ids.0, ids.1, ui.input(|i| i.time));
                // Rows above the view that were estimated and are now measured change the height of everything below them. The change is taken out
                // of the space in front of the next row that starts above the view (the overlap or hole it makes is out of sight), so nothing on screen
                // moves this frame, and the scroll offset follows next frame.
                let wanted_jump = scroll_to.is_some() || self.unread_state.scroll;
                let steady = !cold && !self.list.at_bottom && !wanted_jump;
                let mut drift = 0.0f32;
                // Rows arrived above: the ones just above the anchor row are measured now, wherever the old offset puts them, so the
                // correction is exact and shown by the second pass of this frame.
                // shortcut: 8 rows cover what is above an anchor near the top of the view (where `keep` finds it); one far down may settle a frame later.
                let kept = arrived.then(|| shown.iter().position(|p| self.list.anchor.hold.as_ref() == Some(&p.id))).flatten();
                for (n, p) in shown.iter().copied().enumerate() {
                    let mut row_top = ui.cursor().top();
                    let old = self.list.heights.height(&p.id, || rowcache::raw(p, prev, width));
                    let pending = drift - comp;
                    if steady && pending != 0.0 {
                        // a hole (negative) may reach only up to the top of the view; an overlap (positive) needs the row to start above it
                        let room = clip.top() - row_top;
                        let amount = if pending > 0.0 { if room >= 0.0 { pending } else { 0.0 } } else { pending.max(-room.max(0.0)) };
                        if amount != 0.0 {
                            ui.add_space(-amount);
                            (comp, row_top) = (comp + amount, ui.cursor().top());
                        }
                    }
                    if let Some(d) = self.list.anchor.shift(&p.id, row_top - origin + comp) {
                        shift = d;
                    }
                    tops.push(row_top - origin + comp);
                    let wanted = scroll_to == Some(p.id.as_str()) || (line_at == Some(n) && self.unread_state.scroll) // a jump needs its row drawn
                        || kept.is_some_and(|k| n <= k && k - n < 8);
                    if !wanted && self.list.heights.culled(old, row_top, clip, margin) {
                        skip_row(ui, p, old, named, &view, &mut fa.ask);
                        prev = Some(p);
                        continue;
                    }
                    let day = |p: &Post| when(p.create_at).map(|d| d.date());
                    let t = day(p);
                    let new_day = t != prev.and_then(day);
                    if prev.is_none() || new_day {
                        ui.add_space(8.0);
                        day_divider(ui, &t.map(|d| settings::day_label(d, now.date())).unwrap_or_default());
                        ui.add_space(8.0);
                    }
                    if line_at == Some(n) {
                        if self.unread_state.scroll {
                            // the channel opened with unread messages: start at the first one. Asked again each frame until the line is at the top
                            // (see below): rows above it are measured on the way and move it.
                            (jumped, line_at_y) = (true, Some((ui.cursor().top(), origin)));
                            ui.scroll_to_cursor_animation(Some(egui::Align::TOP), egui::style::ScrollAnimation::none());
                        }
                        #[cfg(test)]
                        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::NULL.with("t_line"), ui.cursor().top())); // the unread-line test reads it
                        new_messages_line(ui);
                        ui.add_space(4.0);
                    }
                    let grouped = !new_day && line_at != Some(n) && rowcache::grouped(prev, p);
                    // a stable id per post, so widget state (code-block scrolling, copy buttons) does not shift when rows are culled
                    let (open, fade) = (ui.opacity(), self.list.fresh.alpha(ui.ctx(), &p.id, ui.input(|i| i.time)));
                    ui.set_opacity(open * fade);
                    if p.is_system() {
                        draw_notice(ui, p, &view);
                    } else {
                        fa.actions.push(ui.push_id(&p.id, |ui| draw_post(ui, p, grouped, &view, &mut fa.ask, true)).inner);
                    }
                    ui.set_opacity(open);
                    ui.add_space(self.settings.density.gap(grouped, 14.0));
                    let h = ui.cursor().top() - row_top;
                    #[cfg(test)]
                    ui.ctx().data_mut(|d| d.get_temp_mut_or_default::<Vec<(String, f32)>>(egui::Id::NULL.with("t_rows")).push((p.id.clone(), row_top))); // the scroll-jolt test reads it
                    self.list.heights.insert(&p.id, h);
                    if steady && ui.cursor().top() <= clip.top() {
                        drift += h - old; // entirely above the view
                    }
                    if first_visible.is_none() && row_top + h > clip.top() {
                        first_visible = Some((p.id.clone(), row_top - origin + comp)); // (from the top of the content: what is above the rows may change)
                    }
                    if scroll_to == Some(p.id.as_str()) {
                        jumped = true;
                        ui.scroll_to_rect(egui::Rect::from_x_y_ranges(ui.min_rect().x_range(), row_top..=ui.cursor().top()), Some(egui::Align::Center));
                    }
                    prev = Some(p);
                }
                if let Some(w) = self.list.window.as_ref().filter(|w| !w.seeking && self.posts.len() < HISTORY_MAX) {
                    ui.vertical_centered(|ui| {
                        if w.asked.is_some() {
                            ui.label(RichText::new("Loading…").color(pal().faint));
                        } else {
                            fa.load_newer |= ui.button("Load newer messages").clicked();
                        }
                        ui.add_space(40.0); // clear of the "Jump to latest" button
                    });
                }
                // after the rows, so they never enter the height cache; a failed reply shows here too while its thread is closed
                let open = self.thread.as_ref().map(|t| t.root.as_str());
                let here = self.send.unsent.iter().filter(|u| self.current.as_ref() == Some(&u.channel) && (u.root.is_empty() || u.error.is_some() && open != Some(u.root.as_str())));
                crate::outbox::rows(ui, here, &mut fa.unsent);
                if std::mem::take(&mut self.unread_state.jump) {
                    jumped = true;
                    ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
                }
                // a row brought into view by the focus or a screen reader is the one to hold in place while the rows around it are measured: in
                // this frame and the next, since egui scrolls one frame later (for a control outside the rows: the row nearest to it)
                let near = a11y::reveal(ui).and_then(|y| shown.get(tops.partition_point(|t| *t <= y - origin).saturating_sub(1))).map(|p| p.id.clone());
                let asked = asked.or_else(|| a11y::focused_now(ui.ctx())).and_then(|node| shown.iter().find(|p| row_id(ui, p).accesskit_id() == node)).map(|p| p.id.clone()).or(near);
                let hold = std::mem::replace(&mut self.list.anchor.hold, asked.clone());
                let held = asked.or(hold).and_then(|id| shown.iter().position(|p| p.id == id)).map(|n| (shown[n].id.clone(), tops[n]));
                match held.or(first_visible) {
                    Some((id, y)) if !jumped => self.list.anchor.set(&id, y),
                    _ => self.list.anchor.reset(), // a jump moves the view on purpose: no correction against the old place
                }
            });
            #[cfg(test)]
            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::NULL.with("t_list"), (scroll.inner_rect, scroll.state.unclamped_offset().y, scroll.content_size.y))); // the bounce test reads it
            // with a "New messages" line, a way back down once the list is not at the bottom
            let at_bottom = scroll.state.unclamped_offset().y + scroll.inner_rect.height() >= scroll.content_size.y - 8.0;
            let latest = !self.in_past();
            self.list.at_bottom = at_bottom && latest;
            if let Some((y, origin)) = line_at_y {
                // done when the line was drawn at the top (egui leaves it 4 points below), is too near the end of the list to get there, or after
                // 30 tries
                self.unread_state.seek += 1;
                if (-1.0..=6.0).contains(&(y - scroll.inner_rect.top())) || (y - origin) + scroll.inner_rect.height() >= scroll.content_size.y || self.unread_state.seek > 30 {
                    self.unread_state.scroll = false;
                } else {
                    ui.ctx().request_repaint();
                }
            }
            if shift == 0.0 {
                shift = comp; // no anchor row to compare (just after a jump): the measured rows above are the whole change
            }
            if shift.abs() > 0.5 && !at_bottom && !jumped {
                self.list.anchor.fix = Some((scroll.state.unclamped_offset().y + shift).max(0.0));
                if arrived {
                    ui.ctx().request_discard("rows arrived above the view"); // never show it at the old offset
                }
                ui.ctx().request_repaint();
            }
            if line_at.is_some() && !at_bottom || !latest {
                let label = self.latest_label();
                let size = vec2(if label.len() > 14 { 240.0 } else { 120.0 }, 28.0);
                let rect = egui::Rect::from_min_size(egui::pos2(scroll.inner_rect.center().x - size.x / 2.0, scroll.inner_rect.bottom() - size.y - 10.0), size);
                let btn = egui::Button::new(RichText::new(label).color(pal().on_accent).strong().size(12.5)).fill(pal().accent).corner_radius(14);
                if ui.put(rect, btn).clicked() {
                    (self.unread_state.jump, fa.to_latest) = (latest, !latest);
                    ui.ctx().request_repaint();
                }
            }
        });
        self.media.placed = slot.and_then(youtube::Slot::take); // where the playing card was drawn (None: its row was not drawn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::frames;

    fn press(at: egui::Pos2) -> Vec<egui::Event> {
        let click = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        vec![egui::Event::PointerMoved(at), click(true), click(false)]
    }

    #[test]
    fn the_member_count_says_how_many_and_opens_the_details() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = demo::app(&ctx, "main");
        let seen = frames(&mut app, vec![]);
        let at = |name: &str| seen.iter().find(|(l, _)| l == name).map(|(_, r)| *r).unwrap_or_else(|| panic!("no {name}"));
        assert!(at("title").right() < at("Members").left() && at("Members").right() < at("purpose").left(), "title, count, header text");
        let nodes = ctx.run_ui(Default::default(), |ui| app.main_ui(ui)).platform_output.accesskit_update.unwrap().nodes;
        assert!(nodes.iter().any(|(_, n)| n.role() == egui::Role::Button && n.label() == Some("4 members")));
        assert!(app.details.is_none());
        frames(&mut app, press(at("Members").center()));
        assert!(app.details.is_some());
    }

    /// Every icon button of the window's bars has a tooltip with its name.
    #[test]
    fn resting_on_an_icon_button_says_what_it_is() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        let seen = frames(&mut app, vec![]);
        let mut t = 100.0;
        for name in ["Notifications", "Mute", "Favorite", "Pinned messages", "Files", "Details", "More actions", "Members", "Settings", "Sign out", "Desktop alerts"] {
            let at = seen.iter().find(|(l, _)| l == name).unwrap_or_else(|| panic!("no {name}")).1.center();
            let mut top = None; // the text drawn last: a tooltip is above everything
            for n in 0..8 {
                t += 0.3;
                let events = if n == 0 { vec![egui::Event::PointerMoved(at)] } else { vec![] };
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))), time: Some(t), events, ..Default::default() };
                let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
                out.textures_delta.clear();
                top = out.shapes.iter().rev().find_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_lowercase()) } else { None });
            }
            assert!(top.as_ref().is_some_and(|t| t.contains(&name.to_lowercase())), "{name}: {top:?}");
        }
    }

    #[test]
    fn a_long_header_is_cut_before_it_is_laid_out() {
        assert_eq!(capped("short"), "short");
        assert_eq!(capped(&"é".repeat(5000)).chars().count(), details::HEADER_MAX);
    }

    #[test]
    fn a_header_of_a_thousand_lines_leaves_the_first_message_near() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        frames(&mut app, vec![]);
        app.posts.truncate(1);
        let mut height = |header: String| {
            let id = app.current.clone();
            app.channels.iter_mut().find(|c| Some(&c.id) == id.as_ref()).unwrap().header = header;
            frames(&mut app, vec![]);
            let (_, _, h): (egui::Rect, f32, f32) = ctx.data(|d| d.get_temp(egui::Id::NULL.with("t_list"))).unwrap();
            h
        };
        let (short, long) = (height("one line".into()), height("x\n\n".repeat(340)));
        assert!(long > short + 50.0 && long < short + INTRO_TEXT_H, "{short} {long}");
    }

    /// A click on the header text shows header and purpose as Markdown: images never, a disguised link is watched. The intro above the
    /// oldest message renders the same texts, only while the beginning is loaded.
    #[test]
    fn header_popup_and_intro_render_the_server_text_safely() {
        let ctx = egui::Context::default();
        let mut app = demo::app(&ctx, "main");
        frames(&mut app, vec![]);
        app.demo_tick(&ctx);
        let id = app.current.clone().unwrap();
        let c = app.channels.iter_mut().find(|c| c.id == id).unwrap();
        (c.header, c.purpose) = ("about ![x](https://evil.example/p.png) [bank.com](https://evil.example/)".into(), "**bold**".into());
        app.list.more = true; // no intro any more
        app.prepared.borrow_mut().clear();
        let seen = frames(&mut app, vec![]);
        assert!(!app.prepared.borrow().contains_key(&format!("Header:{id}")), "intro shown with older messages left");
        let at = seen.iter().find(|(l, _)| l == "purpose").map(|(_, r)| r.left_center() + vec2(4.0, 0.0)).expect("the header text is drawn");
        frames(&mut app, press(at));
        let prepared = app.prepared.borrow().get(&format!("Header:{id}")).map(|p| p.out.clone()).expect("the popup drew the header");
        assert!(!prepared.contains("!["), "{prepared}");
        assert!(app.links.guard.borrow().contains_key("https://evil.example/"));
        // the oldest message is loaded: the intro draws the texts with the popup closed
        app.prepared.borrow_mut().clear();
        app.list.more = false;
        app.list.known = true;
        app.current = None; // (closes the popup's channel)
        frames(&mut app, vec![]);
        app.current = Some(id.clone());
        app.prepared.borrow_mut().clear();
        frames(&mut app, vec![]);
        assert!(app.prepared.borrow().contains_key(&format!("Header:{id}")));
    }

    /// In the bar itself a link of the header opens (asked about first when it hides where it goes), and beside it the popup does.
    #[test]
    fn links_in_the_header_line_open_and_the_rest_shows_the_popup() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = demo::app(&ctx, "main");
        frames(&mut app, vec![]);
        app.demo_tick(&ctx);
        let id = app.current.clone().unwrap();
        app.channels.iter_mut().find(|c| c.id == id).unwrap().header = "Build\n\nstatus [docs](https://docs.example/) and [bank.com](https://evil.example/)".into();
        app.list.more = true; // no intro
        frames(&mut app, vec![]);
        let mut nodes = || ctx.run_ui(Default::default(), |ui| app.main_ui(ui)).platform_output.accesskit_update.unwrap().nodes;
        nodes();
        let nodes = nodes();
        assert!(nodes.iter().any(|(_, n)| n.role() == egui::Role::Button && n.label() == Some("Build status docs and bank.com")));
        let link = |name: &str| nodes.iter().find(|(_, n)| n.role() == egui::Role::Link && n.label().or(n.value()) == Some(name)).and_then(|(_, n)| n.bounds()).map(|b| egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)).unwrap_or_else(|| panic!("no link {name}"));
        let (docs, bank) = (link("docs"), link("bank.com"));
        assert_eq!(docs.y, bank.y, "one line");
        let popup = egui::Id::NULL.with(("chead_text", &id));
        let mut click = |at| {
            let mut opened = vec![];
            for events in [vec![egui::Event::PointerMoved(at)], press(at), vec![]] {
                let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                    app.main_ui(ui);
                    app.guard_links(ui.ctx());
                });
                out.textures_delta.clear();
                opened.extend(out.platform_output.commands.into_iter().filter_map(|c| if let egui::OutputCommand::OpenUrl(u) = c { Some(u.url) } else { None }));
            }
            (opened, app.links.ask.take(), egui::Popup::is_id_open(&ctx, popup))
        };
        assert_eq!(click(docs), (vec!["https://docs.example/".to_string()], None, false));
        assert_eq!(click(bank), (vec![], Some(("bank.com".into(), "https://evil.example/".into())), false));
        assert_eq!(click(docs - vec2(40.0, 0.0)), (vec![], None, true));
    }
}
