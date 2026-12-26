// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The OAuth 2.0 Applications page (spec 060, bead mtl-b37.18): the apps that may ask for access to accounts on this server.
//! The server sends every app's client secret with every read. It is dropped at once: the page shows a secret only right after the server
//! made it. Names, descriptions and addresses are hostile: cleaned, capped, drawn as plain text, never opened or loaded.
//! Endpoints, bodies and limits were read in the server source (`api4/oauth.go`, `app/oauth.go`, `model/oauth.go`).
use super::actions::Secret;
use super::confirm::Confirm;
use super::crud::{self, Page};
use super::list::{self, Item, Line, PER_PAGE, cl, col, dash, friendly, ms, table, yes_no};
use crate::api::{Client, may_have_happened, safe_id};
use crate::settings::pal;
use eframe::egui::{self, RichText};
use serde_json::{Value, json};

const FORBIDDEN: &str = "The server refused: managing OAuth apps needs the \"manage OAuth\" permission (and, for other people's apps, the system-wide one).";
const OFF: &str = "The OAuth 2.0 service provider is turned off on this server, so there are no apps to manage. An administrator can turn it on under Integration Management.";
const STALE: &str = "This app changed on the server after you opened it. Nothing was changed: open it again and retry.";
/// The server's longest list of callback URLs, as it counts it (`[a b c]`).
const CALLBACKS_MAX: usize = 1024;
/// Most callback URLs changed in one go: the confirmation lists every one.
const CALLBACKS_LISTED: usize = 50;
/// (server name, label, the server's longest, rows). The order is that of `Values::text`.
const FIELDS: [(&str, &str, usize, usize); 5] = [
    ("name", "Name", 64, 1),
    ("description", "Description", 512, 1),
    ("homepage", "Homepage (http or https)", 256, 1),
    ("callback_urls", "Callback URLs, one per line", CALLBACKS_MAX, 3),
    ("icon_url", "Icon URL (optional)", 512, 1),
];
const NAME: usize = 0;
const HOMEPAGE: usize = 2;
const CALLBACKS: usize = 3;
const ICON: usize = 4;

#[derive(Clone, Default, PartialEq)]
struct Values {
    text: [String; 5],
    trusted: bool,
    /// A client that cannot keep a secret: it gets none. Only chosen when the app is made.
    public: bool,
}

#[derive(Clone)]
pub struct Row {
    /// The client id.
    id: String,
    values: Values,
    /// It registered itself: its homepage may be empty and its callbacks may use other schemes than http.
    dynamic: bool,
    /// `update_at` as shown: a change is refused when the server's differs.
    stamp: i64,
}

impl Item for Row {
    fn id(&self) -> &str {
        &self.id
    }
}

impl Row {
    fn name(&self) -> &str {
        if self.values.text[NAME].is_empty() { "(no name)" } else { &self.values.text[NAME] }
    }
}

fn row(v: &Value) -> Option<Row> {
    let id = safe_id(v["id"].as_str()?).ok()?.to_string();
    let text = FIELDS.map(|(key, _, max, _)| match &v[key] {
        Value::Array(urls) => {
            // no more in all than a real server allows: it is laid out every frame
            let mut room = CALLBACKS_MAX;
            let fits = |u: &String| room.checked_sub(u.len() + 1).map(|left| room = left).is_some();
            urls.iter().map(|u| cl(u, max)).filter(|u| !u.is_empty()).take_while(fits).collect::<Vec<_>>().join("\n")
        }
        one => cl(one, max),
    });
    // only whether there is a secret is kept
    let values = Values { text, trusted: v["is_trusted"] == json!(true), public: v["client_secret"].as_str().unwrap_or("").is_empty() };
    Some(Row { id, values, dynamic: v["is_dynamically_registered"] == json!(true), stamp: ms(&v["update_at"]) })
}

type Changes = Vec<(&'static str, Value)>;

pub enum Write {
    Create(Changes),
    /// Changed fields only.
    Update { id: String, stamp: i64, values: Changes },
    Regenerate { id: String, stamp: i64 },
    Delete { id: String, stamp: i64 },
}

pub type Req = crud::Req<Write>;
pub type Ans = crud::Ans<Row>;

/// A failure in words, keeping the server's reason for a refusal.
pub(super) fn explain(e: &str) -> String {
    if crate::api::status(e) == Some(501) {
        OFF.into()
    } else if crate::api::status(e) == Some(403) {
        format!("{FORBIDDEN} ({})", cl(&json!(e), 200))
    } else {
        friendly(e, FORBIDDEN)
    }
}

/// The app as it is now, refused if it is not the one that was shown.
fn unchanged(now: &Value, id: &str, stamp: i64) -> Result<(), String> {
    if now["id"].as_str() == Some(id) && ms(&now["update_at"]) == stamp { Ok(()) } else { Err(STALE.into()) }
}

/// The server replaces the whole app, so what is not changed goes back as it was read. The secret is left out: the server keeps its own.
fn update_body(mut now: Value, values: Changes) -> Value {
    if let Some(o) = now.as_object_mut() {
        o.remove("client_secret");
        o.extend(values.into_iter().map(|(k, v)| (k.to_string(), v)));
    }
    now
}

fn new_secret(answer: &Value) -> Option<Secret> {
    answer["client_secret"].as_str().filter(|s| safe_id(s).is_ok()).map(|s| Secret(s.to_string()))
}

/// Each change is sent at most once.
/// shortcut: a change someone else makes between the read and the write is overwritten (the server has no conditional write).
fn write(c: &Client, w: Write) -> Result<Ans, String> {
    let fresh = |id: &str, stamp: i64| -> Result<(String, Value), String> {
        let path = format!("/oauth/apps/{}", safe_id(id).map_err(|e| e.to_string())?);
        let now = c.get_value(&path).map_err(|e| e.to_string())?;
        unchanged(&now, id, stamp)?;
        Ok((path, now))
    };
    let wants_secret = match &w {
        Write::Create(values) => !values.iter().any(|v| v.0 == "is_public"),
        w => matches!(w, Write::Regenerate { .. }),
    };
    let (method, path, body, done) = match w {
        Write::Create(values) => ("POST", "/oauth/apps".to_string(), Some(update_body(json!({}), values)), "Created."),
        Write::Update { id, stamp, values } => {
            let (path, now) = fresh(&id, stamp)?;
            ("PUT", path, Some(update_body(now, values)), "Saved.")
        }
        Write::Regenerate { id, stamp } => ("POST", format!("{}/regen_secret", fresh(&id, stamp)?.0), None, "Secret regenerated. The old one no longer works."),
        Write::Delete { id, stamp } => ("DELETE", fresh(&id, stamp)?.0, None, "Deleted."),
    };
    let answer = match c.raw(method, &path, body) {
        Ok(v) => v,
        Err(e) if may_have_happened(e.as_ref()) => return Ok(Ans::Unsure(e.to_string())),
        Err(e) => return Err(e.to_string()),
    };
    // PUT also answers with the secret, but only a new one is shown
    let secret = if method == "POST" { new_secret(&answer) } else { None };
    let row = row(&answer).map(Box::new);
    if (method != "DELETE" && row.is_none()) || (wants_secret && secret.is_none()) {
        let hint = if wants_secret { "; no secret came with it, so regenerate the app's secret" } else { "" };
        return Ok(Ans::Unsure(format!("its answer could not be read{hint}")));
    }
    Ok(Ans::Wrote { done, row, secret })
}

fn list_ans(v: &Value) -> Ans {
    let (rows, more) = list::page_of(v, "", 0, PER_PAGE, row);
    Ans::List { rows, more }
}

/// Runs on a worker thread.
pub fn fetch(c: &Client, req: Req) -> Result<Ans, String> {
    let get = |path: &str| c.get_value(path).map_err(|e| e.to_string());
    match req {
        Req::List(q) => Ok(list_ans(&get(&format!("/oauth/apps?page={}&per_page={PER_PAGE}", q.page))?)),
        Req::Detail(id) => {
            let id = safe_id(&id).map_err(|e| e.to_string())?;
            row(&get(&format!("/oauth/apps/{id}"))?).map(|r| Ans::Detail(Box::new(r))).ok_or_else(|| "the server sent an app without a valid id".into())
        }
        Req::Write(w) => write(c, *w),
    }
}

/// Fixture answers for the screenshot harness (demo mode sends nothing).
pub fn demo_answer(req: &Req) -> Result<Ans, String> {
    let sample = json!({"id": "oauthdemo1", "name": "Build dashboard", "description": "Shows build results", "homepage": "https://ci.example.com",
        "callback_urls": ["https://ci.example.com/oauth/callback"], "client_secret": "demosecret", "update_at": 1});
    match req {
        Req::List(_) => Ok(list_ans(&json!([sample]))),
        Req::Detail(_) => row(&sample).map(|r| Ans::Detail(Box::new(r))).ok_or_else(|| "bad id".into()),
        Req::Write(_) => Err("Demo mode: nothing was sent.".into()),
    }
}

/// The open create or edit form.
#[derive(Default)]
struct Form {
    /// (id, `update_at`) when editing.
    edit: Option<(String, i64)>,
    dynamic: bool,
    was: Values,
    now: Values,
}

fn urls(text: &str) -> Vec<&str> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).collect()
}

/// As far as it is checked here; the server parses it.
fn http(url: &str) -> bool {
    url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).is_some_and(|rest| !rest.is_empty()) && !url.contains(char::is_whitespace)
}

impl Form {
    fn edit(r: &Row) -> Form {
        Form { edit: Some((r.id.clone(), r.stamp)), dynamic: r.dynamic, was: r.values.clone(), now: r.values.clone() }
    }

    /// The entry it is about (empty: a new one).
    fn id(&self) -> &str {
        self.edit.as_ref().map_or("", |e| &e.0)
    }

    /// What would be sent: only what differs (from nothing, for a new app).
    fn changes(&self) -> Changes {
        let text = FIELDS.iter().zip(self.now.text.iter().zip(&self.was.text)).filter(|(_, (now, was))| now.trim() != was.trim());
        let mut out: Changes = text.map(|((key, ..), (now, _))| (*key, if *key == "callback_urls" { json!(urls(now)) } else { json!(now.trim()) })).collect();
        out.extend((self.now.trusted != self.was.trusted).then(|| ("is_trusted", json!(self.now.trusted))));
        out.extend((self.edit.is_none() && self.now.public).then_some(("is_public", json!(true))));
        out
    }

    /// It becomes trusted, or it is and its callbacks (where access is sent) change.
    fn trust_risk(&self) -> bool {
        self.now.trusted && (!self.was.trusted || urls(&self.now.text[CALLBACKS]) != urls(&self.was.text[CALLBACKS]))
    }

    /// What the question lists: the changes, and for a trusted app where access goes, also when that stays as it is.
    fn question(&self) -> Vec<String> {
        let mut changes = self.changes();
        if self.trust_risk() && !changes.iter().any(|(key, _)| *key == "callback_urls") {
            changes.push(("callback_urls", json!(urls(&self.now.text[CALLBACKS]))));
        }
        let mut lines = lines(&changes);
        if lines.len() > super::confirm::DETAILS_MAX {
            let more = lines.split_off(super::confirm::DETAILS_MAX - 1).len();
            lines.push(format!("And {more} more lines: open the app to see every callback URL"));
        }
        lines
    }

    /// Why the server would refuse it. It counts bytes, so a name can be too long before its box is full.
    fn problem(&self) -> Option<&'static str> {
        let t = |i: usize| self.now.text[i].trim();
        let callbacks = urls(&self.now.text[CALLBACKS]);
        if t(NAME).is_empty() {
            Some("A name is needed.")
        } else if t(NAME).len() > FIELDS[NAME].2 {
            Some("The name is too long.")
        } else if t(HOMEPAGE).is_empty() && !self.dynamic {
            Some("A homepage is needed.")
        } else if !t(HOMEPAGE).is_empty() && (!http(t(HOMEPAGE)) || t(HOMEPAGE).len() > FIELDS[HOMEPAGE].2) {
            Some("The homepage must be an http or https address of at most 256 bytes.")
        } else if callbacks.is_empty() {
            Some("At least one callback URL is needed.")
        } else if callbacks.iter().map(|u| u.len() + 1).sum::<usize>() + 1 > CALLBACKS_MAX {
            Some("The callback URLs are too long together.")
        } else if callbacks.len() > CALLBACKS_LISTED && callbacks != urls(&self.was.text[CALLBACKS]) {
            Some("At most 50 callback URLs can be changed here.")
        } else if !self.dynamic && !callbacks.iter().all(|u| http(u)) {
            Some("Every callback URL must start with http:// or https://.")
        } else if !t(ICON).is_empty() && (!http(t(ICON)) || t(ICON).len() > FIELDS[ICON].2) {
            Some("The icon URL must be an http or https address of at most 512 bytes.")
        } else {
            None
        }
    }
}

/// The lines of the confirmation: every change, and one line per callback URL (a long line would be cut).
fn lines(changes: &Changes) -> Vec<String> {
    let label = |key: &str| FIELDS.iter().find(|f| f.0 == key).map_or(if key == "is_trusted" { "Trusted" } else { "Public client" }, |f| f.1);
    let shown = |v: &Value| match v {
        Value::Bool(b) => yes_no(Some(*b)).to_string(),
        v => dash(v.as_str().unwrap_or("")).to_string(),
    };
    let line = |(k, v): &(&str, Value)| match v {
        Value::Array(urls) => urls.iter().map(|u| format!("Callback URL: {}", shown(u))).collect(),
        v => vec![format!("{}: {}", label(k), shown(v))],
    };
    changes.iter().flat_map(line).collect()
}

#[derive(Default)]
pub struct State {
    pub(super) page: Page<Row, Write>,
    form: Option<Form>,
}

impl State {
    pub fn reset(&mut self) {
        self.page.reset();
        self.form = None;
    }

    /// The console shows page `id`: leaving this one drops the form and a secret that was seen.
    pub fn shown_page(&mut self, id: &str) {
        if id != "oauth_apps" {
            self.form = None;
            self.page.once.drop_seen();
        }
    }

    /// Something typed in the form.
    pub fn draft(&self) -> bool {
        self.form.as_ref().is_some_and(|f| f.now != f.was)
    }

    /// What leaving the page would lose.
    pub fn drafts(&self) -> bool {
        self.draft() || self.page.once.shown()
    }

    /// Back to the list. False: it was showing.
    pub fn back(&mut self) -> bool {
        self.form.take().is_some() || self.page.back()
    }

    /// An answer from the worker. True when the server refused a change, so that my permissions are read again.
    pub fn apply(&mut self, seq: u64, r: Result<Ans, String>) -> bool {
        let Some(done) = self.page.apply(seq, r, self.form.as_ref().map(Form::id), explain) else { return false };
        if done.close_form {
            self.form = None;
        }
        done.refused
    }
}

/// The page. `is_admin`: only a system administrator may mark an app trusted (the server ignores it from anyone else).
pub fn view(ui: &mut egui::Ui, st: &mut State, server: &str, can_write: bool, is_admin: bool) -> Option<(u64, Req)> {
    ui.heading("OAuth 2.0 Applications");
    st.page.status(ui, can_write);
    st.page.once.show(ui, "client secret");
    if st.form.is_some() {
        form_view(ui, st, server, can_write, is_admin);
        return None;
    }
    if st.page.pager.open.is_some() {
        detail_view(ui, st, server, can_write);
        return None;
    }
    // (not while the list was refused: the server would refuse this too)
    if can_write && st.page.pager.err.is_none() && crate::kit::secondary(ui, "Add app…", st.page.idle() && !st.page.once.held()) {
        st.form = Some(Form::default());
        st.page.quiet();
    }
    let texts = list::Texts { title: "", what: "apps", hint: "" };
    let out = list::list(ui, &mut st.page.pager, &texts, |_, _| false, |p| p.rows.is_empty().then(|| "No OAuth apps (or none you may see).".to_string()), rows_table);
    out.map(|due| st.page.request(due))
}

fn rows_table(ui: &mut egui::Ui, rows: &[Row]) -> Option<usize> {
    let line = |r: &Row| Line { cells: vec![r.name().into(), dash(&r.values.text[HOMEPAGE]).into(), yes_no(Some(r.values.trusted)).into()], dim: false, hover: r.name().into(), label: format!("{}. Opens the app", r.name()) };
    table(ui, "admin_oauth_rows", &[col("Name", 180.0, 1.0, 0), col("Homepage", 180.0, 1.3, 2), col("Trusted", 80.0, 0.2, 1)], rows, line, None)
}

fn detail_view(ui: &mut egui::Ui, st: &mut State, server: &str, can_write: bool) {
    if list::back(ui, &mut st.page.pager, "apps") {
        st.page.quiet();
        return;
    }
    let Some(r) = list::loaded(ui, &st.page.pager.detail) else { return };
    let text = |i: usize| dash(&r.values.text[i]).to_string();
    let kind = if r.values.public { "Public (it has no secret)" } else { "Confidential (it has a secret)" };
    let origin = if r.dynamic { "It registered itself" } else { "Added by a person" };
    list::sheet(ui, "admin_oauth_app", r.name(), None, [
        ("Client ID", r.id.clone()), ("Description", text(1)), ("Homepage", text(HOMEPAGE)), ("Callback URLs", text(CALLBACKS)), ("Icon URL", text(ICON)),
        ("Trusted", yes_no(Some(r.values.trusted)).into()), ("Client type", kind.into()), ("Origin", origin.into()),
    ]);
    if !can_write {
        return;
    }
    let (idle, public) = (st.page.idle(), r.values.public);
    let (mut edit, mut regenerate, mut delete) = (false, false, false);
    ui.add_space(8.0);
    if !public {
        ui.add(egui::Label::new(RichText::new("The client secret is shown only once, when it is made. If it is lost, regenerate it.").color(pal().muted)).wrap());
    }
    ui.horizontal_wrapped(|ui| {
        edit = crate::kit::secondary(ui, "Edit…", idle);
        regenerate = !public && crate::kit::secondary(ui, "Regenerate secret…", idle && !st.page.once.held());
        delete = crate::kit::danger(ui, "Delete…", idle);
    });
    let (id, stamp, name) = (r.id.clone(), r.stamp, r.name().to_string());
    let what = format!("OAuth app {name}");
    let client = vec![format!("Client ID: {id}")];
    if edit {
        st.form = Some(Form::edit(r));
        st.page.quiet();
    } else if regenerate {
        let c = Confirm::new(server, "Regenerate the secret of", &what, "The old secret stops working at once; the app must be given the new one.").button("Regenerate secret").details(client);
        st.page.ask(c, Write::Regenerate { id: id.clone(), stamp }, &id, what);
    } else if delete {
        let c = Confirm::new(server, "Delete", &what, "It is removed for good, with every access people gave it: it can no longer act for anyone.").button("Delete").details(client).typed(&name);
        st.page.ask(c, Write::Delete { id: id.clone(), stamp }, &id, what);
    }
}

fn form_view(ui: &mut egui::Ui, st: &mut State, server: &str, can_write: bool, is_admin: bool) {
    let idle = st.page.idle();
    let Some(form) = &mut st.form else { return };
    ui.set_max_width(ui.available_width().min(list::FORM_W));
    // not while it is being saved: what is typed then would be dropped with the form
    ui.add_enabled_ui(idle, |ui| {
        for ((_, label, max, rows), v) in FIELDS.iter().zip(&mut form.now.text) {
            let field = crate::kit::Field::new(label, v).max(*max);
            if *rows > 1 { field.rows(*rows) } else { field }.show(ui);
        }
        if is_admin {
            crate::kit::switch_row(ui, "Trusted", "People are not asked before the app gets access to their account.", &mut form.now.trusted);
        }
        if form.edit.is_none() {
            crate::kit::switch_row(ui, "Public client", "For apps that cannot keep a secret (mobile or browser apps): it gets no secret and must use PKCE. Older servers ignore this.", &mut form.now.public);
        }
    });
    let (problem, changes) = (form.problem(), form.changes());
    if let Some(p) = problem.filter(|_| form.now != form.was) {
        ui.add(egui::Label::new(RichText::new(p).color(pal().warn_text)).wrap());
    }
    let (mut save, mut cancel) = (false, false);
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        save = crate::kit::secondary(ui, if form.edit.is_some() { "Save changes…" } else { "Create app…" }, idle && can_write && problem.is_none() && !changes.is_empty());
        cancel = crate::kit::secondary(ui, "Cancel", true);
    });
    if cancel {
        st.form = None;
    } else if save {
        let name = if form.edit.is_some() { &form.was.text[NAME] } else { &form.now.text[NAME] };
        let what = format!("OAuth app {}", name.trim());
        let (c, w) = match &form.edit {
            Some((id, stamp)) => (Confirm::new(server, "Save changes to", &what, "The fields listed below are changed.").button("Save changes"), (id, *stamp)),
            None => (Confirm::new(server, "Create", &what, "The app can then ask people for access to their account on this server.").button("Create app"), (&String::new(), 0)),
        };
        let mut c = c.details(form.question());
        if form.trust_risk() {
            c = c.risk("Trusted: people are not asked before the app gets access to their account.");
        }
        let id = w.0.clone();
        let w = if id.is_empty() { Write::Create(changes) } else { Write::Update { id: id.clone(), stamp: w.1, values: changes } };
        st.page.ask(c, w, &id, what);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw() -> Value {
        json!({"id": "app1", "creator_id": "u1", "name": "A\u{202e}pp", "description": "d", "homepage": "https://h", "callback_urls": ["https://a/cb", "https://b/cb"], "icon_url": "",
            "client_secret": "SECRETVALUE", "is_trusted": false, "mattermost_app_id": "keepme", "update_at": 7})
    }

    #[test]
    fn a_row_is_cleaned_and_never_holds_the_secret() {
        let r = row(&raw()).unwrap();
        assert_eq!((r.name(), r.values.text[CALLBACKS].as_str(), r.stamp), ("App", "https://a/cb\nhttps://b/cb", 7));
        assert!(!r.values.public && !r.dynamic && r.values.text.iter().all(|t| !t.contains("SECRET")));
        assert!(row(&json!({"id": "a", "client_secret": ""})).unwrap().values.public);
        assert!(row(&json!({"id": "../x"})).is_none() && row(&json!([1])).is_none());
        assert_eq!(row(&json!({"id": "a", "name": 5, "callback_urls": "x"})).unwrap().name(), "(no name)");
        let full: Vec<Value> = (0..PER_PAGE).map(|i| json!({"id": format!("a{i}")})).collect();
        assert!(matches!(list_ans(&json!(full)), Ans::List { more: true, rows } if rows.len() == PER_PAGE));
        assert!(matches!(list_ans(&Value::Null), Ans::List { more: false, .. }));
    }

    #[test]
    fn an_update_keeps_what_it_does_not_change_and_never_sends_the_secret() {
        let mut f = Form::edit(&row(&raw()).unwrap());
        assert!(f.changes().is_empty(), "a cleaned name alone is not a change");
        f.now.text[CALLBACKS] = " https://c/cb \n\n".into();
        f.now.trusted = true;
        f.now.public = true;
        let body = update_body(raw(), f.changes());
        assert_eq!(body["callback_urls"], json!(["https://c/cb"]));
        assert_eq!((&body["is_trusted"], &body["mattermost_app_id"], &body["name"], &body["id"]), (&json!(true), &json!("keepme"), &json!("A\u{202e}pp"), &json!("app1")));
        assert!(body.get("client_secret").is_none() && body.get("is_public").is_none());
        assert!(unchanged(&raw(), "app1", 7).is_ok() && unchanged(&raw(), "app1", 8).is_err() && unchanged(&raw(), "app2", 7).is_err());
    }

    #[test]
    fn a_new_app_sends_what_is_filled() {
        let mut f = Form::default();
        assert!(f.problem().is_some());
        for (i, v) in [(NAME, "App"), (HOMEPAGE, "https://h"), (CALLBACKS, "http://localhost:80/cb")] {
            f.now.text[i] = v.into();
        }
        assert_eq!(f.problem(), None);
        f.now.public = true;
        assert_eq!(update_body(json!({}), f.changes()), json!({"name": "App", "homepage": "https://h", "callback_urls": ["http://localhost:80/cb"], "is_public": true}));
        assert_eq!(lines(&f.changes()), ["Name: App", "Homepage (http or https): https://h", "Callback URL: http://localhost:80/cb", "Public client: Yes"]);
    }

    #[test]
    fn the_form_refuses_what_the_server_would() {
        let good = || Form { now: Values { text: ["n".into(), String::new(), "https://h".into(), "https://c".into(), String::new()], ..Default::default() }, ..Default::default() };
        assert_eq!(good().problem(), None);
        let long = "é".repeat(33); // 66 bytes
        let many = "https://example.com/callback\n".repeat(40);
        for (i, bad) in [(NAME, " "), (NAME, &long), (HOMEPAGE, ""), (HOMEPAGE, "javascript:x"), (HOMEPAGE, "https://"), (CALLBACKS, "\n"), (CALLBACKS, "https://a\ncursor://b"), (CALLBACKS, &many), (ICON, "file:///x")] {
            let mut f = good();
            f.now.text[i] = bad.into();
            assert!(f.problem().is_some(), "{i}: {bad}");
        }
        let mut f = good();
        f.dynamic = true;
        f.now.text[HOMEPAGE].clear();
        f.now.text[CALLBACKS] = "cursor://b".into();
        assert_eq!(f.problem(), None, "an app that registered itself may have these");
    }

    fn write_to(replies: Vec<(u16, &'static str)>, w: Write) -> (Result<Ans, String>, Vec<String>) {
        let (c, asked) = crud::serve(replies);
        let r = write(&c, w);
        let asked = asked.lock().unwrap().clone();
        (r, asked)
    }

    const APP: &str = r#"{"id":"app1","name":"A","client_secret":"SECRETVALUE","mattermost_app_id":"m","update_at":7}"#;

    #[test]
    fn a_new_or_regenerated_secret_is_handed_over_and_an_edit_keeps_quiet_about_it() {
        let (r, asked) = write_to(vec![(201, APP)], Write::Create(vec![("name", json!("A"))]));
        assert!(matches!(r, Ok(Ans::Wrote { row: Some(_), secret: Some(s), .. }) if s.0 == "SECRETVALUE"));
        assert_eq!(asked, [r#"POST /oauth/apps {"name":"A"}"#]);
        let (r, asked) = write_to(vec![(200, APP), (200, APP)], Write::Regenerate { id: "app1".into(), stamp: 7 });
        assert!(matches!(r, Ok(Ans::Wrote { secret: Some(_), .. })));
        assert_eq!(asked, ["GET /oauth/apps/app1", "POST /oauth/apps/app1/regen_secret {}"]);
        let (r, asked) = write_to(vec![(200, APP), (200, APP)], Write::Update { id: "app1".into(), stamp: 7, values: vec![("name", json!("B"))] });
        assert!(matches!(r, Ok(Ans::Wrote { row: Some(_), secret: None, .. })));
        assert!(asked[1].starts_with("PUT /oauth/apps/app1 {") && asked[1].contains(r#""name":"B""#) && asked[1].contains(r#""mattermost_app_id":"m""#) && !asked[1].contains("SECRET"), "{asked:?}");
        let (r, asked) = write_to(vec![(200, APP), (200, r#"{"status":"OK"}"#)], Write::Delete { id: "app1".into(), stamp: 7 });
        assert!(matches!(r, Ok(Ans::Wrote { row: None, secret: None, .. })));
        assert_eq!(asked[1], "DELETE /oauth/apps/app1");
    }

    #[test]
    fn an_answer_without_the_secret_is_not_a_success() {
        let none = r#"{"id":"app1","client_secret":""}"#;
        for lost in ["", "{\"id\":", none] {
            let (r, _) = write_to(vec![(201, lost)], Write::Create(vec![]));
            assert!(matches!(r, Ok(Ans::Unsure(m)) if m.contains("regenerate")), "{lost}");
            let (r, _) = write_to(vec![(200, APP), (200, lost)], Write::Regenerate { id: "app1".into(), stamp: 7 });
            assert!(matches!(r, Ok(Ans::Unsure(_))), "{lost}");
        }
        let (r, _) = write_to(vec![(201, none)], Write::Create(vec![("is_public", json!(true))]));
        assert!(matches!(r, Ok(Ans::Wrote { secret: None, .. })), "a public client has none");
    }

    #[test]
    fn a_changed_app_is_not_written_and_a_gateway_error_is_unsure() {
        let (r, asked) = write_to(vec![(200, APP)], Write::Delete { id: "app1".into(), stamp: 6 });
        assert!(r.is_err_and(|e| e == STALE) && asked.len() == 1);
        let (r, _) = write_to(vec![(200, APP), (502, "")], Write::Delete { id: "app1".into(), stamp: 7 });
        assert!(matches!(r, Ok(Ans::Unsure(_))));
        let (r, _) = write_to(vec![(403, r#"{"message":"no"}"#)], Write::Create(vec![]));
        assert!(r.is_err_and(|e| e.starts_with("403")));
        assert!(write_to(vec![], Write::Delete { id: "../x".into(), stamp: 7 }).0.is_err());
    }

    #[test]
    fn callbacks_are_capped_listed_one_by_one_and_a_trusted_app_warns_when_they_change() {
        let hostile = json!({"id": "a", "callback_urls": vec!["https://example.com/".repeat(20); 512]});
        assert!(row(&hostile).unwrap().values.text[CALLBACKS].len() <= CALLBACKS_MAX);
        let mut f = Form::edit(&row(&raw()).unwrap());
        f.was.trusted = true;
        f.now.trusted = true;
        assert!(!f.trust_risk() && f.question().is_empty());
        f.was.trusted = false; // only that changes: the question still says where access goes
        assert_eq!(f.question()[0], "Trusted: Yes");
        assert!(f.question().len() > 1 && f.question()[1..].iter().all(|l| l.starts_with("Callback URL: ")));
        f.was.trusted = true;
        f.now.text[CALLBACKS] = "https://a/cb\nhttps://evil/cb".into();
        assert!(f.trust_risk());
        assert_eq!(lines(&f.changes()), ["Callback URL: https://a/cb", "Callback URL: https://evil/cb"]);
        f.now.text[CALLBACKS] = "http://a\n".repeat(CALLBACKS_LISTED + 1);
        assert!(f.problem().is_some());
    }

    #[test]
    fn a_new_secret_is_taken_only_in_the_servers_shape() {
        assert_eq!(new_secret(&raw()).unwrap().0, "SECRETVALUE");
        assert!(new_secret(&json!({"client_secret": "a\nb"})).is_none() && new_secret(&json!({"client_secret": ""})).is_none() && new_secret(&Value::Null).is_none());
    }

    #[test]
    fn refusals_are_explained() {
        assert_eq!(explain("501 Not Implemented: The system admin has turned off OAuth2 Service Provider."), OFF);
        assert!(explain("403 Forbidden: limited to admins").contains("limited to admins"));
    }

    #[test]
    fn leaving_drops_the_form_and_a_refusal_keeps_it() {
        let mut st = State::default();
        st.page.demo(demo_answer);
        st.form = Some(Form::edit(st.page.pager.open.as_ref().unwrap()));
        st.form.as_mut().unwrap().now.text[NAME].push('x');
        assert!(st.draft());
        let seq = st.page.sent(Write::Delete { id: "oauthdemo1".into(), stamp: 1 }, "oauthdemo1");
        assert!(st.apply(seq, Err("403 Forbidden: no".into())) && st.draft());
        st.shown_page("oauth_apps");
        assert!(st.draft());
        st.shown_page("users");
        assert!(!st.drafts());
        assert!(st.back() && !st.back());
    }
}
