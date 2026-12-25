// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Ctrl+Up / Ctrl+Down in a message box (Cmd too): the messages I sent from this box before. It starts in an empty box and goes on
//! only while the box holds the recalled text unchanged, so typed text is never replaced. Kept in memory only, forgotten on sign-out.

use eframe::egui;
use std::collections::HashMap;

/// Most messages remembered per box.
const MAX: usize = 20;

#[derive(Default)]
struct Past {
    sent: Vec<String>,
    /// The entry last put in the box; it only counts while the box still holds exactly that text.
    at: usize,
}

/// Per box: the key is `typing_scope` (channel, or channel and thread).
#[derive(Default)]
pub struct Recall(HashMap<String, Past>);

impl Recall {
    pub fn push(&mut self, scope: &str, msg: &str) {
        if msg.trim().is_empty() {
            return;
        }
        let p = self.0.entry(scope.to_string()).or_default();
        if p.sent.last().is_none_or(|last| last != msg) {
            p.sent.push(msg.to_string());
            if p.sent.len() > MAX {
                p.sent.remove(0);
            }
        }
        p.at = p.sent.len(); // the next step back starts at the newest
    }

    /// Whether the box holds a recalled text, unchanged (no suggestion list then: Enter sends).
    pub fn holds(&self, scope: &str, draft: &str) -> bool {
        self.0.get(scope).is_some_and(|p| p.sent.get(p.at).is_some_and(|s| s == draft))
    }

    /// The text the box should show after a step back (`up`) or forward (empty past the newest); None when the key is not ours.
    fn step(&mut self, scope: &str, draft: &str, up: bool) -> Option<String> {
        let recalling = self.holds(scope, draft);
        let p = self.0.get_mut(scope)?;
        if !recalling {
            if !up || !draft.is_empty() {
                return None;
            }
            p.at = p.sent.len();
        }
        p.at = if up { p.at.saturating_sub(1) } else { p.at + 1 };
        Some(p.sent.get(p.at).cloned().unwrap_or_default())
    }

    /// Handle the keys for the focused box `id`.
    pub fn keys(&mut self, ui: &egui::Ui, id: egui::Id, scope: &str, draft: &mut String) {
        for (key, up) in [(egui::Key::ArrowUp, true), (egui::Key::ArrowDown, false)] {
            // (with Shift or Alt the keys select text or change channel)
            let ours = |e: &egui::Event| matches!(e, egui::Event::Key { key: k, pressed: true, modifiers: m, .. } if *k == key && !m.shift && !m.alt && (m.ctrl || m.command));
            let pressed = ui.input(|i| i.events.iter().any(ours));
            if pressed && let Some(text) = self.step(scope, draft, up) {
                ui.input_mut(|i| i.events.retain(|e| !ours(e)));
                *draft = text;
                let end = draft.chars().count();
                crate::composer::set_selection(ui.ctx(), id, (end, end));
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_in_an_empty_box_and_goes_on_only_while_the_text_is_unchanged() {
        let mut r = Recall::default();
        assert_eq!(r.step("c", "", true), None); // nothing sent: the key stays the text box's
        for m in ["one", "two", "two", "  "] {
            r.push("c", m);
        }
        assert_eq!(r.step("c", "half", true), None); // typed text is never replaced
        assert_eq!(r.step("c", "", false), None);
        assert_eq!(r.step("c", "", true).as_deref(), Some("two"));
        assert!(r.holds("c", "two") && !r.holds("c", "two!"));
        assert_eq!(r.step("c", "two", true).as_deref(), Some("one")); // the repeat was kept once, the blank not at all
        assert_eq!(r.step("c", "one", true).as_deref(), Some("one")); // stays at the oldest
        assert_eq!(r.step("c", "one", false).as_deref(), Some("two"));
        assert_eq!(r.step("c", "two", false).as_deref(), Some(""));
        assert_eq!(r.step("c", "", false), None);
        assert_eq!(r.step("c", "", true).as_deref(), Some("two"));
        assert_eq!(r.step("c", "two!", true), None); // edited: it is typed text now
        assert_eq!(r.step("c", "two!", false), None);
        assert_eq!(r.step("other", "", true), None); // per box
    }

    #[test]
    fn the_keys_recall_in_the_channel_box_and_the_reply_box() {
        use crate::{App, demo};
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene("main")));
        let frame = |app: &mut App, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))), events, ..Default::default() };
            ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
        };
        let key = |key, modifiers| [true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }).to_vec();
        frame(&mut app, vec![]);
        let root = app.posts[0].id.clone();
        app.open_thread(root);
        frame(&mut app, vec![]);
        for b in [0, 1] {
            let id = app.box_ids[b].unwrap();
            let draft = |app: &mut App| if b == 0 { app.draft.clone() } else { app.thread.as_ref().unwrap().draft.clone() };
            let text = format!("box {b} @a");
            if b == 0 { app.draft = text.clone() } else { app.thread.as_mut().unwrap().draft = text.clone() }
            ctx.memory_mut(|m| m.request_focus(id));
            frame(&mut app, vec![]);
            app.comp = None; // (setting the text by hand may have opened the list)
            app.comp_dismissed = None;
            frame(&mut app, key(egui::Key::Enter, egui::Modifiers::NONE));
            assert_eq!(draft(&mut app), "", "box {b}: sent");
            frame(&mut app, key(egui::Key::ArrowUp, egui::Modifiers::COMMAND));
            assert_eq!(draft(&mut app), text, "box {b}: back, its own list");
            frame(&mut app, vec![]);
            assert!(app.comp.is_none(), "box {b}: no suggestions for a recalled text");
            frame(&mut app, key(egui::Key::Enter, egui::Modifiers::NONE));
            assert_eq!(draft(&mut app), "", "box {b}: Enter sends it");
            frame(&mut app, key(egui::Key::ArrowUp, egui::Modifiers::COMMAND));
            frame(&mut app, key(egui::Key::ArrowDown, egui::Modifiers::COMMAND));
            assert_eq!(draft(&mut app), "", "box {b}: forward");
            if b == 0 { app.draft = "typed".into() } else { app.thread.as_mut().unwrap().draft = "typed".into() }
            frame(&mut app, key(egui::Key::ArrowUp, egui::Modifiers::COMMAND));
            assert_eq!(draft(&mut app), "typed", "box {b}: typed text stays");
        }
    }

    #[test]
    fn the_list_is_bounded_and_a_send_starts_over() {
        let mut r = Recall::default();
        for n in 0..MAX + 5 {
            r.push("c", &n.to_string());
        }
        assert_eq!(r.0["c"].sent.len(), MAX);
        assert_eq!(r.step("c", "", true), Some((MAX + 4).to_string()));
        r.push("c", "new");
        assert_eq!(r.step("c", "", true).as_deref(), Some("new"));
    }
}
