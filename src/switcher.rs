// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The quick switcher (Ctrl/Cmd+K): this team's channels and direct messages by name, and people the server finds.

use super::*;

#[derive(Default)]
pub(crate) struct Switcher {
    pub(crate) query: String,
    pub(crate) sel: usize,
    pub(crate) asked: String,
    /// The text waiting for the typing to pause, and when it last changed.
    pub(crate) typed: (String, f64),
    pub(crate) people: sidebar::Tracked<Vec<Me>>,
    pub(crate) found: Found,
}

/// What the switcher lists for `key` (the text, my id, and the stamps of the channels, the names and the people the server found):
/// labelling and searching every channel in every frame cost too much.
#[derive(Default)]
pub(crate) struct Found {
    key: Option<(String, String, [u64; 3])>,
    /// Label, id and glyph of the matching channels.
    chans: Vec<(String, String, Glyph)>,
    /// The people I have no direct channel with yet.
    people: Vec<Me>,
}

#[derive(Clone, Copy)]
enum Hit {
    Chan(usize),
    Person(usize),
    /// The profile card of a person (right-click or Shift+click).
    Card(usize),
    /// "Create a direct message": the typed text matched nobody.
    NewDm,
}

impl App {
    /// Bring `sw.found` up to date with the text, the channels, the names and the people found.
    fn switcher_find(&self, sw: &mut Switcher) {
        let me = self.my_id();
        let stamps = [self.channels.stamp(), self.names.stamp(), sw.people.stamp()];
        if sw.found.key.as_ref().is_some_and(|(q, m, s)| *q == sw.query && m == me && *s == stamps) {
            return;
        }
        let labels: Vec<String> = self.channels.iter().map(|c| self.label(c)).collect();
        let glyph = |c: &Channel| match c.kind.as_str() { "P" => Glyph::Ring, "O" => Glyph::Hash, _ => Glyph::Dot };
        let chans = filter(&labels, &sw.query, 8).into_iter().map(|i| (labels[i].clone(), self.channels[i].id.clone(), glyph(&self.channels[i]))).collect();
        // People you already have a direct channel with show up as channels above.
        let has_dm = |id: &str| self.channels.iter().any(|c| c.kind == "D" && dm_other(&c.name, me) == Some(id));
        let people = sw.people.iter().filter(|u| u.id != me && !has_dm(&u.id)).take(5).cloned().collect();
        sw.found = Found { key: Some((sw.query.clone(), me.to_string(), stamps)), chans, people };
    }

    /// Ctrl/Cmd+K: filter this team's channels and DMs by name, and search the server for people to message.
    pub(crate) fn switcher_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut sw) = self.switcher.take() else { return };
        let q = sw.query.trim().to_string();
        if q.len() >= 2 && q != sw.asked {
            if sw.typed.0 != q {
                sw.typed = (q.clone(), self.now);
            }
            if self.now - sw.typed.1 >= 0.3 {
                sw.asked = q.clone();
                self.cmd(Cmd::Search(q.clone()));
            } else {
                self.ctx.request_repaint_after(std::time::Duration::from_millis(320)); // the pause must be noticed without another key press
            }
        } else if q.len() < 2 {
            sw.typed.0.clear();
            sw.asked.clear();
            if !sw.people.is_empty() {
                sw.people.clear(); // (only then: it moves the stamp)
            }
        }
        self.switcher_find(&mut sw);
        let Found { chans, people, .. } = &sw.found;
        let mut rows: Vec<Hit> = (0..chans.len()).map(Hit::Chan).collect();
        rows.extend((0..people.len()).map(Hit::Person));
        if !q.is_empty() && people.is_empty() {
            rows.push(Hit::NewDm);
        }

        let shift_enter = ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::Enter));
        let (down, up, enter) = ui.input_mut(|i| {
            (i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown), i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp), i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
        });
        if down {
            sw.sel += 1;
        }
        if up {
            sw.sel = sw.sel.saturating_sub(1);
        }
        sw.sel = sw.sel.min(rows.len().saturating_sub(1));
        let mut chosen = enter.then(|| rows.get(sw.sel).copied()).flatten();
        if shift_enter && let Some(Hit::Person(i)) = rows.get(sw.sel) {
            chosen = Some(Hit::Card(*i)); // the keyboard way to a person's card
        }

        let resp = crate::dialog::Dialog::new("switcher", "Find channels").subtitle("Type to find a channel or person. Up and Down browse, Enter opens; Shift+Enter or right-click a person for their profile.").show(ui, |ui, dlg| {
            let first = dlg.first_frame;
            dlg.body(ui, |ui, _| {
                let r = crate::kit::search_field(ui, ui.make_persistent_id("switcher-q"), &mut sw.query, "Jump to a channel or person", 512);
                crate::kit::focus_open(ui, &r, first);
                for (n, h) in rows.iter().enumerate() {
                    let first_person = matches!(h, Hit::Person(_)) && (n == 0 || matches!(rows[n - 1], Hit::Chan(_)));
                    if first_person {
                        section(ui, "People");
                    }
                    let clicked = match h {
                        Hit::Chan(i) => sidebar_row(ui, &chans[*i].0, chans[*i].2, n == sw.sel, false, 0, RowFlags::default()).clicked(),
                        Hit::Person(i) => {
                            let r = sidebar_row(ui, &people[*i].username, Glyph::Dot, n == sw.sel, false, 0, RowFlags::default());
                            if r.secondary_clicked() || (r.clicked() && ui.input(|s| s.modifiers.shift)) {
                                chosen = Some(Hit::Card(*i));
                            }
                            r.clicked() && chosen.is_none()
                        }
                        Hit::Card(_) => false,
                        Hit::NewDm => sidebar_row(ui, "Create a direct message…", Glyph::Dot, n == sw.sel, false, 0, RowFlags::default()).clicked(),
                    };
                    if clicked {
                        chosen = Some(*h);
                    }
                }
                if rows.is_empty() {
                    crate::kit::empty_state(ui, icons::Icon::Search, "No matches");
                }
            });
        });
        match chosen {
            Some(Hit::Chan(i)) => self.open_channel(chans[i].1.clone()),
            Some(Hit::Person(i)) => {
                self.names.insert(people[i].id.clone(), people[i].username.clone());
                self.cmd(Cmd::Dm(people[i].id.clone()));
            }
            Some(Hit::Card(i)) => {
                self.names.insert(people[i].id.clone(), people[i].username.clone());
                self.open_profile(people[i].id.clone());
            }
            Some(Hit::NewDm) => {
                self.open_dm_with(q);
            }
            None if !resp.close => self.switcher = Some(sw),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switcher_lists_what_is_there_now() {
        let mut app = App::new(egui::Context::default(), Default::default(), None);
        (app.me, *app.channels) = (Some(demo::me()), demo::channels());
        let me = app.my_id().to_string();
        let person = |id: &str, name: &str| -> Me { serde_json::from_value(serde_json::json!({"id": id, "username": name})).unwrap() };
        let mut sw = Switcher { query: "zeb".into(), ..Default::default() };
        let found = |app: &App, sw: &mut Switcher| {
            app.switcher_find(sw);
            (sw.found.chans.iter().map(|c| c.0.clone()).collect::<Vec<_>>().join(","), sw.found.people.len())
        };
        assert_eq!(found(&app, &mut sw), (String::new(), 0));
        *sw.people = vec![person("u-zeb", "zebra"), person(&me, "zeb-me")];
        assert_eq!(found(&app, &mut sw), (String::new(), 1), "the server's answer, without me");
        app.channels[0].display_name = "Zebras".into();
        assert_eq!(found(&app, &mut sw).0, "Zebras", "a renamed channel");
        let mut dm = app.channels[0].clone();
        (dm.id, dm.kind, dm.name) = ("d-zeb".into(), "D".into(), format!("u-zeb__{me}"));
        app.channels.push(dm);
        assert_eq!(found(&app, &mut sw), ("Zebras".into(), 0), "a direct channel takes the person's place; its name is not known yet");
        app.names.insert("u-zeb".into(), "zeb".into());
        assert_eq!(found(&app, &mut sw).0, "Zebras,zeb");
        sw.query = "zebr".into();
        assert_eq!(found(&app, &mut sw).0, "Zebras");
        app.channels.remove(0);
        assert_eq!(found(&app, &mut sw).0, "");
        // nothing changed: nothing is made again
        sw.found.chans.push(("kept".into(), String::new(), Glyph::Dot));
        assert_eq!(found(&app, &mut sw).0, "kept");
    }
}
