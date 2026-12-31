// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Buttons and menus on bot cards (`POST /posts/{p}/actions/{a}`) and the forms integrations open (`open_dialog`, then
//! `POST /actions/dialogs/submit`, `lookup` and `execute`): which form is shown, what is on its way, and what comes back. What a form may
//! hold is in `forms.rs`, its drawing in `forms_ui.rs`. Everything an integration sends is hostile. Nothing is submitted without a click or
//! Enter, and what is entered goes out before that only through a field that says so.

use super::*;
use crate::forms::{Answer, Choice, Entry, FILES_MAX, Form, Kind, Source, URL_MAX, answer, echoed, form, refreshed, so_far, submission};
use crate::forms_ui::{Did, Look, Pen, SETTLE, menu_salt};
use serde_json::{Map, Value, json};
use std::collections::VecDeque;

/// A form that comes this long after the click does not take the keyboard: by then the user may be typing something else.
const LATE: std::time::Duration = std::time::Duration::from_secs(3);
/// Submits still on their way when their form was closed, remembered to report how they went.
const LEFT_MAX: usize = 8;
/// A dialog event longer than this is ignored.
const EVENT_MAX: usize = 512 * 1024;
/// Trigger ids remembered, and dialogs waiting for one.
const ASKED_MAX: usize = 16;
const WAITING_MAX: usize = 4;
/// Forms one above the other (a button in a form can open another).
const STACK_MAX: usize = 3;
/// Pause in the typing or choosing before the integration or the server is asked, in seconds.
const PAUSE: f64 = 0.35;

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
    /// When it opened, was replaced or uncovered, or a box last changed before `SETTLE` was over.
    opened: std::time::Instant,
    /// Not drawn yet.
    new: bool,
    /// The message box I was typing in when it came: it keeps the keyboard until Tab or a click, and the form does not block the window.
    pub typing: Option<egui::Id>,
    /// When the form above it closed: for a moment nothing in it can be pressed, or a double-click there would land here.
    uncovered: Option<std::time::Instant>,
    /// The text boxes and menu filters drawn, whose egui state (text, undo history) is removed with the form.
    boxes: HashSet<egui::Id>,
    /// Tells this opening from others.
    id: u64,
    /// What the accepted steps before this one sent, without the fields of this one: the last step sends all of it, as the web app does.
    kept: Map<String, Value>,
    /// The values of the submit on its way: `kept` once the integration answers with another step.
    sent: Map<String, Value>,
    /// The names of the passwords in `kept`: they go only with a submit.
    secret: HashSet<String>,
    /// The files chosen, by field name.
    files: HashMap<String, Vec<Att>>,
    /// Ask for the form again at this time (egui's clock) because of this field ("" for none).
    due: Option<(f64, String)>,
    /// The number of that request on its way, and the values when it went.
    asked: Option<(u64, Vec<Entry>)>,
    /// The number of a button's request on its way.
    acting: Option<u64>,
    /// Something was entered that `start` no longer shows.
    touched: bool,
}

/// What a menu asks the server for (`Cmd::DialogLookup`); the answer is a list of choices.
#[derive(Debug)]
pub enum Lookup {
    /// The integration behind a form, with this body.
    Form(Value),
    People { team: String, term: String },
    Channels { team: String, term: String },
}

impl Open {
    fn new(req: Request, late: bool, id: u64) -> Self {
        let start = req.form.fields.iter().map(|f| f.value.clone()).collect();
        Open {
            req, start, late, id,
            error: String::new(), errors: HashMap::new(), sending: None, opened: std::time::Instant::now(), new: true, typing: None, uncovered: None, boxes: HashSet::new(),
            kept: Map::new(), sent: Map::new(), secret: HashSet::new(), files: HashMap::new(), due: None, asked: None, acting: None, touched: false,
        }
    }

    fn body(&self, kind: &str, url: &str, submission: Map<String, Value>) -> Value {
        json!({"type": kind, "url": url, "callback_id": self.req.form.callback_id, "state": self.req.form.state, "channel_id": self.req.channel, "team_id": self.req.team, "submission": submission, "cancelled": false})
    }

    /// What tells the integration that the form was closed: no values.
    fn cancelled(&self) -> Value {
        let mut body = self.body("dialog_submission", &self.req.url, Map::new());
        body["cancelled"] = json!(true);
        body
    }

    /// The steps before and this one.
    fn all(&self, now: Map<String, Value>) -> Map<String, Value> {
        self.kept.clone().into_iter().chain(now).collect()
    }

    /// A field of the form on screen has the value it has there or none: an earlier step's must not come back when it is emptied or removed.
    fn drop_replaced(&mut self) {
        self.req.form.fields.iter().for_each(|f| drop(self.kept.remove(&f.name)));
    }

    /// The question for a menu whose choices come from the integration, or None when it is not (or no longer) in this form.
    fn lookup(&self, l: &Look) -> Option<Value> {
        let Source::Dynamic(url) = &l.source else { return None };
        let f = self.req.form.fields.iter().find(|f| menu_salt(self.id, &f.name) == l.salt && matches!(&f.kind, Kind::Select { source, .. } if *source == l.source))?;
        let mut now = so_far(&self.req.form.fields);
        now.insert("query".into(), json!(l.query));
        now.insert("selected_field".into(), json!(f.name));
        Some(self.body("", url, now))
    }

    fn values(&self) -> Vec<Entry> {
        self.req.form.fields.iter().map(|f| f.value.clone()).collect()
    }

    fn dirty(&self) -> bool {
        self.touched || self.files.values().any(|l| !l.is_empty()) || self.req.form.fields.iter().map(|f| &f.value).ne(self.start.iter())
    }

    /// What Submit sends, or None with the reasons on the form.
    fn submit(&mut self) -> Option<Value> {
        self.error = match self.files.values().map(|l| attach::gate(l)).find(|g| *g != attach::Gate::Ready) {
            Some(attach::Gate::Uploading) => attach::STILL.into(),
            Some(_) => attach::FAILED_FILE.into(),
            None => String::new(),
        };
        if !self.error.is_empty() {
            return None;
        }
        let mut sent = vec![];
        for f in self.req.form.fields.iter_mut().filter(|f| matches!(f.kind, Kind::File { .. })) {
            let ids = self.files.get(&f.name).map(|l| attach::ids(l)).unwrap_or_default();
            sent.extend(ids.clone());
            f.value = Entry::Chosen(ids);
        }
        match submission(&self.req.form.fields) {
            Err(errors) => {
                self.errors = errors;
                None
            }
            Ok(now) => {
                self.errors.clear();
                let all = self.all(now);
                let mut body = self.body("dialog_submission", &self.req.url, all.clone());
                if !sent.is_empty() {
                    body["file_ids"] = json!(sent);
                }
                self.sent = all;
                Some(body)
            }
        }
    }

    /// Ask the integration for the form again if a choice wants that; one question at a time, and not while it is being sent.
    fn refresh(&mut self, now: f64, seq: u64) -> Option<Value> {
        if self.asked.is_some() || self.sending.is_some() || self.due.as_ref().is_none_or(|(at, _)| *at > now) {
            return None;
        }
        let (_, field) = self.due.take()?;
        if field.is_empty() {
            // no field that says so caused it: nothing entered goes out, and all of it stays when the answer comes
            self.asked = Some((seq, self.start.clone()));
            return Some(self.body("refresh", &self.req.form.source_url, Map::new()));
        }
        let mut all = self.all(so_far(&self.req.form.fields));
        all.retain(|name, _| !self.secret.contains(name));
        all.insert("selected_field".into(), json!(field));
        self.asked = Some((seq, self.values()));
        Some(self.body("refresh", &self.req.form.source_url, all))
    }

    fn on_refreshed(&mut self, result: &Result<Value, String>) {
        let Some((_, asked)) = self.asked.take() else { return };
        self.error.clear();
        self.opened = std::time::Instant::now(); // Enter or a click meant for the form before must not submit this one
        match result.as_ref().map(answer) {
            Err(e) => self.error = format!("The form could not be updated: {}", clean_to(e, api::ERR_MAX)),
            Ok(Answer::Errors(error, errors)) => (self.error, self.errors) = (error, errors),
            Ok(Answer::Done) => {}
            Ok(Answer::Next(mut form)) => {
                self.touched = self.dirty();
                self.errors.clear();
                let start = form.fields.iter().map(|f| f.value.clone()).collect();
                refreshed(&self.req.form.fields, &asked, &mut form);
                (self.req.form, self.start) = (*form, start);
                self.drop_replaced();
                self.files.retain(|name, _| self.req.form.fields.iter().any(|f| f.name == *name && matches!(f.kind, Kind::File { .. })));
            }
        }
    }

    /// Nothing of what was typed (passwords too) may stay in egui's memory.
    fn forget_boxes(&self, ctx: &egui::Context) {
        ctx.data_mut(|d| self.boxes.iter().for_each(|&id| {
            d.remove::<egui::text_edit::TextEditState>(id);
            d.remove::<String>(id);
        }));
        crate::dialog::forget_discard(ctx, "interactive");
    }
}

/// What I clicked or ran here, whose form may still come.
struct Asked {
    trigger: String,
    channel: String,
    team: String,
    at: std::time::Instant,
    /// The form whose button it was: the new one opens above it.
    over: Option<u64>,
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
    /// The forms under it, the topmost last.
    under: Vec<Open>,
    seq: u64,
    /// The number of a menu's search on its way (one at a time).
    looking: Option<u64>,
    /// (submit number, form title) of forms closed while sending.
    left: VecDeque<(u64, String)>,
}

impl State {
    pub fn asked(&mut self, trigger: String, channel: String, team: String) {
        self.asked_over(trigger, channel, team, None);
    }

    fn asked_over(&mut self, trigger: String, channel: String, team: String, over: Option<u64>) {
        if !trigger.is_empty() && trigger.len() <= 512 {
            self.asked.push_back(Asked { trigger, channel, team, at: std::time::Instant::now(), over });
            if self.asked.len() > ASKED_MAX {
                self.asked.pop_front();
            }
            self.show_next();
        }
    }

    fn next(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    fn all_open(&mut self) -> impl Iterator<Item = &mut Open> {
        self.under.iter_mut().chain(&mut self.open)
    }

    /// The files chosen in all forms that are open.
    pub fn files(&self) -> impl Iterator<Item = &Att> {
        self.under.iter().chain(&self.open).flat_map(|d| d.files.values().flatten())
    }

    pub fn files_mut(&mut self) -> impl Iterator<Item = &mut Att> {
        self.all_open().flat_map(|d| d.files.values_mut().flatten())
    }

    /// Files were chosen for a field of a form (if it is still open). `room`: bytes that all boxes together may still hold.
    pub fn add_files(&mut self, form: u64, field: &str, paths: &[std::path::PathBuf], mut room: u64) {
        let Some(d) = self.all_open().find(|d| d.id == form) else { return };
        let Some(multi) = d.req.form.fields.iter().find(|f| f.name == field).and_then(|f| if let Kind::File { multi } = f.kind { Some(multi) } else { None }) else { return };
        d.error.clear();
        for p in paths.iter().take(if multi { FILES_MAX } else { 1 }) {
            if !multi {
                d.files.remove(field); // the new one takes its place
            }
            if d.files.values().map(Vec::len).sum::<usize>() >= FILES_MAX {
                d.error = format!("At most {FILES_MAX} files go with one form.");
                break;
            }
            let list = d.files.entry(field.to_string()).or_default();
            match attach::add_up_to(FILES_MAX, list, p, &d.req.channel, room) {
                Ok(()) => room = room.saturating_sub(list.last().map_or(0, |a| a.size)),
                Err(e) => d.error = e,
            }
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
        // above another form only what a button of that form opened, and not while that one is being sent
        let above = self.open.as_ref().map(|d| d.id).filter(|_| self.under.len() + 1 < STACK_MAX && self.open.as_ref().is_some_and(|d| d.sending.is_none()));
        let free = self.open.is_none();
        let found = self.waiting.iter().enumerate().find_map(|(w, r)| Some((w, self.asked.iter().position(|a| a.trigger == r.trigger && (free || (a.over.is_some() && a.over == above)))?)));
        if let Some((w, a)) = found
            && let (Some(mut r), Some(mine)) = (self.waiting.remove(w), self.asked.remove(a))
        {
            if r.channel.is_empty() {
                r.channel = mine.channel;
            }
            r.team = mine.team;
            let id = self.next();
            self.under.extend(self.open.take());
            self.open = Some(Open::new(r, mine.at.elapsed() > LATE, id));
        }
    }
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
        if let Some(d) = self.interact.all_open().find(|d| d.asked.as_ref().is_some_and(|a| a.0 == seq)) {
            return d.on_refreshed(&result);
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
                let (id, kept, mut secret) = (d.id, std::mem::take(&mut d.sent), std::mem::take(&mut d.secret));
                secret.extend(d.req.form.fields.iter().filter(|f| f.password()).map(|f| f.name.clone()));
                *d = Open { kept, secret, ..Open::new(req, false, id) };
                d.drop_replaced();
            }
            Ok(Answer::Done) => return self.close_dialog(),
        }
        self.interact.show_next();
    }

    /// The choices a menu asked for.
    pub fn on_dialog_lookup(&mut self, seq: u64, result: Result<Vec<Choice>, String>) {
        if self.interact.looking != Some(seq) {
            return;
        }
        self.interact.looking = None;
        if let Some(l) = Look::load(&self.ctx).filter(|l| l.sent == Some(seq)) {
            Look { found: Some(result.map(Arc::new).map_err(|e| clean_to(&e, api::ERR_MAX))), ..l }.store(&self.ctx);
        }
    }

    /// Ask for what the open menu wants, once the typing pauses. The next question waits for the answer to the last one.
    fn menu_lookup(&mut self, ctx: &egui::Context) {
        let Some(l) = Look::load(ctx) else { return };
        if l.seen + 1 < ctx.cumulative_pass_nr() {
            return Look::forget(ctx); // the menu is closed
        }
        if l.sent.is_some() || self.interact.looking.is_some() {
            return;
        }
        let wait = l.at + PAUSE - ctx.input(|i| i.time);
        if wait > 0.0 {
            return ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait + 0.01));
        }
        let team = self.interact.open.as_ref().map(|d| d.req.team.clone()).or_else(|| self.team_id().map(String::from)).unwrap_or_default();
        let term = l.query.clone();
        let what = match l.source {
            Source::Options(_) => None,
            Source::Users => Some(Lookup::People { team, term }),
            Source::Channels => Some(Lookup::Channels { team, term }),
            Source::Dynamic(_) => self.interact.open.as_ref().and_then(|d| d.lookup(&l)).map(Lookup::Form),
        };
        let Some(what) = what else { return };
        let seq = self.interact.next();
        self.interact.looking = Some(seq);
        Look { sent: Some(seq), ..l }.store(ctx);
        self.cmd(Cmd::DialogLookup { seq, what });
    }

    /// The answer to a button in a form: the trigger of the form it opens, if any.
    pub fn on_dialog_executed(&mut self, seq: u64, result: Result<String, String>) {
        let Some(d) = self.interact.all_open().find(|d| d.acting == Some(seq)) else { return };
        d.acting = None;
        match result {
            Ok(trigger) => {
                let (channel, team, id) = (d.req.channel.clone(), d.req.team.clone(), d.id);
                self.interact.asked_over(trigger, channel, team, Some(id));
            }
            Err(e) => d.error = format!("The action failed: {}", clean_to(&e, api::ERR_MAX)),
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
        self.interact.open = self.interact.under.pop();
        if let Some(d) = &mut self.interact.open {
            d.opened = std::time::Instant::now();
            d.uncovered = Some(d.opened);
            if d.req.form.refresh_on_return && !d.req.form.source_url.is_empty() {
                d.due.get_or_insert((0.0, String::new()));
            }
        }
        self.interact.show_next();
    }

    /// The message or reply box, if I am in the middle of a message there (after a command it has the focus too, but is empty).
    fn typing_in(&self, ui: &egui::Ui) -> Option<egui::Id> {
        let drafts = [Some(&self.draft), self.thread.as_ref().map(|t| &t.draft)];
        let id = ui.memory(|m| m.focused())?;
        self.boxes.ids.iter().zip(drafts).any(|(b, d)| *b == Some(id) && d.is_some_and(|d| !d.trim().is_empty())).then_some(id)
    }

    pub fn interact_ui(&mut self, ui: &mut egui::Ui) {
        self.menu_lookup(ui.ctx());
        let Some(mut d) = self.interact.open.take() else { return };
        let dirty = d.dirty();
        let (mut submit, mut cancel) = (false, false);
        let title = d.req.form.title.clone();
        let new = std::mem::replace(&mut d.new, false);
        if new {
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
        let settled = d.opened.elapsed() >= SETTLE;
        let held = d.uncovered.is_some_and(|t| t.elapsed() < SETTLE);
        if !settled {
            ui.ctx().request_repaint_after(SETTLE.saturating_sub(d.opened.elapsed())); // the buttons come alive
        }
        let (mut enter, mut did) = (false, None);
        let out = crate::dialog::Dialog::new("interactive", &title)
            .subtitle("Sent by an integration. Never enter your Mattermost password here.")
            .size(crate::dialog::Size::Medium)
            .keep_on_backdrop()
            .no_default() // it arrives from the server while one may be typing
            .floating(floating)
            .dirty(dirty)
            .actions()
            .show(ui, |ui, dlg| {
                let first = dlg.first_frame || new;
                dlg.body(ui, |ui, _| {
                    if held {
                        ui.disable();
                    }
                    let f = &mut d.req.form;
                    if !f.intro.is_empty() {
                        ui.add(egui::Label::new(RichText::new(&f.intro).color(pal().body)).wrap());
                    }
                    if let Some(why) = f.blocked {
                        crate::kit::banner(ui, crate::kit::Tone::Error, why);
                    }
                    let grab = !d.late && !floating;
                    let mut pen = Pen {
                        lists: (&self.names, &self.channels), errors: &d.errors, files: &d.files, boxes: &mut d.boxes, opened: &mut d.opened, form: d.id,
                        grab, focus: first && grab, refreshes: !f.source_url.is_empty(), acting: d.acting.is_some() || !settled, enter: false, did: None, changed: None,
                    };
                    let all = 0..f.fields.len();
                    pen.fields(ui, &mut f.fields, all);
                    let changed;
                    (enter, did, changed) = (pen.enter, pen.did, pen.changed);
                    if let Some(name) = changed {
                        d.due = Some((ui.input(|i| i.time) + PAUSE, name));
                    }
                    if !d.error.is_empty() {
                        crate::kit::banner(ui, crate::kit::Tone::Error, &d.error);
                    }
                });
                dlg.footer(ui, |ui| {
                    let (sending, asking) = (d.sending.is_some(), d.due.is_some() || d.asked.is_some());
                    let ready = settled && !sending && !asking && d.acting.is_none() && d.req.form.blocked.is_none();
                    let label = if sending { "Sending…" } else if asking { "Updating…" } else { &d.req.form.submit_label };
                    submit = crate::kit::primary(ui, label, ready) || (enter && ready);
                    cancel = crate::kit::secondary(ui, "Cancel", !held);
                });
            });
        if cancel || (out.close && !held) {
            if d.req.form.notify_cancel && d.sending.is_none() {
                let seq = self.interact.next();
                self.cmd(Cmd::DialogSubmit { seq, body: d.cancelled() });
            }
            self.interact.open = Some(d);
            self.close_dialog();
            return;
        }
        if let Some(did) = did {
            self.form_did(&mut d, did);
        }
        if submit && let Some(body) = d.submit() {
            let seq = self.interact.next();
            d.sending = Some(seq);
            self.cmd(Cmd::DialogSubmit { seq, body });
        }
        let now = ui.input(|i| i.time);
        if let Some(body) = d.refresh(now, self.interact.seq + 1) {
            let seq = self.interact.next();
            self.cmd(Cmd::DialogSubmit { seq, body });
        } else if let Some((at, _)) = d.due.as_ref().filter(|(at, _)| *at > now) {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(at - now + 0.01));
        }
        self.interact.open = Some(d);
    }

    /// A button in the form, or something about its files.
    fn form_did(&mut self, d: &mut Open, did: Did) {
        match did {
            Did::Run(at) => {
                let Some(Kind::Button { url, context }) = d.req.form.fields.get(at).map(|f| &f.kind) else { return };
                let body = json!({"url": url, "context": context, "channel_id": d.req.channel, "team_id": d.req.team});
                let seq = self.interact.next();
                (d.acting, d.error) = (Some(seq), String::new());
                self.cmd(Cmd::DialogExecute { seq, body });
            }
            Did::Pick(at) => {
                let Some((name, Kind::File { multi })) = d.req.form.fields.get(at).map(|f| (f.name.clone(), &f.kind)) else { return };
                self.attach.pickers += 1;
                attach::pick(&self.ctx, &self.attach_tx, Dest::Form { form: d.id, field: name, multi: *multi });
            }
            Did::File(composer::CardAct::Remove(uid)) => d.files.values_mut().for_each(|l| l.retain(|a| a.uid != uid)),
            Did::File(composer::CardAct::Retry(uid)) => d.files.values_mut().flatten().filter(|a| a.uid == uid && matches!(a.up, attach::Up::Failed(_))).for_each(|a| a.up = attach::Up::Waiting),
        }
    }
}

#[cfg(test)]
mod testserver;

#[cfg(test)]
mod tests;
