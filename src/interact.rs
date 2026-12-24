// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Buttons and menus on bot cards (`POST /posts/{p}/actions/{a}`) and the forms integrations open (`open_dialog`,
//! `POST /actions/dialogs/submit`). Everything an integration sends is hostile: shown as plain cleaned text and capped. What is sent
//! back (ids, values, state, address) is never cut: too long means left out or refused. Nothing is sent without a click.
//! The pure rules are at the top, with tests; then the `App` side.

use super::*;
use serde_json::{Map, Value, json};
use std::collections::VecDeque;

/// Longest values echoed back to the server (bytes).
const URL_MAX: usize = 2048;
const STATE_MAX: usize = 64 * 1024;
const NAME_MAX: usize = 300;
pub const OPTION_VALUE_MAX: usize = 3000;
/// shortcut: the server allows 200 fields and more options; raise these if a real integration needs it.
const FIELDS_MAX: usize = 100;
pub const OPTIONS_MAX: usize = 200;
/// A dialog event longer than this is ignored.
const EVENT_MAX: usize = 512 * 1024;
/// Most rows a menu shows at once (the filter narrows the rest).
const MENU_ROWS: usize = 50;
/// Trigger ids remembered, and dialogs waiting for one.
const ASKED_MAX: usize = 16;
const WAITING_MAX: usize = 4;

/// A click on a card's button, or a choice in its menu.
#[derive(Clone, Debug, PartialEq)]
pub struct Click {
    pub post: String,
    pub channel: String,
    pub action: String,
    pub cookie: String,
    /// The menu choice; None for a button.
    pub selected: Option<String>,
}

/// An action id as the server's route takes it.
pub fn valid_action_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// (shown, sent)
    Options(Vec<(String, String)>),
    Users,
    Channels,
}

pub fn options(v: &Value) -> Vec<(String, String)> {
    v.as_array()
        .into_iter()
        .flatten()
        .take(OPTIONS_MAX)
        .filter_map(|o| {
            let value = o["value"].as_str().filter(|v| !v.is_empty() && v.len() <= OPTION_VALUE_MAX)?;
            let text = clean_to(o["text"].as_str().unwrap_or("").trim(), 100);
            Some((if text.is_empty() { clean_to(value, 100) } else { text }, value.to_string()))
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Text { area: bool, number: bool, password: bool },
    Bool,
    Select { source: Source, multi: bool },
    Radio(Vec<(String, String)>),
    /// A kind this app cannot fill in.
    Unsupported,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Text(String),
    Bool(bool),
    Chosen(Vec<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    pub label: String,
    pub help: String,
    pub hint: String,
    pub optional: bool,
    pub min: usize,
    pub max: usize,
    pub kind: Kind,
    pub value: Entry,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Form {
    pub callback_id: String,
    pub state: String,
    pub title: String,
    pub intro: String,
    pub submit_label: String,
    pub notify_cancel: bool,
    pub fields: Vec<Field>,
    /// Why it cannot be submitted here.
    pub blocked: Option<&'static str>,
}

/// One `open_dialog` event.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub trigger: String,
    pub url: String,
    /// "" when the server (an older one) does not say.
    pub channel: String,
    pub form: Form,
}

fn shown(v: &Value, max: usize) -> String {
    let bounded: String = v.as_str().unwrap_or("").chars().take(max * 2).map(|c| if c.is_whitespace() { ' ' } else { c }).collect();
    clean_to(bounded.trim(), max)
}

/// A value that goes back unchanged: None when too long to keep.
fn echoed(v: &Value, max: usize) -> Option<String> {
    let s = v.as_str().unwrap_or("");
    (s.len() <= max).then(|| s.to_string())
}

fn field(e: &Value) -> Option<Field> {
    let name = e["name"].as_str().filter(|n| !n.is_empty() && n.len() <= NAME_MAX)?.to_string();
    let ty = e["type"].as_str().unwrap_or("");
    let sub = e["subtype"].as_str().unwrap_or("");
    let cap = if ty == "textarea" { 3000 } else { 150 };
    let max = e["max_length"].as_u64().filter(|&n| n > 0).map_or(cap, |n| (n as usize).min(cap));
    let default = e["default"].as_str().filter(|d| d.len() <= 4 * OPTION_VALUE_MAX).unwrap_or("");
    let source = match e["data_source"].as_str().unwrap_or("") {
        "" => Some(Source::Options(options(&e["options"]))),
        "users" => Some(Source::Users),
        "channels" => Some(Source::Channels),
        _ => None,
    };
    let known = |v: &str, src: &Source| !matches!(src, Source::Options(o) if !o.iter().any(|(_, x)| x == v));
    let (kind, value) = match ty {
        "text" | "textarea" => {
            let area = ty == "textarea";
            let text: String = default.chars().filter(|&c| !c.is_control() || (area && c == '\n')).take(max).collect();
            (Kind::Text { area, number: sub == "number", password: sub == "password" && !area }, Entry::Text(text))
        }
        "bool" => (Kind::Bool, Entry::Bool(default == "true")),
        "select" if source.is_some() => {
            let (source, multi) = (source?, e["multiselect"].as_bool() == Some(true));
            let chosen = default.split(if multi { ',' } else { '\0' }).map(str::trim).filter(|v| !v.is_empty() && known(v, &source)).take(if multi { OPTIONS_MAX } else { 1 }).map(String::from).collect();
            (Kind::Select { source, multi }, Entry::Chosen(chosen))
        }
        "radio" => {
            let o = options(&e["options"]);
            let chosen = o.iter().filter(|(_, v)| v == default).take(1).map(|(_, v)| v.clone()).collect();
            (Kind::Radio(o), Entry::Chosen(chosen))
        }
        _ => (Kind::Unsupported, Entry::Text(String::new())),
    };
    let label = shown(&e["display_name"], 60);
    Some(Field {
        label: if label.is_empty() { clean_to(&name, 60) } else { label },
        name,
        help: shown(&e["help_text"], 300),
        hint: shown(&e["placeholder"], 150),
        optional: e["optional"].as_bool() == Some(true),
        min: e["min_length"].as_u64().map_or(0, |n| (n as usize).min(max)),
        max,
        kind,
        value,
    })
}

/// The `dialog` object of an event, or of a submit answer that continues with another step.
pub fn form(d: &Value) -> Form {
    let mut f = Form {
        title: shown(&d["title"], 80),
        intro: commands::notice_text(&d["introduction_text"].as_str().unwrap_or("").chars().take(4000).collect::<String>()).unwrap_or_default(),
        submit_label: shown(&d["submit_label"], 30),
        notify_cancel: d["notify_on_cancel"].as_bool() == Some(true),
        ..Default::default()
    };
    if f.title.is_empty() {
        f.title = "Form".into();
    }
    if f.submit_label.is_empty() {
        f.submit_label = "Submit".into();
    }
    match (echoed(&d["callback_id"], URL_MAX), echoed(&d["state"], STATE_MAX)) {
        (Some(c), Some(s)) => (f.callback_id, f.state) = (c, s),
        _ => f.blocked = Some("This form is too large to send back."),
    }
    let list = d["elements"].as_array().map_or(&[][..], Vec::as_slice);
    if list.len() > FIELDS_MAX {
        f.blocked = Some("This form has too many fields for this app.");
    }
    for e in list.iter().take(FIELDS_MAX) {
        // display only: nothing to send
        if matches!(e["type"].as_str(), Some("preview" | "action_button")) {
            continue;
        }
        let collapsible = e["type"] == "collapsible"; // its fields may be required
        match field(e) {
            Some(x) if !f.fields.iter().any(|y| y.name == x.name) => {
                if x.kind == Kind::Unsupported && (!x.optional || collapsible) {
                    f.blocked = Some("This form needs a kind of field this app does not support. Use the web app for it.");
                }
                f.fields.push(x);
            }
            _ => f.blocked = Some("This form has a field this app cannot read."),
        }
    }
    f
}

/// `data.dialog` of `open_dialog`: the request, or None when it cannot be answered.
pub fn parse_event(text: &str) -> Option<Request> {
    if text.len() > EVENT_MAX {
        return None;
    }
    let v: Value = serde_json::from_str(text).ok()?;
    let id = |k: &str| v[k].as_str().filter(|s| api::safe_id(s).is_ok()).unwrap_or("").to_string();
    let url = echoed(&v["url"], URL_MAX).filter(|u| !u.is_empty())?;
    let trigger = v["trigger_id"].as_str().filter(|t| !t.is_empty() && t.len() <= 512)?.to_string();
    Some(Request { trigger, url, channel: id("channel_id"), form: form(&v["dialog"]) })
}

/// The `submission` object, or what is wrong per field name.
pub fn submission(fields: &[Field]) -> Result<Map<String, Value>, HashMap<String, String>> {
    let (mut out, mut bad) = (Map::new(), HashMap::new());
    for f in fields {
        let missing = |bad: &mut HashMap<String, String>| {
            if !f.optional {
                bad.insert(f.name.clone(), "This field is required.".to_string());
            }
        };
        let value = match (&f.kind, &f.value) {
            (Kind::Unsupported, _) => continue,
            (Kind::Text { number, .. }, Entry::Text(t)) => {
                let n = t.chars().count();
                if t.trim().is_empty() {
                    missing(&mut bad);
                    continue;
                } else if n < f.min || n > f.max {
                    bad.insert(f.name.clone(), format!("Enter {} to {} characters.", f.min, f.max));
                    continue;
                } else if *number {
                    let t = t.trim();
                    match t.parse::<i64>().map(Value::from).ok().or_else(|| t.parse::<f64>().ok().and_then(serde_json::Number::from_f64).map(Value::Number)) {
                        Some(v) => v,
                        None => {
                            bad.insert(f.name.clone(), "Enter a number.".to_string());
                            continue;
                        }
                    }
                } else {
                    json!(t)
                }
            }
            (Kind::Bool, Entry::Bool(b)) => json!(b),
            (kind, Entry::Chosen(c)) => match c.first() {
                None => {
                    missing(&mut bad);
                    continue;
                }
                Some(_) if matches!(kind, Kind::Select { multi: true, .. }) => json!(c),
                Some(first) => json!(first),
            },
            _ => continue,
        };
        out.insert(f.name.clone(), value);
    }
    if bad.is_empty() { Ok(out) } else { Err(bad) }
}

/// What the server answered to a submit.
#[derive(Debug, PartialEq)]
pub enum Answer {
    Done,
    Errors(String, HashMap<String, String>),
    Next(Box<Form>),
}

pub fn answer(v: &Value) -> Answer {
    let error = commands::notice_text(&v["error"].as_str().unwrap_or("").chars().take(500).collect::<String>()).unwrap_or_default();
    let errors: HashMap<String, String> = v["errors"].as_object().into_iter().flatten().take(FIELDS_MAX).filter_map(|(k, e)| Some((k.clone(), shown(e, 200))).filter(|(k, e)| k.len() <= NAME_MAX && !e.is_empty())).collect();
    if !error.is_empty() || !errors.is_empty() {
        Answer::Errors(error, errors)
    } else if v["type"] == "form" && v["form"].is_object() {
        Answer::Next(Box::new(form(&v["form"])))
    } else {
        Answer::Done // shortcut: a "navigate" answer only closes the form
    }
}

/// The dialog on screen.
pub struct Open {
    req: Request,
    /// The field values as the server gave them, to know whether closing loses anything.
    start: Vec<Entry>,
    error: String,
    errors: HashMap<String, String>,
    /// The number of the submit on its way.
    sending: Option<u64>,
}

impl Open {
    fn new(req: Request) -> Self {
        let start = req.form.fields.iter().map(|f| f.value.clone()).collect();
        Open { req, start, error: String::new(), errors: HashMap::new(), sending: None }
    }

    fn body(&self, submission: Map<String, Value>, cancelled: bool) -> Value {
        json!({"type": "dialog_submission", "url": self.req.url, "callback_id": self.req.form.callback_id, "state": self.req.form.state, "channel_id": self.req.channel, "submission": submission, "cancelled": cancelled})
    }
}

/// Reset on sign-out.
#[derive(Default)]
pub struct State {
    /// Clicks on their way: (post, action).
    pub busy: HashSet<(String, String)>,
    /// (trigger id, channel) of what I clicked or ran here: only their dialogs are shown.
    asked: VecDeque<(String, String)>,
    waiting: VecDeque<Request>,
    pub open: Option<Open>,
    seq: u64,
}

impl State {
    pub fn asked(&mut self, trigger: String, channel: String) {
        if !trigger.is_empty() && trigger.len() <= 512 {
            self.asked.push_back((trigger, channel));
            if self.asked.len() > ASKED_MAX {
                self.asked.pop_front();
            }
            self.show_next();
        }
    }

    /// The server sends a dialog to all my devices; it is shown here only if its trigger is one of mine from this app.
    pub fn arrived(&mut self, r: Request) {
        self.waiting.push_back(r);
        if self.waiting.len() > WAITING_MAX {
            self.waiting.pop_front();
        }
        self.show_next();
    }

    fn show_next(&mut self) {
        if self.open.is_some() {
            return;
        }
        let found = self.waiting.iter().enumerate().find_map(|(w, r)| Some((w, self.asked.iter().position(|a| a.0 == r.trigger)?)));
        if let Some((w, a)) = found
            && let (Some(mut r), Some((_, channel))) = (self.waiting.remove(w), self.asked.remove(a))
        {
            if r.channel.is_empty() {
                r.channel = channel;
            }
            self.open = Some(Open::new(r));
        }
    }
}

/// The people and channels a menu may offer: names by user id, and my channels.
pub type Lists<'a> = (&'a HashMap<String, String>, &'a [api::Channel]);

/// A menu button that lists `source` with a filter; returns the value clicked. `chosen` marks and names the current ones.
pub fn menu(ui: &mut egui::Ui, salt: egui::Id, placeholder: &str, chosen: &[String], multi: bool, source: &Source, (names, channels): Lists) -> Option<String> {
    let label_of = |v: &str| match source {
        Source::Options(o) => o.iter().find(|(_, x)| x == v).map(|(t, _)| t.clone()),
        Source::Users => names.get(v).map(|n| clean_to(n, 60)),
        Source::Channels => channels.iter().find(|c| c.id == v).map(|c| clean_to(&c.display_name, 60)),
    };
    let text = chosen.iter().take(3).filter_map(|v| label_of(v)).collect::<Vec<_>>().join(", ");
    let text = if text.is_empty() { placeholder.to_string() } else { clean_to(&text, 60) };
    let mut picked = None;
    egui::ComboBox::from_id_salt(salt).selected_text(text).width(220.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).height(280.0).show_ui(ui, |ui| {
        let fid = salt.with("filter");
        let mut filter: String = ui.data(|d| d.get_temp(fid)).unwrap_or_default();
        let big = match source {
            Source::Options(o) => o.len() > 8,
            _ => true,
        };
        if big {
            ui.add(egui::TextEdit::singleline(&mut filter).hint_text("Filter").char_limit(64));
            ui.data_mut(|d| d.insert_temp(fid, filter.clone()));
        }
        let want = filter.to_lowercase();
        let hit = |t: &str| t.to_lowercase().contains(&want);
        // shortcut: people are those this app has already seen, channels those I am in; search the server when that is too few.
        let mut list: Vec<(String, &str)> = match source {
            Source::Options(o) => o.iter().filter(|(t, _)| hit(t)).map(|(t, v)| (t.clone(), v.as_str())).collect(),
            Source::Users => names.iter().filter(|(_, n)| !n.starts_with('(') && hit(n)).map(|(id, n)| (clean_to(n, 60), id.as_str())).collect(),
            Source::Channels => channels.iter().filter(|c| matches!(c.kind.as_str(), "O" | "P") && c.delete_at == 0 && hit(&c.display_name)).map(|c| (clean_to(&c.display_name, 60), c.id.as_str())).collect(),
        };
        if !matches!(source, Source::Options(_)) {
            list.sort();
        }
        if list.is_empty() {
            ui.label(RichText::new("Nothing found").color(pal().faint));
        }
        for (t, v) in list.iter().take(MENU_ROWS) {
            if ui.selectable_label(chosen.iter().any(|c| c == v), t).clicked() {
                picked = Some(v.to_string());
                if !multi {
                    ui.data_mut(|d| d.remove::<String>(fid));
                    ui.close();
                }
            }
        }
        if list.len() > MENU_ROWS {
            ui.label(RichText::new("Type to narrow the list").color(pal().faint));
        }
    });
    picked
}

impl App {
    /// A button or a menu choice on a card was clicked.
    pub fn card_click(&mut self, c: Click) {
        if self.interact.busy.insert((c.post.clone(), c.action.clone())) {
            self.cmd(Cmd::PostAction(Box::new(c)));
        }
    }

    pub fn on_action_done(&mut self, c: Click, result: Result<Value, String>) {
        self.interact.busy.remove(&(c.post, c.action));
        match result {
            Ok(v) => {
                self.interact.asked(v["trigger_id"].as_str().unwrap_or("").to_string(), c.channel);
                if let Some(g) = v["goto_location"].as_str().filter(|g| !g.is_empty() && g.len() <= URL_MAX) {
                    self.follow_goto(g, false);
                }
            }
            Err(e) => self.status = format!("The action failed: {}", clean_to(&e, api::ERR_MAX)),
        }
    }

    pub fn on_dialog_answer(&mut self, seq: u64, result: Result<Value, String>) {
        let Some(d) = self.interact.open.as_mut().filter(|d| d.sending == Some(seq)) else { return };
        d.sending = None;
        d.errors.clear();
        d.error.clear();
        match result.as_ref().map(answer) {
            Err(e) => d.error = clean_to(e, api::ERR_MAX),
            Ok(Answer::Errors(error, errors)) => {
                // an error for a field that is not shown must still be seen
                let other: Vec<&str> = errors.iter().filter(|(k, _)| !d.req.form.fields.iter().any(|f| &f.name == *k)).map(|(_, e)| e.as_str()).collect();
                d.error = [error.as_str()].into_iter().chain(other).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
                d.errors = errors;
            }
            Ok(Answer::Next(form)) => {
                let mut req = d.req.clone();
                req.form = *form;
                *d = Open::new(req);
            }
            Ok(Answer::Done) => self.close_dialog(),
        }
    }

    fn close_dialog(&mut self) {
        crate::dialog::forget_discard(&self.ctx, "interactive");
        self.interact.open = None;
        self.interact.show_next();
    }

    pub fn interact_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut d) = self.interact.open.take() else { return };
        let dirty = d.req.form.fields.iter().map(|f| &f.value).ne(d.start.iter());
        let (mut submit, mut cancel) = (false, false);
        let title = d.req.form.title.clone();
        let out = crate::dialog::Dialog::new("interactive", &title)
            .subtitle("Sent by an integration. Never enter your Mattermost password here.")
            .size(crate::dialog::Size::Medium)
            .keep_on_backdrop()
            .dirty(dirty)
            .actions()
            .show(ui, |ui, dlg| {
                let first = dlg.first_frame;
                dlg.body(ui, |ui, _| {
                    let f = &mut d.req.form;
                    if !f.intro.is_empty() {
                        ui.add(egui::Label::new(RichText::new(&f.intro).color(pal().body)).wrap());
                    }
                    if let Some(why) = f.blocked {
                        crate::kit::banner(ui, crate::kit::Tone::Error, why);
                    }
                    let mut focus = first;
                    for (i, x) in f.fields.iter_mut().enumerate() {
                        ui.add_space(crate::kit::sp::S2);
                        let name = if x.optional { format!("{} (optional)", x.label) } else { x.label.clone() };
                        let label = ui.add(egui::Label::new(RichText::new(name).strong().color(pal().text)).wrap());
                        match (&x.kind, &mut x.value) {
                            (Kind::Text { area, password, .. }, Entry::Text(t)) => {
                                let edit = if *area { egui::TextEdit::multiline(t).desired_rows(4) } else { egui::TextEdit::singleline(t).password(*password) };
                                let r = ui.add(edit.id_salt(("field", i)).char_limit(x.max).hint_text(&x.hint).desired_width(f32::INFINITY)).labelled_by(label.id);
                                crate::kit::focus_open(ui, &r, std::mem::take(&mut focus));
                            }
                            (Kind::Bool, Entry::Bool(b)) => {
                                let text = if x.hint.is_empty() { x.label.as_str() } else { x.hint.as_str() };
                                ui.checkbox(b, text);
                            }
                            (Kind::Select { source, multi }, Entry::Chosen(c)) => {
                                let hint = if x.hint.is_empty() { "Choose" } else { &x.hint };
                                if let Some(v) = menu(ui, egui::Id::NULL.with(("field-menu", i)), hint, c, *multi, source, (&self.names, &self.channels)) {
                                    match c.iter().position(|x| *x == v) {
                                        Some(at) if *multi => drop(c.remove(at)),
                                        _ if *multi => c.push(v),
                                        _ => *c = vec![v],
                                    }
                                }
                                if x.optional && !c.is_empty() && ui.small_button("Clear").clicked() {
                                    c.clear();
                                }
                            }
                            (Kind::Radio(o), Entry::Chosen(c)) => {
                                for (text, v) in o.iter() {
                                    if ui.radio(c.first() == Some(v), text).clicked() {
                                        *c = vec![v.clone()];
                                    }
                                }
                            }
                            _ => drop(ui.label(RichText::new("This kind of field is not supported here.").color(pal().faint))),
                        }
                        if !x.help.is_empty() {
                            ui.add(egui::Label::new(crate::kit::caption(&x.help)).wrap());
                        }
                        if let Some(e) = d.errors.get(&x.name) {
                            crate::kit::banner(ui, crate::kit::Tone::Error, e);
                        }
                    }
                    if !d.error.is_empty() {
                        crate::kit::banner(ui, crate::kit::Tone::Error, &d.error);
                    }
                });
                dlg.footer(ui, |ui| {
                    let ready = d.sending.is_none() && d.req.form.blocked.is_none();
                    submit = crate::kit::primary(ui, if d.sending.is_some() { "Sending…" } else { &d.req.form.submit_label }, ready);
                    cancel = crate::kit::secondary(ui, "Cancel", true);
                });
            });
        if cancel || out.close {
            if d.req.form.notify_cancel && d.sending.is_none() {
                self.interact.seq += 1;
                self.cmd(Cmd::DialogSubmit { seq: self.interact.seq, body: d.body(Map::new(), true) });
            }
            self.close_dialog();
            return;
        }
        if submit {
            match submission(&d.req.form.fields) {
                Err(errors) => d.errors = errors,
                Ok(map) => {
                    d.errors.clear();
                    d.error.clear();
                    self.interact.seq += 1;
                    d.sending = Some(self.interact.seq);
                    self.cmd(Cmd::DialogSubmit { seq: self.interact.seq, body: d.body(map, false) });
                }
            }
        }
        self.interact.open = Some(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dialog(elements: Value) -> Form {
        form(&json!({"title": "T", "elements": elements}))
    }

    #[test]
    fn a_hostile_dialog_is_cleaned_capped_and_never_cuts_what_is_sent_back() {
        let long = "x".repeat(100_000);
        let f = form(&json!({"title": format!("a\u{202e}b\n{long}"), "introduction_text": long, "state": "s", "elements": [{"name": "n", "type": "text", "max_length": 1_000_000, "min_length": 1_000_000, "default": "a\nb\u{0}"}]}));
        assert!(f.title.starts_with("ab x") && f.title.chars().count() <= 81 && f.intro.len() < 5000 && f.blocked.is_none());
        assert_eq!((f.fields[0].max, f.fields[0].min, &f.fields[0].value), (150, 150, &Entry::Text("ab".into())));
        assert!(form(&json!({"state": long.repeat(2)})).blocked.is_some());
        assert!(dialog(json!((0..101).map(|i| json!({"name": format!("f{i}"), "type": "bool"})).collect::<Vec<_>>())).blocked.is_some());
        assert!(dialog(json!([{"name": long, "type": "text"}])).blocked.is_some());
        assert!(dialog(json!([{"name": "a", "type": "bool"}, {"name": "a", "type": "bool"}])).blocked.is_some());
        let o = options(&json!([{"text": "ok", "value": "v"}, {"text": "big", "value": long}, {"text": "none"}, 5]));
        assert_eq!(o, [("ok".to_string(), "v".to_string())]);
    }

    #[test]
    fn unsupported_fields_block_only_when_required() {
        assert!(dialog(json!([{"name": "d", "type": "date"}])).blocked.is_some());
        assert!(dialog(json!([{"name": "d", "type": "select", "data_source": "dynamic"}])).blocked.is_some());
        assert!(dialog(json!([{"name": "c", "type": "collapsible", "optional": true}])).blocked.is_some());
        let f = dialog(json!([{"name": "d", "type": "date", "optional": true}, {"name": "p", "type": "preview"}]));
        assert!(f.blocked.is_none() && f.fields.len() == 1);
        assert_eq!(submission(&f.fields), Ok(Map::new()));
    }

    #[test]
    fn a_submission_has_the_server_s_types_and_reports_what_is_missing() {
        let mut f = dialog(json!([
            {"name": "t", "type": "text"},
            {"name": "n", "type": "text", "subtype": "number", "default": "12"},
            {"name": "b", "type": "bool"},
            {"name": "s", "type": "select", "options": [{"text": "A", "value": "a"}], "default": "zz"},
            {"name": "m", "type": "select", "multiselect": true, "options": [{"text": "A", "value": "a"}, {"text": "B", "value": "b"}], "default": "a,b,c"},
            {"name": "r", "type": "radio", "optional": true, "options": [{"text": "A", "value": "a"}]},
        ]));
        let bad = submission(&f.fields).unwrap_err();
        assert_eq!({ let mut k: Vec<_> = bad.keys().cloned().collect(); k.sort(); k }, ["s", "t"]);
        f.fields[0].value = Entry::Text("hi".into());
        f.fields[3].value = Entry::Chosen(vec!["a".into()]);
        assert_eq!(Value::Object(submission(&f.fields).unwrap()), json!({"t": "hi", "n": 12, "b": false, "s": "a", "m": ["a", "b"]}));
        f.fields[1].value = Entry::Text("NaN".into());
        assert!(submission(&f.fields).unwrap_err().contains_key("n"));
    }

    #[test]
    fn only_a_dialog_i_caused_here_opens() {
        let req = |t: &str| parse_event(&json!({"trigger_id": t, "url": "http://x", "dialog": {"title": "T"}}).to_string()).unwrap();
        let mut s = State::default();
        s.arrived(req("other-device"));
        assert!(s.open.is_none());
        s.asked("mine".into(), "c1".into());
        assert!(s.open.is_none());
        s.arrived(req("mine"));
        assert_eq!(s.open.as_ref().unwrap().req.channel, "c1");
        s.arrived(req("mine")); // used up
        s.open = None;
        s.show_next();
        assert!(s.open.is_none() && s.waiting.len() <= WAITING_MAX);
        for junk in ["", "{}", "[1]", r#"{"trigger_id":"t"}"#, r#"{"url":"u"}"#] {
            assert!(parse_event(junk).is_none(), "{junk}");
        }
    }

    #[test]
    fn a_form_is_drawn_and_nothing_is_sent_by_drawing_it() {
        let ctx = egui::Context::default();
        let mut app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene("main")));
        let dialog = json!({"title": "Open a ticket", "introduction_text": "Tell us more", "elements": [
            {"name": "s", "display_name": "Summary", "type": "text", "default": "Broken"},
            {"name": "d", "display_name": "Details", "type": "textarea", "help_text": "What happened"},
            {"name": "u", "display_name": "Owner", "type": "select", "data_source": "users"},
            {"name": "p", "display_name": "Urgent", "type": "bool"},
            {"name": "r", "display_name": "Area", "type": "radio", "options": [{"text": "Backend", "value": "b"}]},
        ]});
        let event = json!({"trigger_id": "t", "url": "http://x", "dialog": dialog}).to_string();
        let mut seen = String::new();
        for i in 0..6 {
            if i == 2 {
                app.interact.arrived(parse_event(&event).unwrap());
                app.interact.asked("t".into(), demo::MAIN.into());
            }
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), egui::vec2(1280.0, 900.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
            out.textures_delta.clear();
            seen = out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect::<Vec<_>>().join("|");
        }
        for want in ["Open a ticket", "Tell us more", "Summary", "Broken", "What happened", "Owner", "Urgent", "Backend", "Submit", "Cancel"] {
            assert!(seen.contains(want), "{want}: {seen}");
        }
        assert!(app.chan_modal() && app.interact.open.as_ref().is_some_and(|d| d.sending.is_none()));
    }

    #[test]
    fn a_submit_answer_is_errors_a_next_step_or_done() {
        assert_eq!(answer(&json!({})), Answer::Done);
        assert!(matches!(answer(&json!({"errors": {"a": "bad"}})), Answer::Errors(e, m) if e.is_empty() && m["a"] == "bad"));
        assert!(matches!(answer(&json!({"type": "form", "form": {"title": "Two"}})), Answer::Next(f) if f.title == "Two"));
        assert!(valid_action_id("abc_DEF-9") && !valid_action_id("../x") && !valid_action_id(""));
    }
}
