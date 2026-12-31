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
    name_with(r, || name.to_string());
}

/// The same for a name that has to be put together: only done while a screen reader is connected. `name` must not ask egui anything (its lock is held).
pub fn name_with(r: &egui::Response, name: impl FnOnce() -> String) {
    r.ctx.accesskit_node_builder(r.id, |n| n.set_label(crate::text::flat(&name(), 200)));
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

/// Call at the end of what a scroll area holds: the control in it that just got the focus comes into view (egui leaves it where it is).
/// Not for a press of the mouse: what is under the pointer must not move (a click in a cut-off code block starts a selection). Its top edge when the view moves for it.
pub fn reveal(ui: &egui::Ui) -> Option<f32> {
    let r = ui.memory(|m| m.focused()).and_then(|id| ui.ctx().read_response(id))?;
    let (view, mine) = (ui.clip_rect().y_range(), r.layer_id == ui.layer_id() && ui.min_rect().expand(1.0).contains_rect(r.rect));
    let mine = mine && r.sense.senses_click(); // (a message row: `follow` did it)
    let mine = mine && !ui.input(|i| i.pointer.any_down() || i.pointer.any_released());
    // in a dialog the edges with more behind them fade (`Dialog`): the control comes clear of that too
    let edge = if ui.layer_id().order == egui::Order::Foreground { ui.spacing().scroll.fade.size } else { 0.0 };
    let hidden = mine && r.gained_focus() && !(view.contains(r.rect.top() - edge) && view.contains(r.rect.bottom() + edge));
    if hidden {
        ui.scroll_to_rect_animation(r.rect.expand2(egui::vec2(0.0, edge.max(8.0))), None, egui::style::ScrollAnimation::none());
    }
    hidden.then_some(r.rect.top())
}

/// Call before drawing a dialog's layer (or the admin console's, the background): when a window over it has closed, what had the focus in it
/// gets it back. Asked for a few frames: a closed window's layer still counts as modal for egui on the first ones.
pub fn keep_focus(ctx: &egui::Context, layer: egui::LayerId) {
    let key = layer.id.with("focus-kept");
    let (focused, over, pass) = (ctx.memory(|m| m.focused()), ctx.memory(|m| m.top_modal_layer()).is_some_and(|l| l != layer), ctx.cumulative_pass_nr());
    // (what an earlier opening left is not used: its focus may have been on a button that deletes)
    let kept = ctx.data(|d| d.get_temp::<(Option<egui::Id>, u8, u64)>(key)).filter(|k| pass <= k.2 + 1);
    let (last, tries, _) = kept.unwrap_or_default();
    let (last, tries) = match last {
        _ if over => (last, 3),
        Some(id) if tries > 0 => {
            ctx.memory_mut(|m| m.request_focus(id));
            ctx.request_repaint();
            (last, tries - 1)
        }
        // (a window has the focus one frame before it counts as open: what is not in this layer is not kept)
        _ => (focused.filter(|id| ctx.read_response(*id).is_some_and(|r| r.layer_id == layer)).or(last), 0),
    };
    ctx.data_mut(|d| d.insert_temp(key, (last, tries, pass)));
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
    use serde_json::json;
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
                v.push((format!("{tn} on {gn}"), t, g, 4.5));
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
        for (gn, g) in [("ground", p.ground), ("panel", p.panel)] {
            // a choice that is on (`kit::segmented`) and my reaction
            v.push((format!("text on a chip that is on ({gn})"), p.text, blend(p.accent, 0.22, g), 4.5));
            v.push((format!("\"Acknowledged\" on its tint ({gn})"), p.accent, blend(p.accent, 0.12, g), 4.5)); // (`draw_acks`)
            v.push((format!("warn_text on {gn}"), p.warn_text, g, 4.5));
            // a chosen row (`kit::list_row`) and the one under the pointer, with what is written in them and the focus ring
            for (rn, r) in [("chosen", blend(p.accent, 0.08, g)), ("hovered", blend(p.strong, 0.06, g))] {
                for (tn, t) in [("text", p.text), ("muted", p.muted), ("faint", p.faint), ("accent", p.accent)] {
                    v.push((format!("{tn} on a {rn} row ({gn})"), t, r, 4.5));
                }
                v.push((format!("focus ring on a {rn} row ({gn})"), p.accent, r, 3.0));
            }
        }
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

    /// Check boxes and radio circles (`kit::outlined`) and the chosen choice of `kit::segmented`, in every theme and in a pasted one whose
    /// links are the colour of its background.
    #[test]
    fn check_boxes_and_the_chosen_segment_stand_out_in_every_theme() {
        let ctx = egui::Context::default();
        let hostile: crate::custom_theme::Custom = serde_json::from_value(serde_json::json!({"centerChannelBg": "#ffffff", "linkColor": "#ffffff"})).unwrap();
        let presets = [Theme::Dark, Theme::Light, Theme::Denim, Theme::Sapphire, Theme::Quartz, Theme::Indigo, Theme::Onyx];
        let schemes = presets.iter().flat_map(|t| [false, true].map(|light| (format!("{t:?} light {light}"), t.scheme(light), light))).chain([("hostile".into(), hostile.scheme(), true)]);
        let mut failed = vec![];
        for (name, scheme, light) in schemes {
            let (p, mut drawn) = (scheme.main, None);
            ctx.all_styles_mut(|s| s.visuals = scheme.visuals(light));
            let mut out = ctx.run_ui(Default::default(), |ui| crate::kit::outlined(ui, |ui| drawn = Some(ui.visuals().widgets.inactive)));
            out.textures_delta.clear();
            let w = drawn.unwrap();
            let (edge, mark, fill) = (w.bg_stroke.color, w.fg_stroke.color, w.bg_fill);
            let pairs = [("outline on panel", edge, p.panel, 3.0), ("outline on raised", edge, p.raised, 3.0), ("check mark in its box", mark, fill, 3.0), ("chosen segment on the capsule", p.accent, p.raised, 3.0), ("its words", p.on_accent, p.accent, 4.5)];
            for (what, fg, bg, min) in pairs {
                let r = contrast(fg, bg);
                if r < min {
                    failed.push(format!("{name}: {what} is {r:.2}:1, needs {min}:1"));
                }
            }
        }
        assert!(failed.is_empty(), "{}", failed.join("\n"));
    }

    #[test]
    fn accent_is_a_visible_focus_ring_on_the_panel() {
        for (light, p) in [(false, &DARK), (true, &LIGHT)] {
            let egui_ring = crate::settings::visuals(light).widgets.active.bg_stroke.color; // (check boxes, menus, plain buttons)
            for bg in [p.panel, p.ground, p.raised, p.rail] {
                assert!(contrast(p.accent, bg) >= 3.0 && contrast(egui_ring, bg) >= 3.0, "{bg:?}");
            }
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
        frame(ctx, app, i, events).0
    }

    /// The same, and what was painted.
    fn frame(ctx: &egui::Context, app: &mut crate::App, i: u32, events: Vec<egui::Event>) -> (Nodes, Vec<egui::epaint::ClippedShape>) {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))), time: Some(f64::from(i) * 0.1), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            app.main_ui(ui);
            app.demo_tick(ui.ctx());
        });
        out.textures_delta.clear();
        (out.platform_output.accesskit_update.expect("accesskit is on").nodes, out.shapes)
    }

    /// The scene set up and settled, and its tree.
    fn scene(name: &'static str) -> (egui::Context, crate::App, Nodes) {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = crate::demo::app(&ctx, name);
        let nodes = (0..40).map(|i| step(&ctx, &mut app, i, vec![])).last().expect("forty frames");
        (ctx, app, nodes)
    }

    /// What `f` finds wrong in each demo scene (six at a time: there are 90).
    fn every_scene(f: impl Fn(&'static str) -> Vec<String> + Sync) -> Vec<String> {
        let next = std::sync::atomic::AtomicUsize::new(0);
        let work = || std::iter::from_fn(|| crate::demo::SCENES.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))).flat_map(|s| f(s)).collect::<Vec<_>>();
        std::thread::scope(|t| {
            let all: Vec<_> = (0..6).map(|_| t.spawn(work)).collect();
            all.into_iter().flat_map(|h| h.join().expect("no scene panics")).collect()
        })
    }

    fn is_control(n: &egui::accesskit::Node) -> bool {
        use egui::accesskit::{Action, Role};
        (n.supports_action(Action::Click) || n.supports_action(Action::Focus)) && !matches!(n.role(), Role::Label | Role::ScrollBar)
    }

    /// Every control and window of every demo scene has a name a screen reader can say (and a control is not called text), and every scene shows something of its own.
    #[test]
    fn every_control_in_the_demo_scenes_has_a_name() {
        use egui::accesskit::{Action, Role};
        let names = |nodes: &Nodes| nodes.iter().filter_map(|(_, n)| n.label().or(n.value()).map(str::to_string)).collect::<std::collections::BTreeSet<_>>();
        let main = names(&scene("main").2);
        let bad = every_scene(|s| {
            let nodes = scene(s).2;
            let mut bad = vec![];
            let mut buttons = std::collections::HashSet::new();
            for (_, n) in &nodes {
                let (click, focus) = (n.supports_action(Action::Click), n.supports_action(Action::Focus));
                if is_control(n) && n.label().is_none_or(|l| l.trim().is_empty()) && n.labelled_by().is_empty() {
                    bad.push(format!("{s}: no name: {:?} {:?} {:?}", n.role(), n.value(), n.bounds()));
                }
                if n.role() == Role::Dialog && n.label().is_none() || n.role() == Role::Label && click && focus {
                    bad.push(format!("{s}: a window without a title, or a button that says it is text: {:?} {:?}", n.role(), n.value().or(n.label())));
                }
                // in the admin console a button that repeats says whose it is
                if s.starts_with("admin") && is_control(n) && n.label().is_some_and(|l| !buttons.insert(l)) {
                    bad.push(format!("{s}: two controls are called {:?}", n.label()));
                }
            }
            if s != "main" && names(&nodes).is_subset(&main) {
                bad.push(format!("{s}: shows only the main window"));
            }
            bad
        });
        assert!(bad.is_empty(), "{} problems:\n{}", bad.len(), bad.join("\n"));
    }

    #[test]
    fn a_table_cell_says_its_column_and_a_row_its_place() {
        let nodes = scene("adminusers").2;
        assert!(nodes.iter().any(|(_, n)| n.value().is_some_and(|v| v.starts_with("Email: ") && v.contains('@'))));
        let row = nodes.iter().find(|(_, n)| n.label().is_some_and(|l| l.ends_with("Opens the user"))).expect("a row");
        let (at, of) = (row.1.position_in_set().expect("a place"), row.1.size_of_set().expect("a size"));
        assert!((1..=of).contains(&at) && of > 1, "{at} of {of}");
    }

    /// The look of what is painted near `at`, without its text: to see whether the focus shows.
    fn look(shapes: &[egui::epaint::ClippedShape], at: egui::Rect) -> std::collections::BTreeSet<String> {
        fn add(s: &egui::Shape, at: egui::Rect, out: &mut std::collections::BTreeSet<String>) {
            match s {
                egui::Shape::Vec(v) => v.iter().for_each(|s| add(s, at, out)),
                egui::Shape::Text(t) if at.intersects(t.visual_bounding_rect()) => drop(out.insert(format!("{:?} {:?} {:?} {:?}", t.pos, t.underline, t.fallback_color, t.override_text_color))),
                egui::Shape::Text(_) | egui::Shape::Noop | egui::Shape::Mesh(_) | egui::Shape::Callback(_) => {}
                s if at.contains_rect(s.visual_bounding_rect()) => drop(out.insert(format!("{s:?}"))),
                _ => {}
            }
        }
        let mut out = std::collections::BTreeSet::new();
        shapes.iter().for_each(|s| add(&s.shape, at.expand(6.0), &mut out));
        out
    }

    fn press(key: egui::Key) -> Vec<egui::Event> {
        vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]
    }

    /// Tab from the first control round to it again, then Escape until no window is left. What is wrong on the way is listed.
    /// `known`: what earlier scenes showed of the main window and the admin menu, not looked at again (the walk is long enough).
    fn walk(s: &'static str, known: &std::sync::Mutex<std::collections::HashSet<String>>) -> Vec<String> {
        use egui::accesskit::Role;
        let (ctx, mut app, nodes) = scene(s);
        let mut bad = vec![];
        let mut i = 40;
        let mut frame = |app: &mut crate::App, events| {
            i += 1;
            frame(&ctx, app, i, events)
        };
        let is_open = |nodes: &Nodes| nodes.iter().any(|(_, n)| n.role() == Role::Dialog);
        let say = |nodes: &Nodes, id| nodes.iter().find(|(i, _)| *i == id).map_or_else(String::new, |(_, n)| format!("{:?} {:?}", n.role(), n.label().or(n.value()).unwrap_or("")));
        let window = is_open(&nodes);
        let (mut stops, mut before, mut lost) = (vec![], vec![], 0);
        loop {
            let (first, _) = frame(&mut app, press(egui::Key::Tab));
            let at = ctx.memory(|m| m.focused()).map(|id| id.accesskit_id());
            if let Some(id) = at.filter(|id| !window && !stops.contains(id) && !known.lock().expect("no panic").insert(say(&first, *id))) {
                stops.push(id);
                continue;
            }
            (0..2).for_each(|_| drop(frame(&mut app, vec![]))); // a list moves for the focus two frames later
            let (nodes, shapes) = frame(&mut app, vec![]);
            let Some(r) = ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)) else {
                lost += 1; // (after the last control egui focuses nothing once, then the first)
                if lost > 2 {
                    bad.push(format!("{s}: Tab goes nowhere after {} controls", stops.len()));
                    break;
                }
                continue;
            };
            let id = r.id.accesskit_id();
            if stops.contains(&id) {
                if stops[0] != id {
                    bad.push(format!("{s}: Tab does not come round, it is stuck at {}", say(&nodes, id)));
                }
                break;
            }
            stops.push(id);
            let what = say(&nodes, id);
            if r.interact_rect.height() < r.rect.height().min(40.0) - 2.0 {
                bad.push(format!("{s}: out of view with the focus: {what} {:?}", r.rect));
            }
            let mut same = !what.contains("Input") && look(&shapes, r.rect) == look(&before, r.rect);
            if same {
                // (or the list moved, and the row before it was here with the focus)
                ctx.memory_mut(|m| m.surrender_focus(r.id));
                frame(&mut app, vec![]);
                let off = frame(&mut app, vec![]).1;
                same = ctx.memory(|m| m.focused()) != Some(r.id) && look(&shapes, r.rect) == look(&off, r.rect); // (some boxes take it back)
                ctx.memory_mut(|m| m.request_focus(r.id));
                frame(&mut app, vec![]);
            }
            if same {
                bad.push(format!("{s}: the focus does not show: {what} {:?}", r.rect));
            }
            before = shapes;
        }
        if window {
            // (a window over the main one: all of its own controls, by the keyboard)
            let own = ctx.memory(|m| m.top_modal_layer());
            for (id, n) in nodes.iter().filter(|(id, n)| is_control(n) && !n.is_disabled() && !stops.contains(id)) {
                let inside = ctx.viewport(|v| v.prev_pass.widgets.layers().any(|(l, w)| Some(*l) == own && w.iter().any(|w| w.id.accesskit_id() == *id && w.sense.is_focusable())));
                if inside {
                    bad.push(format!("{s}: Tab does not reach {:?} {:?}", n.role(), n.label()));
                }
            }
            let closed = (0..4).any(|_| {
                frame(&mut app, press(egui::Key::Escape));
                (0..6).map(|_| frame(&mut app, vec![])).last().is_some_and(|(n, _)| !is_open(&n) || n.iter().any(|(_, n)| n.label() == Some("Discard"))) // (or it asks about what was typed)
            });
            if !closed {
                bad.push(format!("{s}: Escape does not close it"));
            }
        }
        bad
    }

    #[test]
    fn the_keyboard_goes_round_every_demo_scene_in_view_and_escape_closes_its_window() {
        let known = Default::default();
        let bad = every_scene(|s| walk(s, &known));
        assert!(bad.is_empty(), "{} problems:\n{}", bad.len(), bad.join("\n"));
    }

    /// Tab goes to a message, then through what is in it, then its bar; Shift+Tab the same way back.
    #[test]
    fn tab_visits_a_message_before_its_own_buttons_and_shift_tab_goes_the_same_way_back() {
        let (ctx, mut app, _) = scene("main");
        let mut i = 40;
        let mut go = |shift| {
            let modifiers = if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
            let tab = egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers };
            for events in [vec![tab], vec![], vec![]] {
                i += 1;
                frame(&ctx, &mut app, i, events);
            }
            i += 1;
            let nodes = step(&ctx, &mut app, i, vec![]);
            let at = ctx.memory(|m| m.focused()).map(|id| id.accesskit_id());
            nodes.into_iter().find(|(id, _)| Some(*id) == at).map_or_else(String::new, |(_, n)| n.label().or(n.value()).unwrap_or("").to_string())
        };
        while !go(false).starts_with("Message from bob") {}
        let mut there: Vec<_> = std::iter::repeat_with(|| go(false)).take_while(|l| !l.starts_with("Message from cy")).collect();
        assert_eq!(there.last().map(String::as_str), Some("More actions"), "the bar comes last");
        there.truncate(there.iter().position(|l| l.starts_with("React with")).expect("the bar"));
        assert!(there.len() >= 5 && there[0] == "Profile of bob" && there.iter().any(|l| l == "changelog"), "{there:?}");
        // the bar is drawn only while the keyboard is on the message, so the way back comes to what is in it first
        let mut back: Vec<_> = std::iter::repeat_with(|| go(true)).take_while(|l| !l.starts_with("Message from bob")).collect();
        back.reverse();
        assert_eq!(back, there);
    }

    /// The text of a burn-on-read message is in the tree only between opening it and its end, in view or not, whatever the server sent.
    #[test]
    fn a_burn_on_read_text_is_read_out_only_while_it_is_open() {
        use crate::priority::Deadline;
        const SECRET: &str = "quokka";
        for out_of_view in [false, true] {
            let (ctx, mut app, _) = scene("priority2");
            app.posts.iter_mut().find(|p| p.id == "q-3").expect("the sealed one").message = format!("the word is {SECRET}");
            if out_of_view {
                let last = app.posts.last().expect("a post").clone();
                app.posts.extend((0..60).map(|i| crate::api::Post { id: format!("later-{i}"), kind: String::new(), message: "later".into(), create_at: last.create_at + i, ..last.clone() }));
            }
            let mut i = 40;
            let mut said = |app: &mut crate::App| {
                let nodes = (0..6).map(|_| { i += 1; step(&ctx, app, i, vec![]) }).last().expect("six frames");
                let row = nodes.iter().find(|(_, n)| n.label().is_some_and(|l| l.starts_with("Message from cy: burn-on-read message")));
                assert!(row.is_none_or(|(_, n)| n.bounds().is_some_and(|b| b.y1 < 0.0) == out_of_view)); // (a burned one leaves the list)
                format!("{nodes:?}").contains(SECRET)
            };
            assert!(!said(&mut app), "sealed");
            app.burn.burns.insert("q-3".into(), Deadline::after_ms(60_000));
            assert_eq!(said(&mut app), !out_of_view, "open: read where it is drawn, and a row out of view says only what it is");
            app.burn.burns.insert("q-3".into(), Deadline::after_ms(0));
            assert!(!said(&mut app), "burned");
        }
    }

    /// A press in a code block that is cut off by the view starts a selection: the list must not move under the pointer.
    #[test]
    fn a_press_in_a_cut_off_code_block_does_not_move_the_messages() {
        let (ctx, mut app, _) = scene("main");
        let mut i = 40;
        let mut go = |events: Vec<egui::Event>| {
            i += 1;
            step(&ctx, &mut app, i, events)
        };
        let find = |nodes: &Nodes, label: &str| nodes.iter().filter(|(_, n)| n.label().is_some_and(|l| l.starts_with(label))).filter_map(|(id, n)| n.bounds().map(|b| (*id, b))).collect::<Vec<_>>();
        go(vec![egui::Event::PointerMoved(egui::pos2(700.0, 400.0))]);
        let cut = (0..400).find_map(|_| {
            go(vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, 25.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: egui::Modifiers::NONE }]);
            let nodes = (0..8).map(|_| go(vec![])).last().expect("eight frames");
            let bottom = find(&nodes, "Message # Engineering").first().expect("the message box").1.y0 - 65.0; // (its frame and the typing line are between)
            find(&nodes, "Code").into_iter().find(|(_, b)| b.y0 + 20.0 < bottom && b.y1 > bottom + 20.0)
        });
        let (id, was) = cut.expect("a code block cut off by the bottom of the view");
        let at = egui::pos2(was.x0 as f32 + 20.0, was.y0 as f32 + 10.0);
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        for events in [vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![], vec![], vec![button(false)], vec![], vec![]] {
            let nodes = go(events);
            let now = find(&nodes, "Code").into_iter().find(|(n, _)| *n == id).expect("still drawn").1;
            assert!((now.y0 - was.y0).abs() < 1.0, "moved from {} to {}", was.y0, now.y0);
        }
        assert_eq!(ctx.memory(|m| m.focused()).map(|f| f.accesskit_id()), Some(id), "the press did focus the block");
    }

    /// Names, titles and texts of a hostile server: no control has a control or direction character, or a line break, in what is read out.
    #[test]
    fn hostile_names_reach_no_control_of_the_tree_uncleaned() {
        const BAD: &str = "\u{202e}\u{2066}\u{7}\u{200b}x\ny";
        // (as the server sends them: names are cleaned when they are read, texts when they are shown)
        fn read<T: serde::de::DeserializeOwned>(v: serde_json::Value) -> T {
            serde_json::from_value(v).expect("parses")
        }
        for s in ["main", "browse", "details", "dm", "saved", "pinned", "threads", "files", "switcher", "card"] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let mut app = crate::demo::app(&ctx, s);
            let mut nodes = vec![];
            for i in 0..40 {
                nodes = step(&ctx, &mut app, i, vec![]);
                if i == 5 {
                    let who: crate::api::Me = read(json!({"id": "u-bad", "username": format!("bad{BAD}")}));
                    app.names.insert(who.id, who.username);
                    app.teams.push(read(json!({"id": "t-bad", "name": "bad", "display_name": format!("team{BAD}")})));
                    let channel = app.channels[0].id.clone();
                    app.channels.push(read(json!({"id": "c-bad", "name": format!("bad{BAD}"), "display_name": format!("chan{BAD}"), "type": "O", "header": BAD, "purpose": BAD})));
                    let (last, here) = app.posts.last().map(|p| (p.create_at, p.channel_id.clone())).unwrap_or((0, channel));
                    app.posts.push(read(json!({"id": "p-bad", "channel_id": here, "user_id": "u-bad", "create_at": last + 1, "message": format!("hello{BAD} [link{0}](https://example.com) @bad", BAD.replace('\u{200b}', "")), // (Thai needs that one: a message keeps it)
                        "metadata": {"files": [{"id": "f-bad", "name": format!("report{BAD}.pdf"), "size": 10, "mime_type": "application/pdf"}, {"id": "f-png", "name": format!("p{BAD}.png"), "size": 10, "width": 20, "height": 20, "mime_type": "image/png"}],
                            "reactions": [{"user_id": "u-bad", "post_id": "p-bad", "emoji_name": format!("smile{BAD}")}],
                            "embeds": [{"type": "opengraph", "url": "https://example.com", "data": {"title": format!("title{BAD}"), "site_name": BAD, "description": BAD}}]}})));
                }
            }
            let shown = |w: &str| nodes.iter().any(|(_, n)| is_control(n) && n.label().is_some_and(|l| l.contains(w)));
            for w in ["badx", "chanx", "teamx", "reportx"] {
                assert!(s != "main" || shown(w), "{w} is shown");
            }
            let bad: Vec<_> = nodes.iter().filter(|(_, n)| is_control(n) && n.label().is_some_and(|l| l.chars().any(|c| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')))).map(|(_, n)| format!("{:?} {:?}", n.role(), n.label())).collect();
            assert!(bad.is_empty(), "{s}:\n{}", bad.join("\n"));
        }
    }

    #[test]
    fn the_admin_page_gets_the_focus_back_when_a_window_over_it_closes() {
        let (ctx, mut app, _) = scene("adminuser");
        (40..75).for_each(|i| drop(step(&ctx, &mut app, i, press(egui::Key::Tab))));
        let at = ctx.memory(|m| m.focused());
        assert!(at.is_some());
        app.about = true;
        (75..80).for_each(|i| drop(step(&ctx, &mut app, i, vec![])));
        assert_ne!(ctx.memory(|m| m.focused()), at);
        step(&ctx, &mut app, 80, press(egui::Key::Escape));
        (81..86).for_each(|i| drop(step(&ctx, &mut app, i, vec![])));
        assert_eq!((app.about, ctx.memory(|m| m.focused())), (false, at));
    }
}
