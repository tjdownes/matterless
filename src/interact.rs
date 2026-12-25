// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Buttons and menus on bot cards (`POST /posts/{p}/actions/{a}`) and the forms integrations open (`open_dialog`, then
//! `POST /actions/dialogs/submit`, `lookup` and `execute`): which form is shown, what is on its way, and what comes back. What a form may
//! hold is in `forms.rs`, its drawing in `forms_ui.rs`. Everything an integration sends is hostile. Nothing is submitted without a click or
//! Enter, and what is entered goes out before that only through a field that says so.

use super::*;
use crate::forms::{Answer, Choice, Entry, FILES_MAX, Form, Kind, Source, URL_MAX, answer, echoed, form, refreshed, so_far, submission};
use crate::forms_ui::{Did, Look, Pen, menu_salt};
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
    /// When it opened, or a box last changed before `SETTLE` was over.
    opened: std::time::Instant,
    /// Not drawn yet.
    new: bool,
    /// The message box I was typing in when it came: it keeps the keyboard until Tab or a click, and the form does not block the window.
    pub typing: Option<egui::Id>,
    /// The text boxes drawn, whose egui state (undo history) is removed with the form.
    boxes: HashSet<egui::Id>,
    /// Tells this opening from others.
    id: u64,
    /// What the steps before this one sent: the last step sends all of it, as the web app does.
    kept: Map<String, Value>,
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
            error: String::new(), errors: HashMap::new(), sending: None, opened: std::time::Instant::now(), new: true, typing: None, boxes: HashSet::new(),
            kept: Map::new(), secret: HashSet::new(), files: HashMap::new(), due: None, asked: None, acting: None, touched: false,
        }
    }

    fn body(&self, kind: &str, url: &str, submission: Map<String, Value>) -> Value {
        json!({"type": kind, "url": url, "callback_id": self.req.form.callback_id, "state": self.req.form.state, "channel_id": self.req.channel, "team_id": self.req.team, "submission": submission, "cancelled": false})
    }

    /// The steps before and this one; a field of this step that is empty now does not keep an earlier value.
    fn all(&self, now: Map<String, Value>) -> Map<String, Value> {
        let mut all = self.kept.clone();
        self.req.form.fields.iter().for_each(|f| drop(all.remove(&f.name)));
        all.extend(now);
        all
    }

    /// The question for a menu whose choices come from the integration, or None when it is not (or no longer) in this form.
    fn lookup(&self, l: &Look) -> Option<Value> {
        let Source::Dynamic(url) = &l.source else { return None };
        let f = self.req.form.fields.iter().find(|f| menu_salt(&f.name) == l.salt && matches!(&f.kind, Kind::Select { source, .. } if *source == l.source))?;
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
                self.kept = all;
                self.secret.extend(self.req.form.fields.iter().filter(|f| f.password()).map(|f| f.name.clone()));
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
        let mut all = self.all(so_far(&self.req.form.fields));
        all.retain(|name, _| !self.secret.contains(name));
        if !field.is_empty() {
            all.insert("selected_field".into(), json!(field));
        }
        self.asked = Some((seq, self.values()));
        Some(self.body("refresh", &self.req.form.source_url, all))
    }

    fn on_refreshed(&mut self, result: &Result<Value, String>) {
        let Some((_, asked)) = self.asked.take() else { return };
        self.error.clear();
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
                self.files.retain(|name, _| self.req.form.fields.iter().any(|f| f.name == *name && matches!(f.kind, Kind::File { .. })));
            }
        }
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

    /// Sign-out: everything goes, typed text included.
    pub fn reset(&mut self, ctx: &egui::Context) {
        self.all_open().for_each(|d| d.forget_boxes(ctx));
        Look::forget(ctx);
        *self = State { seq: self.seq, ..Default::default() }; // (a late answer must not match a new number)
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
                let (id, kept, secret) = (d.id, std::mem::take(&mut d.kept), std::mem::take(&mut d.secret));
                self.interact.open = Some(Open { kept, secret, ..Open::new(req, false, id) });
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
        if let Some(d) = self.interact.open.as_mut().filter(|d| d.req.form.refresh_on_return && !d.req.form.source_url.is_empty()) {
            d.due = Some((0.0, String::new()));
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
                        grab, focus: first && grab, refreshes: !f.source_url.is_empty(), acting: d.acting.is_some(), enter: false, did: None, changed: None,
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
                    let ready = !sending && !asking && d.acting.is_none() && d.req.form.blocked.is_none();
                    let label = if sending { "Sending…" } else if asking { "Updating…" } else { &d.req.form.submit_label };
                    submit = crate::kit::primary(ui, label, ready) || (enter && ready);
                    cancel = crate::kit::secondary(ui, "Cancel", true);
                });
            });
        if cancel || out.close {
            if d.req.form.notify_cancel && d.sending.is_none() {
                let mut body = d.body("dialog_submission", &d.req.url, Map::new());
                body["cancelled"] = json!(true);
                let seq = self.interact.next();
                self.cmd(Cmd::DialogSubmit { seq, body });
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
                self.pickers += 1;
                attach::pick(&self.ctx, &self.attach_tx, Dest::Form { form: d.id, field: name, multi: *multi }, self.attach_gen);
            }
            Did::File(composer::CardAct::Remove(uid)) => d.files.values_mut().for_each(|l| l.retain(|a| a.uid != uid)),
            Did::File(composer::CardAct::Retry(uid)) => d.files.values_mut().flatten().filter(|a| a.uid == uid && matches!(a.up, attach::Up::Failed(_))).for_each(|a| a.up = attach::Up::Waiting),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forms_ui::SETTLE;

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
        let body = d.body("dialog_submission", &d.req.url, Map::new());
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
    fn an_action_id_fits_the_server_s_route() {
        assert!(valid_action_id("abc_DEF-9") && !valid_action_id("../x") && !valid_action_id(""));
    }

    fn opened(app: &mut App, trigger: &str, dialog: Value) {
        app.interact.asked(trigger.into(), "u".repeat(26), "team".into());
        app.interact.arrived(parse_event(&json!({"trigger_id": trigger, "url": "http://x", "dialog": dialog}).to_string()).unwrap());
    }

    fn open(app: &mut App) -> &mut Open {
        app.interact.open.as_mut().unwrap()
    }

    /// Draws frames until `secs` have passed on egui's clock.
    fn later(ctx: &egui::Context, app: &mut App, secs: f64) {
        let time = Some(ctx.input(|i| i.time) + secs);
        let input = egui::RawInput { time, screen_rect: Some(egui::Rect::from_min_size(Default::default(), egui::vec2(1280.0, 900.0))), ..Default::default() };
        ctx.run_ui(input, |ui| app.main_ui(ui)).textures_delta.clear();
    }

    fn press(ctx: &egui::Context, app: &mut App, pos: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for events in [vec![egui::Event::PointerMoved(pos)], vec![button(true)], vec![button(false)], vec![]] {
            frame(ctx, app, events);
        }
    }

    /// The place of a text on screen.
    fn text_at(ctx: &egui::Context, app: &mut App, want: &str) -> Option<egui::Pos2> {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Default::default(), egui::vec2(1280.0, 900.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| app.main_ui(ui));
        out.textures_delta.clear();
        out.shapes.iter().find_map(|s| if let egui::Shape::Text(t) = &s.shape { (t.galley.text() == want).then(|| t.visual_bounding_rect().center()) } else { None })
    }

    fn all_kinds() -> Value {
        json!({"title": "Everything", "source_url": "http://x/form", "elements": [
            {"name": "pw", "display_name": "Code", "type": "text", "subtype": "password", "optional": true},
            {"name": "r", "display_name": "Area", "type": "radio", "refresh": true, "options": [{"text": "Backend", "value": "b"}, {"text": "Web side", "value": "f"}]},
            {"name": "day", "display_name": "Day", "type": "date", "optional": true},
            {"name": "g", "display_name": "Teams", "type": "checkbox_group", "optional": true, "options": [{"text": "Alpha", "value": "a"}]},
            {"name": "m", "display_name": "Slots", "type": "checkbox_matrix", "optional": true, "matrix_config": {"rows": [{"text": "Monday", "value": "mo"}], "columns": [{"text": "Morning", "value": "am"}]}},
            {"name": "f", "display_name": "Proof", "type": "file", "optional": true},
            {"name": "c", "display_name": "Advanced", "type": "collapsible", "collapsible_config": {"collapsed": true, "elements": [{"name": "in", "display_name": "Hidden box", "type": "text"}]}},
            {"display_name": "Schedule", "type": "action_button", "action_button": {"url": "/plugins/p/go", "context": {"k": "v"}}},
        ]})
    }

    #[test]
    fn every_kind_is_drawn_and_only_a_choice_asks_for_the_form_again() {
        let (ctx, mut app) = demo_app();
        (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
        opened(&mut app, "t", all_kinds());
        (0..4).for_each(|_| later(&ctx, &mut app, 1.0));
        for want in ["Alpha", "Monday", "Morning", "Choose a file…", "Advanced", "Schedule", "YYYY-MM-DD"] {
            assert!(text_at(&ctx, &mut app, want).is_some(), "{want}");
        }
        assert!(text_at(&ctx, &mut app, "Hidden box").is_none(), "the section is closed");
        let d = open(&mut app);
        assert!(d.due.is_none() && d.asked.is_none() && d.acting.is_none() && !d.dirty(), "drawing asks nothing");
        d.req.form.fields[0].value = Entry::Text("hunter2".into());
        let at = text_at(&ctx, &mut app, "Web side").unwrap();
        press(&ctx, &mut app, at);
        assert!(open(&mut app).due.is_some() && open(&mut app).asked.is_none(), "after a pause");
        later(&ctx, &mut app, 1.0);
        let (seq, _) = open(&mut app).asked.clone().expect("asked once");
        let d = open(&mut app);
        d.due = Some((0.0, "r".into()));
        assert!(d.refresh(1e9, 99).is_none(), "one at a time");
        d.due = None;
        // what was typed meanwhile stays, and so does the password; a section with an error opens
        d.req.form.fields[2].value = Entry::Text("2026-01-02".into());
        app.on_dialog_answer(seq, Ok(json!({"type": "form", "form": all_kinds()})));
        let d = open(&mut app);
        assert!(d.asked.is_none() && d.dirty());
        assert_eq!([0, 1, 2].map(|i| d.req.form.fields[i].value.clone()), [Entry::Text("hunter2".into()), Entry::Chosen(vec!["f".into()]), Entry::Text("2026-01-02".into())]);
        assert!(d.submit().is_none() && d.errors.contains_key("in"));
        (0..3).for_each(|_| later(&ctx, &mut app, 1.0));
        assert!(text_at(&ctx, &mut app, "Hidden box").is_some());
    }

    #[test]
    fn a_password_goes_only_with_submit_and_earlier_steps_come_along() {
        let (_, mut app) = demo_app();
        opened(&mut app, "t", all_kinds());
        let d = open(&mut app);
        d.req.form.fields[0].value = Entry::Text("hunter2".into());
        d.req.form.fields[1].value = Entry::Chosen(vec!["b".into()]);
        d.req.form.fields[7].value = Entry::Text("deep".into());
        d.due = Some((0.0, "r".into()));
        let body = d.refresh(1.0, 5).unwrap();
        assert_eq!((&body["type"], &body["url"], &body["submission"]["selected_field"], &body["submission"]["r"]), (&json!("refresh"), &json!("http://x/form"), &json!("r"), &json!("b")));
        assert!(!body.to_string().contains("hunter2"));
        let sent = d.submit().unwrap();
        assert_eq!(sent["submission"], json!({"pw": "hunter2", "r": "b", "g": [], "m": [], "in": "deep"}));
        assert!(sent.get("file_ids").is_none() && sent["cancelled"] == false);
        d.sending = Some(6);
        app.on_dialog_answer(6, Ok(json!({"type": "form", "form": {"title": "Two", "source_url": "http://x/form", "elements": [{"name": "r", "type": "text", "default": "new"}]}})));
        open(&mut app).due = Some((0.0, "r".into()));
        let again = open(&mut app).refresh(1.0, 7).unwrap();
        assert!(again["submission"]["in"] == "deep" && !again.to_string().contains("hunter2"), "nor a password of an earlier step");
        assert_eq!(open(&mut app).submit().unwrap()["submission"], json!({"pw": "hunter2", "r": "new", "g": [], "m": [], "in": "deep"}));
    }

    #[test]
    fn a_button_s_form_opens_above_and_only_that_one() {
        let (ctx, mut app) = demo_app();
        (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
        let mut parent = all_kinds();
        parent["refresh_on_return"] = json!(true);
        opened(&mut app, "t", parent);
        (0..4).for_each(|_| later(&ctx, &mut app, 1.0));
        opened(&mut app, "other", json!({"title": "Other"}));
        assert_eq!(open(&mut app).req.form.title, "Everything", "a form of something else waits");
        let at = text_at(&ctx, &mut app, "Schedule").unwrap();
        press(&ctx, &mut app, at);
        let seq = open(&mut app).acting.expect("the button was pressed");
        app.interact.arrived(parse_event(&json!({"trigger_id": "child", "url": "http://x", "dialog": {"title": "Child"}}).to_string()).unwrap());
        app.on_dialog_executed(seq, Ok("child".into()));
        assert_eq!(open(&mut app).req.form.title, "Child");
        assert_eq!(app.interact.under.len(), 1);
        app.close_dialog();
        assert_eq!(open(&mut app).req.form.title, "Everything");
        assert!(open(&mut app).due.is_some() && app.interact.under.is_empty(), "it is asked for again");
        app.close_dialog();
        assert_eq!(open(&mut app).req.form.title, "Other");
        app.on_dialog_executed(seq, Ok("late".into())); // its form is gone
        assert!(app.interact.asked.is_empty());
    }

    #[test]
    fn files_of_a_form_are_bounded_and_hold_back_submit_until_they_are_uploaded() {
        let (_, mut app) = demo_app();
        opened(&mut app, "t", json!({"title": "Files", "elements": [{"name": "one", "type": "file"}, {"name": "many", "type": "file", "allow_multiple": true, "optional": true}]}));
        let dir = std::env::temp_dir().join(format!("matterless-form-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths: Vec<_> = (0..12).map(|i| dir.join(format!("{i}.txt"))).collect();
        paths.iter().for_each(|p| std::fs::write(p, "x").unwrap());
        let id = open(&mut app).id;
        app.interact.add_files(id + 100, "one", &paths, 1000);
        app.interact.add_files(id, "nothing", &paths, 1000);
        assert_eq!(app.all_atts().count(), 0);
        assert!(open(&mut app).submit().is_none() && open(&mut app).errors.contains_key("one"));
        app.interact.add_files(id, "one", &paths[..2], 1000);
        app.interact.add_files(id, "one", &paths[1..2], 1000);
        assert_eq!(app.interact.files().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["1.txt"], "the new one takes its place");
        assert!(open(&mut app).submit().is_none() && open(&mut app).error == attach::STILL);
        app.interact.add_files(id, "many", &paths, 1000);
        assert_eq!(app.all_atts().count(), FILES_MAX);
        assert!(open(&mut app).error.contains("At most"));
        app.interact.files_mut().enumerate().for_each(|(i, a)| a.up = attach::Up::Done(format!("id{i}")));
        let body = open(&mut app).submit().unwrap();
        assert_eq!(body["file_ids"].as_array().unwrap().len(), FILES_MAX);
        assert_eq!(body["submission"]["many"].as_str().unwrap().split(',').count(), FILES_MAX - 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_menu_searches_after_a_pause_one_question_at_a_time() {
        let (ctx, mut app) = demo_app();
        (0..3).for_each(|_| frame(&ctx, &mut app, vec![]));
        opened(&mut app, "t", json!({"title": "Pick", "elements": [
            {"name": "pw", "type": "text", "subtype": "password", "default": "hunter2"},
            {"name": "d", "display_name": "City", "type": "select", "data_source": "dynamic", "data_source_url": "/plugins/p/cities"},
        ]}));
        (0..4).for_each(|_| later(&ctx, &mut app, 1.0));
        assert!(app.interact.looking.is_none(), "a closed menu asks nothing");
        let at = text_at(&ctx, &mut app, "Choose").unwrap();
        press(&ctx, &mut app, at);
        assert!(app.interact.looking.is_none() && Look::load(&ctx).is_some());
        let body = open(&mut app).lookup(&Look::load(&ctx).unwrap()).unwrap();
        assert_eq!((&body["url"], &body["submission"]["selected_field"], &body["submission"]["query"]), (&json!("/plugins/p/cities"), &json!("d"), &json!("")));
        assert!(!body.to_string().contains("hunter2"));
        (0..2).for_each(|_| later(&ctx, &mut app, 1.0));
        let first = app.interact.looking.expect("asked");
        (0..3).for_each(|_| later(&ctx, &mut app, 1.0));
        assert_eq!(app.interact.looking, Some(first), "once");
        app.on_dialog_lookup(first, Ok(vec![("Oslo".into(), "osl".into())]));
        let at = text_at(&ctx, &mut app, "Oslo").expect("the answer is listed");
        press(&ctx, &mut app, at);
        let f = &open(&mut app).req.form.fields[1];
        assert_eq!((&f.value, f.known.as_slice()), (&Entry::Chosen(vec!["osl".into()]), &[("Oslo".to_string(), "osl".to_string())][..]));
        (0..3).for_each(|_| later(&ctx, &mut app, 1.0));
        assert!(app.interact.looking.is_none() && Look::load(&ctx).is_none(), "closed");
    }
}
