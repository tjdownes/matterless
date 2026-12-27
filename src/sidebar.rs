// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The sidebar: the channel rows (`sidebar_row`, its lead picture or icon and presence dot), section titles, the order of the four lists,
//! and the footer height.

use crate::api::Channel;
use crate::favorites::{self, Section};
use crate::settings::pal;
use crate::{App, icons};
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, RichText, Sense, Stroke, vec2};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Height of the sidebar footer: your picture and name, and beside them the alerts switch, Settings and sign out.
pub(crate) const SIDEBAR_FOOT: f32 = 48.0;
/// Height of the sidebar's header (team name, About) above its divider.
pub(crate) const SIDEBAR_HEAD: f32 = 56.0;

#[derive(PartialEq, Clone, Copy)]
pub(crate) enum Glyph {
    Hash,
    Ring,
    Dot,
    /// A person's presence (direct messages).
    Person(Presence),
}

/// Whether someone is around. Anything the server says that we do not know counts as offline.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Presence {
    Online,
    Away,
    Dnd,
    Offline,
}

impl Presence {
    pub(crate) fn parse(s: &str) -> Presence {
        match s {
            "online" => Presence::Online,
            "away" => Presence::Away,
            "dnd" => Presence::Dnd,
            _ => Presence::Offline,
        }
    }
}

/// What a sidebar row marks besides its name: a muted channel, and an unsent message waiting in it.
#[derive(Default, Clone, Copy)]
pub(crate) struct RowFlags<'a> {
    pub(crate) muted: bool,
    pub(crate) draft: bool,
    /// Picture or icon in front of the name instead of the plain glyph (spec 065).
    pub(crate) art: Option<RowArt>,
    /// The row has a "…" menu button: the badge makes room for it while the row is hot.
    pub(crate) more: bool,
    /// The row can be dragged to another place (the server's categories): it senses drags and says so to a screen reader.
    pub(crate) drag: bool,
    /// The person's custom status emoji ("" for none): the character, or the name of the custom one that `status_pic` shows.
    pub(crate) status: &'a str,
    pub(crate) status_pic: Option<egui::load::SizedTexture>,
}

/// A small picture in a line of text, its left middle at `at`.
pub(crate) fn paint_picture(p: &egui::Painter, at: egui::Pos2, t: egui::load::SizedTexture) {
    p.image(t.id, Align2::LEFT_CENTER.anchor_size(at, t.size), egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);
}

/// Ids of a row's "…" button and its menu, derived from the row's own.
pub(crate) fn more_id(row: egui::Id) -> egui::Id {
    row.with("more")
}
pub(crate) fn menu_id(row: egui::Id) -> egui::Id {
    row.with("menu")
}

/// The row (or title) shows its "…": the pointer is over it, it or its button has the keyboard focus, or its menu is open.
pub(crate) fn row_hot(ui: &egui::Ui, r: &egui::Response) -> bool {
    ui.rect_contains_pointer(r.rect) || r.has_focus() || ui.memory(|m| m.has_focus(more_id(r.id))) || egui::Popup::is_id_open(ui.ctx(), menu_id(r.id))
}

/// What `sidebar_row` needs to paint a row's lead: its kind, and for a direct message the picture (if loaded) and the fallback colour.
#[derive(Clone, Copy)]
pub(crate) struct RowArt {
    pub(crate) lead: icons::Lead,
    pub(crate) pic: Option<egui::TextureId>,
    pub(crate) color: Color32,
    pub(crate) presence: Presence,
}

/// Height of every sidebar row (`chan_row` replaces rows outside the view by a gap of this height).
pub(crate) const ROW_H: f32 = 32.0;

/// One 32px sidebar row, painted by hand to match the mock-up. True when clicked.
pub(crate) fn sidebar_row(ui: &mut egui::Ui, label: &str, glyph: Glyph, active: bool, unread: bool, badge: i64, flags: RowFlags) -> egui::Response {
    sidebar_row_hot(ui, label, glyph, active, unread, badge, flags).0
}

/// `sidebar_row`, and whether the row is hot (shows its "…"; always false without `flags.more`), worked out once.
pub(crate) fn sidebar_row_hot(ui: &mut egui::Ui, label: &str, glyph: Glyph, active: bool, unread: bool, badge: i64, flags: RowFlags) -> (egui::Response, bool) {
    let RowFlags { muted, draft, art, more, drag, status, status_pic } = flags;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), if drag { Sense::click_and_drag() } else { Sense::click() });
    let presence = match glyph {
        Glyph::Person(Presence::Online) => ", online",
        Glyph::Person(Presence::Away) => ", away",
        Glyph::Person(Presence::Dnd) => ", do not disturb",
        Glyph::Person(Presence::Offline) => ", offline",
        _ => "",
    };
    let kind = art.map_or("", |a| a.lead.prefix());
    resp.widget_info(|| {
        let count = if badge > 0 { format!(", {badge} mentions") } else if unread { ", unread".into() } else { String::new() };
        egui::WidgetInfo::selected(egui::Role::Button, true, active, format!("{kind}{label}{}{status}{presence}{count}{}{}{}", if status.is_empty() { "" } else { " " }, if muted { ", muted" } else { "" }, if draft { ", draft" } else { "" }, if drag { ", draggable: drag to reorder, or use the row menu" } else { "" }))
    });
    let hot = more && row_hot(ui, &resp);
    let h = crate::motion::hover(ui.ctx(), "side_row", resp.id, resp.hovered() && !active);
    let bg = if active { pal().raised } else { pal().raised.gamma_multiply(0.5 * h) };
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius::same(6), bg);
    let c = rect.left_center() + vec2(18.0, 0.0);
    match art {
        Some(a) => paint_lead(ui, &p, c, a, label, pal().panel.blend(bg), muted), // the dot's ring is the row's colour, opaque
        None => match glyph {
            Glyph::Hash => drop(p.text(c, Align2::CENTER_CENTER, "#", FontId::proportional(15.0), pal().faint)),
            Glyph::Ring => drop(p.circle_stroke(c, 4.0, Stroke::new(1.5, pal().faint))),
            Glyph::Dot => drop(p.circle_filled(c, 4.5, pal().faint)),
            Glyph::Person(Presence::Online) => drop(p.circle_filled(c, 4.5, pal().online)),
            Glyph::Person(Presence::Away) => drop(p.circle_filled(c, 4.5, pal().away)),
            Glyph::Person(Presence::Dnd) => drop(p.circle_filled(c, 4.5, pal().busy)),
            Glyph::Person(Presence::Offline) => drop(p.circle_stroke(c, 4.0, Stroke::new(1.5, pal().faint))),
        },
    }
    let loud = unread && (!muted || badge > 0);
    if loud {
        // a bar, so unread does not rest on colour alone (on some themes the two text colours are nearly the same)
        p.rect_filled(egui::Rect::from_center_size(rect.left_center() + vec2(1.5, 0.0), vec2(3.0, 16.0)), CornerRadius::same(2), pal().text);
    }
    let col = if loud && !active { crate::settings::extra().unread.unwrap_or(pal().text) } else if active { pal().text } else if muted { pal().faint } else { pal().muted };
    let at = rect.left_center() + vec2(34.0, 0.0);
    if status.is_empty() {
        p.text(at, Align2::LEFT_CENTER, label, FontId::proportional(14.0), col);
    } else {
        // the name is cut short so the emoji after it, and what stands at the row's right, stay in view
        let room = rect.width() - 34.0 - 30.0 - if badge > 0 { 34.0 } else { 0.0 } - if muted { 20.0 } else { 0.0 } - if draft { 36.0 } else { 0.0 } - if more { 24.0 } else { 0.0 };
        let mut job = egui::text::LayoutJob::simple_singleline(label.to_string(), FontId::proportional(14.0), col);
        job.wrap = egui::text::TextWrapping::truncate_at_width(room.max(0.0));
        let g = p.layout_job(job);
        let w = g.size().x;
        p.galley(at - vec2(0.0, g.size().y / 2.0), g, col);
        let at = at + vec2(w + 6.0, 0.0);
        match status_pic {
            Some(t) => paint_picture(&p, at, t),
            None => drop(p.text(at, Align2::LEFT_CENTER, status, FontId::proportional(13.0), col)),
        }
    }
    let shift = if more { 24.0 * crate::motion::hover(ui.ctx(), "row_shift", resp.id, hot) } else { 0.0 }; // (bounded: only the hot row and the last three own state)
    let mut right = rect.right() - 10.0 - shift;
    if badge > 0 {
        let g = p.layout_no_wrap(badge.to_string(), FontId::proportional(11.0), pal().on_accent);
        let pill = egui::Rect::from_center_size(rect.right_center() - vec2(10.0 + shift + g.size().x / 2.0 + 6.0, 0.0), vec2(g.size().x + 14.0, 17.0));
        p.rect_filled(pill, CornerRadius::same(9), pal().accent);
        p.galley(pill.center() - g.size() / 2.0, g, pal().on_accent);
        right = pill.left() - 6.0;
    }
    if muted {
        icons::paint(&p, egui::Rect::from_center_size(egui::pos2(right - 7.0, rect.center().y), vec2(14.0, 14.0)), icons::Icon::BellOff, pal().faint);
        right -= 20.0;
    }
    if draft {
        p.text(egui::pos2(right, rect.center().y), Align2::RIGHT_CENTER, "Draft", FontId::proportional(11.0), pal().faint); // an unsent message waits here
    }
    crate::kit::focus_ring_in(ui, &resp);
    if let Glyph::Person(p) = glyph {
        let what = match p {
            Presence::Online => "Online",
            Presence::Away => "Away",
            Presence::Dnd => "Do not disturb",
            Presence::Offline => "Offline",
        };
        return (resp.on_hover_text(what), hot);
    }
    (resp, hot)
}

/// A sidebar row's lead (spec 065): a 20 px round picture (initials on a colour until it loads) with the presence dot, a drawn icon,
/// or the member count of a group. `ring` is the row's colour behind the dot.
pub(crate) fn paint_lead(ui: &egui::Ui, p: &egui::Painter, c: egui::Pos2, art: RowArt, label: &str, ring: Color32, muted: bool) {
    let rect = egui::Rect::from_center_size(c, vec2(20.0, 20.0));
    let ink = if muted { pal().faint.gamma_multiply(0.6) } else { pal().faint };
    match art.lead {
        icons::Lead::Icon(i) => icons::paint(p, egui::Rect::from_center_size(c, vec2(16.0, 16.0)), i, ink),
        icons::Lead::Group(n) => {
            p.circle_filled(c, 10.0, pal().raised);
            p.text(c, Align2::CENTER_CENTER, if n > 9 { "9+".to_string() } else { n.to_string() }, FontId::proportional(11.0), ink);
        }
        icons::Lead::Person => {
            match art.pic {
                Some(t) => egui::Image::new((t, rect.size())).corner_radius(10).tint(if muted { Color32::from_white_alpha(130) } else { Color32::WHITE }).paint_at(ui, rect),
                None => {
                    p.circle_filled(c, 10.0, art.color);
                    p.text(c, Align2::CENTER_CENTER, sidebar_initial(label).encode_utf8(&mut [0; 4]), FontId::proportional(11.0), Color32::from_rgb(0x0d, 0x10, 0x14));
                }
            }
            let dot = rect.right_bottom() - vec2(1.5, 1.5);
            p.circle_filled(dot, 5.5, ring);
            match art.presence {
                Presence::Online => drop(p.circle_filled(dot, 4.0, pal().online)),
                Presence::Away => drop(p.circle_filled(dot, 4.0, pal().away)),
                Presence::Dnd => drop(p.circle_filled(dot, 4.0, pal().busy)),
                Presence::Offline => drop(p.circle_stroke(dot, 3.2, Stroke::new(1.4, pal().faint))),
            }
        }
    }
}

/// The one letter on a person's circle: the first letter or digit of the name, else its first character (an emoji), else "?".
pub(crate) fn sidebar_initial(label: &str) -> char {
    let c = label.chars().find(|c| c.is_alphanumeric()).or_else(|| label.chars().next()).unwrap_or('?');
    c.to_uppercase().next().unwrap_or(c)
}

pub(crate) fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(RichText::new(title.to_uppercase()).size(11.0).color(pal().faint).strong());
    });
}

/// Sidebar rows: label and channel.
pub(crate) type Rows<'a> = Vec<(Rc<str>, &'a Channel)>;

/// A value that takes a new stamp whenever it is borrowed to be changed, so anything built from it knows it is out of date without any
/// call site having to say so. Stamps are unique in the process: a value replaced by a default one (stamp 0, empty) is noticed too.
#[derive(Default)]
pub(crate) struct Tracked<T> {
    value: T,
    stamp: u64,
}

impl<T> Tracked<T> {
    pub(crate) fn stamp(&self) -> u64 {
        self.stamp
    }
}

impl<T: Default> From<T> for Tracked<T> {
    fn from(value: T) -> Self {
        let mut t = Self::default();
        *t = value;
        t
    }
}

impl<T> std::ops::Deref for Tracked<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T> std::ops::DerefMut for Tracked<T> {
    fn deref_mut(&mut self) -> &mut T {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.stamp = NEXT.fetch_add(1, Relaxed);
        &mut self.value
    }
}

/// Everything the sorted rows are built from (`Tracked` stamps for the collections, the values themselves for the small things).
#[derive(PartialEq)]
struct RowsKey {
    stamps: [u64; 6],
    current: Option<String>,
    me: String,
    flags: [bool; 4],
    dm_shown: usize,
}

/// The last lists built, as (label, index into `channels`): sorting and labelling every channel every frame cost too much.
#[derive(Default)]
pub(crate) struct RowCache {
    key: Option<RowsKey>,
    lists: Vec<Vec<(Rc<str>, usize)>>,
    #[cfg(test)]
    pub(crate) built: usize,
}

impl App {
    /// The sidebar's four lists in display order: favorites, unread channels, other channels, direct and group messages (each sorted by name).
    pub(crate) fn sidebar_lists(&self) -> [Rows<'_>; 4] {
        let mut out = self.cached_rows(|| self.build_lists().into()).into_iter();
        std::array::from_fn(|_| out.next().unwrap_or_default())
    }

    /// `build`'s lists (the app's own four, or one per server category: which one is part of the key through `cats.list`), built again only
    /// when something they depend on changed.
    pub(crate) fn cached_rows<'a>(&'a self, build: impl FnOnce() -> Vec<Rows<'a>>) -> Vec<Rows<'a>> {
        let st = &self.settings;
        let key = RowsKey {
            stamps: [self.channels.stamp(), self.names.stamp(), self.unread.stamp(), self.fav.favs.stamp(), self.rows.closed.stamp(), self.cats.list.stamp()],
            current: self.current.clone(),
            me: self.my_id().to_string(),
            flags: [self.unread_only, st.ungroup_unreads, st.sort_channels_recent, st.sort_dms_recent],
            dm_shown: st.dm_shown(),
        };
        let mut cache = self.row_cache.borrow_mut();
        if cache.key.as_ref() != Some(&key) {
            let start = self.channels.as_ptr();
            let at = |c: &Channel| (std::ptr::from_ref(c).addr() - start.addr()) / size_of::<Channel>();
            cache.lists = build().into_iter().map(|l| l.into_iter().map(|(label, c)| (label, at(c))).collect()).collect();
            cache.key = Some(key);
            #[cfg(test)]
            {
                cache.built += 1;
            }
        }
        cache.lists.iter().map(|l| l.iter().map(|(label, i)| (label.clone(), &self.channels[*i])).collect()).collect()
    }

    fn build_lists(&self) -> [Rows<'_>; 4] {
        let mut lists: [Rows<'_>; 4] = Default::default();
        for c in self.channels.iter() {
            if self.row_hidden(c) {
                continue;
            }
            let at = match favorites::section_of(&c.kind, self.fav.favs.contains(&c.id), !self.settings.ungroup_unreads && self.unread.contains_key(&c.id)) {
                Section::Favorites => 0,
                Section::Unreads => 1,
                Section::Channels => 2,
                Section::Direct => 3,
            };
            lists[at].push((self.label(c).into(), c));
        }
        for list in &mut lists {
            list.sort_by_cached_key(|(l, _)| l.to_lowercase());
        }
        let (cur, st) = (self.current.as_deref(), &self.settings);
        crate::rowmenu::limit_recent(&mut lists[3], st.dm_shown(), |c| cur == Some(c.id.as_str()) || self.unread.contains_key(&c.id));
        crate::rowmenu::order(&mut lists[2], st.sort_channels_recent);
        crate::rowmenu::order(&mut lists[3], st.sort_dms_recent);
        lists
    }

    /// A channel of a folded section of the app's own grouping stays hidden, unless it is unread or open (as Mattermost does).
    pub(crate) fn fold_hides(&self, bit: u8, id: &str) -> bool {
        bit != 0 && self.settings.fold_mask & bit != 0 && !self.unread.contains_key(id) && self.current.as_deref() != Some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_rebuilt_only_when_what_they_show_changes() {
        let mut app = App::new(egui::Context::default(), Default::default(), None);
        (app.me, *app.channels) = (Some(crate::demo::me()), crate::demo::channels());
        let ids = |a: &App| a.sidebar_lists().iter().map(|l| l.iter().map(|(label, c)| format!("{label}/{}", c.id)).collect::<Vec<_>>()).collect::<Vec<_>>();
        let first = app.channels.iter().find(|c| c.kind == "O").unwrap().id.clone();
        ids(&app);
        ids(&app);
        assert_eq!(app.row_cache.borrow().built, 1, "nothing changed");
        let changes: [&dyn Fn(&mut App); 10] = [
            &|a| {
                a.unread.insert(a.channels[0].id.clone(), (1, 0));
            },
            &|a| {
                a.fav.favs.insert(a.channels[1].id.clone());
            },
            &|a| {
                a.names.insert("someone".into(), "new name".into());
            },
            &|a| {
                a.rows.closed.insert(a.channels[2].id.clone());
            },
            &|a| a.channels[0].display_name = "Zzz renamed".into(),
            &|a| a.current = Some(a.channels[0].id.clone()),
            &|a| a.unread_only = true,
            &|a| a.settings.sort_channels_recent = true,
            &|a| a.settings.ungroup_unreads = true,
            &|a| a.unread = Default::default(),
        ];
        for (n, change) in changes.iter().enumerate() {
            change(&mut app);
            let cached = ids(&app);
            assert_eq!(app.row_cache.borrow().built, n + 2, "change {n}");
            app.row_cache = Default::default();
            assert_eq!(ids(&app), cached, "change {n}: the cached rows are the fresh ones");
            app.row_cache.borrow_mut().built = n + 2;
        }
        app.unread_only = false;
        app.channels.retain(|c| c.id != first);
        assert!(ids(&app).concat().iter().all(|row| !row.ends_with(&format!("/{first}"))));
    }

    #[test]
    fn sidebar_initial_prefers_letters() {
        assert_eq!(sidebar_initial("ann"), 'A');
        assert_eq!(sidebar_initial("😀 bob"), 'B');
        assert_eq!(sidebar_initial("😀"), '😀');
        assert_eq!(sidebar_initial(""), '?');
    }

    #[test]
    fn unread_and_muted_rows_differ_in_shape_not_only_colour() {
        // (bars, shapes) painted by one row
        let row = |unread, muted, badge| {
            let mut out = egui::Context::default().run_ui(egui::RawInput::default(), |ui| {
                sidebar_row(ui, "town", Glyph::Hash, false, unread, badge, RowFlags { muted, ..Default::default() });
            });
            out.textures_delta.clear();
            let bars = out.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.rect.size() == vec2(3.0, 16.0))).count();
            (bars, out.shapes.len())
        };
        let (read, unread, muted) = (row(false, false, 0), row(true, false, 0), row(false, true, 0));
        assert_eq!((read.0, unread.0, muted.0), (0, 1, 0));
        assert_eq!(row(true, true, 0).0, 0); // muted and only unread: stays quiet
        assert_eq!(row(true, true, 2).0, 1); // mentions in a muted channel still count
        assert!(muted.1 > read.1, "a muted row has its bell-off mark");
    }

    #[test]
    fn presence_text_maps_to_four_states() {
        assert_eq!(Presence::parse("online"), Presence::Online);
        assert_eq!(Presence::parse("away"), Presence::Away);
        assert_eq!(Presence::parse("dnd"), Presence::Dnd);
        assert_eq!(Presence::parse("offline"), Presence::Offline);
        assert_eq!(Presence::parse("something new"), Presence::Offline);
        assert_eq!(Presence::parse(""), Presence::Offline);
    }
}
