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
        Icon::File => {
            line(&[(14.0, 3.0), (6.0, 3.0), (6.0, 21.0), (19.0, 21.0), (19.0, 8.0), (14.0, 3.0), (14.0, 8.0), (19.0, 8.0)]);
        }
    }
}

/// A square icon button. `on`: drawn pressed (a toggle that is on). Disabled ones look faint and do nothing. The tooltip says what
/// it does (with the keys, if any); `label` is what a screen reader reads.
pub fn button(ui: &mut egui::Ui, icon: Icon, label: &str, tip: &str, on: bool, enabled: bool) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(vec2(28.0, 28.0), if enabled { Sense::click() } else { Sense::hover() });
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, label));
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
}
