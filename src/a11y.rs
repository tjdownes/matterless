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
pub mod tests;
