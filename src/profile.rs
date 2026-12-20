// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Profile card and my own profile (spec 034). The pure rules are at the top, with tests; the windows and handlers are `impl App` blocks
//! (this module is a child of the crate root, so it can reach `App`'s private fields).

use super::*;
use serde_json::Value;

/// Longest first name, last name and nickname, and longest position, that I may send (the server's own limits).
const NAME_MAX: usize = 64;
const POSITION_MAX: usize = 128;

/// Text from the server or from a text box, made safe to show and to send: control and invisible characters dropped, trimmed, cut to `max`.
fn field(s: &str, max: usize) -> String {
    clean_to(s, usize::MAX).trim().chars().take(max).collect()
}

/// What the profile card shows, cleaned once when the answer arrives. Empty text means "not shown" (the server hides what its privacy
/// settings do not let me see, and people leave fields empty).
#[derive(Debug, PartialEq)]
struct Details {
    /// Full name, else nickname, else username.
    title: String,
    username: String,
    /// Only when it is not already the title.
    nickname: String,
    position: String,
    email: String,
}

fn details(u: &Me) -> Details {
    let username = field(&u.username, 64);
    let full = field(&format!("{} {}", field(&u.first_name, NAME_MAX), field(&u.last_name, NAME_MAX)), 2 * NAME_MAX + 1);
    let nick = field(&u.nickname, NAME_MAX);
    let title = [full, nick.clone(), username.clone()].into_iter().find(|s| !s.is_empty()).unwrap_or_default();
    Details { nickname: if nick == title { String::new() } else { nick }, title, username, position: field(&u.position, POSITION_MAX), email: field(&u.email, 128) }
}

/// A username that is safe to put after "@" in a message or on the clipboard (what the server allows: letters, digits, `.`, `-`, `_`).
fn mentionable(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// The message box text after "Mention": `@name ` added at the end, with a space before it unless the text is empty or ends in one.
fn with_mention(draft: &str, username: &str) -> String {
    let gap = if draft.is_empty() || draft.ends_with(char::is_whitespace) { "" } else { " " };
    format!("{draft}{gap}@{username} ")
}

/// The body of `PUT /users/me/patch`: only the fields whose cleaned text differs from what I have now. None when nothing changed.
fn patch_body(old: &Me, first: &str, last: &str, nickname: &str, position: &str) -> Option<Value> {
    let mut body = serde_json::Map::new();
    for (key, new, old, max) in [("first_name", first, &old.first_name, NAME_MAX), ("last_name", last, &old.last_name, NAME_MAX), ("nickname", nickname, &old.nickname, NAME_MAX), ("position", position, &old.position, POSITION_MAX)] {
        let new = field(new, max);
        if new != field(old, max) {
            body.insert(key.to_string(), Value::String(new));
        }
    }
    (!body.is_empty()).then_some(Value::Object(body))
}

/// Colour and words for a presence (the words matter: colour alone is not enough).
fn presence_look(p: Presence) -> (Color32, &'static str) {
    match p {
        Presence::Online => (pal().online, "Online"),
        Presence::Away => (pal().away, "Away"),
        Presence::Dnd => (pal().busy, "Do not disturb"),
        Presence::Offline => (pal().faint, "Offline"),
    }
}

/// The card of someone else.
struct Card {
    id: String,
    /// None while the answer is on its way.
    shown: Option<Result<Details, String>>,
    /// "Message" was clicked and the direct channel is being opened.
    opening: bool,
    error: String,
}

/// My own profile window: the text boxes, and whether a save is on its way.
struct MyDlg {
    first: String,
    last: String,
    nickname: String,
    position: String,
    saving: bool,
    error: String,
}

/// The profile windows that live for one session.
#[derive(Default)]
pub struct ProfileState {
    card: Option<Card>,
    mine: Option<MyDlg>,
}

impl App {
    pub fn profile_modal(&self) -> bool {
        self.profile.card.is_some() || self.profile.mine.is_some() || self.cstat_modal()
    }

    /// Open the card of a person (my own id opens my profile instead). Also what a members list would call.
    pub fn open_profile(&mut self, id: String) {
        if safe_id(&id).is_err() {
            return;
        }
        if id == self.my_id() {
            return self.open_my_profile();
        }
        self.profile.card = Some(Card { id: id.clone(), shown: None, opening: false, error: String::new() });
        self.want_avatars.borrow_mut().push(id.clone());
        self.cmd(Cmd::Profile(id.clone()));
        self.cmd(Cmd::Statuses(vec![id])); // fresh presence (the poll only covers my direct-message partners)
    }

    pub fn open_my_profile(&mut self) {
        if let Some(me) = &self.me {
            self.profile.mine = Some(MyDlg { first: field(&me.first_name, NAME_MAX), last: field(&me.last_name, NAME_MAX), nickname: field(&me.nickname, NAME_MAX), position: field(&me.position, POSITION_MAX), saving: false, error: String::new() });
        }
    }

    /// The answer to a profile fetch; one for a card that is closed or for someone else is dropped.
    pub fn on_profile(&mut self, id: String, result: Result<Me, String>) {
        if id == self.my_id() {
            // my own fetch (after a refused custom status change): what the server has
            if let (Ok(u), Some(m)) = (result, self.me.as_mut()) {
                m.custom_status = u.custom_status;
            }
            return;
        }
        if let Some(c) = self.profile.card.as_mut().filter(|c| c.id == id) {
            c.shown = Some(match result {
                Ok(u) if u.id == id => {
                    self.cstat.note(&id, u.custom_status.clone());
                    Ok(details(&u))
                }
                Ok(_) => Err("The server answered for someone else.".to_string()),
                Err(e) => Err(clean_to(&e, 200)),
            });
        }
    }

    /// "Message" failed: the reason goes on the card, nothing else is touched.
    pub fn on_profile_dm_failed(&mut self, id: String, error: String) {
        if let Some(c) = self.profile.card.as_mut().filter(|c| c.id == id) {
            c.opening = false;
            c.error = clean_to(&error, 200);
        }
    }

    /// A direct channel is open: a card that asked for it has done its job (any other card, or none, is left alone).
    pub fn close_card(&mut self) {
        if self.profile.card.as_ref().is_some_and(|c| c.opening) {
            self.profile.card = None;
        }
    }

    /// The answer to my own save. A good one is the truth about my account, window open or not; a refusal only matters to an open window.
    pub fn on_my_profile(&mut self, result: Result<Me, String>) {
        match result {
            Ok(u) if u.id == self.my_id() => {
                self.names.insert(u.id.clone(), u.username.clone());
                self.notif.prefs = notify::Prefs::of(&u);
                self.me = Some(u);
                // only the window that is saving closes: one opened again after an Esc keeps its text
                if self.profile.mine.as_ref().is_some_and(|d| d.saving) {
                    self.profile.mine = None;
                    self.status = "Profile saved.".to_string();
                }
            }
            Ok(_) => {
                if let Some(d) = self.profile.mine.as_mut() {
                    d.saving = false;
                }
            }
            Err(e) => {
                if let Some(d) = self.profile.mine.as_mut() {
                    d.saving = false;
                    d.error = clean_to(&e, 200);
                }
            }
        }
    }

    fn row(ui: &mut egui::Ui, label: &str, value: &str) {
        if !value.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(label).size(12.0).color(pal().faint));
                ui.label(RichText::new(value).size(13.0).color(pal().body));
            });
        }
    }

    pub fn profile_ui(&mut self, ui: &mut egui::Ui) {
        self.card_ui(ui);
        self.my_profile_ui(ui);
        self.cstat_ui(ui);
    }

    fn card_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut card) = self.profile.card.take() else { return };
        let known = self.names.get(&card.id).map(|n| clean_name(n));
        let presence = self.presence.get(&card.id).copied();
        let custom = self.custom_of(&card.id).map(custom_status::line).filter(|l| !l.is_empty());
        let (mut message, mut mention, mut copy) = (false, false, false);
        let resp = crate::motion::modal(ui.ctx(), ui.make_persistent_id("profile-card"))
            .frame(egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border)).corner_radius(12).inner_margin(Margin::same(20)))
            .show(ui.ctx(), |ui| {
                ui.set_width(320.0);
                let d = card.shown.as_ref().and_then(|r| r.as_ref().ok());
                let name = d.map(|d| d.username.clone()).or(known).unwrap_or_default();
                ui.horizontal_top(|ui| {
                    avatar(ui, &card.id, &name, 72.0, avatar_texture(&self.avatars, &card.id));
                    ui.vertical(|ui| {
                        ui.set_max_width(220.0);
                        if let Some(d) = d {
                            ui.label(RichText::new(&d.title).size(18.0).strong());
                            if d.title != d.username {
                                ui.label(RichText::new(format!("@{}", d.username)).color(pal().muted));
                            }
                        } else if !name.is_empty() {
                            ui.label(RichText::new(format!("@{name}")).size(16.0).strong());
                        }
                        if let Some(p) = presence {
                            let (col, text) = presence_look(p);
                            ui.label(RichText::new(format!("{} {text}", if p == Presence::Offline { "○" } else { "●" })).size(12.5).color(col));
                        }
                        if let Some(l) = &custom {
                            ui.label(RichText::new(l).size(13.0).color(pal().body)).on_hover_text(l);
                        }
                    });
                });
                ui.add_space(8.0);
                match &card.shown {
                    None => {
                        ui.label(RichText::new("Loading…").color(pal().faint));
                    }
                    Some(Err(e)) => {
                        ui.colored_label(pal().error, format!("Could not load the profile: {e}"));
                    }
                    Some(Ok(d)) => {
                        Self::row(ui, "Nickname", &d.nickname);
                        Self::row(ui, "Position", &d.position);
                        Self::row(ui, "Email", &d.email);
                    }
                }
                if !card.error.is_empty() {
                    ui.colored_label(pal().error, format!("Could not open the conversation: {}", card.error));
                }
                ui.add_space(10.0);
                let can_mention = !card.opening && card.shown.as_ref().and_then(|r| r.as_ref().ok()).is_some_and(|d| mentionable(&d.username));
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(!card.opening, egui::Button::new(RichText::new("Message").color(pal().on_accent).strong()).fill(pal().accent)).clicked() {
                        message = true;
                    }
                    if ui.add_enabled(can_mention, egui::Button::new("Mention")).on_hover_text("Put @username in the message box").clicked() {
                        mention = true;
                    }
                    if ui.add_enabled(can_mention, egui::Button::new("Copy @username")).clicked() {
                        copy = true;
                    }
                });
                ui.add_space(6.0);
                ui.label(RichText::new("Esc closes this window").size(12.0).color(pal().faint));
            });
        let username = card.shown.as_ref().and_then(|r| r.as_ref().ok()).map(|d| d.username.clone()).filter(|u| mentionable(u));
        let id = card.id.clone();
        let mut keep = !resp.should_close();
        if let Some(u) = &username {
            if copy {
                ui.ctx().copy_text(format!("@{u}"));
            }
            if mention {
                self.draft = with_mention(&self.draft, u);
                keep = false;
            }
        }
        if message && !card.opening {
            card.opening = true;
            card.error.clear();
            self.cmd(Cmd::Direct(id));
        }
        if keep {
            self.profile.card = Some(card);
        }
    }

    fn my_profile_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut d) = self.profile.mine.take() else { return };
        let Some(me) = self.me.clone() else { return };
        let (mut save, mut changed) = (false, false);
        let resp = crate::motion::modal(ui.ctx(), ui.make_persistent_id("my-profile"))
            .frame(egui::Frame::new().fill(pal().panel).stroke(Stroke::new(1.0, pal().border)).corner_radius(12).inner_margin(Margin::same(20)))
            .show(ui.ctx(), |ui| {
                ui.set_width(380.0);
                ui.horizontal_top(|ui| {
                    avatar(ui, &me.id, &me.username, 56.0, avatar_texture(&self.avatars, &me.id));
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Your profile").size(18.0).strong());
                        ui.label(RichText::new(format!("@{}", field(&me.username, 64))).color(pal().muted));
                        let email = field(&me.email, 128);
                        if !email.is_empty() {
                            ui.label(RichText::new(email).size(12.5).color(pal().faint));
                        }
                    });
                });
                ui.add_space(10.0);
                let mut enter = false;
                egui::Grid::new("my-profile-fields").num_columns(2).spacing(vec2(10.0, 8.0)).show(ui, |ui| {
                    for (label, text, max) in [("First name", &mut d.first, NAME_MAX), ("Last name", &mut d.last, NAME_MAX), ("Nickname", &mut d.nickname, NAME_MAX), ("Position", &mut d.position, POSITION_MAX)] {
                        ui.label(RichText::new(label).color(pal().muted));
                        let r = ui.add_enabled(!d.saving, egui::TextEdit::singleline(text).char_limit(max).desired_width(240.0));
                        enter |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        ui.end_row();
                    }
                });
                changed = patch_body(&me, &d.first, &d.last, &d.nickname, &d.position).is_some();
                if !d.error.is_empty() {
                    ui.add_space(6.0);
                    ui.colored_label(pal().error, format!("Could not save: {}", d.error));
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let b = egui::Button::new(RichText::new(if d.saving { "Saving…" } else { "Save" }).color(pal().on_accent).strong()).fill(pal().accent);
                    if (ui.add_enabled(changed && !d.saving, b).clicked() || enter) && changed && !d.saving {
                        save = true;
                    }
                    ui.label(RichText::new("Esc closes without saving").size(12.0).color(pal().faint));
                });
                ui.label(RichText::new("Your picture is changed on the server's website; the server may lock some fields.").size(11.5).color(pal().faint));
            });
        if save && let Some(body) = patch_body(&me, &d.first, &d.last, &d.nickname, &d.position) {
            d.saving = true;
            d.error.clear();
            self.cmd(Cmd::PatchMe(body));
        }
        if !resp.should_close() {
            self.profile.mine = Some(d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(first: &str, last: &str, nick: &str, pos: &str, email: &str) -> Me {
        Me { id: "u".into(), username: "jdoe".into(), first_name: first.into(), last_name: last.into(), nickname: nick.into(), position: pos.into(), email: email.into(), notify_props: None, custom_status: None, delete_at: 0 }
    }

    #[test]
    fn the_title_falls_back_from_full_name_to_nickname_to_username() {
        assert_eq!(details(&user("Jane", "Doe", "JD", "", "")).title, "Jane Doe");
        assert_eq!(details(&user("Jane", "", "", "", "")).title, "Jane");
        assert_eq!(details(&user("", "Doe", "", "", "")).title, "Doe");
        assert_eq!(details(&user("", "", "JD", "", "")).title, "JD");
        assert_eq!(details(&user("", "", "", "", "")).title, "jdoe");
        assert_eq!(details(&user(" ", "\u{200B}", "", "", "")).title, "jdoe");
    }

    #[test]
    fn missing_fields_are_empty_and_the_nickname_is_not_repeated() {
        let d = details(&user("", "", "JD", "", ""));
        assert_eq!((d.nickname.as_str(), d.position.as_str(), d.email.as_str()), ("", "", ""));
        assert_eq!(details(&user("Jane", "Doe", "JD", "Boss", "j@x.org")), Details { title: "Jane Doe".into(), username: "jdoe".into(), nickname: "JD".into(), position: "Boss".into(), email: "j@x.org".into() });
    }

    #[test]
    fn hostile_text_is_cleaned_and_capped() {
        assert_eq!(field("a\u{202E}b\nc\u{0}d", 10), "abcd");
        assert_eq!(field("  x  ", 10), "x");
        let d = details(&user(&"f".repeat(500), &"l".repeat(500), "", &"p".repeat(500), &"e".repeat(500)));
        assert_eq!(d.position.chars().count(), POSITION_MAX);
        assert_eq!(d.email.chars().count(), 128);
        assert_eq!(d.title.chars().count(), 2 * NAME_MAX + 1);
        assert!(!field("# **bold** [x](http://y)", 50).is_empty()); // shown as it is: never rendered as markdown
    }

    #[test]
    fn only_plain_usernames_can_be_mentioned() {
        assert!(mentionable("j.doe-1_x"));
        for bad in ["", "a b", "a@b", "x\n", "é", &"a".repeat(65)] {
            assert!(!mentionable(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_mention_is_added_after_a_space() {
        assert_eq!(with_mention("", "jd"), "@jd ");
        assert_eq!(with_mention("hi", "jd"), "hi @jd ");
        assert_eq!(with_mention("hi ", "jd"), "hi @jd ");
        assert_eq!(with_mention("hi\n", "jd"), "hi\n@jd ");
    }

    #[test]
    fn the_patch_has_only_what_changed() {
        let me = user("Jane", "Doe", "JD", "Boss", "");
        assert_eq!(patch_body(&me, "Jane", "Doe", "JD", "Boss"), None);
        assert_eq!(patch_body(&me, " Jane ", "Doe", "JD", "Boss"), None); // trimming is not a change
        assert_eq!(patch_body(&me, "Jane", "Smith", "JD", "Boss"), Some(serde_json::json!({"last_name": "Smith"})));
        assert_eq!(patch_body(&me, "Jane", "Doe", "", "CEO"), Some(serde_json::json!({"nickname": "", "position": "CEO"}))); // emptying a field is a change
        assert_eq!(patch_body(&me, "Ja\u{0}ne", "Doe", "JD", "Boss"), None);
        let long = patch_body(&me, &"x".repeat(300), "Doe", "JD", "Boss").unwrap();
        assert_eq!(long["first_name"].as_str().unwrap().chars().count(), NAME_MAX);
    }
}
