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
/// Choices of all fields together: radio buttons are all drawn in every frame.
const OPTIONS_TOTAL: usize = 1000;
/// A form that comes this long after the click does not take the keyboard: by then the user may be typing something else.
const LATE: std::time::Duration = std::time::Duration::from_secs(3);
/// Enter in a box does not send a form before it has been open this long without typing: it may have been meant for the message box behind it.
const SETTLE: std::time::Duration = std::time::Duration::from_secs(1);
/// Submits still on their way when their form was closed, remembered to report how they went.
const LEFT_MAX: usize = 8;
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
    /// The team on screen at the click (filled by `card_click`): a form's submit needs it.
    pub team: String,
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
    /// Mine, from the click or command: the channel's team, or the one on screen for a direct or group message.
    pub team: String,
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
    let mut choices = 0;
    for e in list.iter().take(FIELDS_MAX) {
        // display only: nothing to send
        if matches!(e["type"].as_str(), Some("preview" | "action_button")) {
            continue;
        }
        let collapsible = e["type"] == "collapsible"; // its fields may be required
        let parsed = field(e);
        choices += match parsed.as_ref().map(|x| &x.kind) {
            Some(Kind::Radio(o) | Kind::Select { source: Source::Options(o), .. }) => o.len(),
            _ => 0,
        };
        if choices > OPTIONS_TOTAL {
            f.blocked = Some("This form has too many choices for this app.");
            break;
        }
        match parsed {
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
    Some(Request { trigger, url, channel: id("channel_id"), team: String::new(), form: form(&v["dialog"]) })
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
    /// It came late: it does not take the keyboard.
    late: bool,
    /// When it opened, or a box last changed before `SETTLE` was over.
    opened: std::time::Instant,
    /// Not drawn yet.
    new: bool,
    /// The message box I was typing in when it came: it keeps the keyboard until Tab or a click, and the form does not block the window.
    pub typing: Option<egui::Id>,
    /// The text boxes drawn, whose egui state (undo history) is removed with the form.
    boxes: HashSet<egui::Id>,
}

impl Open {
    fn new(req: Request, late: bool) -> Self {
        let start = req.form.fields.iter().map(|f| f.value.clone()).collect();
        Open { req, start, error: String::new(), errors: HashMap::new(), sending: None, late, opened: std::time::Instant::now(), new: true, typing: None, boxes: HashSet::new() }
    }

    fn body(&self, submission: Map<String, Value>, cancelled: bool) -> Value {
        json!({"type": "dialog_submission", "url": self.req.url, "callback_id": self.req.form.callback_id, "state": self.req.form.state, "channel_id": self.req.channel, "team_id": self.req.team, "submission": submission, "cancelled": cancelled})
    }

    /// Nothing of what was typed (passwords too) may stay in egui's memory.
    fn forget_boxes(&self, ctx: &egui::Context) {
        ctx.data_mut(|d| self.boxes.iter().for_each(|&id| d.remove::<egui::text_edit::TextEditState>(id)));
        crate::dialog::forget_discard(ctx, "interactive");
    }
}

/// What I clicked or ran here, whose form may still come.
struct Asked {
    trigger: String,
    channel: String,
    team: String,
    at: std::time::Instant,
}

/// Reset on sign-out.
#[derive(Default)]
pub struct State {
    /// Clicks on their way: (post, action).
    pub busy: HashSet<(String, String)>,
    /// Only the dialogs of these are shown.
    asked: VecDeque<Asked>,
    waiting: VecDeque<Request>,
    pub open: Option<Open>,
    seq: u64,
    /// (submit number, form title) of forms closed while sending.
    left: VecDeque<(u64, String)>,
}

impl State {
    pub fn asked(&mut self, trigger: String, channel: String, team: String) {
        if !trigger.is_empty() && trigger.len() <= 512 {
            self.asked.push_back(Asked { trigger, channel, team, at: std::time::Instant::now() });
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
        let found = self.waiting.iter().enumerate().find_map(|(w, r)| Some((w, self.asked.iter().position(|a| a.trigger == r.trigger)?)));
        if let Some((w, a)) = found
            && let (Some(mut r), Some(mine)) = (self.waiting.remove(w), self.asked.remove(a))
        {
            if r.channel.is_empty() {
                r.channel = mine.channel;
            }
            r.team = mine.team;
            self.open = Some(Open::new(r, mine.at.elapsed() > LATE));
        }
    }

    /// Sign-out: everything goes, typed text included.
    pub fn reset(&mut self, ctx: &egui::Context) {
        if let Some(d) = &self.open {
            d.forget_boxes(ctx);
        }
        *self = State::default();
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
            crate::a11y::name(&ui.add(egui::TextEdit::singleline(&mut filter).hint_text("Filter").char_limit(64)), "Filter");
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
    pub fn card_click(&mut self, mut c: Click) {
        c.team = self.team_id().unwrap_or_default().to_string();
        if self.interact.busy.insert((c.post.clone(), c.action.clone())) {
            self.cmd(Cmd::PostAction(Box::new(c)));
        }
    }

    pub fn on_action_done(&mut self, c: Click, result: Result<Value, String>) {
        self.interact.busy.remove(&(c.post, c.action));
        match result {
            Ok(v) => {
                self.interact.asked(v["trigger_id"].as_str().unwrap_or("").to_string(), c.channel, c.team);
                if let Some(g) = v["goto_location"].as_str().filter(|g| !g.is_empty() && g.len() <= URL_MAX) {
                    // a late answer must not switch channels under a window with typed input
                    if self.any_modal() || self.interact.open.is_some() {
                        self.status = "The action wants to open another page: close this window and click it again.".into();
                    } else {
                        self.follow_goto(g, false);
                    }
                }
            }
            Err(e) => self.status = format!("The action failed: {}", clean_to(&e, api::ERR_MAX)),
        }
    }

    pub fn on_dialog_answer(&mut self, seq: u64, result: Result<Value, String>) {
        if let Some(i) = self.interact.left.iter().position(|l| l.0 == seq) {
            if let Some((_, title)) = self.interact.left.remove(i) {
                let said = match result.as_ref().map(answer) {
                    Ok(Answer::Done) => "was sent.".to_string(),
                    Ok(Answer::Next(_)) => "was sent, and has another step: run it again.".to_string(),
                    Ok(Answer::Errors(error, errors)) => format!("was not accepted: {}", if error.is_empty() { errors.into_values().collect::<Vec<_>>().join(" ") } else { error }),
                    Err(e) => format!("may not have been sent: {e}"),
                };
                self.status = format!("The form \"{title}\" {}", clean_to(&said, api::ERR_MAX));
            }
            return;
        }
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
                d.forget_boxes(&self.ctx);
                *d = Open::new(req, false);
            }
            Ok(Answer::Done) => self.close_dialog(),
        }
    }

    fn close_dialog(&mut self) {
        if let Some(d) = self.interact.open.take() {
            d.forget_boxes(&self.ctx);
            if let Some(seq) = d.sending {
                self.interact.left.push_back((seq, d.req.form.title));
                if self.interact.left.len() > LEFT_MAX {
                    self.interact.left.pop_front();
                }
            }
        }
        self.interact.show_next();
    }

    /// The message or reply box, if I am in the middle of a message there (after a command it has the focus too, but is empty).
    fn typing_in(&self, ui: &egui::Ui) -> Option<egui::Id> {
        let drafts = [Some(&self.draft), self.thread.as_ref().map(|t| &t.draft)];
        let id = ui.memory(|m| m.focused())?;
        self.box_ids.iter().zip(drafts).any(|(b, d)| *b == Some(id) && d.is_some_and(|d| !d.trim().is_empty())).then_some(id)
    }

    pub fn interact_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut d) = self.interact.open.take() else { return };
        let dirty = d.req.form.fields.iter().map(|f| &f.value).ne(d.start.iter());
        let (mut submit, mut cancel, mut enter) = (false, false, false);
        let title = d.req.form.title.clone();
        if std::mem::replace(&mut d.new, false) {
            d.typing = self.typing_in(ui);
        }
        let tab = ui.input(|i| i.key_pressed(egui::Key::Tab));
        if d.typing.is_some() && (tab || ui.memory(|m| m.focused()) != d.typing) {
            if tab {
                // egui has moved the focus on to a button beside the message box: the form's first box takes it instead
                ui.memory_mut(|m| {
                    m.move_focus(egui::FocusDirection::None);
                    m.focused().into_iter().for_each(|id| m.surrender_focus(id));
                });
                d.late = false;
            }
            (d.typing, d.opened) = (None, std::time::Instant::now());
        }
        let floating = d.typing.is_some();
        let out = crate::dialog::Dialog::new("interactive", &title)
            .subtitle("Sent by an integration. Never enter your Mattermost password here.")
            .size(crate::dialog::Size::Medium)
            .keep_on_backdrop()
            .no_default() // it arrives from the server while one may be typing
            .floating(floating)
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
                    let mut focus = first && !d.late && !floating;
                    for (i, x) in f.fields.iter_mut().enumerate() {
                        ui.add_space(crate::kit::sp::S2);
                        let name = if x.optional { format!("{} (optional)", x.label) } else { x.label.clone() };
                        let label = ui.add(egui::Label::new(RichText::new(name).strong().color(pal().text)).wrap());
                        match (&x.kind, &mut x.value) {
                            (Kind::Text { area, password, .. }, Entry::Text(t)) => {
                                let edit = if *area { egui::TextEdit::multiline(t).desired_rows(4) } else { egui::TextEdit::singleline(t).password(*password) };
                                let r = ui.add(edit.id_salt(("field", i)).char_limit(x.max).hint_text(&x.hint).desired_width(f32::INFINITY)).labelled_by(label.id);
                                if !d.late && !floating {
                                    crate::kit::focus_open(ui, &r, std::mem::take(&mut focus));
                                }
                                if r.changed() && d.opened.elapsed() < SETTLE {
                                    d.opened = std::time::Instant::now();
                                }
                                enter |= !*area && crate::kit::entered_keep(ui, &r) && d.opened.elapsed() >= SETTLE;
                                // egui's undo history would keep what was typed: it is emptied in every frame
                                if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), r.id) {
                                    state.clear_undoer();
                                }
                                d.boxes.insert(r.id);
                            }
                            (Kind::Bool, Entry::Bool(b)) => {
                                let text = if x.hint.is_empty() { x.label.as_str() } else { x.hint.as_str() };
                                crate::kit::outlined(ui, |ui| ui.checkbox(b, text));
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
                                    if crate::kit::outlined(ui, |ui| ui.radio(c.first() == Some(v), text)).clicked() {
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
                    submit = crate::kit::primary(ui, if d.sending.is_some() { "Sending…" } else { &d.req.form.submit_label }, ready) || (enter && ready);
                    cancel = crate::kit::secondary(ui, "Cancel", true);
                });
            });
        if cancel || out.close {
            if d.req.form.notify_cancel && d.sending.is_none() {
                self.interact.seq += 1;
                self.cmd(Cmd::DialogSubmit { seq: self.interact.seq, body: d.body(Map::new(), true) });
            }
            self.interact.open = Some(d);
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
        let many: Vec<Value> = (0..200).map(|i| json!({"text": "o", "value": format!("{i}")})).collect();
        let huge = dialog(json!((0..100).map(|i| json!({"name": format!("r{i}"), "type": "radio", "options": many})).collect::<Vec<_>>()));
        assert!(huge.blocked.is_some() && huge.fields.len() == 5);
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
        s.asked("mine".into(), "c1".into(), "t1".into());
        assert!(s.open.is_none());
        s.arrived(req("mine"));
        let d = s.open.as_ref().unwrap();
        assert_eq!((d.req.channel.as_str(), d.late), ("c1", false));
        let body = d.body(Map::new(), true);
        assert_eq!((&body["team_id"], &body["channel_id"]), (&json!("t1"), &json!("c1")));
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
                app.interact.asked("t".into(), demo::MAIN.into(), "team".into());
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

    fn demo_app() -> (egui::Context, App) {
        let ctx = egui::Context::default();
        let app = App::new(ctx.clone(), Default::default(), Some(demo::Run::for_scene("main")));
        (ctx, app)
    }

    fn frame(ctx: &egui::Context, app: &mut App, events: Vec<egui::Event>) {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), egui::vec2(1280.0, 900.0))), events, ..Default::default() };
        ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
    }

    fn password_event() -> Request {
        let dialog = json!({"title": "Sign in", "elements": [{"name": "p", "display_name": "Secret", "type": "text", "subtype": "password"}]});
        parse_event(&json!({"trigger_id": "t", "url": "http://x", "dialog": dialog}).to_string()).unwrap()
    }

    #[test]
    fn a_typed_password_leaves_no_undo_history_and_no_state() {
        let (ctx, mut app) = demo_app();
        (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
        for round in ["closed", "next step", "signed out"] {
            app.interact.asked("t".into(), "c".into(), "team".into());
            app.interact.arrived(password_event());
            (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
            for ch in ["h", "u", "n", "t"] {
                frame(&ctx, &mut app, vec![egui::Event::Text(ch.into())]);
            }
            let d = app.interact.open.as_ref().unwrap();
            assert_eq!(d.req.form.fields[0].value, Entry::Text("hunt".into()), "{round}");
            let id = *d.boxes.iter().next().unwrap();
            let state = egui::TextEdit::load_state(&ctx, id).unwrap();
            let now = (egui::text_selection::CCursorRange::default(), "hunt".to_string());
            assert!(!state.undoer().has_undo(&now), "{round}: nothing to undo back to");
            match round {
                "closed" => app.close_dialog(),
                "next step" => {
                    app.interact.open.as_mut().unwrap().sending = Some(7);
                    app.on_dialog_answer(7, Ok(json!({"type": "form", "form": {"title": "Two"}})));
                }
                _ => app.interact.reset(&ctx),
            }
            assert!(egui::TextEdit::load_state(&ctx, id).is_none(), "{round}");
            app.interact.open = None;
            (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
        }
    }

    #[test]
    fn a_form_closed_while_sending_still_says_how_it_went() {
        let (_, mut app) = demo_app();
        for (result, want) in [(Ok(json!({})), "was sent."), (Ok(json!({"error": "No room"})), "was not accepted: No room"), (Err("timed out".to_string()), "may not have been sent: timed out")] {
            app.interact.asked("t".into(), "c".into(), "team".into());
            app.interact.arrived(password_event());
            app.interact.open.as_mut().unwrap().sending = Some(3);
            app.close_dialog();
            app.on_dialog_answer(3, result);
            assert!(app.status.contains("Sign in") && app.status.ends_with(want), "{}", app.status);
        }
    }

    #[test]
    fn a_late_form_does_not_take_the_keyboard() {
        let (ctx, mut app) = demo_app();
        (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
        app.interact.asked("t".into(), "c".into(), "team".into());
        app.interact.asked[0].at -= LATE * 2;
        app.interact.arrived(password_event());
        (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
        frame(&ctx, &mut app, vec![egui::Event::Text("x".into())]);
        assert_eq!(app.interact.open.as_ref().unwrap().req.form.fields[0].value, Entry::Text(String::new()));
    }

    fn key(key: egui::Key) -> Vec<egui::Event> {
        vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]
    }

    #[test]
    fn a_form_leaves_the_keyboard_to_a_message_being_typed_until_tab() {
        for late in [false, true] {
            let (ctx, mut app) = demo_app();
            (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
            let composer = app.box_ids[0].unwrap();
            ctx.memory_mut(|m| m.request_focus(composer));
            frame(&ctx, &mut app, vec![egui::Event::Text("hel".into())]);
            app.interact.asked("t".into(), "c".into(), "team".into());
            if late {
                app.interact.asked[0].at -= LATE * 2;
            }
            app.interact.arrived(password_event());
            for ch in ["l", "o", " ", "you"] {
                frame(&ctx, &mut app, vec![egui::Event::Text(ch.into())]);
            }
            assert_eq!(app.draft, "hello you");
            frame(&ctx, &mut app, key(egui::Key::Enter));
            frame(&ctx, &mut app, vec![egui::Event::Text("next".into())]);
            assert_eq!(app.draft, "next", "Enter sent the message, not the form");
            assert_eq!(app.interact.open.as_ref().unwrap().req.form.fields[0].value, Entry::Text(String::new()));
            frame(&ctx, &mut app, key(egui::Key::Tab));
            frame(&ctx, &mut app, vec![]);
            let (focused, d) = (ctx.memory(|m| m.focused()).expect("Tab goes into the form"), app.interact.open.as_ref().unwrap());
            assert!(d.boxes.contains(&focused), "late {late}");
        }
    }

    #[test]
    fn a_click_into_a_form_beside_a_message_being_typed_counts_at_once() {
        let two = json!({"trigger_id": "t", "url": "http://x", "dialog": {"title": "Two", "elements": [{"name": "a", "type": "text", "optional": true}, {"name": "b", "type": "text", "optional": true}]}}).to_string();
        for target in ["second box", "Submit"] {
            let (ctx, mut app) = demo_app();
            (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
            ctx.memory_mut(|m| m.request_focus(app.box_ids[0].unwrap()));
            frame(&ctx, &mut app, vec![egui::Event::Text("hello".into())]);
            app.interact.asked("t".into(), "c".into(), "team".into());
            app.interact.arrived(parse_event(&two).unwrap());
            (0..4).for_each(|_| frame(&ctx, &mut app, vec![]));
            crate::icons::SEEN.with(|s| s.borrow_mut().clear());
            frame(&ctx, &mut app, vec![]);
            let submit = crate::icons::SEEN.with(|s| s.borrow().iter().find(|(l, _)| l == "button Submit").unwrap().1);
            let d = app.interact.open.as_ref().unwrap();
            assert!(d.typing.is_some());
            let low = d.boxes.iter().filter_map(|id| ctx.read_response(*id)).max_by(|a, b| a.rect.top().total_cmp(&b.rect.top())).unwrap();
            let pos = if target == "Submit" { submit.center() } else { low.rect.center() };
            let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![egui::Event::PointerMoved(pos)], vec![button(true)], vec![], vec![button(false)], vec![], vec![egui::Event::Text("x".into())]] {
                frame(&ctx, &mut app, events);
            }
            let d = app.interact.open.as_ref().unwrap();
            assert_eq!((app.draft.as_str(), d.typing), ("hello", None), "{target}");
            assert_eq!(d.sending.is_some(), target == "Submit", "{target}");
            assert_eq!(d.req.form.fields[1].value == Entry::Text("x".into()), target != "Submit", "{target}");
        }
    }

    #[test]
    fn enter_sends_the_form_only_after_a_pause_in_the_typing() {
        let (ctx, mut app) = demo_app();
        (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
        app.interact.asked("t".into(), "c".into(), "team".into());
        app.interact.arrived(password_event());
        (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
        let ago = |app: &mut App| app.interact.open.as_mut().unwrap().opened -= SETTLE * 6 / 10;
        ago(&mut app);
        frame(&ctx, &mut app, vec![egui::Event::Text("x".into())]);
        ago(&mut app); // 1.2 s after it opened, 0.6 s after the last letter
        frame(&ctx, &mut app, key(egui::Key::Enter));
        assert!(app.interact.open.as_ref().unwrap().sending.is_none());
        frame(&ctx, &mut app, vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE }]);
        ago(&mut app);
        frame(&ctx, &mut app, key(egui::Key::Enter));
        assert!(app.interact.open.as_ref().unwrap().sending.is_some());
    }

    #[test]
    fn enter_in_a_one_line_box_sends_the_form_once_it_has_been_open_a_moment() {
        let enter = || vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];
        for (settled, area, held, sends) in [(true, false, false, true), (false, false, false, false), (true, true, false, false), (true, false, true, false)] {
            let (ctx, mut app) = demo_app();
            (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
            app.interact.asked("t".into(), "c".into(), "team".into());
            let mut r = password_event();
            r.form.fields[0].kind = Kind::Text { area, number: false, password: false };
            app.interact.arrived(r);
            (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
            frame(&ctx, &mut app, vec![egui::Event::Text("x".into())]);
            if held {
                frame(&ctx, &mut app, enter()); // too early, and never released: the next one is the system's key repeat
            }
            if settled {
                app.interact.open.as_mut().unwrap().opened -= SETTLE;
            }
            frame(&ctx, &mut app, enter());
            frame(&ctx, &mut app, vec![]);
            let d = app.interact.open.as_ref().unwrap();
            assert_eq!(d.sending.is_some(), sends, "settled {settled}, area {area}, held {held}");
            assert!(ctx.memory(|m| m.focused()).is_some_and(|f| d.boxes.contains(&f)), "the box keeps the focus");
        }
    }

    #[test]
    fn a_button_s_web_address_is_asked_about_not_opened() {
        let (ctx, mut app) = demo_app();
        (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
        let click = Click { post: "p".into(), channel: "c".into(), team: "t".into(), action: "a".into(), cookie: String::new(), selected: None };
        app.on_action_done(click, Ok(json!({"goto_location": "https://elsewhere.example/x"})));
        app.cmdst.open.as_deref().expect("waits for the question");
    }

    #[test]
    fn a_submit_answer_is_errors_a_next_step_or_done() {
        assert_eq!(answer(&json!({})), Answer::Done);
        assert!(matches!(answer(&json!({"errors": {"a": "bad"}})), Answer::Errors(e, m) if e.is_empty() && m["a"] == "bad"));
        assert!(matches!(answer(&json!({"type": "form", "form": {"title": "Two"}})), Answer::Next(f) if f.title == "Two"));
        assert!(valid_action_id("abc_DEF-9") && !valid_action_id("../x") && !valid_action_id(""));
    }
}
