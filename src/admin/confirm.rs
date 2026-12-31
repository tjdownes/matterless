// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The one confirmation every destructive or outward admin write goes through (spec 060, FR-020): it names the server, the object and the
//! effect, its button repeats the verb, and Esc or Cancel do nothing. For permanent or mass actions the admin must also type a word.
use crate::settings::pal;
use eframe::egui::{self, RichText};

/// Longest word the admin is asked to type.
const WORD_MAX: usize = 60;
/// Most detail lines shown: a change with more differences must not be offered.
pub const DETAILS_MAX: usize = 60;
/// Longest detail line: a scheme's description (1024) with its label.
const DETAIL_LEN: usize = 1100;
/// What is asked for when the object's own name cannot be used.
const FIXED_WORD: &str = "DELETE";
/// The same, for giving someone a role.
pub const GRANT_WORD: &str = "GRANT";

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
    /// The confirm button, when the verb alone reads badly on it.
    button: Option<&'static str>,
    /// Further lines, such as each changed value.
    pub(super) details: Vec<String>,
    /// The word to type before the button works.
    word: Option<String>,
    typed: String,
    /// What it is done to on screen (`tether::key`), if that is drawn somewhere.
    target: Option<egui::Id>,
}

/// Text that came from the server or the admin, made safe to show: no invisible or control characters.
fn tidy(s: &str, max: usize) -> String {
    crate::text::flat(s, max).chars().take(max).collect()
}

impl Confirm {
    pub fn new(server: &str, verb: &str, object: &str, effect: &str) -> Confirm {
        Confirm { server: tidy(server, 120), verb: tidy(verb, 60), object: tidy(object, 160), effect: tidy(effect, 300), risk: None, button: None, details: Vec::new(), word: None, typed: String::new(), target: None }
    }

    pub fn risk(mut self, note: &str) -> Confirm {
        self.risk = Some(tidy(note, 300));
        self
    }

    pub fn button(mut self, label: &'static str) -> Confirm {
        self.button = Some(label);
        self
    }

    pub fn target(mut self, key: egui::Id) -> Confirm {
        self.target = Some(key);
        self
    }

    pub fn details(mut self, lines: Vec<String>) -> Confirm {
        self.details = lines.iter().take(DETAILS_MAX).map(|l| tidy(l, DETAIL_LEN)).collect();
        self
    }

    /// Require typing `word` (for permanent or mass actions: the object's name, or a word such as DELETE). A name that is empty, too long
    /// to type, or has hidden characters in it (so that two different names could look the same) is replaced by the fixed word, never dropped.
    pub fn typed(self, word: &str) -> Confirm {
        self.typed_or(word, FIXED_WORD)
    }

    /// The same, with the word that is asked for in place of such a name.
    pub fn typed_or(mut self, word: &str, instead: &str) -> Confirm {
        let w = word.trim();
        let clean = tidy(w, usize::MAX);
        self.word = Some(if clean.is_empty() || clean != w || clean.chars().count() > WORD_MAX { instead.to_string() } else { clean });
        self
    }

    pub fn title(&self) -> String {
        format!("{} {}?", self.verb, self.object)
    }

    /// The lines under the title, which names the object: what happens, and on which server.
    pub fn lines(&self) -> [String; 2] {
        [self.effect.clone(), format!("It happens on the server {}.", self.server)]
    }

    #[cfg(test)]
    pub fn risk_text(&self) -> &str {
        self.risk.as_deref().unwrap_or_default()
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
        let (title, verb) = (self.title(), self.button.map_or_else(|| self.verb.clone(), str::to_string));
        let mut d = crate::dialog::Dialog::new("admin_confirm", &title).destroys().actions();
        if let Some(key) = self.target {
            d = d.target(key);
        }
        let out = d.show(host, |ui, dlg| {
            let first = dlg.first_frame;
            dlg.body(ui, |ui, _| {
                let [effect, on] = self.lines();
                ui.label(RichText::new(effect).color(pal().body));
                ui.label(crate::kit::muted(&on));
                for l in &self.details {
                    ui.add(egui::Label::new(RichText::new(l).color(pal().body)).wrap());
                }
                if let Some(r) = &self.risk {
                    ui.add_space(4.0);
                    ui.label(RichText::new(r).color(pal().warn_text).strong());
                }
                if let Some(prompt) = self.prompt() {
                    let r = crate::kit::Field::new(&prompt, &mut self.typed).show(ui);
                    crate::kit::focus_open(ui, &r, first); // safe: the word itself is the confirmation, and Enter does not press the button
                }
            });
            dlg.footer(ui, |ui| {
                if crate::kit::danger(ui, &verb, self.ready()) {
                    answer = Answer::Confirmed;
                }
                if crate::kit::secondary(ui, "Cancel", true) {
                    answer = Answer::Cancelled;
                }
            });
        });
        if answer == Answer::Pending && out.close {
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
        assert!(l[0].contains("cannot log in"));
        assert_eq!(l[1], "It happens on the server chat.example.com.");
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
        // Tab to Close, Cancel and the Confirm button, then Enter confirms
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
        for _ in 0..3 {
            step(&mut c2, vec![key(egui::Key::Tab, true), key(egui::Key::Tab, false)]);
        }
        assert_eq!(step(&mut c2, vec![key(egui::Key::Enter, true), key(egui::Key::Enter, false)]), Answer::Confirmed);
    }

    #[test]
    fn a_typed_confirmation_opens_in_its_box_and_enter_there_does_not_confirm() {
        let ctx = egui::Context::default();
        let mut c = Confirm::new("s", "Delete", "team Ops", "gone").typed("Ops");
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        let mut answers = vec![];
        for events in [vec![], vec![], vec![egui::Event::Text("Ops".into())], vec![], vec![key(egui::Key::Enter)], vec![], vec![key(egui::Key::Escape)]] {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| answers.push(c.show(ui)));
            out.textures_delta.clear();
        }
        assert!(c.ready(), "typed at once, without a click: {:?}", c.typed);
        assert_eq!(answers.pop(), Some(Answer::Cancelled));
        assert!(answers.iter().all(|a| *a == Answer::Pending), "{answers:?}");
    }
}
