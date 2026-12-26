// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! "Add people" in the window Invite people (mtl-yab0.10, mtl-lqjd): people of this server who are not in the team, found by name, picked, and
//! added after a question that names each of them and the team. `teamdlg.rs` holds the window and sends the requests.

use super::*;
use crate::kit::{self, Tone};
use serde_json::{Value, json};

/// People added at once (the server takes 256; the question must stay readable) and people kept from one search.
const PICK_MAX: usize = 20;
pub const FOUND_MAX: usize = 50;

/// Someone the search found, text already cleaned.
#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    pub id: String,
    user: String,
    full: String,
    guest: bool,
    bot: bool,
}

impl Person {
    /// The user name first: only that is unique, a full name can be anything ("Bob (@bob)").
    fn label(&self) -> String {
        let kind = if self.guest { " · Guest" } else if self.bot { " · Bot" } else { "" };
        if self.full.is_empty() { format!("@{}{kind}", self.user) } else { format!("@{} · {}{kind}", self.user, self.full) }
    }
}

/// The people of a `POST /users/search` answer: safe ids, each once, active accounts.
fn people(v: &Value) -> Vec<Person> {
    let mut seen = HashSet::new();
    let list = v.as_array().into_iter().flatten().take(2 * FOUND_MAX).filter_map(|u| {
        let id = u["id"].as_str().filter(|i| safe_id(i).is_ok())?;
        let text = |k: &str| clean_to(u[k].as_str().unwrap_or(""), 64);
        let person = Person {
            id: id.into(),
            user: text("username"),
            full: format!("{} {}", text("first_name"), text("last_name")).trim().into(),
            guest: u["roles"].as_str().is_some_and(|r| r.split_whitespace().any(|r| r == "system_guest")),
            bot: u["is_bot"] == true,
        };
        (!person.user.is_empty() && u["delete_at"].as_i64().unwrap_or(0) == 0 && seen.insert(id)).then_some(person)
    });
    list.take(FOUND_MAX).collect()
}

/// What my roles allow in the team; both true until an answer says otherwise (the server decides anyway).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct May {
    add: bool,
    guests: bool,
}

/// `{"add", "guests"}` for a team, on a worker thread.
pub fn load_may(c: &Client, team: &str) -> Result<Value, String> {
    let (_, roles) = crate::history::my_permissions(c, team, &[])?;
    Ok(json!({"add": crate::history::allows(&roles, "add_user_to_team"), "guests": crate::history::allows(&roles, "invite_guest")}))
}

pub struct Add {
    term: String,
    /// The search the list answers; an answer for another text is dropped.
    want: String,
    /// `None` before the first search and while one runs.
    found: Option<Vec<Person>>,
    picked: Vec<Person>,
    may: May,
    /// The team's members come from groups: only the groups decide who is in it.
    synced: bool,
    confirm: bool,
    pub busy: bool,
    error: String,
    note: String,
}

impl Default for Add {
    fn default() -> Self {
        Add { term: String::new(), want: String::new(), found: None, picked: vec![], may: May { add: true, guests: true }, synced: false, confirm: false, busy: false, error: String::new(), note: String::new() }
    }
}

/// What became of `asked` (id, username) in the server's answer: the ids added, "Added …" and "Not added: …" with the reasons (or "").
pub fn outcome(asked: &[(String, String)], answer: &Value) -> (Vec<String>, String, String) {
    let (mut ids, mut added, mut refused) = (vec![], vec![], vec![]);
    for (id, user) in asked {
        match answer.as_array().into_iter().flatten().find(|m| m["user_id"].as_str() == Some(id.as_str())) {
            Some(m) if m["error"].is_null() => {
                ids.push(id.clone());
                added.push(format!("@{user}"));
            }
            Some(m) => refused.push(format!("@{user}: {}", clean_to(m["error"]["message"].as_str().unwrap_or("refused"), 120))),
            None => refused.push(format!("@{user}: the server did not say")),
        }
    }
    let note = if added.is_empty() { String::new() } else { format!("Added {}.", added.join(", ")) };
    let error = if refused.is_empty() { String::new() } else { clean_to(&format!("Not added: {}", refused.join("; ")), 600) };
    (ids, note, error)
}

/// What the tab asks for.
#[derive(Debug, PartialEq)]
pub enum Ask {
    Find(String),
    Add(Vec<String>),
}

impl Add {
    pub fn dirty(&self) -> bool {
        !self.picked.is_empty()
    }

    pub fn on_team(&mut self, team: &Value) {
        self.synced = team["group_constrained"] == true;
    }

    pub fn on_may(&mut self, v: &Value) {
        self.may = May { add: v["add"] == true, guests: v["guests"] == true };
        if !self.may.guests {
            self.picked.retain(|p| !p.guest); // the server refuses all of them for one guest
        }
    }

    pub fn on_found(&mut self, term: &str, r: Result<Value, String>) {
        if term != self.want {
            return;
        }
        match r {
            Ok(v) => self.found = Some(people(&v)),
            Err(e) => (self.want, self.error) = (String::new(), format!("Could not search: {e}")),
        }
    }

    /// The server's answer names each person it added or refused; one it leaves out stays picked and is named too.
    pub fn on_added(&mut self, asked: &[String], r: Result<Value, String>) {
        self.busy = false;
        let answer = match r {
            Ok(v) => v,
            Err(e) => return self.error = format!("Could not add them: {e}"),
        };
        let people: Vec<_> = self.picked_names().filter(|p| asked.contains(&p.0)).collect();
        let (added, note, error) = outcome(&people, &answer);
        let gone = |p: &Person| added.contains(&p.id);
        self.picked.retain(|p| !gone(p));
        if let Some(f) = &mut self.found {
            f.retain(|p| !gone(p));
        }
        if !note.is_empty() {
            self.note = note;
        }
        if !error.is_empty() {
            self.error = error;
        }
    }

    /// Those picked, as (id, username): the window may be closed when the answer comes.
    pub fn picked_names(&self) -> impl Iterator<Item = (String, String)> + '_ {
        self.picked.iter().map(|p| (p.id.clone(), p.user.clone()))
    }

    fn toggle(&mut self, p: &Person) {
        self.note.clear();
        self.error.clear();
        if let Some(n) = self.picked.iter().position(|x| x.id == p.id) {
            self.picked.remove(n);
        } else if self.picked.len() < PICK_MAX {
            self.picked.push(p.clone());
        } else {
            self.error = format!("Add at most {PICK_MAX} people at a time.");
        }
    }

    /// Why nobody can be added here, if so.
    fn closed(&self) -> Option<&'static str> {
        if self.synced {
            Some("This team's members come from groups on the server, so people cannot be added here. An administrator changes the groups.")
        } else if !self.may.add {
            Some("Your roles do not let you add people to this team. Ask a team admin.")
        } else {
            None
        }
    }

    pub fn can_send(&self) -> bool {
        !self.busy && !self.picked.is_empty() && self.closed().is_none()
    }

    pub fn ask_confirm(&mut self) {
        self.confirm = true;
    }

    /// The body of the tab.
    pub fn ui(&mut self, ui: &mut egui::Ui, first: bool) -> Option<Ask> {
        if let Some(why) = self.closed() {
            kit::banner(ui, Tone::Info, why);
            return None;
        }
        let mut ask = None;
        let r = kit::search_field(ui, egui::Id::NULL.with("team_add_search"), &mut self.term, "Search by name or username, then press Enter", 64);
        kit::focus_open(ui, &r, first);
        let term = self.term.trim();
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !term.is_empty() {
            (self.want, self.found) = (term.into(), None);
            self.error.clear();
            ask = Some(Ask::Find(term.into()));
            r.request_focus();
        }
        let mut toggled = None;
        egui::ScrollArea::vertical().id_salt("team_add_list").max_height(kit::list_height(ui, 0.0)).auto_shrink([false, false]).show(ui, |ui| {
            for (tone, text) in [(Tone::Info, &self.note), (Tone::Error, &self.error)] {
                if !text.is_empty() {
                    kit::banner(ui, tone, text);
                }
            }
            if !self.picked.is_empty() {
                kit::section_header(ui, &format!("Picked ({})", self.picked.len()));
                ui.horizontal_wrapped(|ui| {
                    for p in &self.picked {
                        let r = ui.add_enabled(!self.busy, egui::Button::new(RichText::new(format!("@{}  ×", p.user)).size(12.5)).fill(pal().ground)).on_hover_text("Click to remove");
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Remove @{}", p.user)));
                        if r.clicked() {
                            toggled = Some(p.clone());
                        }
                    }
                });
            }
            let Some(found) = &self.found else {
                ui.label(kit::muted(if self.want.is_empty() { "Find people who have an account on this server and are not in the team yet." } else { "Searching…" }));
                return;
            };
            let said = if found.is_empty() { "No one found who is not in the team already.".to_string() } else { format!("{} found{}", found.len(), if found.len() == FOUND_MAX { " (the first 50; type more of the name)" } else { "" }) };
            crate::a11y::announce(ui, &said);
            ui.label(kit::caption(&said));
            for p in found {
                let on = self.picked.iter().any(|x| x.id == p.id);
                let barred = p.guest && !self.may.guests;
                let label = p.label();
                let r = kit::list_row(ui, &label, 36.0, on, !barred, |ui, row| {
                    row.actions(ui, |ui| drop(ui.label(kit::caption(if barred { "You may not add guests" } else if on { "Picked" } else { "" }))));
                    row.text(ui, |ui| drop(ui.add(egui::Label::new(RichText::new(&label).color(if barred { pal().muted } else { pal().text })).truncate())));
                });
                if r.clicked() && !barred && !self.busy {
                    toggled = Some(p.clone());
                }
            }
            crate::a11y::reveal(ui);
        });
        if let Some(p) = toggled {
            self.toggle(&p);
        }
        ask
    }

    /// The question before anybody is added: each person by user name, and the team.
    pub fn confirm_ui(&mut self, ui: &egui::Ui, team: &str) -> Option<Ask> {
        if !self.confirm {
            return None;
        }
        let (mut yes, mut no) = (false, false);
        let label = if self.picked.len() == 1 { "Add 1 person".to_string() } else { format!("Add {} people", self.picked.len()) };
        let o = crate::dialog::Dialog::new("confirm_team_add", &format!("{label} to {team}?")).no_default().actions().show(ui, |ui, dlg| {
            dlg.body(ui, |ui, _| {
                ui.label(kit::muted("They join at once, without being asked, and can read the team's public channels."));
                for p in &self.picked {
                    ui.add(egui::Label::new(RichText::new(p.label()).color(pal().text)).wrap());
                }
            });
            dlg.footer(ui, |ui| {
                yes = kit::primary(ui, &label, self.can_send());
                no = kit::secondary(ui, "Cancel", true);
            });
        });
        self.confirm = !(yes || no || o.close);
        yes.then(|| {
            self.busy = true;
            self.note.clear();
            self.error.clear();
            Ask::Add(self.picked.iter().map(|p| p.id.clone()).collect())
        })
    }

    /// The screenshot scene `addpeople` (and the window tests): a search answered, two people picked.
    #[cfg(any(test, feature = "demo"))]
    pub fn demo() -> Add {
        let user = |id: &str, first: &str, last: &str| json!({"id": format!("u-{id}"), "username": id, "first_name": first, "last_name": last, "roles": if id == "gus" { "system_guest" } else { "system_user" }});
        let mut a = Add { term: "a".into(), want: "a".into(), ..Default::default() };
        a.on_may(&json!({"add": true, "guests": false}));
        a.on_found("a", Ok(json!([user("ann", "Ann", "Archer"), user("fay", "Fay", "Frost"), user("gus", "Gus", "Garner"), user("lee", "Lee", "Adams")])));
        a.picked = a.found.iter().flatten().take(2).cloned().collect();
        a
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn found_people_are_clean_unique_and_active() {
        let got = people(&json!([
            {"id": "u1", "username": "ann\u{202e}", "first_name": "Bob (@bob)", "last_name": ""},
            {"id": "u1", "username": "dup"},
            {"id": "../u", "username": "bad"},
            {"id": "u2", "username": "old", "delete_at": 5},
            {"id": "u3"},
            {"id": "u4", "username": "gus", "roles": "system_guest"},
            {"id": "u5", "username": "robo", "is_bot": true},
            7
        ]));
        assert_eq!(got.iter().map(Person::label).collect::<Vec<_>>(), ["@ann · Bob (@bob)", "@gus · Guest", "@robo · Bot"]);
        assert_eq!(people(&json!((0..90).map(|i| json!({"id": format!("u{i}"), "username": "x"})).collect::<Vec<_>>())).len(), FOUND_MAX);
        assert!(people(&json!({"message": "no"})).is_empty());
    }

    #[test]
    fn only_the_search_asked_last_is_shown() {
        let mut a = Add { want: "bo".into(), ..Default::default() };
        a.on_found("b", Ok(json!([{"id": "u1", "username": "x"}])));
        assert!(a.found.is_none());
        a.on_found("bo", Ok(json!([{"id": "u1", "username": "bob"}])));
        assert_eq!(a.found.as_ref().unwrap().len(), 1);
    }

    #[test]
    fn the_answer_says_who_was_added_and_who_was_not() {
        let mut a = Add::demo();
        let ids: Vec<String> = a.picked.iter().map(|p| p.id.clone()).collect();
        a.busy = true;
        a.on_added(&ids, Ok(json!([{"user_id": "u-ann", "member": {}, "error": null}, {"user_id": "u-fay", "member": null, "error": {"message": "too\u{202e} many"}}])));
        assert!(!a.busy && a.note == "Added @ann." && a.error == "Not added: @fay: too many", "{} {}", a.note, a.error);
        assert_eq!(a.picked.iter().map(|p| p.user.as_str()).collect::<Vec<_>>(), ["fay"], "the refused one stays picked");
        assert!(!a.found.as_ref().unwrap().iter().any(|p| p.user == "ann"), "she is in the team now");
        a.on_added(&["u-fay".into()], Ok(Value::Null));
        assert!(a.error.contains("did not say") && a.picked.len() == 1);
        a.on_added(&["u-fay".into()], Err("403 no".into()));
        assert!(a.error.contains("Could not add them: 403"));
    }

    #[test]
    fn nobody_is_added_without_the_permission_or_to_a_synced_team() {
        let mut a = Add::demo();
        assert!(a.can_send());
        a.on_team(&json!({"group_constrained": true}));
        assert!(!a.can_send() && a.closed().unwrap().contains("groups"));
        a.on_team(&json!({"group_constrained": null}));
        a.on_may(&json!({"add": false, "guests": false}));
        assert!(!a.can_send());
    }

    #[test]
    fn at_most_twenty_are_picked_and_guests_go_when_i_may_not_add_them() {
        let p = |i: usize, guest| Person { id: format!("u{i}"), user: format!("n{i}"), full: String::new(), guest, bot: false };
        let mut a = Add::default();
        (0..PICK_MAX + 1).for_each(|i| a.toggle(&p(i, i == 0)));
        assert!(a.picked.len() == PICK_MAX && a.error.contains("at most 20"));
        a.toggle(&p(3, false));
        assert_eq!(a.picked.len(), PICK_MAX - 1);
        a.on_may(&json!({"add": true, "guests": false}));
        assert!(!a.picked.iter().any(|p| p.guest));
    }
}
