// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The forms integrations open, without their window (`interact.rs`): what the `dialog` object of an event may hold, the values of its
//! fields, and what is sent back. Everything in a form is hostile: shown as plain cleaned text and capped. What is sent back (names, values,
//! state, addresses) is never cut: too long means left out or refused.
//! Fields as in the server's `model/integration_action.go` and the web app's `dialog_conversion.ts`.

use super::*;
use jiff::civil::{Date, DateTime, Time};
use jiff::tz::{AmbiguousOffset, TimeZone};
use jiff::{Span, Timestamp, ZonedDateTime};
use serde_json::{Map, Value, json};

/// Longest values echoed back to the server (bytes).
pub const URL_MAX: usize = 2048;
const STATE_MAX: usize = 64 * 1024;
const NAME_MAX: usize = 300;
pub const OPTION_VALUE_MAX: usize = 3000;
/// Fields of a form, those in sections and the sections included (the server's own limit).
const FIELDS_MAX: usize = 200;
/// Sections inside sections (the server's own limit).
const DEPTH_MAX: usize = 3;
pub const OPTIONS_MAX: usize = 200;
/// Choices of all fields together: radio buttons and check boxes are all drawn in every frame.
const OPTIONS_TOTAL: usize = 1000;
/// Rows and columns of a grid of check boxes (the server's own limits).
const ROWS_MAX: usize = 30;
const COLUMNS_MAX: usize = 10;
/// Files one form can send (the server's own limit).
pub const FILES_MAX: usize = 10;
const DATE: &str = "%Y-%m-%d";
const DATE_TIME: &str = "%Y-%m-%d %H:%M";

/// (shown, sent)
pub type Choice = (String, String);

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Options(Vec<Choice>),
    Users,
    Channels,
    /// The integration behind this address is asked for the choices.
    Dynamic(String),
}

pub fn options(v: &Value) -> Vec<Choice> {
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

/// A date, or a date and time.
#[derive(Clone, Debug, PartialEq)]
pub struct When {
    pub time: bool,
    /// As the integration wrote them ("today", "+2d", "2026-12-25", …): worked out when they are needed.
    min: String,
    max: String,
    /// The zone the time is meant in; None is this computer's.
    zone: Option<TimeZone>,
    /// Minutes between the times that may be chosen; 0: any.
    step: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Text { area: bool, number: bool, password: bool },
    Bool,
    Select { source: Source, multi: bool },
    Radio(Vec<Choice>),
    /// Any number of check boxes; what is chosen goes back as a list.
    Group(Vec<Choice>),
    /// A check box (or, with `single`, a radio button per row) where a row and a column meet; a choice is "row:column".
    Grid { rows: Vec<Choice>, columns: Vec<Choice>, single: bool },
    When(When),
    /// Files of mine, uploaded to the channel; the window keeps them, `Entry::Chosen` gets their ids.
    File { multi: bool },
    /// The fields up to (not including) `until` belong to it.
    Section { open: bool, until: usize },
    /// Asks the integration behind `url` for something, usually another form. Sends `context` and nothing that was typed.
    Button { url: String, context: Map<String, Value> },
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
    /// A change asks the integration for the form again.
    pub refresh: bool,
    pub kind: Kind,
    pub value: Entry,
    /// Names of chosen values that came from a search.
    pub known: Vec<Choice>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Form {
    pub callback_id: String,
    pub state: String,
    pub title: String,
    pub intro: String,
    pub submit_label: String,
    pub notify_cancel: bool,
    /// Whom to ask for the form again; "" nobody.
    pub source_url: String,
    pub refresh_on_return: bool,
    /// In the order they are shown; a section is followed by what is in it.
    pub fields: Vec<Field>,
    /// Why it cannot be submitted here.
    pub blocked: Option<&'static str>,
}

fn shown(v: &Value, max: usize) -> String {
    let bounded: String = v.as_str().unwrap_or("").chars().take(max * 2).map(|c| if c.is_whitespace() { ' ' } else { c }).collect();
    clean_to(bounded.trim(), max)
}

/// A value that goes back unchanged: None when too long to keep.
pub fn echoed(v: &Value, max: usize) -> Option<String> {
    let s = v.as_str().unwrap_or("");
    (s.len() <= max).then(|| s.to_string())
}

/// An address the server takes for a lookup or a button (`IsValidLookupURL`): a plugin of its own, or a web address. The server calls it.
fn callable(url: &str) -> bool {
    match url.strip_prefix("/plugins/") {
        Some(_) => url.len() <= URL_MAX && !url.contains("..") && !url.contains("//"),
        None => url.len() <= URL_MAX && url::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.has_host()),
    }
}

/// The default of a field that is a list of values, as far as they are among `known`.
fn listed(default: &str, known: &[Choice]) -> Vec<String> {
    let mut found: Vec<String> = vec![];
    for v in default.split(',').map(str::trim) {
        if known.iter().any(|(_, x)| x == v) && !found.iter().any(|f| f == v) {
            found.push(v.to_string());
        }
    }
    found
}

/// The kind of a choice field and what is chosen at first.
fn chooser(e: &Value, default: &str) -> (Kind, Entry) {
    let source = match (e["data_source"].as_str().unwrap_or(""), e["data_source_url"].as_str().unwrap_or("")) {
        ("", _) => Source::Options(options(&e["options"])),
        ("users", _) => Source::Users,
        ("channels", _) => Source::Channels,
        ("dynamic", url) if callable(url) => Source::Dynamic(url.to_string()),
        _ => return (Kind::Unsupported, Entry::Text(String::new())),
    };
    let multi = e["multiselect"].as_bool() == Some(true);
    let chosen = match &source {
        Source::Options(o) if multi => listed(default, o),
        Source::Options(o) => o.iter().filter(|(_, v)| v == default).take(1).map(|(_, v)| v.clone()).collect(),
        _ => default.split(if multi { ',' } else { '\0' }).map(str::trim).filter(|v| !v.is_empty()).take(if multi { OPTIONS_MAX } else { 1 }).map(String::from).collect(),
    };
    (Kind::Select { source, multi }, Entry::Chosen(chosen))
}

/// A grid of check boxes. None: it has no rows or columns, too many, or values that would garble what is sent.
fn grid(e: &Value, default: &str) -> Option<(Kind, Entry)> {
    let c = &e["matrix_config"];
    let (rows, columns) = (options(&c["rows"]), options(&c["columns"]));
    let plain = |l: &[Choice], max| !l.is_empty() && l.len() <= max && l.iter().all(|(_, v)| !v.contains([':', ',', ';']));
    if !plain(&rows, ROWS_MAX) || !plain(&columns, COLUMNS_MAX) {
        return None;
    }
    let single = c["row_selection"] == "single";
    let mut chosen = vec![];
    for (row, columns) in default.split(';').filter_map(|r| r.trim().split_once(':')).filter(|(r, _)| rows.iter().any(|(_, x)| x == r)).map(|(r, c)| (r, listed(c, &columns))) {
        chosen.extend(columns.into_iter().take(if single { 1 } else { COLUMNS_MAX }).map(|c| format!("{row}:{c}")));
    }
    Some((Kind::Grid { rows, columns, single }, Entry::Chosen(chosen)))
}

fn when(e: &Value, default: &str, time: bool) -> (Kind, Entry) {
    let c = &e["datetime_config"];
    let text = |k: &str| c[k].as_str().filter(|s| s.len() <= 40).unwrap_or("").to_string();
    let step = c["time_interval"].as_u64().filter(|n| (1..=1440).contains(n) && 1440 % n == 0).unwrap_or(60) as u32;
    let w = When { time, min: text("min_date"), max: text("max_date"), zone: time.then(|| text("location_timezone")).and_then(|z| crate::dates::zone(&z)), step: if c["manual_time_entry"] == true { 0 } else { step } };
    let value = w.resolve(default, &crate::dates::now()).map_or_else(String::new, |t| t.strftime(if time { DATE_TIME } else { DATE }).to_string());
    (Kind::When(w), Entry::Text(value))
}

fn button(e: &Value) -> Kind {
    let b = &e["action_button"];
    let url = b["url"].as_str().filter(|u| callable(u));
    let context = b["context"].as_object().cloned().unwrap_or_default();
    let fits = context.len() <= 50 && context.iter().all(|(k, v)| k.len() <= 128 && v.as_str().is_some_and(|v| v.len() <= 2048));
    url.filter(|_| fits).map_or(Kind::Unsupported, |u| Kind::Button { url: u.to_string(), context })
}

fn field(e: &Value) -> Option<Field> {
    let ty = e["type"].as_str().unwrap_or("");
    let nameless = matches!(ty, "collapsible" | "action_button"); // nothing is sent under their name
    let name = e["name"].as_str().filter(|n| (nameless || !n.is_empty()) && n.len() <= NAME_MAX).or(nameless.then_some(""))?.to_string();
    let sub = e["subtype"].as_str().unwrap_or("");
    let cap = if ty == "textarea" { 3000 } else { 150 };
    let max = e["max_length"].as_u64().filter(|&n| n > 0).map_or(cap, |n| (n as usize).min(cap));
    let default = e["default"].as_str().filter(|d| d.len() <= 4 * OPTION_VALUE_MAX).unwrap_or("");
    let none = || Entry::Chosen(vec![]);
    let (kind, value) = match ty {
        "text" | "textarea" => {
            let area = ty == "textarea";
            let text: String = crate::text::clean_name(default).chars().filter(|&c| !c.is_control() || (area && c == '\n')).take(max).collect();
            (Kind::Text { area, number: sub == "number", password: sub == "password" }, Entry::Text(text))
        }
        "bool" => (Kind::Bool, Entry::Bool(default == "true")),
        "select" => chooser(e, default),
        "radio" => {
            let o = options(&e["options"]);
            let chosen = o.iter().filter(|(_, v)| v == default).take(1).map(|(_, v)| v.clone()).collect();
            (Kind::Radio(o), Entry::Chosen(chosen))
        }
        "checkbox_group" => {
            let o = options(&e["options"]);
            let chosen = listed(default, &o);
            (Kind::Group(o), Entry::Chosen(chosen))
        }
        "checkbox_matrix" => grid(e, default).unwrap_or((Kind::Unsupported, none())),
        "date" | "datetime" => when(e, default, ty == "datetime"),
        // files the integration names as the default are not sent back: only what is chosen here is
        "file" => (Kind::File { multi: e["allow_multiple"].as_bool() == Some(true) }, none()),
        "collapsible" => (Kind::Section { open: e["collapsible_config"]["collapsed"] != true, until: 0 }, none()),
        "action_button" => (button(e), none()),
        _ => (Kind::Unsupported, none()),
    };
    let label = shown(&e["display_name"], 60);
    let known = match (&kind, &value) {
        (Kind::Select { source: Source::Dynamic(_), .. }, Entry::Chosen(c)) => c.iter().map(|v| (clean_to(v, 60), v.clone())).collect(),
        _ => vec![],
    };
    Some(Field {
        label: if label.is_empty() { clean_to(&name, 60) } else { label },
        name,
        help: shown(&e["help_text"], 300),
        hint: shown(&e["placeholder"], 150),
        optional: e["optional"].as_bool() == Some(true),
        min: e["min_length"].as_u64().map_or(0, |n| (n as usize).min(max)),
        max,
        refresh: e["refresh"].as_bool() == Some(true),
        kind,
        value,
        known,
    })
}

/// How many choices of a field are drawn.
fn drawn(k: &Kind) -> usize {
    match k {
        Kind::Radio(o) | Kind::Group(o) | Kind::Select { source: Source::Options(o), .. } => o.len(),
        Kind::Grid { rows, columns, .. } => rows.len() * columns.len(),
        _ => 0,
    }
}

impl Form {
    /// Add the fields of `list`, and after a section what is in it. An error says why the form cannot be used and ends the reading.
    fn read(&mut self, list: &Value, depth: usize, choices: &mut usize) -> Result<(), &'static str> {
        for e in list.as_array().into_iter().flatten() {
            if self.fields.len() >= FIELDS_MAX {
                return Err("This form has too many fields for this app.");
            }
            if e["type"] == "preview" {
                continue; // display only: nothing to send
            }
            let f = field(e).filter(|f| f.name.is_empty() || !self.fields.iter().any(|y| y.name == f.name)).ok_or("This form has a field this app cannot read.")?;
            *choices += drawn(&f.kind);
            if *choices > OPTIONS_TOTAL {
                return Err("This form has too many choices for this app.");
            }
            if f.kind == Kind::Unsupported && !f.optional && e["type"] != "action_button" {
                self.blocked = Some("This form needs a kind of field this app does not support. Use the web app for it.");
            }
            let at = self.fields.len();
            let section = matches!(f.kind, Kind::Section { .. });
            self.fields.push(f);
            if section {
                if depth >= DEPTH_MAX {
                    return Err("This form has too many sections inside sections.");
                }
                self.read(&e["collapsible_config"]["elements"], depth + 1, choices)?;
                let end = self.fields.len();
                if let Kind::Section { until, .. } = &mut self.fields[at].kind {
                    *until = end;
                }
            }
        }
        Ok(())
    }
}

/// The `dialog` object of an event, or of a submit answer that continues with another step.
pub fn form(d: &Value) -> Form {
    let mut f = Form {
        title: shown(&d["title"], 80),
        intro: commands::notice_text(&d["introduction_text"].as_str().unwrap_or("").chars().take(4000).collect::<String>()).unwrap_or_default(),
        submit_label: shown(&d["submit_label"], 30),
        notify_cancel: d["notify_on_cancel"].as_bool() == Some(true),
        source_url: echoed(&d["source_url"], URL_MAX).unwrap_or_default(),
        refresh_on_return: d["refresh_on_return"].as_bool() == Some(true),
        ..Default::default()
    };
    if f.title.is_empty() {
        f.title = "Form".into();
    }
    if f.submit_label.is_empty() {
        f.submit_label = "Submit".into();
    }
    if let Err(why) = f.read(&d["elements"], 0, &mut 0) {
        f.blocked = Some(why);
        // a section that was not read to its end holds what is there
        let end = f.fields.len();
        f.fields.iter_mut().for_each(|x| if let Kind::Section { until: until @ 0, .. } = &mut x.kind { *until = end });
    }
    match (echoed(&d["callback_id"], URL_MAX), echoed(&d["state"], STATE_MAX)) {
        (Some(c), Some(s)) => (f.callback_id, f.state) = (c, s),
        _ => f.blocked = Some("This form is too large to send back."),
    }
    f
}

impl When {
    /// The zone of the field; `now` is in this computer's.
    fn tz<'a>(&'a self, now: &'a ZonedDateTime) -> &'a TimeZone {
        self.zone.as_ref().unwrap_or(now.time_zone())
    }

    /// The moment a clock in the field's zone shows `t`: the earlier one when it happens twice, None in the hour that a change to summer
    /// time skips (jiff would move it).
    fn moment(&self, t: DateTime, now: &ZonedDateTime) -> Option<Timestamp> {
        let t = self.tz(now).to_ambiguous_timestamp(t);
        if matches!(t.offset(), AmbiguousOffset::Gap { .. }) { None } else { t.earlier().ok() }
    }

    /// What an integration's date means on a clock in the field's zone: `today`, `tomorrow`, `yesterday`, a distance (`+3d`, `-1w`, `+2m`
    /// from the start of the day; `+4H`, `+30M`, `+90S` from now), or a date with or without a time.
    fn resolve(&self, s: &str, now: &ZonedDateTime) -> Option<DateTime> {
        let (tz, now) = (self.tz(now), now.timestamp());
        let start = |d: Date| d.to_datetime(Time::midnight());
        let from_day = |by: Span| tz.to_datetime(now).date().checked_add(by).ok().map(start);
        let from_now = |by: Span| now.checked_add(by).ok().map(|t| tz.to_datetime(t));
        match s {
            "today" => return from_day(Span::new()),
            "tomorrow" => return from_day(Span::new().days(1)),
            "yesterday" => return from_day(Span::new().days(-1)),
            _ => {}
        }
        if let Some(rest) = s.strip_prefix(['+', '-']) {
            let (n, unit) = rest.split_at_checked(rest.len().checked_sub(1)?)?;
            let n: i64 = n.parse().ok().filter(|_| (1..=3).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))?;
            let n = if s.starts_with('-') { -n } else { n };
            return match unit {
                "d" => from_day(Span::new().days(n)),
                "w" => from_day(Span::new().weeks(n)),
                "m" => from_day(Span::new().months(n)),
                "H" => from_now(Span::new().hours(n)),
                "M" => from_now(Span::new().minutes(n)),
                "S" => from_now(Span::new().seconds(n)),
                _ => None,
            };
        }
        let sane = |t: DateTime| (1..=9999).contains(&t.year()).then_some(t);
        let day = |s: &str| Date::strptime(DATE, s).ok().map(start);
        if let Ok(t) = s.parse::<Timestamp>() {
            // a date field takes the day as it is written, whatever the zone
            return if self.time { Some(tz.to_datetime(t)) } else { day(s.get(..10)?) }.and_then(sane);
        }
        ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M"].iter().find_map(|f| DateTime::strptime(f, s).ok()).or_else(|| day(s)).and_then(sane)
    }

    /// What goes back for the text typed, or what is wrong with it.
    fn read(&self, typed: &str, now: &ZonedDateTime) -> Result<String, String> {
        let typed = typed.trim();
        let start = |d: Date| d.to_datetime(Time::midnight());
        let t = if self.time { DateTime::strptime(DATE_TIME, typed).ok() } else { Date::strptime(DATE, typed).ok().map(start) };
        let Some(t) = t.filter(|t| (1..=9999).contains(&t.year())) else {
            return Err(if self.time { "Enter a date and time like 2026-12-31 14:30." } else { "Enter a date like 2026-12-31." }.into());
        };
        if self.step > 0 && self.time && !(t.hour() as u32 * 60 + t.minute() as u32).is_multiple_of(self.step) {
            return Err(format!("Choose a time in steps of {} minutes, counted from midnight.", self.step));
        }
        let say = |t: DateTime| t.strftime(if self.time { DATE_TIME } else { DATE }).to_string();
        let day = |t: DateTime| if self.time { t } else { start(t.date()) };
        if let Some(m) = self.resolve(&self.min, now).filter(|m| t < day(*m)) {
            return Err(format!("Not before {}.", say(m)));
        }
        if let Some(m) = self.resolve(&self.max, now).filter(|m| t > *m) {
            return Err(format!("Not after {}.", say(m)));
        }
        if !self.time {
            return Ok(say(t));
        }
        self.moment(t, now).map(|t| t.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()).ok_or_else(|| "The clocks change then: that time does not exist on that day.".into())
    }

    /// How to write it, and in which zone a time is meant.
    pub fn how(&self) -> String {
        match (self.time, &self.zone) {
            (false, _) => "YYYY-MM-DD".into(),
            (true, None) => format!("YYYY-MM-DD HH:MM, {}", crate::dates::whose()),
            (true, Some(z)) => format!("YYYY-MM-DD HH:MM, the time in {}", z.iana_name().unwrap_or("UTC")),
        }
    }
}

impl Field {
    pub fn password(&self) -> bool {
        matches!(self.kind, Kind::Text { password: true, .. })
    }

    /// Not half typed: a date that is empty or complete, and anything else.
    pub fn settled(&self) -> bool {
        !matches!((&self.kind, &self.value), (Kind::When(w), Entry::Text(t)) if !t.trim().is_empty() && w.read(t, &crate::dates::now()).is_err())
    }

    /// Nothing entered.
    fn blank(&self) -> bool {
        match &self.value {
            Entry::Text(t) => t.is_empty(),
            Entry::Bool(b) => !b,
            Entry::Chosen(c) => c.is_empty(),
        }
    }

    /// What is sent for the field, `Ok(None)` for nothing, or what is wrong with it.
    fn sent(&self) -> Result<Option<Value>, String> {
        let required = "This field is required.";
        let empty = |v: Option<Value>| if self.optional { Ok(v) } else { Err(required.to_string()) };
        Ok(Some(match (&self.kind, &self.value) {
            (Kind::Text { .. } | Kind::When(_), Entry::Text(t)) if t.trim().is_empty() => return empty(None),
            (Kind::Text { number, .. }, Entry::Text(t)) => {
                let n = t.chars().count();
                if n < self.min || n > self.max {
                    return Err(format!("Enter {} to {} characters.", self.min, self.max));
                }
                if !number {
                    json!(t)
                } else {
                    let t = t.trim();
                    t.parse::<i64>().map(Value::from).ok().or_else(|| t.parse::<f64>().ok().and_then(serde_json::Number::from_f64).map(Value::Number)).ok_or("Enter a number.")?
                }
            }
            (Kind::When(w), Entry::Text(t)) => json!(w.read(t, &crate::dates::now())?),
            (Kind::Bool, Entry::Bool(b)) => json!(b),
            (Kind::Group(_) | Kind::Grid { .. }, Entry::Chosen(c)) if c.is_empty() => return empty(Some(json!([]))),
            (_, Entry::Chosen(c)) if c.is_empty() => return if matches!(self.kind, Kind::Select { .. } | Kind::Radio(_) | Kind::File { .. }) { empty(None) } else { Ok(None) },
            (Kind::Group(_) | Kind::Select { multi: true, .. }, Entry::Chosen(c)) => json!(c),
            (Kind::Grid { rows, columns, .. }, Entry::Chosen(c)) => rows
                .iter()
                .filter_map(|(_, r)| {
                    let on: Vec<&str> = columns.iter().map(|(_, k)| k.as_str()).filter(|k| c.iter().any(|x| x.split_once(':') == Some((r, k)))).collect();
                    (!on.is_empty()).then(|| json!(format!("{r}:{}", on.join(","))))
                })
                .collect(),
            (Kind::File { .. }, Entry::Chosen(c)) => json!(c.join(",")),
            (Kind::Select { .. } | Kind::Radio(_), Entry::Chosen(c)) => json!(c.first()),
            _ => return Ok(None),
        }))
    }
}

/// The `submission` object, or what is wrong per field name.
pub fn submission(fields: &[Field]) -> Result<Map<String, Value>, HashMap<String, String>> {
    let (mut out, mut bad) = (Map::new(), HashMap::new());
    for f in fields {
        match f.sent() {
            Ok(Some(v)) => drop(out.insert(f.name.clone(), v)),
            Ok(None) => {}
            Err(e) => drop(bad.insert(f.name.clone(), e)),
        }
    }
    if bad.is_empty() { Ok(out) } else { Err(bad) }
}

/// What is entered so far, for a refresh or a search of the integration: without files and what is missing or wrong, and never a password.
pub fn so_far(fields: &[Field]) -> Map<String, Value> {
    fields.iter().filter(|f| !f.password() && !matches!(f.kind, Kind::File { .. })).filter_map(|f| Some((f.name.clone(), f.sent().ok()??))).collect()
}

/// Fill in the form an integration answered a refresh with. Its values count, except where they would lose something: what was entered since it
/// was asked (`asked`: the values then), passwords, which it was never told, files, and a field that it left empty stay as they are.
pub fn refreshed(old: &[Field], asked: &[Entry], new: &mut Form) {
    for (f, asked) in old.iter().zip(asked) {
        let same = new.fields.iter_mut().find(|n| !n.name.is_empty() && n.name == f.name && n.kind == f.kind);
        if let Some(n) = same.filter(|n| f.value != *asked || f.password() || matches!(f.kind, Kind::File { .. }) || n.blank()) {
            (n.value, n.known) = (f.value.clone(), f.known.clone());
        }
    }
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
        Answer::Done // "navigate" too: it carries no address, the web app also only closes the form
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
        assert!(dialog(json!((0..=FIELDS_MAX).map(|i| json!({"name": format!("f{i}"), "type": "bool"})).collect::<Vec<_>>())).blocked.is_some());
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
        for bad in [
            json!({"name": "d", "type": "hologram"}),
            json!({"name": "d", "type": "select", "data_source": "dynamic", "data_source_url": "file:///etc/passwd"}),
            json!({"name": "d", "type": "checkbox_matrix"}),
        ] {
            let mut optional = bad.clone();
            optional["optional"] = json!(true);
            assert!(dialog(json!([bad])).blocked.is_some(), "{bad}");
            let f = dialog(json!([optional, {"name": "p", "type": "preview"}]));
            assert!(f.blocked.is_none() && f.fields.len() == 1);
            assert_eq!(submission(&f.fields), Ok(Map::new()));
        }
        let f = dialog(json!([{"type": "action_button", "display_name": "Go", "action_button": {"url": "javascript:x"}}]));
        assert!(f.blocked.is_none() && f.fields[0].kind == Kind::Unsupported, "nothing is lost without the button");
    }

    #[test]
    fn only_addresses_the_server_would_call_are_taken() {
        for (url, ok) in [
            ("/plugins/p/x", true), ("https://a.example/x", true), ("http://a.example", true),
            ("/plugins/../api/v4/users", false), ("/plugins/p//x", false), ("/api/v4/users", false), ("javascript:alert(1)", false), ("file:///etc", false), ("", false),
        ] {
            assert_eq!(callable(url), ok, "{url}");
        }
        assert!(!callable(&format!("https://a.example/{}", "x".repeat(URL_MAX))));
    }

    #[test]
    fn sections_keep_their_fields_and_their_depth_is_bounded() {
        let nest = |n: usize| (0..n).fold(json!({"name": "in", "type": "bool"}), |e, i| json!({"name": format!("s{i}"), "type": "collapsible", "collapsible_config": {"elements": [e, {"name": format!("b{i}"), "type": "bool"}]}}));
        let f = dialog(json!([nest(2), {"name": "after", "type": "bool"}]));
        assert_eq!(f.fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["s1", "s0", "in", "b0", "b1", "after"]);
        assert_eq!([0, 1].map(|i| if let Kind::Section { until, .. } = f.fields[i].kind { until } else { 0 }), [5, 4]);
        assert_eq!(submission(&f.fields).unwrap().len(), 4, "a section sends nothing itself");
        assert!(dialog(json!([nest(DEPTH_MAX)])).blocked.is_none());
        let deep = dialog(json!([nest(50)]));
        assert!(deep.blocked.is_some() && deep.fields.iter().all(|f| !matches!(f.kind, Kind::Section { until, .. } if until != deep.fields.len())));
        let wide: Vec<Value> = (0..300).map(|i| json!({"name": format!("w{i}"), "type": "bool"})).collect();
        assert!(dialog(json!([{"name": "s", "type": "collapsible", "collapsible_config": {"elements": wide}}])).blocked.is_some(), "nested fields count");
    }

    #[test]
    fn groups_and_grids_go_back_in_the_server_s_form() {
        let o = json!([{"text": "A", "value": "a"}, {"text": "B", "value": "b"}]);
        let mut f = dialog(json!([
            {"name": "g", "type": "checkbox_group", "options": o, "default": "b, a,zz,a"},
            {"name": "m", "type": "checkbox_matrix", "matrix_config": {"rows": o, "columns": o}, "default": "b:b,a;a:a;zz:a;a:zz"},
            {"name": "s", "type": "checkbox_matrix", "matrix_config": {"rows": o, "columns": o, "row_selection": "single"}, "default": "a:a,b"},
        ]));
        assert_eq!(Value::Object(submission(&f.fields).unwrap()), json!({"g": ["b", "a"], "m": ["a:a", "b:a,b"], "s": ["a:a"]}));
        f.fields.iter_mut().for_each(|f| f.value = Entry::Chosen(vec![]));
        assert_eq!(submission(&f.fields).unwrap_err().len(), 3);
        f.fields.iter_mut().for_each(|f| f.optional = true);
        assert_eq!(Value::Object(submission(&f.fields).unwrap()), json!({"g": [], "m": [], "s": []}));
        let odd = json!([{"text": "A", "value": "a:b"}]);
        assert!(dialog(json!([{"name": "m", "type": "checkbox_matrix", "matrix_config": {"rows": odd, "columns": o}}])).blocked.is_some());
        let rows: Vec<Value> = (0..=ROWS_MAX).map(|i| json!({"text": "r", "value": format!("{i}")})).collect();
        assert!(dialog(json!([{"name": "m", "type": "checkbox_matrix", "matrix_config": {"rows": rows, "columns": o}}])).blocked.is_some());
    }

    fn a_when(time: bool, config: Value) -> When {
        let (Kind::When(w), _) = when(&json!({"datetime_config": config}), "", time) else { panic!() };
        w
    }

    fn at(utc: &str, zone: &str) -> ZonedDateTime {
        utc.parse::<Timestamp>().unwrap().to_zoned_datetime(crate::dates::zone(zone).unwrap())
    }

    #[test]
    fn an_integration_s_dates_are_worked_out() {
        let now = &at("2026-01-31T10:20:30Z", "UTC");
        let w = a_when(true, json!({"location_timezone": "Asia/Tokyo"})); // 19:20 there
        for (given, want) in [
            ("today", "2026-01-31 00:00"), ("tomorrow", "2026-02-01 00:00"), ("yesterday", "2026-01-30 00:00"), ("+1d", "2026-02-01 00:00"), ("-1w", "2026-01-24 00:00"),
            ("+1m", "2026-02-28 00:00"), ("+2H", "2026-01-31 21:20"), ("-20M", "2026-01-31 19:00"), ("+30S", "2026-01-31 19:21"),
            ("2026-03-01T12:00:00Z", "2026-03-01 21:00"), ("2026-03-01T12:00", "2026-03-01 12:00"), ("2026-03-01", "2026-03-01 00:00"),
        ] {
            assert_eq!(w.resolve(given, now).unwrap().strftime(DATE_TIME).to_string(), want, "{given}");
        }
        for junk in ["", "+", "-", "+d", "+1000d", "+-1d", "+1x", "+é", "é", "next week", "2026-13-01", "99999-01-01"] {
            assert_eq!(w.resolve(junk, now), None, "{junk}");
        }
        // a date field takes the day as written, and "today" is this computer's
        let (day, late) = (a_when(false, json!({})), at("2026-01-31T23:30:00Z", "Asia/Tokyo"));
        for (given, want) in [("2026-03-01T23:30:00-05:00", "2026-03-01"), ("2026-03-01T00:30:00Z", "2026-03-01"), ("today", "2026-02-01")] {
            assert_eq!(day.resolve(given, &late).unwrap().strftime(DATE).to_string(), want, "{given}");
        }
    }

    #[test]
    fn a_typed_date_is_checked_and_sent_in_utc() {
        let now = &at("2026-01-10T10:00:00Z", "UTC");
        let day = a_when(false, json!({"min_date": "today", "max_date": "+1w"}));
        assert_eq!(day.read(" 2026-01-17 ", now), Ok("2026-01-17".into()));
        for bad in ["2026-01-01", "2026-01-19", "2026-02-30", "17.1.2026", "today", "2026-01-17 10:00"] {
            assert!(day.read(bad, now).is_err(), "{bad}");
        }
        let time = a_when(true, json!({"location_timezone": "Europe/Berlin", "time_interval": 30}));
        assert_eq!(time.read("2026-07-01 14:30", now), Ok("2026-07-01T12:30:00Z".into()));
        assert!(time.read("2026-07-01 14:10", now).unwrap_err().contains("30 minutes"));
        // clocks change: in the zone of the field, and in this computer's when it names none
        for (field, now) in [(json!({"location_timezone": "Europe/Berlin", "time_interval": 30}), now), (json!({"time_interval": 30}), &at("2026-01-10T10:00:00Z", "Europe/Berlin"))] {
            let time = a_when(true, field);
            for skipped in ["2026-03-29 02:00", "2026-03-29 02:30"] {
                assert!(time.read(skipped, now).unwrap_err().contains("does not exist"), "{skipped}");
            }
            for (typed, sent) in [("2026-03-29 01:30", "2026-03-29T00:30:00Z"), ("2026-03-29 03:00", "2026-03-29T01:00:00Z"), ("2026-10-25 02:30", "2026-10-25T00:30:00Z"), ("2026-10-25 03:00", "2026-10-25T02:00:00Z")] {
                assert_eq!(time.read(typed, now).as_deref(), Ok(sent), "{typed}: the earlier one of two");
            }
        }
        assert_eq!(time.how(), "YYYY-MM-DD HH:MM, the time in Europe/Berlin");
        assert!(a_when(true, json!({"location_timezone": "Europe/Berlin", "manual_time_entry": true})).read("2026-07-01 14:11", now).is_ok());
        assert_eq!((a_when(true, json!({"time_interval": 7})).step, a_when(true, json!({"location_timezone": "Mars/Base"})).zone), (60, None));
        let mut f = dialog(json!([{"name": "d", "type": "date"}])).fields.remove(0);
        assert!(f.settled() && f.sent().is_err(), "required");
        f.value = Entry::Text("2026-0".into());
        assert!(!f.settled() && so_far(&[f]).is_empty());
    }

    #[test]
    fn a_default_text_is_what_it_looks_like() {
        for ty in ["text", "textarea"] {
            let f = dialog(json!([{"name": "t", "type": ty, "default": "a\u{202E}b\u{200B}c\u{200E}d"}]));
            assert_eq!(submission(&f.fields).unwrap()["t"], "abcd", "{ty}");
        }
    }

    #[test]
    fn files_chosen_go_only_with_submit() {
        let mut f = dialog(json!([{"name": "f", "type": "file"}, {"name": "t", "type": "text", "default": "x"}]));
        f.fields[0].value = Entry::Chosen(vec!["id".into()]);
        assert_eq!(Value::Object(so_far(&f.fields)), json!({"t": "x"}));
        assert_eq!(submission(&f.fields).unwrap()["f"], "id");
    }

    #[test]
    fn files_named_by_the_integration_are_not_sent_back() {
        let f = dialog(json!([{"name": "f", "type": "file", "default": "someoneelsesfile0000000000", "optional": true}]));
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
    fn a_submit_answer_is_errors_a_next_step_or_done() {
        assert_eq!(answer(&json!({})), Answer::Done);
        assert_eq!(answer(&json!({"type": "navigate"})), Answer::Done);
        assert!(matches!(answer(&json!({"errors": {"a": "bad"}})), Answer::Errors(e, m) if e.is_empty() && m["a"] == "bad"));
        assert!(matches!(answer(&json!({"type": "form", "form": {"title": "Two"}})), Answer::Next(f) if f.title == "Two"));
    }
}
