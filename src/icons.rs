// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The message box's icons (spec 062), drawn with the painter as strokes on a 24 x 24 grid (no icon font, no image files), and the
//! icon button every toolbar uses: a hit area of at least 28 px, a screen-reader name, a tooltip, a focus ring, colours from `pal()`.

use super::*;
use egui::{Color32, FontId, Painter, Pos2, Rect, Shape};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Aa,
    Bold,
    Italic,
    Strike,
    Heading,
    Link,
    Code,
    CodeBlock,
    Quote,
    Bullets,
    Numbers,
    Paperclip,
    Smile,
    Send,
    Eye,
    Close,
    File,
    Globe,
    Lock,
    Archive,
    People,
    Search,
    Threads,
    Compass,
    Filter,
    Bookmark,
    Star,
    StarFill,
    Bell,
    BellDot,
    BellOff,
    Pin,
    Info,
    Alert,
    Flame,
    More,
    Gear,
    Keyboard,
    SignOut,
    Clock,
    Picture,
    Video,
    Sound,
    ZoomIn,
    ZoomOut,
    FitPage,
    FitWidth,
    Download,
    SaveAs,
}

impl From<format::Kind> for Icon {
    fn from(k: format::Kind) -> Icon {
        match k {
            format::Kind::Bold => Icon::Bold,
            format::Kind::Italic => Icon::Italic,
            format::Kind::Strike => Icon::Strike,
            format::Kind::Code => Icon::Code,
            format::Kind::Heading => Icon::Heading,
            format::Kind::Link => Icon::Link,
            format::Kind::CodeBlock => Icon::CodeBlock,
            format::Kind::Quote => Icon::Quote,
            format::Kind::Bullets => Icon::Bullets,
            format::Kind::Numbers => Icon::Numbers,
        }
    }
}

/// Points of an arc (degrees, y pointing down) around `c`.
fn arc(c: (f32, f32), r: f32, from: f32, to: f32) -> Vec<(f32, f32)> {
    let n = 14;
    (0..=n).map(|i| from + (to - from) * i as f32 / n as f32).map(|a| (c.0 + r * a.to_radians().cos(), c.1 + r * a.to_radians().sin())).collect()
}

/// A stadium (capsule) outline around the line between two points.
fn capsule(a: (f32, f32), b: (f32, f32), r: f32) -> Vec<(f32, f32)> {
    let ang = (b.1 - a.1).atan2(b.0 - a.0).to_degrees();
    let mut v = arc(b, r, ang - 90.0, ang + 90.0);
    v.extend(arc(a, r, ang + 90.0, ang + 270.0));
    v.push(v[0]);
    v
}

fn rotate(points: Vec<(f32, f32)>, deg: f32) -> Vec<(f32, f32)> {
    let (s, c) = deg.to_radians().sin_cos();
    points.into_iter().map(|(x, y)| (12.0 + (x - 12.0) * c - (y - 12.0) * s, 12.0 + (x - 12.0) * s + (y - 12.0) * c)).collect()
}

/// Draw `icon` centred in `rect`, in `color`.
pub fn paint(p: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let u = rect.width().min(rect.height()) / 24.0;
    let o = rect.center() - egui::vec2(12.0, 12.0) * u;
    let at = |x: f32, y: f32| Pos2::new(o.x + x * u, o.y + y * u);
    let st = Stroke::new((1.7 * u).max(1.2), color);
    let line = |pts: &[(f32, f32)]| p.add(Shape::line(pts.iter().map(|&(x, y)| at(x, y)).collect(), st));
    let poly = |pts: &[(f32, f32)]| p.add(Shape::closed_line(pts.iter().map(|&(x, y)| at(x, y)).collect(), st));
    let dot = |x: f32, y: f32, r: f32| p.circle_filled(at(x, y), r * u, color);
    // a letter, drawn twice a little apart so it reads as bold (the bundled fonts have no bold face)
    let letter = |s: &str, size: f32, bold: bool| {
        let f = FontId::proportional(size * u);
        p.text(at(12.0, 12.0), Align2::CENTER_CENTER, s, f.clone(), color);
        if bold {
            p.text(at(12.6, 12.0), Align2::CENTER_CENTER, s, f, color);
        }
    };
    match icon {
        Icon::Clock => {
            poly(&arc((12.0, 12.0), 8.5, 0.0, 360.0));
            line(&[(12.0, 7.0), (12.0, 12.0), (15.5, 14.0)]);
        }
        Icon::Aa => letter("Aa", 15.0, false),
        Icon::Bold => letter("B", 18.0, true),
        Icon::Heading => letter("H", 18.0, true),
        Icon::Italic => {
            line(&[(14.5, 5.0), (9.5, 19.0)]);
            line(&[(11.0, 5.0), (18.0, 5.0)]);
            line(&[(6.0, 19.0), (13.0, 19.0)]);
        }
        Icon::Strike => {
            letter("S", 17.0, false);
            line(&[(4.0, 12.5), (20.0, 12.5)]);
        }
        Icon::Link => {
            line(&rotate(capsule((8.0, 16.0), (11.0, 13.0), 3.4), 0.0));
            line(&rotate(capsule((13.0, 11.0), (16.0, 8.0), 3.4), 0.0));
            line(&[(10.0, 14.0), (14.0, 10.0)]);
        }
        Icon::Code => {
            line(&[(8.0, 7.0), (3.0, 12.0), (8.0, 17.0)]);
            line(&[(16.0, 7.0), (21.0, 12.0), (16.0, 17.0)]);
        }
        Icon::CodeBlock => {
            poly(&[(3.0, 4.5), (21.0, 4.5), (21.0, 19.5), (3.0, 19.5)]);
            line(&[(9.5, 9.0), (6.5, 12.0), (9.5, 15.0)]);
            line(&[(14.5, 9.0), (17.5, 12.0), (14.5, 15.0)]);
        }
        Icon::Quote => {
            for x in [8.0, 16.5] {
                dot(x, 9.5, 2.6);
                line(&[(x + 2.3, 10.5), (x - 0.5, 16.5)]);
            }
        }
        Icon::Bullets => {
            for y in [7.0, 12.0, 17.0] {
                dot(5.0, y, 1.5);
                line(&[(9.5, y), (20.5, y)]);
            }
        }
        Icon::Numbers => {
            for (n, y) in ["1", "2", "3"].iter().zip([7.0, 12.0, 17.0]) {
                p.text(at(5.0, y), Align2::CENTER_CENTER, n, FontId::proportional(8.5 * u), color);
                line(&[(10.0, y), (20.5, y)]);
            }
        }
        Icon::Paperclip => {
            // an upright clip (outer loop, then the inner one), turned 45 degrees
            let mut clip = vec![(8.0, 7.0)];
            clip.extend(arc((12.0, 7.0), 4.0, 180.0, 360.0));
            clip.push((16.0, 17.0));
            clip.extend(arc((12.0, 17.0), 4.0, 0.0, 180.0));
            clip.push((8.0, 9.5));
            clip.extend(arc((10.0, 9.5), 2.0, 180.0, 360.0));
            clip.push((12.0, 15.5));
            line(&rotate(clip, 40.0));
        }
        Icon::Smile => {
            p.circle_stroke(at(12.0, 12.0), 9.0 * u, st);
            dot(8.8, 9.8, 1.2);
            dot(15.2, 9.8, 1.2);
            line(&arc((12.0, 12.0), 5.0, 30.0, 150.0));
        }
        Icon::Send => {
            // a paper plane: the outline and the fold
            poly(&[(3.0, 11.0), (21.0, 3.0), (14.0, 21.0), (11.0, 13.0)]);
            line(&[(11.0, 13.0), (21.0, 3.0)]);
        }
        Icon::Eye => {
            let top: Vec<(f32, f32)> = (0..=16).map(|i| 2.0 + 20.0 * i as f32 / 16.0).map(|x| (x, 12.0 - 6.5 * (1.0 - ((x - 12.0) / 10.0).powi(2)))).collect();
            let bottom: Vec<(f32, f32)> = top.iter().map(|&(x, y)| (x, 24.0 - y)).collect();
            line(&top);
            line(&bottom);
            p.circle_stroke(at(12.0, 12.0), 3.0 * u, st);
        }
        Icon::ZoomIn | Icon::ZoomOut => {
            p.circle_stroke(at(10.5, 10.5), 6.5 * u, st);
            line(&[(15.2, 15.2), (20.5, 20.5)]);
            line(&[(7.5, 10.5), (13.5, 10.5)]);
            if icon == Icon::ZoomIn {
                line(&[(10.5, 7.5), (10.5, 13.5)]);
            }
        }
        Icon::FitPage => {
            for (x, y, dx, dy) in [(4.0, 4.0, 5.0, 5.0), (20.0, 4.0, -5.0, 5.0), (4.0, 20.0, 5.0, -5.0), (20.0, 20.0, -5.0, -5.0)] {
                line(&[(x, y + dy), (x, y), (x + dx, y)]);
            }
        }
        Icon::FitWidth => {
            line(&[(3.0, 5.0), (3.0, 19.0)]);
            line(&[(21.0, 5.0), (21.0, 19.0)]);
            line(&[(6.5, 12.0), (17.5, 12.0)]);
            line(&[(9.5, 9.0), (6.5, 12.0), (9.5, 15.0)]);
            line(&[(14.5, 9.0), (17.5, 12.0), (14.5, 15.0)]);
        }
        Icon::Download => {
            line(&[(12.0, 4.0), (12.0, 15.0)]);
            line(&[(7.5, 10.5), (12.0, 15.0), (16.5, 10.5)]);
            line(&[(4.0, 16.0), (4.0, 20.0), (20.0, 20.0), (20.0, 16.0)]);
        }
        Icon::SaveAs => {
            // a download with a pencil: you choose
            line(&[(9.0, 4.0), (9.0, 14.0)]);
            line(&[(5.0, 10.0), (9.0, 14.0), (13.0, 10.0)]);
            line(&[(3.0, 16.0), (3.0, 20.0), (15.0, 20.0)]);
            poly(&[(14.5, 13.5), (19.5, 8.5), (22.0, 11.0), (17.0, 16.0), (14.0, 16.5)]);
        }
        Icon::Close => {
            line(&[(6.0, 6.0), (18.0, 18.0)]);
            line(&[(18.0, 6.0), (6.0, 18.0)]);
        }
        Icon::Globe => {
            p.circle_stroke(at(12.0, 12.0), 9.0 * u, st);
            line(&[(3.0, 12.0), (21.0, 12.0)]);
            line(&arc((12.0, 12.0), 9.0, -90.0, 90.0).into_iter().map(|(x, y)| (12.0 + (x - 12.0) * 0.45, y)).collect::<Vec<_>>());
            line(&arc((12.0, 12.0), 9.0, 90.0, 270.0).into_iter().map(|(x, y)| (12.0 + (x - 12.0) * 0.45, y)).collect::<Vec<_>>());
        }
        Icon::Lock => {
            poly(&[(5.5, 11.0), (18.5, 11.0), (18.5, 21.0), (5.5, 21.0)]);
            let mut hook = vec![(8.5, 11.0), (8.5, 8.0)];
            hook.extend(arc((12.0, 8.0), 3.5, 180.0, 360.0));
            hook.push((15.5, 11.0));
            line(&hook);
        }
        Icon::Archive => {
            poly(&[(3.0, 4.0), (21.0, 4.0), (21.0, 9.0), (3.0, 9.0)]);
            line(&[(5.0, 9.0), (5.0, 20.0), (19.0, 20.0), (19.0, 9.0)]);
            line(&[(10.0, 13.0), (14.0, 13.0)]);
        }
        Icon::People => {
            p.circle_stroke(at(12.0, 8.0), 3.5 * u, st);
            line(&arc((12.0, 21.0), 8.0, 195.0, 345.0));
        }
        Icon::Search => {
            p.circle_stroke(at(10.0, 10.0), 6.5 * u, st);
            line(&[(15.0, 15.0), (21.0, 21.0)]);
        }
        Icon::Threads => {
            // two speech bubbles: the front one whole, the one behind it showing its top left corner
            line(&[(9.0, 14.0), (3.0, 14.0), (3.0, 3.5), (15.0, 3.5), (15.0, 9.0)]);
            poly(&[(9.0, 9.0), (21.0, 9.0), (21.0, 18.0), (18.0, 18.0), (18.0, 21.5), (14.0, 18.0), (9.0, 18.0)]);
        }
        Icon::Compass => {
            p.circle_stroke(at(12.0, 12.0), 9.0 * u, st);
            poly(&[(15.5, 8.5), (13.2, 13.2), (8.5, 15.5), (10.8, 10.8)]);
        }
        Icon::Filter => {
            poly(&[(3.0, 4.5), (21.0, 4.5), (14.0, 12.5), (14.0, 20.0), (10.0, 18.0), (10.0, 12.5)]);
        }
        Icon::Bookmark => {
            poly(&[(6.0, 3.0), (18.0, 3.0), (18.0, 21.0), (12.0, 16.5), (6.0, 21.0)]);
        }
        Icon::Star | Icon::StarFill => {
            let pts: Vec<(f32, f32)> = (0..10)
                .map(|i| {
                    let (r, a) = (if i % 2 == 0 { 9.5 } else { 4.2 }, (i as f32 * 36.0 - 90.0).to_radians());
                    (12.0 + r * a.cos(), 12.6 + r * a.sin())
                })
                .collect();
            poly(&pts);
            if icon == Icon::StarFill {
                // the star is not convex: fill it as a fan from the centre
                for i in 0..10 {
                    let (a, b) = (pts[i], pts[(i + 1) % 10]);
                    p.add(Shape::convex_polygon(vec![at(12.0, 12.6), at(a.0, a.1), at(b.0, b.1)], color, Stroke::NONE));
                }
            }
        }
        Icon::Bell | Icon::BellDot | Icon::BellOff => {
            let mut b = vec![(5.0, 17.0), (6.5, 15.0), (6.5, 10.0)];
            b.extend(arc((12.0, 10.0), 5.5, 180.0, 360.0));
            b.extend([(17.5, 15.0), (19.0, 17.0), (5.0, 17.0)]);
            line(&b);
            line(&arc((12.0, 17.5), 2.2, 20.0, 160.0));
            if icon == Icon::BellOff {
                line(&[(4.0, 4.0), (20.0, 20.0)]);
            }
            if icon == Icon::BellDot {
                dot(18.5, 5.5, 3.0); // the dot says "settings for this channel's alerts", unlike the plain bell
            }
        }
        Icon::Pin => {
            // a push pin: head, body and needle, turned
            line(&rotate(vec![(9.0, 3.5), (15.0, 3.5), (14.0, 9.0), (17.0, 13.0), (7.0, 13.0), (10.0, 9.0), (9.0, 3.5)], 35.0));
            line(&rotate(vec![(12.0, 13.0), (12.0, 21.0)], 35.0));
        }
        Icon::Info => {
            p.circle_stroke(at(12.0, 12.0), 9.0 * u, st);
            dot(12.0, 7.8, 1.3);
            line(&[(12.0, 11.0), (12.0, 17.0)]);
        }
        Icon::Alert => {
            p.circle_stroke(at(12.0, 12.0), 9.0 * u, st);
            line(&[(12.0, 7.0), (12.0, 13.0)]);
            dot(12.0, 16.5, 1.3);
        }
        Icon::Flame => {
            poly(&[(12.0, 3.0), (17.0, 9.5), (18.5, 14.5), (16.5, 19.5), (12.0, 21.0), (7.5, 19.5), (5.5, 14.5), (7.0, 10.5), (9.5, 13.0), (10.0, 8.0)]);
        }
        Icon::More => {
            for x in [5.0, 12.0, 19.0] {
                dot(x, 12.0, 1.9);
            }
        }
        Icon::Gear => {
            let teeth: Vec<(f32, f32)> = (0..48)
                .map(|i| {
                    let (a, r) = ((i as f32 * 7.5).to_radians(), if (i / 3) % 2 == 0 { 9.5 } else { 7.6 });
                    (12.0 + r * a.cos(), 12.0 + r * a.sin())
                })
                .collect();
            poly(&teeth);
            p.circle_stroke(at(12.0, 12.0), 3.0 * u, st);
        }
        Icon::Keyboard => {
            poly(&[(3.0, 6.0), (21.0, 6.0), (21.0, 18.0), (3.0, 18.0)]);
            for x in [7.0, 12.0, 17.0] {
                dot(x, 10.0, 1.1);
            }
            line(&[(8.0, 14.5), (16.0, 14.5)]);
        }
        Icon::SignOut => {
            line(&[(10.0, 4.0), (4.5, 4.0), (4.5, 20.0), (10.0, 20.0)]);
            line(&[(9.0, 12.0), (20.0, 12.0)]);
            line(&[(16.0, 8.0), (20.0, 12.0), (16.0, 16.0)]);
        }
        Icon::Picture => {
            poly(&[(4.0, 5.0), (20.0, 5.0), (20.0, 19.0), (4.0, 19.0)]);
            line(&[(4.0, 16.0), (9.0, 11.0), (13.0, 15.0), (16.0, 12.0), (20.0, 16.0)]);
            dot(15.5, 8.8, 1.4);
        }
        Icon::Video => {
            poly(&[(3.0, 5.0), (21.0, 5.0), (21.0, 19.0), (3.0, 19.0)]);
            poly(&[(10.0, 8.5), (15.5, 12.0), (10.0, 15.5)]);
        }
        Icon::Sound => {
            poly(&[(4.0, 9.5), (8.0, 9.5), (12.5, 5.5), (12.5, 18.5), (8.0, 14.5), (4.0, 14.5)]);
            line(&[(15.5, 9.0), (17.0, 12.0), (15.5, 15.0)]);
            line(&[(18.0, 6.5), (20.5, 12.0), (18.0, 17.5)]);
        }
        Icon::File => {
            line(&[(14.0, 3.0), (6.0, 3.0), (6.0, 21.0), (19.0, 21.0), (19.0, 8.0), (14.0, 3.0), (14.0, 8.0), (19.0, 8.0)]);
        }
    }
}

/// The five buttons under the team name (spec 067).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Top {
    Unread,
    Jump,
    Threads,
    Browse,
    Saved,
}

pub const TOPS: [Top; 5] = [Top::Unread, Top::Jump, Top::Threads, Top::Browse, Top::Saved];

/// The modifier key the shortcuts name on this platform.
pub const MOD: &str = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };

impl Top {
    pub fn icon(self) -> Icon {
        match self {
            Top::Unread => Icon::Filter,
            Top::Jump => Icon::Search,
            Top::Threads => Icon::Threads,
            Top::Browse => Icon::Compass,
            Top::Saved => Icon::Bookmark,
        }
    }

    /// The short word under the icon when the user asks for text labels.
    pub fn short(self) -> &'static str {
        match self {
            Top::Unread => "Unread",
            Top::Jump => "Jump to",
            Top::Threads => "Threads",
            Top::Browse => "Browse",
            Top::Saved => "Saved",
        }
    }

    /// What a screen reader reads: the full name, and the unread count for Threads.
    pub fn name(self, unread: i64) -> String {
        match self {
            Top::Unread => "Filter by unread".into(),
            Top::Jump => "Jump to…".into(),
            Top::Threads if unread > 0 => format!("Threads, {unread} unread"),
            Top::Threads => "Threads".into(),
            Top::Browse => "Browse channels".into(),
            Top::Saved => "Saved messages".into(),
        }
    }

    /// The tooltip: the name and the keys (`m` is the modifier name, "Cmd" or "Ctrl").
    pub fn tip(self, unread: i64, m: &str) -> String {
        match self {
            Top::Unread => format!("Filter by unread ({m}+Shift+U)"),
            Top::Jump => format!("Jump to… ({m} K)"),
            Top::Threads => format!("{} ({m}+Shift+T)", self.name(unread)),
            Top::Browse => format!("Browse channels ({m}+Shift+L)"),
            Top::Saved => format!("Saved messages ({m}+Shift+S)"),
        }
    }
}

/// The unread pill's text: nothing for none, "99+" above 99.
pub fn badge_text(n: i64) -> Option<String> {
    (n > 0).then(|| if n > 99 { "99+".into() } else { n.to_string() })
}

/// Geometry of the top row (spec 067), in points: the gap under the header's divider, the gap above the first section, the left margin of
/// the first cell, the space between cells, the minimum cell width, the icon size, and the row height without / with labels.
pub const TOP_PAD: f32 = 4.0;
pub const TOP_PAD_BELOW: f32 = 6.0;
pub const TOP_LEFT: f32 = 6.0;
pub const TOP_GAP: f32 = 4.0;
pub const TOP_CELL: f32 = 34.0;
pub const TOP_ICON: f32 = 22.0;
pub const TOP_H: [f32; 2] = [32.0, 46.0];

/// The four top buttons as one left-aligned row, packed with `TOP_GAP` between them. A cell is `TOP_CELL` wide (wider when its label
/// needs it), so the row stays inside the sidebar. The height depends only on `text`. Returns the one clicked, and the cells' rects.
pub fn top_row(ui: &mut egui::Ui, unread: i64, open: [bool; TOPS.len()], text: bool) -> (Option<Top>, [Rect; TOPS.len()]) {
    ui.add_space(TOP_PAD);
    let entry = ui.cursor().top();
    let h = TOP_H[text as usize];
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    ui.add_space(TOP_PAD_BELOW);
    // the Threads cell grows by what its unread pill hangs out past the icon, so the pill never covers the icon or the next cell
    let widths: Vec<f32> = TOPS
        .into_iter()
        .map(|which| {
            let lw = if text { ui.painter().layout_no_wrap(which.short().into(), FontId::proportional(11.0), Color32::WHITE).size().x + 4.0 } else { 0.0 };
            let extra = if which == Top::Threads { badge_text(unread).map_or(0.0, |t| (pill_width(ui.painter(), &t) - 12.0).max(0.0).ceil()) } else { 0.0 };
            TOP_CELL.max(lw.ceil()) + extra
        })
        .collect();
    // the group of cells is centred in the sidebar width (never closer than TOP_LEFT to the edge)
    let total = widths.iter().sum::<f32>() + TOP_GAP * (TOPS.len() - 1) as f32;
    let (mut x, mut clicked, mut rects) = (row.left() + ((row.width() - total) / 2.0).max(TOP_LEFT), None, [Rect::NOTHING; TOPS.len()]);
    for (i, (which, on)) in TOPS.into_iter().zip(open).enumerate() {
        // the left edge of the cell is a whole pixel so the icon is not blurred
        let rect = Rect::from_min_size(egui::pos2(x.round(), row.top()), vec2(widths[i], h));
        rects[i] = rect;
        x = rect.right() + TOP_GAP;
        if top_button(ui, rect, which, unread, on, text).clicked() {
            clicked = Some(which);
        }
    }
    ui.ctx().data_mut(|d| d.insert_temp(geom_id(), (entry, rects))); // for the test of the real window (`Geom`)
    (clicked, rects)
}

/// Where the last frame put the row: the cursor where the row's own gap above it ended, and the four cells (read by the test that runs the
/// whole window; a row that is laid out right in a toy `Ui` can still land on the header's divider in the real sidebar).
pub fn geom_id() -> egui::Id {
    egui::Id::NULL.with("top_row_geometry")
}

/// The unread pill's width.
fn pill_width(p: &Painter, t: &str) -> f32 {
    (p.layout_no_wrap(t.into(), FontId::proportional(9.5), Color32::WHITE).size().x + 7.0).max(14.0)
}

/// One top button in `rect`: the icon (with an unread pill), and under it the short label when `text` is on. `on`: its window is
/// open. The tooltip shows at once and opens below, because the icon alone must be obvious.
fn top_button(ui: &mut egui::Ui, rect: Rect, which: Top, unread: i64, on: bool, text: bool) -> egui::Response {
    let r = ui.interact(rect, ui.scope_id().with(("top", which.short())), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, which.name(unread)));
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let fill = if on { pal().accent.gamma_multiply(0.22) } else { pal().strong.gamma_multiply(0.10 * crate::motion::hover(ui.ctx(), "top_icon", r.id, r.hovered())) };
        p.rect_filled(rect, 6, fill);
        if r.has_focus() {
            p.rect_stroke(rect.shrink(1.0), 6, Stroke::new(2.0, pal().accent), egui::StrokeKind::Inside);
        }
        let color = if on { pal().accent } else if r.hovered() { pal().text } else { pal().muted };
        let cx = (rect.center().x - if which == Top::Threads { badge_text(unread).map_or(0.0, |t| (pill_width(p, &t) - 12.0).max(0.0).ceil()) } else { 0.0 } / 2.0).round();
        let icon_rect = Rect::from_center_size(egui::pos2(cx, rect.top() + 16.0), vec2(TOP_ICON, TOP_ICON));
        paint(p, icon_rect, which.icon(), color);
        if text {
            p.text(egui::pos2(cx, rect.bottom() - 9.0), Align2::CENTER_CENTER, which.short(), FontId::proportional(11.0), color);
        }
        if let (Top::Threads, Some(t)) = (which, badge_text(unread)) {
            let galley = p.layout_no_wrap(t, FontId::proportional(9.5), pal().on_accent);
            let size = vec2(pill_width(p, galley.text()), 13.0);
            let pill = Rect::from_min_size(egui::pos2(icon_rect.right() - 6.0, rect.top() + 1.0), size);
            p.rect_filled(pill, 6.5, pal().accent);
            p.galley(pill.center() - galley.size() / 2.0, galley, pal().on_accent);
        }
    }
    if r.hovered() {
        // egui reads the delay from the global style at the moment the tooltip is requested: zero for this one call, then back
        let delay = ui.ctx().global_style().interaction.tooltip_delay;
        ui.ctx().global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
        let r = r.on_hover_text(which.tip(unread, MOD));
        ui.ctx().global_style_mut(|s| s.interaction.tooltip_delay = delay);
        return r;
    }
    r
}

// What the tests of the real window read back: every icon button drawn this pass, by its screen-reader name (nothing is kept in a build).
#[cfg(test)]
thread_local! {
    pub static SEEN: std::cell::RefCell<Vec<(String, Rect)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A square icon button. `on`: drawn pressed (a toggle that is on). Disabled ones look faint and do nothing. The tooltip says what
/// it does (with the keys, if any); `label` is what a screen reader reads.
pub fn button(ui: &mut egui::Ui, icon: Icon, label: &str, tip: &str, on: bool, enabled: bool) -> egui::Response {
    button_as(ui, icon, label, tip, on, enabled, Some(egui::Role::Button))
}

/// A plain action (it has no on/off state): a screen reader says "name, button".
pub fn action(ui: &mut egui::Ui, icon: Icon, label: &str, tip: &str) -> egui::Response {
    button_as(ui, icon, label, tip, false, true, None)
}

/// An action that can be out of reach (a step at its end).
pub fn step(ui: &mut egui::Ui, icon: Icon, label: &str, tip: &str, enabled: bool) -> egui::Response {
    button_as(ui, icon, label, tip, false, enabled, None)
}

/// A true toggle: `label` is the same whatever the state (the state is only in `on`, which a screen reader reads as selected or
/// checked); `role` is Button or CheckBox. The tooltip may say the state.
pub fn toggle(ui: &mut egui::Ui, icon: Icon, label: &str, tip: &str, on: bool, role: egui::Role) -> egui::Response {
    button_as(ui, icon, label, tip, on, true, Some(role))
}

/// `toggle_role`: None for an action (labelled), else the role of a toggle (selected state).
fn button_as(ui: &mut egui::Ui, icon: Icon, label: &str, tip: &str, on: bool, enabled: bool, toggle_role: Option<egui::Role>) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(vec2(28.0, 28.0), if enabled { Sense::click() } else { Sense::hover() });
    match toggle_role {
        Some(role) => r.widget_info(|| egui::WidgetInfo::selected(role, enabled, on, label)),
        None => r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label)),
    }
    #[cfg(test)]
    SEEN.with(|s| s.borrow_mut().push((label.to_string(), rect)));
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let fill = if on { pal().accent.gamma_multiply(0.22) } else if r.hovered() && enabled { pal().strong.gamma_multiply(0.10) } else { Color32::TRANSPARENT };
        p.rect_filled(rect, 6, fill);
        if r.has_focus() {
            p.rect_stroke(rect.shrink(1.0), 6, Stroke::new(2.0, pal().accent), egui::StrokeKind::Inside);
        }
        let color = if !enabled { pal().faint.gamma_multiply(0.6) } else if on { pal().accent } else if r.hovered() { pal().text } else { pal().muted };
        paint(p, rect.shrink(5.0), icon, color);
    }
    if enabled && !tip.is_empty() { r.on_hover_text(tip) } else { r }
}

/// The round Send button: the accent colour when there is something to send, grey otherwise.
pub fn send_button(ui: &mut egui::Ui, enabled: bool, tip: &str) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(vec2(32.0, 32.0), if enabled { Sense::click() } else { Sense::hover() });
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, "Send"));
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let fill = if !enabled { pal().raised } else if r.hovered() { pal().accent.gamma_multiply(0.85) } else { pal().accent };
        p.circle_filled(rect.center(), 15.0, fill);
        if r.has_focus() {
            p.circle_stroke(rect.center(), 16.0, Stroke::new(2.0, pal().text));
        }
        paint(p, rect.shrink(8.0), Icon::Send, if enabled { pal().on_accent } else { pal().faint });
    }
    if tip.is_empty() { r } else { r.on_hover_text(tip) }
}

/// What a sidebar row shows in front of its name (spec 065).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lead {
    Icon(Icon),
    /// A group message with this many other people (the badge shows at most 9).
    Group(usize),
    /// A direct message: the person's picture and presence.
    Person,
}

impl Lead {
    /// Said by a screen reader before the name.
    pub fn prefix(self) -> &'static str {
        match self {
            Lead::Person => "direct message with ",
            Lead::Group(_) | Lead::Icon(Icon::People) => "group message with ",
            Lead::Icon(Icon::Lock) => "private channel ",
            Lead::Icon(Icon::Globe) => "public channel ",
            Lead::Icon(Icon::Archive) => "archived channel ",
            Lead::Icon(_) => "",
        }
    }
}

/// The others in a group message's name ("ann, bob, me": usernames cannot hold a comma or a space), without me. None when the name is
/// not such a list (a group with no display name is called by a 40-letter hash) or leaves fewer than two people.
pub fn group_others(label: &str, me: &str) -> Option<usize> {
    let n = label.split(", ").filter(|n| *n != me).count();
    (n >= 2 && label.contains(", ")).then_some(n)
}

/// The lead of a channel row: public globe, private lock, archived box (either kind), people for direct and group messages. None: a
/// kind this version does not know, drawn as the plain glyph.
pub fn lead(kind: &str, archived: bool, label: &str, me: &str) -> Option<Lead> {
    Some(match kind {
        _ if archived => Lead::Icon(Icon::Archive),
        "O" => Lead::Icon(Icon::Globe),
        "P" => Lead::Icon(Icon::Lock),
        "D" => Lead::Person,
        "G" => group_others(label, me).map_or(Lead::Icon(Icon::People), Lead::Group),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_button_texts() {
        assert_eq!(badge_text(0), None);
        assert_eq!(badge_text(-1), None);
        assert_eq!(badge_text(7).as_deref(), Some("7"));
        assert_eq!(badge_text(99).as_deref(), Some("99"));
        assert_eq!(badge_text(100).as_deref(), Some("99+"));
        assert_eq!(Top::Threads.name(3), "Threads, 3 unread");
        assert_eq!(Top::Threads.tip(0, "Cmd"), "Threads (Cmd+Shift+T)");
        assert_eq!(Top::Jump.tip(0, "Ctrl"), "Jump to… (Ctrl K)");
        assert_eq!(Top::Browse.tip(0, "Cmd"), "Browse channels (Cmd+Shift+L)");
        assert_eq!(Top::Saved.tip(0, "Ctrl"), "Saved messages (Ctrl+Shift+S)");
        assert_eq!(Top::Unread.tip(0, "Cmd"), "Filter by unread (Cmd+Shift+U)");
        assert_eq!(TOPS.map(Top::short), ["Unread", "Jump to", "Threads", "Browse", "Saved"]);
    }

    #[test]
    fn lead_by_kind() {
        assert_eq!(lead("O", false, "town", "me"), Some(Lead::Icon(Icon::Globe)));
        assert_eq!(lead("P", false, "ops", "me"), Some(Lead::Icon(Icon::Lock)));
        assert_eq!(lead("P", true, "ops", "me"), Some(Lead::Icon(Icon::Archive)));
        assert_eq!(lead("D", false, "ann", "me"), Some(Lead::Person));
        assert_eq!(lead("G", false, "ann, bob, cy", "me"), Some(Lead::Group(3)));
        assert_eq!(lead("?", false, "x", "me"), None);
    }

    #[test]
    fn group_count_skips_me_and_hash_names() {
        assert_eq!(group_others("ann, bob, me", "me"), Some(2)); // the name includes me
        assert_eq!(group_others("ann, bob", "me"), Some(2));
        assert_eq!(group_others("ann, me", "me"), None); // one other person is not a group
        let hash = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(group_others(hash, "me"), None);
        assert_eq!(lead("G", false, hash, "me"), Some(Lead::Icon(Icon::People)));
        assert_eq!(group_others("Ann, the Great, bob", "me"), Some(3)); // a comma in a nickname splits at ", " only; a miscount is the worst case
        assert_eq!(group_others("a,b, c", "me"), Some(2)); // a bare comma is not a separator
    }

    /// Runs the row in a 260 pt wide ui under a 56 pt header, as the sidebar does; returns the header bottom, the rects, the cursor after.
    fn row_in_sidebar(unread: i64, text: bool) -> (f32, [Rect; TOPS.len()], f32) {
        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 600.0))), ..Default::default() };
        let (mut header, mut rects, mut after) = (0.0, [Rect::NOTHING; TOPS.len()], 0.0);
        let mut out = ctx.run_ui(input, |ui| {
            ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(Pos2::ZERO, vec2(260.0, 400.0))), |ui| {
                let (h, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
                header = h.bottom();
                rects = top_row(ui, unread, [false; TOPS.len()], text).1;
                after = ui.cursor().top();
            });
        });
        out.textures_delta.clear(); // egui panics if a TexturesDelta is dropped unhandled
        (header, rects, after)
    }

    #[test]
    fn top_row_layout() {
        for text in [false, true] {
            let (header, rects, after) = row_in_sidebar(0, text);
            let top = rects[0].top();
            assert!(top >= header + 8.0, "row top {top} too close to the header bottom {header}");
            assert!(after - rects[0].bottom() >= 6.0, "first section too close to the row");
            let (l, r) = (rects[0].left(), 260.0 - rects[TOPS.len() - 1].right());
            assert!(l >= 4.0 && (l - r).abs() <= 1.0, "the icon group is not centred: left margin {l}, right margin {r}");
            for (i, r) in rects.iter().enumerate() {
                assert!(r.right() <= 260.0 - 8.0, "button {i} runs past the right margin: {r:?}");
                assert_eq!((r.top(), r.height()), (top, TOP_H[text as usize]));
                if i > 0 {
                    assert!(r.left() >= rects[i - 1].right() + TOP_GAP - 0.01, "buttons {} and {i} overlap or touch", i - 1);
                }
            }
            // the height never depends on the unread count
            for n in [1, 99, 1000] {
                let (_, r, _) = row_in_sidebar(n, text);
                assert!(r[TOPS.len() - 1].right() <= 252.0, "row runs past the margin with {n} unread");
                if !text && n > 99 {
                    // the pill (icon right - 6 .. +width) fits in the grown cell, so it covers 6 x 13 pt of the 22 x 22 icon (16%)
                    assert!(r[2].width() > TOP_CELL && r[3].left() >= r[2].right() + TOP_GAP - 0.01);
                }
                let (_, r, a) = row_in_sidebar(n, text);
                assert_eq!((r[0].height(), a), (rects[0].height(), after));
            }
        }
    }
}
