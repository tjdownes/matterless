// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Drawing the fields of an integration's form (`forms.rs`), and the menu with a filter that they share with bot cards (`cards.rs`). A menu
//! of people, channels or an integration's own choices searches the server: it says what it wants in egui's memory (`Look`), and the app
//! asks (`App::menu_lookup` in `interact.rs`), after a pause in the typing and one request at a time.

use super::*;
use crate::forms::{Choice, Entry, Field, Kind, Source};
use std::ops::Range;

/// A form is not sent, nor a button in it pressed, before it has been on screen this long without typing: the key or click may have been
/// meant for the message box behind it, or for the form that was there before.
pub const SETTLE: std::time::Duration = std::time::Duration::from_secs(1);
/// Most rows a menu shows at once (the filter narrows the rest).
const MENU_ROWS: usize = 50;

/// The people and channels a menu may offer: names by user id, and my channels.
pub type Lists<'a> = (&'a HashMap<String, String>, &'a [api::Channel]);

/// What the open menu wants to know from the server, and the answer once it is here.
#[derive(Clone)]
pub struct Look {
    pub salt: egui::Id,
    pub source: Source,
    pub query: String,
    /// When the query was last changed (egui's clock).
    pub at: f64,
    /// The pass it was last drawn in: a closed menu wants nothing.
    pub seen: u64,
    /// The number of the request.
    pub sent: Option<u64>,
    pub found: Option<Result<Arc<Vec<Choice>>, String>>,
}

impl Look {
    fn id() -> egui::Id {
        egui::Id::NULL.with("menu-look")
    }

    pub fn load(ctx: &egui::Context) -> Option<Look> {
        ctx.data(|d| d.get_temp(Self::id()))
    }

    pub fn store(self, ctx: &egui::Context) {
        ctx.data_mut(|d| d.insert_temp(Self::id(), self));
    }

    pub fn forget(ctx: &egui::Context) {
        ctx.data_mut(|d| d.remove::<Look>(Self::id()));
    }

    /// Note what is wanted now; returns what is known about it.
    fn want(ui: &egui::Ui, salt: egui::Id, source: &Source, query: &str) -> Option<Result<Arc<Vec<Choice>>, String>> {
        let mut l = Self::load(ui.ctx())
            .filter(|l| l.salt == salt && l.query == query && l.source == *source)
            .unwrap_or_else(|| Look { salt, source: source.clone(), query: query.to_string(), at: ui.input(|i| i.time), seen: 0, sent: None, found: None });
        l.seen = ui.ctx().cumulative_pass_nr();
        let found = l.found.clone();
        l.store(ui.ctx());
        found
    }
}

/// A menu button that lists its source with a filter.
pub struct Menu<'a> {
    pub salt: egui::Id,
    pub hint: &'a str,
    pub chosen: &'a [String],
    pub multi: bool,
    pub source: &'a Source,
    /// Names of values that came from an earlier search.
    pub known: &'a [Choice],
}

impl Menu<'_> {
    fn label_of(&self, v: &str, (names, channels): Lists) -> Option<String> {
        let own = match self.source {
            Source::Options(o) => o.iter().find(|(_, x)| x == v).map(|(t, _)| t.clone()),
            Source::Users => names.get(v).map(|n| clean_to(n, 60)),
            Source::Channels => channels.iter().find(|c| c.id == v).map(|c| clean_to(&c.display_name, 60)),
            Source::Dynamic(_) => None,
        };
        own.or_else(|| self.known.iter().find(|(_, x)| x == v).map(|(t, _)| t.clone()))
    }

    /// What this app holds itself: the choices, the people it has seen, my channels.
    fn held(&self, (names, channels): Lists, want: &str) -> Vec<Choice> {
        let hit = |t: &str| t.to_lowercase().contains(want);
        let mut list: Vec<Choice> = match self.source {
            Source::Options(o) => return o.iter().filter(|(t, _)| hit(t)).cloned().collect(),
            Source::Users => names.iter().filter(|(_, n)| !n.starts_with('(') && hit(n)).map(|(id, n)| (clean_to(n, 60), id.clone())).collect(),
            Source::Channels => channels.iter().filter(|c| matches!(c.kind.as_str(), "O" | "P") && c.delete_at == 0 && hit(&c.display_name)).map(|c| (clean_to(&c.display_name, 60), c.id.clone())).collect(),
            Source::Dynamic(_) => vec![],
        };
        list.sort();
        list
    }

    /// Draws it; returns what was clicked in it.
    pub fn show(&self, ui: &mut egui::Ui, lists: Lists, name: &str) -> Option<Choice> {
        let text = self.chosen.iter().take(3).filter_map(|v| self.label_of(v, lists)).collect::<Vec<_>>().join(", ");
        let text = if text.is_empty() { self.hint.to_string() } else { clean_to(&text, 60) };
        let r = crate::kit::dropdown(ui, self.salt, |ui, combo| combo.selected_text(text).width(220.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).height(280.0).show_ui(ui, |ui| self.list(ui, lists)));
        crate::a11y::name(&r.response, name);
        r.inner.flatten()
    }

    fn list(&self, ui: &mut egui::Ui, lists: Lists) -> Option<Choice> {
        let fid = filter_id(self.salt);
        let mut filter: String = ui.data(|d| d.get_temp(fid)).unwrap_or_default();
        if !matches!(self.source, Source::Options(o) if o.len() <= 8) {
            let r = crate::kit::boxed(ui, false, |ui| ui.add(egui::TextEdit::singleline(&mut filter).id(fid).hint_text("Filter").char_limit(64).margin(crate::kit::BOX_MARGIN)));
            crate::a11y::name(&r, "Filter");
            ui.data_mut(|d| d.insert_temp(fid, filter.clone()));
        }
        let query = filter.trim();
        let mut list = self.held(lists, &query.to_lowercase());
        // people and channels: with nothing typed those at hand are enough
        let asks = match self.source {
            Source::Options(_) => false,
            Source::Dynamic(_) => true,
            _ => !query.is_empty(),
        };
        let mut note = if list.is_empty() { "Nothing found" } else { "" };
        if asks {
            match Look::want(ui, self.salt, self.source, query) {
                None => note = "Searching…",
                Some(Err(e)) => drop(ui.label(RichText::new(clean_to(&e, 120)).color(pal().error))),
                Some(Ok(found)) => {
                    list.extend(found.iter().filter(|(_, v)| !list.iter().any(|(_, x)| x == v)).cloned().collect::<Vec<_>>());
                    note = if list.is_empty() { "Nothing found" } else { "" };
                }
            }
        }
        let mut picked = None;
        for c in list.iter().take(MENU_ROWS) {
            if ui.selectable_label(self.chosen.contains(&c.1), &c.0).clicked() {
                picked = Some(c.clone());
                if !self.multi {
                    ui.data_mut(|d| d.remove::<String>(fid));
                    ui.close();
                }
            }
        }
        if !note.is_empty() {
            ui.label(RichText::new(note).color(pal().faint));
        }
        if list.len() > MENU_ROWS {
            ui.label(RichText::new("Type to narrow the list").color(pal().faint));
        }
        picked
    }
}

/// The menu of a field of the form with this number.
pub fn menu_salt(form: u64, field: &str) -> egui::Id {
    egui::Id::NULL.with(("field-menu", form, field))
}

/// Where a menu keeps what is typed in its filter.
pub fn filter_id(salt: egui::Id) -> egui::Id {
    salt.with("filter")
}

/// What was asked for by a click in the form.
pub enum Did {
    /// The button at this place in the list of fields.
    Run(usize),
    /// Choose files for this field.
    Pick(usize),
    File(composer::CardAct),
}

/// What the fields need while they are drawn, and what came of it.
pub struct Pen<'a> {
    pub lists: Lists<'a>,
    pub errors: &'a HashMap<String, String>,
    pub files: &'a HashMap<String, Vec<Att>>,
    /// The text boxes and menu filters drawn, whose egui state is removed with the form.
    pub boxes: &'a mut HashSet<egui::Id>,
    pub opened: &'a mut std::time::Instant,
    /// Of this opening: the fold of a section belongs to it.
    pub form: u64,
    /// May the form take the keyboard, and shall its first box now?
    pub grab: bool,
    pub focus: bool,
    /// The integration can be asked for the form again.
    pub refreshes: bool,
    /// No button can be pressed now: one is not answered yet, or the form has just come.
    pub acting: bool,
    /// Enter in a one-line box.
    pub enter: bool,
    pub did: Option<Did>,
    /// The field with `refresh` that was changed.
    pub changed: Option<String>,
}

pub const TOLD: &str = "Using this field sends what you have entered so far (except passwords) to the integration.";

/// A check box or radio button without a text of its own, in a grid.
fn cell(ui: &mut egui::Ui, on: bool, single: bool, name: String) -> bool {
    let r = crate::kit::outlined(ui, |ui| if single { ui.radio(on, "") } else { ui.checkbox(&mut { on }, "") });
    crate::a11y::name(&r, &name);
    r.clicked()
}

fn toggle(list: &mut Vec<String>, v: String) {
    match list.iter().position(|x| *x == v) {
        Some(at) => drop(list.remove(at)),
        None => list.push(v),
    }
}

impl Pen<'_> {
    /// The fields in `range`; those of a closed section are left out.
    pub fn fields(&mut self, ui: &mut egui::Ui, fields: &mut [Field], range: Range<usize>) {
        let mut at = range.start;
        while at < range.end {
            ui.add_space(crate::kit::sp::S2);
            if let Kind::Section { open, until } = fields[at].kind {
                let (title, help) = (fields[at].label.clone(), fields[at].help.clone());
                let title = if title.is_empty() { "More".to_string() } else { title };
                let wrong = fields[at + 1..until].iter().any(|f| self.errors.contains_key(&f.name)); // an error must be seen
                egui::CollapsingHeader::new(RichText::new(title).strong().color(pal().text)).id_salt(("form-section", self.form, at)).default_open(open).open(wrong.then_some(true)).show(ui, |ui| {
                    if !help.is_empty() {
                        ui.add(egui::Label::new(crate::kit::caption(&help)).wrap());
                    }
                    self.fields(ui, fields, at + 1..until);
                });
                at = until.max(at + 1);
            } else {
                self.field(ui, &mut fields[at], at);
                at += 1;
            }
        }
    }

    fn field(&mut self, ui: &mut egui::Ui, x: &mut Field, at: usize) {
        if let Kind::Button { .. } | Kind::Unsupported = x.kind {
            return self.button(ui, x, at);
        }
        let refresh = x.refresh && self.refreshes && !matches!(x.kind, Kind::Text { .. } | Kind::File { .. });
        let was = refresh.then(|| x.value.clone());
        let name = if x.optional { format!("{} (optional)", x.label) } else { x.label.clone() };
        let label = ui.add(egui::Label::new(RichText::new(name).strong().color(pal().text)).wrap());
        match (&x.kind, &mut x.value) {
            (Kind::Text { .. } | Kind::When(_), _) => self.text(ui, x, label.id),
            (Kind::Bool, Entry::Bool(b)) => {
                let text = if x.hint.is_empty() { x.label.as_str() } else { x.hint.as_str() };
                crate::kit::outlined(ui, |ui| ui.checkbox(b, text));
            }
            (Kind::Select { source, multi }, Entry::Chosen(c)) => {
                let hint = if x.hint.is_empty() { "Choose" } else { &x.hint };
                let salt = menu_salt(self.form, &x.name);
                self.boxes.insert(filter_id(salt));
                let picked = Menu { salt, hint, chosen: c, multi: *multi, source, known: &x.known }.show(ui, self.lists, &x.label);
                if let Some((text, v)) = picked {
                    if *multi {
                        toggle(c, v.clone());
                    } else {
                        *c = vec![v.clone()];
                    }
                    x.known.retain(|(_, k)| *k != v && c.contains(k)); // only what is chosen
                    x.known.push((text, v));
                }
                if x.optional && !c.is_empty() && ui.small_button("Clear").clicked() {
                    c.clear();
                }
            }
            (Kind::Radio(o), Entry::Chosen(c)) => {
                for (text, v) in o {
                    if crate::kit::outlined(ui, |ui| ui.radio(c.first() == Some(v), text)).clicked() {
                        *c = vec![v.clone()];
                    }
                }
            }
            (Kind::Group(o), Entry::Chosen(c)) => {
                for (text, v) in o {
                    if crate::kit::outlined(ui, |ui| ui.checkbox(&mut c.contains(v), text)).clicked() {
                        toggle(c, v.clone());
                    }
                }
            }
            (Kind::Grid { rows, columns, single }, Entry::Chosen(c)) => grid(ui, &x.name, (rows, columns, *single), c),
            (Kind::File { multi }, _) => self.files(ui, &x.name, *multi, at),
            _ => {}
        }
        for note in [x.help.as_str(), if refresh || matches!(x.kind, Kind::Select { source: Source::Dynamic(_), .. }) { TOLD } else { "" }] {
            if !note.is_empty() {
                ui.add(egui::Label::new(crate::kit::caption(note)).wrap());
            }
        }
        if let Some(e) = self.errors.get(&x.name) {
            crate::kit::banner(ui, crate::kit::Tone::Error, e);
        }
        // a date that is being typed is no choice yet
        if was.is_some_and(|w| w != x.value) && x.settled() {
            self.changed = Some(x.name.clone());
        }
    }

    fn text(&mut self, ui: &mut egui::Ui, x: &mut Field, label: egui::Id) {
        let Entry::Text(t) = &mut x.value else { return };
        let (area, password) = if let Kind::Text { area, password, .. } = x.kind { (area, password) } else { (false, false) };
        let edit = if area { egui::TextEdit::multiline(t).desired_rows(4) } else { egui::TextEdit::singleline(t) }.password(password);
        let max = if let Kind::When(_) = x.kind { 16 } else { x.max };
        let r = crate::kit::boxed(ui, false, |ui| ui.add(edit.id_salt(("field", &x.name)).char_limit(max).hint_text(&x.hint).desired_width(f32::INFINITY).margin(crate::kit::BOX_MARGIN))).labelled_by(label);
        if self.grab {
            crate::kit::focus_open(ui, &r, std::mem::take(&mut self.focus));
        }
        if r.changed() && self.opened.elapsed() < SETTLE {
            *self.opened = std::time::Instant::now();
        }
        self.enter |= !area && crate::kit::entered_keep(ui, &r) && self.opened.elapsed() >= SETTLE;
        crate::kit::forget_undo(ui.ctx(), r.id);
        self.boxes.insert(r.id);
        if let Kind::When(w) = &x.kind {
            ui.add(egui::Label::new(crate::kit::caption(&w.how())).wrap());
        }
    }

    fn button(&mut self, ui: &mut egui::Ui, x: &Field, at: usize) {
        if !x.help.is_empty() {
            ui.add(egui::Label::new(RichText::new(&x.help).color(pal().body)).wrap());
        }
        if x.kind == Kind::Unsupported {
            ui.label(RichText::new(format!("{}: not supported here.", if x.label.is_empty() { "This field" } else { &x.label })).color(pal().faint));
        } else if ui.add_enabled(!self.acting, egui::Button::new(if x.label.is_empty() { "Open" } else { &x.label })).clicked() {
            self.did = Some(Did::Run(at));
        }
    }

    fn files(&mut self, ui: &mut egui::Ui, name: &str, multi: bool, at: usize) {
        let list = self.files.get(name).map_or(&[][..], Vec::as_slice);
        if !list.is_empty() && let Some(act) = ui.push_id(("form-files", name), |ui| composer::cards(ui, list, true)).inner {
            self.did = Some(Did::File(act));
        }
        if ui.button(if multi { "Choose files…" } else { "Choose a file…" }).clicked() {
            self.did = Some(Did::Pick(at));
        }
    }
}

fn grid(ui: &mut egui::Ui, name: &str, (rows, columns, single): (&[Choice], &[Choice], bool), chosen: &mut Vec<String>) {
    egui::ScrollArea::horizontal().id_salt(("form-grid", name)).show(ui, |ui| {
        egui::Grid::new(("form-grid-cells", name)).striped(true).show(ui, |ui| {
            ui.label("");
            columns.iter().for_each(|(t, _)| drop(ui.label(crate::kit::caption(&clean_to(t, 30)))));
            ui.end_row();
            for (row, r) in rows {
                ui.label(RichText::new(clean_to(row, 40)).color(pal().body));
                for (column, c) in columns {
                    let v = format!("{r}:{c}");
                    if cell(ui, chosen.contains(&v), single, format!("{row}, {column}")) {
                        if single && !chosen.contains(&v) {
                            chosen.retain(|x| x.split_once(':').is_none_or(|(o, _)| o != r));
                        }
                        toggle(chosen, v); // (a radio button too: pressing it again takes the choice back)
                    }
                }
                ui.end_row();
            }
        });
    });
}
