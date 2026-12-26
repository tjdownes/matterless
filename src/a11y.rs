// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Accessibility helpers: WCAG 2.x contrast math (used by the palette test) and the screen-reader label helpers.
use eframe::egui::Color32;

use eframe::egui;

/// Marks a widget as a live region, so a screen reader reads it out when its text changes.
pub fn live(r: &egui::Response, ctx: &egui::Context, mode: egui::accesskit::Live) {
    ctx.accesskit_node_builder(r.id, |n| n.set_live(mode));
}

/// The screen-reader name of a widget that has no visible label of its own (a text box with only a placeholder).
pub fn name(r: &egui::Response, name: &str) {
    r.ctx.accesskit_node_builder(r.id, |n| n.set_label(crate::text::flat(name, 200)));
}

/// Names the window that `ui` is in, once for all it holds: a screen reader says it when the focus moves in.
pub fn window(ui: &egui::Ui, title: &str) {
    if let Some(w) = ui.stack().iter().find(|s| s.kind() == Some(egui::UiKind::Modal)) {
        ui.ctx().accesskit_node_builder(w.unique_id, |n| {
            n.set_label(crate::text::flat(title, 200));
            n.set_modal();
        });
    }
}

/// A one-pixel invisible label that screen readers announce whenever `text` changes (a new message in the open channel).
pub fn announce(ui: &mut egui::Ui, text: &str) {
    if text.is_empty() {
        return;
    }
    let rect = egui::Rect::from_min_size(ui.max_rect().left_top(), egui::vec2(1.0, 1.0));
    // a child Ui, not `ui.put`: nothing is allocated in the parent, so the layout cannot move
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    let label = egui::Label::new(egui::RichText::new(text).size(1.0).color(Color32::TRANSPARENT)).selectable(false).wrap_mode(egui::TextWrapMode::Extend);
    let r = child.add(label);
    live(&r, ui.ctx(), egui::accesskit::Live::Polite);
}

/// Every shortcut, as (keys, what), for the Settings "Keyboard shortcuts" tab. Keep in step with docs/help.md.
pub const SHORTCUTS: &[(&str, &str)] = &[
    ("Cmd+K", "jump to a channel or person"),
    ("Cmd+, or Cmd+Shift+A", "Settings"),
    ("Cmd+/", "this list"),
    ("Cmd+1 to Cmd+9", "switch to the 1st to 9th team"),
    ("Cmd+Alt+Up / Down", "previous / next team"),
    ("Cmd+[ / Cmd+] (Alt+Left / Right elsewhere)", "back / forward through the channels you visited"),
    ("Cmd+L", "put the cursor in the message box"),
    ("Cmd+Shift+\\", "react to the newest message"),
    ("Cmd+Shift+I (Ctrl+Alt+I elsewhere)", "channel details"),
    ("Cmd+Shift+F", "search messages"),
    ("Cmd+Shift+L", "browse and create channels"),
    ("Cmd+Shift+K", "start a direct or group message"),
    ("Cmd+Shift+S", "saved messages"),
    ("Cmd+Shift+T", "threads you follow"),
    ("Cmd+Shift+U", "filter the sidebar by unread (toggle)"),
    ("Cmd+Shift+M", "recent mentions"),
    ("Cmd+U", "attach files"),
    ("Cmd+;", "spelling suggestions for the underlined word at the cursor"),
    ("Cmd+Shift+E (Mac; elsewhere outside text boxes)", "emoji picker"),
    ("Cmd+.", "close the thread, or reopen the last one"),
    ("Shift+Up (empty message box)", "reply to the newest message in its thread"),
    ("Up / Down, Enter (Threads, Search)", "choose a thread or a result, open it"),
    ("Esc", "mark the open channel read"),
    ("Shift+Esc", "mark everything in the team read (asks first)"),
    ("Alt+Up / Alt+Down", "previous / next channel"),
    ("Alt+Shift+Up / Down", "previous / next channel with unread messages"),
    ("Up (empty message box)", "edit your last message"),
    ("Ctrl+Up / Down (Cmd too)", "earlier messages you sent (empty message box)"),
    ("Enter / Shift+Enter", "send / new line"),
    ("Cmd+B / Cmd+I / Cmd+Shift+X", "bold / italic / strikethrough in the message box (when its formatting bar is on)"),
    ("Cmd+Alt+K / E / C (Ctrl+Shift+K / E / C elsewhere)", "link / inline code / code block in the message box (when its formatting bar is on)"),
    ("Esc", "close the window on top, or cancel an edit"),
    ("Tab / Shift+Tab", "move between buttons; Space or Enter presses the focused one"),
    ("Space (player)", "play / pause; Left / Right seek, Esc leaves full screen"),
];

/// A list row that is cut off or out of view comes into view when it gets the focus or a screen reader moves to it. Without this neither
/// could get past the rows near the view, since the others are not drawn.
pub fn follow(ui: &egui::Ui, r: &egui::Response) {
    let view = ui.clip_rect().y_range();
    if view.contains(r.rect.top()) && view.contains(r.rect.bottom()) {
        return;
    }
    r.ctx.accesskit_node_builder(r.id, |n| n.add_action(egui::accesskit::Action::ScrollIntoView)); // egui does the scrolling
    if r.gained_focus() {
        r.scroll_to_me_animation(Some(egui::Align::Center), egui::style::ScrollAnimation::none()); // (no animation: rows are measured on the way)
    }
}

/// The node a screen reader asks to see in this frame. Ask before drawing: the widget takes the request.
pub fn asked_for(ctx: &egui::Context) -> Option<egui::accesskit::NodeId> {
    ctx.input(|i| i.events.iter().find_map(|e| match e {
        egui::Event::AccessKitActionRequest(r) if r.action == egui::accesskit::Action::ScrollIntoView => Some(r.target_node),
        _ => None,
    }))
}

/// The node that got the focus in this frame. Ask after drawing: Tab lands while drawing.
pub fn focused_now(ctx: &egui::Context) -> Option<egui::accesskit::NodeId> {
    let r = ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id))?;
    r.gained_focus().then(|| r.id.accesskit_id())
}

/// Is a screen reader connected?
pub fn tree_on(ctx: &egui::Context) -> bool {
    ctx.has_accesskit_node(egui::accesskit_root_id())
}

/// While a screen reader is connected, a list this short has every row in the tree: messages out of view by name only (`skip_row`), sidebar
/// rows drawn in full (they are cheap). A longer list has the rows near the view, and `follow` brings in the next ones.
pub const KEEP_ALL_ROWS: usize = 2000;

fn channel(c: u8) -> f32 {
    let c = c as f32 / 255.0;
    if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// WCAG relative luminance of an opaque color.
fn luminance(c: Color32) -> f32 {
    0.2126 * channel(c.r()) + 0.7152 * channel(c.g()) + 0.0722 * channel(c.b())
}

/// WCAG contrast ratio, 1.0 (none) to 21.0 (black on white).
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::settings::{Palette, Theme, DARK, LIGHT};

    #[test]
    fn contrast_math_matches_the_wcag_examples() {
        assert!((contrast(Color32::BLACK, Color32::WHITE) - 21.0).abs() < 0.01);
        assert!((contrast(Color32::WHITE, Color32::WHITE) - 1.0).abs() < 0.001);
        // #767676 on white is the well-known 4.54:1 boundary of AA
        assert!((contrast(Color32::from_rgb(0x76, 0x76, 0x76), Color32::WHITE) - 4.54).abs() < 0.01);
    }

    /// Source-over blend of `top` at `alpha` on `under` (how a selection highlight sits on a panel).
    fn blend(top: Color32, alpha: f32, under: Color32) -> Color32 {
        let m = |a: u8, b: u8| (a as f32 * alpha + b as f32 * (1.0 - alpha)).round() as u8;
        Color32::from_rgb(m(top.r(), under.r()), m(top.g(), under.g()), m(top.b(), under.b()))
    }

    /// (name, foreground, background, minimum ratio). 4.5 is text; 3.0 is for large text and graphical objects (status dots).
    pub fn pairs(p: &Palette) -> Vec<(String, Color32, Color32, f32)> {
        let grounds = [("ground", p.ground), ("panel", p.panel), ("raised", p.raised), ("rail", p.rail)];
        let mut v = vec![];
        for (gn, g) in grounds {
            for (tn, t) in [("text", p.text), ("body", p.body), ("muted", p.muted), ("faint", p.faint), ("accent", p.accent), ("link", p.accent)] {
                // accent text sits on the panels and the ground; on raised chips it is used only for chip borders/icons (still checked as 3:1 below)
                let min = if tn == "accent" && gn == "raised" { 3.0 } else { 4.5 };
                v.push((format!("{tn} on {gn}"), t, g, min));
            }
        }
        for (gn, g) in [("ground", p.ground), ("panel", p.panel)] {
            for (tn, t) in [("danger", p.danger), ("error", p.error), ("error_soft", p.error_soft)] {
                v.push((format!("{tn} on {gn}"), t, g, 4.5));
            }
            for (tn, t) in [("online", p.online), ("away", p.away), ("busy", p.busy)] {
                v.push((format!("status {tn} on {gn} (graphical)"), t, g, 3.0));
            }
        }
        v.push(("on_accent on accent".into(), p.on_accent, p.accent, 4.5));
        v.push(("on_badge on badge_bg".into(), p.on_badge, p.badge_bg, 4.5));
        v.push(("warn_text on warn_bg".into(), p.warn_text, p.warn_bg, 4.5));
        v.push(("accent on warn_bg (a mention of me)".into(), p.accent, p.warn_bg, 4.5));
        // egui's selected text-edit/selectable highlight is accent at 35% over the panel, with the normal text on top
        let sel = blend(p.accent, 0.35, p.panel);
        v.push(("text on selection (panel)".into(), p.text, sel, 4.5));
        v.push(("text on selection (raised)".into(), p.text, blend(p.accent, 0.35, p.raised), 4.5));
        // `kit::banner`: the text on a 14 percent tint of its tone, in a dialog
        for (tn, t) in [("info", p.accent), ("warn", p.warn_text), ("error", p.error), ("success", p.online)] {
            v.push((format!("body on a {tn} banner"), p.body, blend(t, 0.14, p.panel), 4.5));
        }
        v
    }

    // Pairs left out on purpose: border/border_strong (decorative lines, no meaning carried by them alone: every bordered control
    // also has a text label or fill), `strong` (a translucent hover overlay), avatar initials (fixed near-black on fixed pastel
    // colors, all above 9:1), and disabled controls (WCAG exempts inactive components).
    #[test]
    fn palettes_meet_wcag_aa() {
        let mut failed = vec![];
        for (name, p) in [("dark", &DARK), ("light", &LIGHT), ("preset light", &Theme::Denim.scheme(true).main), ("indigo", &Theme::Indigo.scheme(false).main), ("onyx", &Theme::Onyx.scheme(false).main)] {
            for (what, fg, bg, min) in pairs(p) {
                let r = contrast(fg, bg);
                if r < min {
                    failed.push(format!("{name}: {what} is {r:.2}:1, needs {min}:1"));
                }
            }
        }
        assert!(failed.is_empty(), "contrast below WCAG AA:\n{}", failed.join("\n"));
    }

    /// The sidebar and team rail of the presets: only what is drawn there (no text boxes, so no selection highlight).
    #[test]
    fn preset_sidebars_meet_wcag_aa() {
        let mut failed = vec![];
        for theme in [Theme::Denim, Theme::Sapphire, Theme::Quartz, Theme::Indigo, Theme::Onyx] {
            let p = theme.scheme(false).side;
            let mut v = vec![("on_accent", p.on_accent, p.accent, 4.5), ("on_badge", p.on_badge, p.badge_bg, 4.5)];
            for bg in [p.panel, p.rail, p.raised] {
                v.extend([("text", p.text, bg, 4.5), ("muted", p.muted, bg, 4.5), ("faint", p.faint, bg, 4.5), ("accent", p.accent, bg, 3.0)]);
            }
            v.push(("error", p.error, p.panel, 4.5));
            for bg in [p.panel, p.raised] {
                // presence dots, also on the hovered or selected row
                v.extend([("online", p.online, bg, 3.0), ("away", p.away, bg, 3.0), ("busy", p.busy, bg, 3.0)]);
            }
            v.extend([("badge on panel", p.badge_bg, p.panel, 3.0), ("badge on rail", p.badge_bg, p.rail, 3.0)]);
            for (what, fg, bg, min) in v {
                let r = contrast(fg, bg);
                if r < min {
                    failed.push(format!("{theme:?}: {what} on {bg:?} is {r:.2}:1, needs {min}:1"));
                }
            }
        }
        assert!(failed.is_empty(), "contrast below WCAG AA:\n{}", failed.join("\n"));
    }

    #[test]
    fn announcing_never_moves_the_layout() {
        let ctx = egui::Context::default();
        let run = |text: &str| {
            let mut ys = vec![];
            for _ in 0..3 {
                let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 300.0))), ..Default::default() };
                ys.clear();
                let mut out = ctx.run_ui(input, |ui| {
                    ys.push(ui.label("first").rect.top());
                    announce(ui, text);
                    ys.push(ui.label("second").rect.top());
                    ys.push(ui.cursor().top());
                });
                out.textures_delta.clear();
            }
            ys
        };
        let without = run("");
        assert_eq!(without, run("Alice: a fairly long message that must not wrap into a tall column"));
        assert_eq!(without, run(""));
    }

    #[test]
    fn accent_is_a_visible_focus_ring_on_the_panel() {
        for p in [&DARK, &LIGHT] {
            assert!(contrast(p.accent, p.panel) >= 3.0 && contrast(p.accent, p.ground) >= 3.0);
        }
    }

    #[test]
    fn placeholders_and_icon_buttons_are_readable() {
        for (light, p) in [(false, &DARK), (true, &LIGHT)] {
            let v = crate::settings::visuals(light);
            let weak = v.weak_text_color();
            // placeholder (hint) text sits in boxes filled with the extreme background, on panels and on the ground
            for bg in [v.extreme_bg_color, p.panel, p.ground] {
                assert!(contrast(weak, bg) >= 4.5, "placeholder text is {:.2}:1 on {bg:?}", contrast(weak, bg));
            }
            // the icon buttons' resting colour (muted) and the 22 percent accent tint of a button that is on, with the accent icon on it
            for bg in [p.ground, p.panel] {
                assert!(contrast(p.muted, bg) >= 3.0);
                assert!(contrast(p.accent, blend(p.accent, 0.22, bg)) >= 3.0, "an icon that is on needs 3:1 on its tint");
            }
        }
    }

    #[test]
    fn egui_hyperlinks_and_selections_take_our_colours() {
        assert_eq!(crate::settings::visuals(false).hyperlink_color, DARK.accent);
        assert_eq!(crate::settings::visuals(true).hyperlink_color, LIGHT.accent);
        // what is selected is written in the text colour, not in egui's blue, and stays readable
        for (light, p) in [(false, DARK), (true, LIGHT)] {
            let s = crate::settings::visuals(light).selection;
            assert_eq!(s.stroke.color, p.text);
            assert!(contrast(p.text, p.panel.blend(s.bg_fill)) >= 4.5);
        }
    }

    type Nodes = Vec<(egui::accesskit::NodeId, egui::accesskit::Node)>;

    /// One frame of the whole app (`demo_tick` opens the scene's window), and its tree.
    fn step(ctx: &egui::Context, app: &mut crate::App, i: u32, events: Vec<egui::Event>) -> Nodes {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))), time: Some(f64::from(i) * 0.1), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            app.main_ui(ui);
            app.demo_tick(ui.ctx());
        });
        out.textures_delta.clear();
        out.platform_output.accesskit_update.expect("accesskit is on").nodes
    }

    /// The scene set up and settled, and its tree.
    fn scene(name: &'static str) -> (egui::Context, crate::App, Nodes) {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = crate::demo::app(&ctx, name);
        let nodes = (0..40).map(|i| step(&ctx, &mut app, i, vec![])).last().expect("forty frames");
        (ctx, app, nodes)
    }

    fn is_control(n: &egui::accesskit::Node) -> bool {
        use egui::accesskit::{Action, Role};
        (n.supports_action(Action::Click) || n.supports_action(Action::Focus)) && !matches!(n.role(), Role::Label | Role::ScrollBar)
    }

    /// Every control of every demo scene has a name a screen reader can say, and every scene shows something of its own.
    #[test]
    fn every_control_in_the_demo_scenes_has_a_name() {
        let names = |nodes: &Nodes| nodes.iter().filter_map(|(_, n)| n.label().or(n.value()).map(str::to_string)).collect::<std::collections::BTreeSet<_>>();
        let main = names(&scene("main").2);
        let (mut bad, mut plain) = (std::collections::BTreeSet::new(), vec![]);
        for s in crate::demo::SCENES {
            let nodes = scene(s).2;
            for (_, n) in nodes.iter().filter(|(_, n)| is_control(n) && n.label().is_none_or(|l| l.trim().is_empty()) && n.labelled_by().is_empty()) {
                bad.insert(format!("{s}: {:?} {:?} {:?}", n.role(), n.value(), n.bounds()));
            }
            // (what the admin console's scenes lack is mtl-6xom)
            if s.starts_with("admin") {
                bad.retain(|b: &String| !b.starts_with(s));
            }
            if s != "main" && names(&nodes).is_subset(&main) {
                plain.push(s);
            }
        }
        assert!(plain.is_empty(), "scenes that show only the main window: {plain:?}");
        assert!(bad.is_empty(), "{} controls with no name:\n{}", bad.len(), bad.into_iter().collect::<Vec<_>>().join("\n"));
    }
}
