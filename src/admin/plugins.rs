// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Plugin Management page (spec 060, bead mtl-b37.21): the installed plugins with their status; enable, disable and remove. The
//! server-wide settings above the list are drawn by `config_ui.rs`. Uploading, installing and a plugin's own settings are left out on
//! purpose. What a plugin says about itself is hostile: cleaned, capped, plain text, no address is opened or loaded.
//! Endpoints and answers were read in the server source (`api4/plugin.go`, `app/plugin.go`, `app/plugin_install.go`,
//! `model/plugin_status.go`, `model/manifest.go`, `model/plugin_valid.go`).
use super::confirm::Confirm;
use super::crud::{self, Page};
use super::list::{self, Item, Line, cl, col, dash, friendly, table};
use crate::api::{Client, may_have_happened};
use eframe::egui;
use serde_json::{Value, json};
use std::collections::HashMap;

const FORBIDDEN: &str = "The server refused this.";
const OFF: &str = "Plugins are turned off on this server (PluginSettings.Enable), so none are listed. They can be turned on under Server-wide plugin settings.";
const GONE: &str = "This plugin is no longer installed. Nothing was changed.";
const STALE: &str = "Another version of this plugin was installed after you opened it. Nothing was changed: open it again and retry.";
/// Most plugins listed, and most statuses read (one per plugin and cluster node).
const ROWS_MAX: usize = 1000;
const STATUSES_MAX: usize = 10_000;

#[derive(Clone)]
pub struct Row {
    id: String,
    name: String,
    version: String,
    description: String,
    homepage: String,
    status: String,
    /// The server's reason when it does not run.
    error: String,
    /// It runs, or the server tried to run it: "Disable" is offered instead of "Enable".
    /// shortcut: an enabled plugin the server never tried to start counts as off; read `PluginSettings.PluginStates` if that matters.
    on: bool,
}

impl Item for Row {
    fn id(&self) -> &str {
        &self.id
    }
}

/// The server's rule for a plugin id, which goes into a path. One of dots only is refused too.
pub(super) fn valid_id(id: &str) -> bool {
    (3..=190).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) && id.bytes().any(|b| b != b'.')
}

fn state_name(state: i64) -> &'static str {
    match state {
        0 => "Not running",
        1 => "Starting",
        2 => "Running",
        3 => "Failed to start",
        4 => "Stopped after failing",
        5 => "Stopping",
        _ => "Unknown",
    }
}

/// The answers of `GET /plugins` (`{active, inactive}`) and `GET /plugins/statuses` (a line per plugin and node; null when unreadable), by name.
fn rows(plugins: &Value, statuses: &Value) -> Vec<Row> {
    let mut nodes: HashMap<&str, Vec<&Value>> = HashMap::new();
    for s in statuses.as_array().into_iter().flatten().take(STATUSES_MAX) {
        nodes.entry(s["plugin_id"].as_str().unwrap_or("")).or_default().push(s);
    }
    let one = |v: &Value, active: bool| {
        let id = v["id"].as_str().filter(|i| valid_id(i))?;
        let mine = nodes.get(id).map_or(&[][..], Vec::as_slice);
        let mut states: Vec<i64> = mine.iter().map(|s| s["state"].as_i64().unwrap_or(-1)).collect();
        if states.is_empty() {
            states.push(if active { 2 } else { 0 });
        }
        states.sort_unstable();
        states.dedup();
        let error = mine.iter().map(|s| cl(&s["error"], 300)).find(|e| !e.is_empty()).unwrap_or_default();
        let name = Some(cl(&v["name"], 64)).filter(|n| !n.is_empty()).unwrap_or_else(|| id.to_string());
        let mut status: Vec<&str> = states.iter().map(|s| state_name(*s)).collect();
        status.dedup();
        Some(Row { id: id.into(), name, version: cl(&v["version"], 64), description: cl(&v["description"], 500), homepage: cl(&v["homepage_url"], 300), status: status.join(", "), error, on: active || states.iter().any(|s| *s != 0) })
    };
    let list = |key: &str, active: bool| plugins[key].as_array().into_iter().flatten().filter_map(|v| one(v, active)).collect::<Vec<_>>();
    let mut out = list("active", true);
    out.extend(list("inactive", false));
    out.sort_by_cached_key(|r| (r.name.to_lowercase(), r.id.clone()));
    out.truncate(ROWS_MAX);
    out
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    Enable,
    Disable,
    Remove,
}

pub struct Write {
    act: Act,
    id: String,
    /// As shown: nothing is sent when the server has another one by now.
    version: String,
}

pub type Req = crud::Req<Write>;
pub type Ans = crud::Ans<Row>;

/// A failure in words. A refusal keeps the server's reason (a licence add-on the plugin needs is one too).
pub(super) fn explain(e: &str) -> String {
    if crate::api::status(e) == Some(501) {
        OFF.into()
    } else if crate::api::status(e) == Some(403) {
        format!("{FORBIDDEN} ({})", cl(&json!(e), 250))
    } else {
        friendly(e, FORBIDDEN)
    }
}

fn read(c: &Client) -> Result<Vec<Row>, String> {
    let plugins = c.get_value("/plugins").map_err(|e| e.to_string())?;
    // best effort: without the statuses the list still says what runs
    Ok(rows(&plugins, &c.get_value("/plugins/statuses").unwrap_or_default()))
}

fn find(rows: Vec<Row>, id: &str) -> Option<Box<Row>> {
    rows.into_iter().find(|r| r.id == id).map(Box::new)
}

fn request(act: Act, id: &str) -> (&'static str, String) {
    match act {
        Act::Enable => ("POST", format!("/plugins/{id}/enable")),
        Act::Disable => ("POST", format!("/plugins/{id}/disable")),
        Act::Remove => ("DELETE", format!("/plugins/{id}")),
    }
}

/// Sent at most once, and only for the plugin and version that were shown. An id that is not valid is in no list, so it is never sent.
fn write(c: &Client, w: Write) -> Result<Ans, String> {
    let now = find(read(c)?, &w.id).ok_or(GONE)?;
    if now.version != w.version {
        return Err(STALE.into());
    }
    let (method, path) = request(w.act, &w.id);
    match c.raw(method, &path, None) {
        Ok(_) => {}
        Err(e) if may_have_happened(e.as_ref()) => return Ok(Ans::Unsure(e.to_string())),
        Err(e) => return Err(e.to_string()),
    }
    let done = match w.act {
        Act::Enable => "Enabled. The status says whether it runs.",
        Act::Disable => "Disabled.",
        Act::Remove => return Ok(Ans::Wrote { done: "Removed.", row: None, secret: None }),
    };
    Ok(Ans::Wrote { done, row: read(c).ok().and_then(|r| find(r, &w.id)), secret: None })
}

/// Runs on a worker thread.
pub fn fetch(c: &Client, req: Req) -> Result<Ans, String> {
    match req {
        Req::List(_) => Ok(Ans::List { rows: read(c)?, more: false }), // the server does not page them
        Req::Detail(id) => find(read(c)?, &id).map(Ans::Detail).ok_or_else(|| GONE.into()),
        Req::Write(w) => write(c, *w),
    }
}

/// Fixture answers for the screenshot harness (demo mode sends nothing).
pub fn demo_answer(req: &Req) -> Result<Ans, String> {
    let all = rows(
        &json!({"active": [{"id": "com.example.board", "name": "Board", "version": "2.1.0", "description": "Task boards in channels", "homepage_url": "https://example.com/board"}],
            "inactive": [{"id": "com.example.polls", "name": "Polls", "version": "1.4.2", "description": "Ask a channel"}]}),
        &json!([{"plugin_id": "com.example.board", "state": 2}, {"plugin_id": "com.example.polls", "state": 3, "error": "unable to start the plugin"}]),
    );
    match req {
        Req::List(_) => Ok(Ans::List { rows: all, more: false }),
        Req::Detail(id) => find(all, id).map(Ans::Detail).ok_or_else(|| GONE.into()),
        Req::Write(_) => Err("Demo mode: nothing was sent.".into()),
    }
}

#[derive(Default)]
pub struct State {
    pub(super) page: Page<Row, Write>,
}

impl State {
    /// An answer from the worker. True when the server refused a change, so that my permissions are read again.
    pub fn apply(&mut self, seq: u64, r: Result<Ans, String>) -> bool {
        self.page.apply(seq, r, None, explain).is_some_and(|s| s.refused)
    }
}

fn question(server: &str, act: Act, r: &Row) -> Confirm {
    let object = format!("plugin {}", r.name);
    let c = match act {
        Act::Enable => Confirm::new(server, "Enable", &object, "It starts on the server, for everyone.").risk("A plugin has wide access to the server and everything on it."),
        Act::Disable => Confirm::new(server, "Disable", &object, "It stops at once and its features disappear for everyone, until it is enabled again."),
        Act::Remove => Confirm::new(server, "Remove", &object, "It is stopped and its files are deleted from the server. The settings and data it saved are left. To get it back, install it again from the web System Console.").typed(&r.name),
    };
    c.details(vec![format!("Plugin ID: {}", r.id), format!("Version: {}", dash(&r.version))])
}

/// The page; `settings` draws the server-wide settings, above the list.
pub fn view(ui: &mut egui::Ui, st: &mut State, server: &str, can_write: bool, settings: impl FnOnce(&mut egui::Ui)) -> Option<(u64, Req)> {
    ui.heading("Plugin Management");
    st.page.status(ui, can_write);
    if st.page.pager.open.is_some() {
        detail_view(ui, st, server, can_write);
        return None;
    }
    settings(ui);
    if crate::kit::secondary(ui, "Refresh", !st.page.pager.loading) {
        st.page.pager.restart_list();
    }
    let texts = list::Texts { title: "", what: "plugins", hint: "" };
    let out = list::list(ui, &mut st.page.pager, &texts, |_, _| false, |p| p.rows.is_empty().then(|| "No plugins are installed.".to_string()), rows_table);
    out.map(|due| st.page.request(due))
}

fn rows_table(ui: &mut egui::Ui, rows: &[Row]) -> Option<usize> {
    let line = |r: &Row| Line { cells: vec![r.name.clone(), dash(&r.version).into(), r.status.clone(), r.id.clone()], dim: !r.on, hover: r.name.clone(), label: format!("{}, {}. Opens the plugin", r.name, r.status) };
    table(ui, "admin_plugin_rows", &[col("Name", 180.0, 1.0, 0), col("Version", 90.0, 0.2, 2), col("Status", 140.0, 0.4, 1), col("Plugin ID", 200.0, 1.0, 3)], rows, line, None)
}

fn detail_view(ui: &mut egui::Ui, st: &mut State, server: &str, can_write: bool) {
    if list::back(ui, &mut st.page.pager, "plugins") {
        st.page.quiet();
        return;
    }
    let Some(r) = list::loaded(ui, &st.page.pager.detail) else { return };
    let problem = Some(r.error.clone()).filter(|e| !e.is_empty());
    list::sheet(ui, "admin_plugin", &r.name, problem, [("Status", r.status.clone()), ("Version", dash(&r.version).into()), ("Plugin ID", r.id.clone()), ("Description", dash(&r.description).into()), ("Homepage", dash(&r.homepage).into())]);
    if !can_write {
        return;
    }
    let idle = st.page.idle();
    let mut act = None;
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        let (label, toggle) = if r.on { ("Disable…", Act::Disable) } else { ("Enable…", Act::Enable) };
        if crate::kit::secondary(ui, label, idle) {
            act = Some(toggle);
        }
        if crate::kit::danger(ui, "Remove…", idle) {
            act = Some(Act::Remove);
        }
    });
    if let Some(act) = act {
        let (c, id, what) = (question(server, act, r), r.id.clone(), format!("plugin {}", r.name));
        let w = Write { act, id: id.clone(), version: r.version.clone() };
        st.page.ask(c, w, &id, what);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugins_and_their_statuses_are_joined_sorted_and_cleaned() {
        let plugins = json!({"active": [{"id": "com.b", "name": "b\u{202e}eta", "version": "1.0"}, {"id": "../../users", "name": "evil"}, 5],
            "inactive": [{"id": "com.a", "name": "Alpha"}, {"id": "com.c"}, {"name": "no id"}]});
        let statuses = json!([{"plugin_id": "com.b", "state": 2}, {"plugin_id": "com.b", "state": 3, "error": "node 2:\nboom"}, {"plugin_id": "com.a", "state": 0}, {"plugin_id": "gone", "state": 2}, "x"]);
        let r = rows(&plugins, &statuses);
        assert_eq!(r.iter().map(|r| (r.name.as_str(), r.status.as_str(), r.on)).collect::<Vec<_>>(), [("Alpha", "Not running", false), ("beta", "Running, Failed to start", true), ("com.c", "Not running", false)]);
        assert_eq!(r[1].error, "node 2: boom");
        // without the statuses: what the list itself says
        let r = rows(&plugins, &Value::Null);
        assert_eq!((r[0].on, r[1].status.as_str()), (false, "Running"));
        assert!(rows(&json!("odd"), &json!({"a": 1})).is_empty());
    }

    #[test]
    fn a_plugin_that_failed_can_be_disabled() {
        let r = rows(&json!({"inactive": [{"id": "abc"}]}), &json!([{"plugin_id": "abc", "state": 4}, {"plugin_id": "abc", "state": 99}]));
        assert!(r[0].on);
        assert_eq!(r[0].status, "Stopped after failing, Unknown");
    }

    #[test]
    fn ids_follow_the_servers_rule() {
        for ok in ["com.mattermost.calls", "abc", "A-b_c.1"] {
            assert!(valid_id(ok), "{ok}");
        }
        for bad in ["", "ab", "...", "a/b", "a b", "com.x?y", "com.%2e", &"a".repeat(191)] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn the_requests_match_the_server() {
        assert_eq!(request(Act::Enable, "com.a"), ("POST", "/plugins/com.a/enable".into()));
        assert_eq!(request(Act::Disable, "com.a"), ("POST", "/plugins/com.a/disable".into()));
        assert_eq!(request(Act::Remove, "com.a"), ("DELETE", "/plugins/com.a".into()));
    }

    #[test]
    fn a_change_is_sent_only_for_the_plugin_that_was_shown() {
        const ON: &str = r#"{"active":[{"id":"com.a","version":"1"}],"inactive":[]}"#;
        const OUT: &str = r#"{"active":[],"inactive":[{"id":"com.a","version":"1"}]}"#;
        let to = |replies: Vec<(u16, &'static str)>, act, version: &str| {
            let (c, asked) = crud::serve(replies);
            let r = write(&c, Write { act, id: "com.a".into(), version: version.into() });
            let asked = asked.lock().unwrap().clone();
            (r, asked)
        };
        let (r, asked) = to(vec![(200, ON), (200, "[]"), (200, "{}"), (200, OUT), (200, "[]")], Act::Disable, "1");
        assert!(matches!(r, Ok(Ans::Wrote { row: Some(r), .. }) if !r.on));
        assert_eq!(asked[2], "POST /plugins/com.a/disable {}");
        let (r, asked) = to(vec![(200, ON), (200, "[]"), (200, "{}")], Act::Remove, "1");
        assert!(matches!(r, Ok(Ans::Wrote { row: None, .. })) && asked[2] == "DELETE /plugins/com.a");
        let (r, asked) = to(vec![(200, ON), (200, "[]")], Act::Remove, "2");
        assert!(r.is_err_and(|e| e == STALE) && asked.len() == 2);
        let (r, _) = to(vec![(200, "{}"), (200, "[]")], Act::Enable, "1");
        assert!(r.is_err_and(|e| e == GONE));
        let (r, _) = to(vec![(200, OUT), (200, "[]"), (504, "")], Act::Enable, "1");
        assert!(matches!(r, Ok(Ans::Unsure(_))));
    }

    #[test]
    fn only_removing_asks_for_a_typed_name() {
        let mut st = State::default();
        st.page.demo(demo_answer);
        let r = st.page.pager.open.clone().unwrap();
        assert_eq!(question("s", Act::Remove, &r).prompt().as_deref(), Some("Type Board to confirm"));
        assert!(question("s", Act::Enable, &r).ready() && question("s", Act::Disable, &r).ready());
    }

    #[test]
    fn refusals_keep_the_servers_reason() {
        assert_eq!(explain("501 Not Implemented: Plugins have been disabled."), OFF);
        assert!(explain("403 Forbidden: This plugin requires the X add-on").contains("X add-on"));
        let mut st = State::default();
        let seq = st.page.sent(Write { act: Act::Enable, id: "abc".into(), version: String::new() }, "abc");
        assert!(st.apply(seq, Err("403 Forbidden: no".into())));
    }
}
