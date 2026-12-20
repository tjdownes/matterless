// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The one confirmation every destructive or outward admin write goes through (spec 060, FR-020): it names the server, the object and the
//! effect, its button repeats the verb, and Esc or Cancel do nothing. For permanent or mass actions the admin must also type a word.
//! The writes themselves come with the beads that need them (mtl-b37.5 and later); until then only the tests build one.
#![allow(dead_code)]
use crate::settings::pal;
use eframe::egui::{self, Margin, RichText, Stroke};

/// Longest word the admin is asked to type.
const WORD_MAX: usize = 60;
/// What is asked for when the object's own name cannot be used.
const FIXED_WORD: &str = "DELETE";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Answer {
    Pending,
    Confirmed,
    Cancelled,
}

pub struct Confirm {
    /// The server's name as the app knows it.
    server: String,
    /// "Deactivate", "Revoke all sessions": the dialog title and the confirm button.
    verb: String,
    /// What it is done to: `user alice`, `setting ServiceSettings.SiteURL`.
    object: String,
    /// One sentence on what happens.
    effect: String,
    /// A risk note shown in the warning color (lock-out risks, FR-036).
    risk: Option<String>,
    /// The word to type before the button works.
    word: Option<String>,
    typed: String,
}

/// Text that came from the server or the admin, made safe to show: no invisible or control characters.
fn tidy(s: &str, max: usize) -> String {
    crate::text::clean_name(s).chars().filter(|c| !c.is_control()).take(max).collect()
}

impl Confirm {
    pub fn new(server: &str, verb: &str, object: &str, effect: &str) -> Confirm {
        Confirm { server: tidy(server, 120), verb: tidy(verb, 60), object: tidy(object, 160), effect: tidy(effect, 300), risk: None, word: None, typed: String::new() }
    }

    pub fn risk(mut self, note: &str) -> Confirm {
        self.risk = Some(tidy(note, 300));
        self
    }

    /// Require typing `word` (for permanent or mass actions: the object's name, or a word such as DELETE). A name that is empty, too long
    /// to type, or has hidden characters in it (so that two different names could look the same) is replaced by the fixed word, never dropped.
    pub fn typed(mut self, word: &str) -> Confirm {
        let w = word.trim();
        let clean = tidy(w, usize::MAX);
        self.word = Some(if clean.is_empty() || clean != w || clean.chars().count() > WORD_MAX { FIXED_WORD.to_string() } else { clean });
        self
    }

    pub fn title(&self) -> String {
        format!("{} {}?", self.verb, self.object)
    }

    /// The lines under the title.
    pub fn lines(&self) -> [String; 3] {
        [format!("Server: {}", self.server), format!("Object: {}", self.object), format!("Effect: {}", self.effect)]
    }

    pub fn prompt(&self) -> Option<String> {
        self.word.as_ref().map(|w| format!("Type {w} to confirm"))
    }

    /// The button may be pressed: always, unless a word is asked for and what was typed is not exactly it.
    pub fn ready(&self) -> bool {
        self.word.as_ref().is_none_or(|w| self.typed.trim() == w)
    }

    /// Draw the dialog over everything and say what was decided. Enter does not confirm unless the Confirm button has the keyboard focus; Esc cancels.
    pub fn show(&mut self, host: &egui::Ui) -> Answer {
        let mut answer = Answer::Pending;
        let resp = egui::Modal::new(host.make_persistent_id("admin_confirm"))
            .frame(egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border)).corner_radius(12).inner_margin(Margin::same(16)))
            .show(host.ctx(), |ui| {
                ui.set_max_width(420.0);
                ui.label(RichText::new(self.title()).strong().size(16.0));
                ui.add_space(4.0);
                for l in self.lines() {
                    ui.label(RichText::new(l).color(pal().body));
                }
                if let Some(r) = &self.risk {
                    ui.add_space(4.0);
                    ui.label(RichText::new(r).color(pal().warn_text).strong());
                }
                if let Some(prompt) = self.prompt() {
                    ui.add_space(6.0);
                    ui.label(RichText::new(prompt).color(pal().muted));
                    let r = ui.add(egui::TextEdit::singleline(&mut self.typed).desired_width(300.0));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Type the name to confirm"));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        answer = Answer::Cancelled;
                    }
                    let b = egui::Button::new(RichText::new(&self.verb).color(pal().on_badge).strong()).fill(pal().badge_bg);
                    if ui.add_enabled(self.ready(), b).clicked() {
                        answer = Answer::Confirmed;
                    }
                });
            });
        if answer == Answer::Pending && resp.should_close() {
            answer = Answer::Cancelled;
        }
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_server_object_and_effect() {
        let c = Confirm::new("chat.example.com", "Deactivate", "user alice", "They are signed out and cannot log in.");
        assert_eq!(c.title(), "Deactivate user alice?");
        let l = c.lines();
        assert_eq!(l[0], "Server: chat.example.com");
        assert_eq!(l[1], "Object: user alice");
        assert!(l[2].contains("cannot log in"));
        assert!(c.ready() && c.prompt().is_none());
    }

    #[test]
    fn a_typed_word_must_match_exactly() {
        let mut c = Confirm::new("s", "Delete", "team Ops", "gone").typed("Ops");
        assert!(!c.ready());
        assert_eq!(c.prompt().as_deref(), Some("Type Ops to confirm"));
        c.typed = "ops".into();
        assert!(!c.ready(), "case matters");
        c.typed = "Ops2".into();
        assert!(!c.ready());
        c.typed = "  Ops ".into();
        assert!(c.ready(), "surrounding spaces are forgiven");
    }

    #[test]
    fn hostile_names_are_cleaned_and_capped() {
        let evil = format!("al\u{202E}ice\u{0007}{}", "x".repeat(500));
        let c = Confirm::new("s\ns", "Do", &evil, "e").typed(&evil);
        assert!(!c.object.contains('\u{202E}') && !c.object.contains('\u{7}'));
        assert!(c.object.chars().count() <= 160);
        assert_eq!(c.word.as_deref(), Some(FIXED_WORD), "a name with hidden characters or too long is replaced");
        assert!(!c.server.contains('\n'));
        assert!(!c.ready());
        for w in ["\u{200B}", "", "   "] {
            let c = Confirm::new("s", "v", "o", "e").typed(w);
            assert!(!c.ready() && c.word.as_deref() == Some(FIXED_WORD), "an empty word still asks for one: {w:?}");
        }
        let c = Confirm::new("s", "v", "o", "e").typed("  Ops  ");
        assert_eq!(c.word.as_deref(), Some("Ops"));
    }

    #[test]
    fn esc_cancels_and_enter_confirms_only_with_the_button_focused() {
        let ctx = egui::Context::default();
        let mut c = Confirm::new("s", "Delete", "user bob", "gone");
        let mut run = |events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))), events, ..Default::default() };
            let mut a = Answer::Pending;
            let mut out = ctx.run_ui(input, |ui| a = c.show(ui));
            out.textures_delta.clear();
            a
        };
        assert_eq!(run(vec![]), Answer::Pending);
        let key = |k, pressed| egui::Event::Key { key: k, physical_key: Some(k), pressed, repeat: false, modifiers: Default::default() };
        assert_eq!(run(vec![key(egui::Key::Enter, true), key(egui::Key::Enter, false)]), Answer::Pending);
        assert_eq!(run(vec![key(egui::Key::Escape, true), key(egui::Key::Escape, false)]), Answer::Cancelled);
        // Tab to Cancel, Tab to the Confirm button, then Enter confirms
        let mut c2 = Confirm::new("s", "Delete", "user bob", "gone");
        let ctx2 = egui::Context::default();
        let step = |c: &mut Confirm, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))), events, ..Default::default() };
            let mut a = Answer::Pending;
            let mut out = ctx2.run_ui(input, |ui| a = c.show(ui));
            out.textures_delta.clear();
            a
        };
        step(&mut c2, vec![]);
        for _ in 0..2 {
            step(&mut c2, vec![key(egui::Key::Tab, true), key(egui::Key::Tab, false)]);
        }
        assert_eq!(step(&mut c2, vec![key(egui::Key::Enter, true), key(egui::Key::Enter, false)]), Answer::Confirmed);
    }
}
