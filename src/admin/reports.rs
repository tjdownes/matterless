// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Server Logs page of the Admin console (spec 060), the two downloads on it (the log file and the support packet) and the user report
//! export on the Users page. Downloads are saved to the Downloads folder, owner-only and marked as downloaded, and never opened.
//! Log lines are hostile and may hold private data: cleaned, capped, kept in memory for the open console only, never logged.
//! The export is the server's own (`POST /reports/users/export`): it sends the CSV to the administrator as a direct message and needs a
//! Professional or higher licence; the server's refusal is shown as it comes.
//! A level or search words send `POST /logs/query`, which looks through the whole log file (JSON lines only). It has no usable paging (a
//! page skips lines, not matches), so the newest `MATCHES_MAX` are asked for. Servers before 12.2 ignore the search words without a word:
//! there the lines are checked here and the page says so. Servers before 12 do the same with the export's search words: such an export is
//! refused here, for it would send people nobody asked for.
use super::confirm::{Answer, Confirm};
use super::list::{self, Line, cl, combo, friendly, table, col};
use super::stats::Slot;
use super::users;
use crate::api::Client;
use crate::settings::pal;
use eframe::egui::{self, RichText};
use serde_json::{Map, Value, json};

const FORBIDDEN: &str = "The server does not let you see this. Ask a system administrator for permission.";
const IGNORED: &str = "Nothing was exported. Servers before Mattermost 12 ignore the search words and would send you everyone who fits the role and status. You can export without the search: then all of those users are in the file.";
const PER_PAGE: usize = 200;
/// The most matches asked for from each node.
const MATCHES_MAX: usize = 1000;
/// The longest search words the server takes.
const TERM_MAX: usize = 256;
/// The most plugins offered for the support packet.
const PLUGINS_MAX: usize = 50;
const MSG_MAX: usize = 2000;
/// The most lines kept from one answer (a cluster sends a page for every node).
const LINES_MAX: usize = 5000;
/// The largest log page read (ureq's own default of 10 MB is too small for long lines on several nodes).
const PAGE_MAX: u64 = 64 << 20;
/// The most a download may be; a longer one is an error and nothing is kept.
const DOWNLOAD_MAX: u64 = 1 << 30;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LogLine {
    time: String,
    level: String,
    message: String,
    caller: String,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum File {
    Log,
    /// With the server's logs or not, and the plugins that add their data only when asked.
    SupportPacket { logs: bool, plugins: Vec<String> },
}

/// Lines, newest first.
#[derive(Default, Debug, PartialEq)]
pub struct Logs {
    lines: Vec<LogLine>,
    /// There are older ones.
    more: bool,
    /// The server is too old to search for words: only the lines it sent were looked at.
    unsearched: bool,
    /// The server stopped looking at its time or size limit.
    cut: bool,
}

/// A plugin that adds data to the support packet when asked: id, name, ticked.
type Extra = (String, String, bool);

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Range {
    Month,
    PreviousMonth,
    HalfYear,
    #[default]
    All,
}

impl Range {
    const ITEMS: [(Range, &'static str); 4] = [(Range::All, "All time"), (Range::Month, "Last 30 days"), (Range::PreviousMonth, "Previous month"), (Range::HalfYear, "Last 6 months")];

    fn value(self) -> &'static str {
        match self {
            Range::Month => "last_30_days",
            Range::PreviousMonth => "previous_month",
            Range::HalfYear => "last_6_months",
            Range::All => "all_time",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Level {
    #[default]
    All,
    Error,
    Warn,
    Info,
    Debug,
}

impl Level {
    const ITEMS: [(Level, &'static str); 5] = [(Level::All, "All levels"), (Level::Error, "Error"), (Level::Warn, "Warning"), (Level::Info, "Info"), (Level::Debug, "Debug")];

    /// The server's names for it (it compares them exactly).
    fn names(self) -> &'static [&'static str] {
        match self {
            Level::All => &[],
            Level::Error => &["error", "fatal", "panic", "critical"],
            Level::Warn => &["warn"],
            Level::Info => &["info"],
            Level::Debug => &["debug", "trace"],
        }
    }
}

pub enum Req {
    /// Page 0 is the newest lines.
    Logs(u32),
    /// The newest matches in the whole log.
    Search(Level, String),
    /// The plugins that can add to the support packet.
    Plugins,
    Download(File),
    /// The dates and filters, as confirmed.
    Export(Range, users::Query),
}

pub enum Ans {
    Logs(Logs),
    Plugins(Vec<Extra>),
    /// Where the file was saved.
    Saved(String),
    Exporting,
    /// Nothing was sent: this server would ignore the search words. What could be exported without them.
    SearchIgnored(Range, users::Query),
}

fn text(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_string)
}

/// A line of the server's JSON format. The other fields (the error, the path) follow the message.
fn entry(o: &Map<String, Value>) -> LogLine {
    let get = |k: &str, max| o.get(k).map_or(String::new(), |v| cl(v, max));
    let mut message = get("msg", MSG_MAX);
    for (k, v) in o.iter().filter(|(k, _)| !["timestamp", "level", "msg", "caller"].contains(&k.as_str())).take(20) {
        message.push_str(&format!(" {k}={}", text(v)));
    }
    LogLine { time: get("timestamp", 40), level: get("level", 10).to_ascii_lowercase(), message: cl(&Value::from(message), MSG_MAX), caller: get("caller", 120) }
}

/// One log line: JSON, or plain text kept whole.
fn line(raw: &str) -> LogLine {
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::Object(o)) => entry(&o),
        _ => LogLine { message: cl(&Value::from(raw), MSG_MAX), ..Default::default() },
    }
}

/// Adds a line of `node` (empty: the only one). False when the page is full, which its last line says.
fn add(lines: &mut Vec<LogLine>, node: &str, mut l: LogLine) -> bool {
    if lines.len() == LINES_MAX {
        lines.push(LogLine { message: "More lines were not shown: download the log file.".into(), ..Default::default() });
        return false;
    }
    if !node.is_empty() {
        l.message = format!("[{node}] {}", l.message);
    }
    lines.push(l);
    true
}

/// The answer of `POST /logs/query`: `{node: [line, ..]}`, oldest first. `term`: the search words (the server ignores case, and does not
/// look at the time and level); `old`: this server cannot search for them, so it is done here.
fn matches(v: &Value, term: &str, old: bool) -> Result<Ans, String> {
    let nodes = v.as_object().ok_or("unexpected answer")?;
    let term = term.to_lowercase();
    let holds = |o: &Map<String, Value>| !old || o.iter().any(|(k, v)| !["timestamp", "level"].contains(&k.as_str()) && text(v).to_lowercase().contains(&term));
    let mut a = Logs { unsearched: old, ..Default::default() };
    'all: for (node, list) in nodes {
        let node = if nodes.len() > 1 { cl(&Value::from(node.as_str()), 64) } else { String::new() };
        let list = list.as_array().map_or(&[][..], Vec::as_slice);
        a.more |= list.len() >= MATCHES_MAX;
        for o in list.iter().rev().filter_map(Value::as_object) {
            if o.get("scan_limited") == Some(&Value::Bool(true)) {
                a.cut = true; // not a line of the log: how the server says that it stopped
            } else if holds(o) && !add(&mut a.lines, &node, entry(o)) {
                break 'all;
            }
        }
    }
    Ok(Ans::Logs(a))
}

/// The running plugins that say (`props.support_packet`) that they add to the support packet only when asked.
fn extras(v: &Value) -> Result<Ans, String> {
    let one = |p: &Value| {
        let id = p["id"].as_str().filter(|i| super::plugins::valid_id(i) && !p["props"]["support_packet"].is_null())?;
        Some((id.to_string(), Some(cl(&p["name"], 64)).filter(|n| !n.is_empty()).unwrap_or_else(|| id.into()), false))
    };
    Ok(Ans::Plugins(v["active"].as_array().ok_or("unexpected answer")?.iter().filter_map(one).take(PLUGINS_MAX).collect()))
}

/// The query of the export with the filters of the Users page, and the same in words.
fn export(range: Range, q: &users::Query) -> (String, Vec<String>) {
    fn label<T: PartialEq>(items: &[(T, &str)], cur: &T) -> String {
        items.iter().find(|(k, _)| k == cur).map_or(String::new(), |(_, l)| l.to_string())
    }
    let mut s = url::form_urlencoded::Serializer::new(String::new());
    s.append_pair("date_range", range.value());
    let mut words = vec![format!("Activity dates: {}", label(&Range::ITEMS, &range))];
    if !q.role.is_empty() {
        s.append_pair("role_filter", q.role);
        words.push(format!("Role: {}", label(&users::ROLES, &q.role)));
    }
    if q.status != users::Status::All {
        s.append_pair(if q.status == users::Status::Active { "hide_inactive" } else { "hide_active" }, "true");
        words.push(format!("Status: {}", label(&users::STATUSES, &q.status)));
    }
    if !q.term.is_empty() {
        s.append_pair("search_term", &q.term);
        words.push(format!("Search: {}", q.term));
    }
    (s.finish(), words)
}

/// The line the server draws around a node's name in a clustered answer.
fn is_rule(s: &str) -> bool {
    s.len() >= 20 && s.bytes().all(|b| b == b'-')
}

/// `GET /logs` answers a list of strings, oldest first. A cluster sends every node's page in that one list, each after a five-line header
/// (rule, rule, name, rule, rule): they are shown node by node, newest first within each, every message naming its node.
fn lines(v: &Value) -> Result<Ans, String> {
    let all: Vec<&str> = v.as_array().ok_or("unexpected answer")?.iter().filter_map(Value::as_str).collect();
    let mut nodes: Vec<(String, Vec<&str>)> = vec![(String::new(), Vec::new())];
    let mut i = 0;
    while i < all.len() {
        if let [a, b, name, c, d, ..] = all[i..]
            && [a, b, c, d].into_iter().all(is_rule)
        {
            nodes.push((cl(&Value::from(name), 64), Vec::new()));
            i += 5;
            continue;
        }
        if let Some((_, l)) = nodes.last_mut() {
            l.push(all[i]);
        }
        i += 1;
    }
    let mut a = Logs::default();
    'all: for (node, mut raw) in nodes {
        raw.retain(|s| !s.trim().is_empty()); // the blank lines between nodes are not log lines
        a.more |= raw.len() >= PER_PAGE;
        for r in raw.into_iter().rev() {
            if !add(&mut a.lines, &node, line(r)) {
                break 'all;
            }
        }
    }
    Ok(Ans::Logs(a))
}

/// Passes the download through until the session ends.
struct UntilStopped<'a, W> {
    to: W,
    stopped: &'a dyn Fn() -> bool,
}

impl<W: std::io::Write> std::io::Write for UntilStopped<'_, W> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        if (self.stopped)() {
            return Err(std::io::Error::other("cancelled: you signed out"));
        }
        self.to.write(b)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.to.flush()
    }
}

fn save(c: &Client, file: File, stopped: &dyn Fn() -> bool) -> Result<Ans, String> {
    let stamp = jiff::ZonedDateTime::now().strftime("%Y%m%d-%H%M%S");
    let (path, name) = match file {
        File::Log => ("/logs/download".to_string(), format!("mattermost-logs-{stamp}.log")),
        File::SupportPacket { logs, plugins } => {
            let plugins: String = plugins.iter().map(|id| format!("&plugin_packets={id}")).collect(); // `valid_id`: nothing to escape
            (format!("/system/support_packet?basic_server_logs={logs}{plugins}"), format!("mattermost-support-packet-{stamp}.zip"))
        }
    };
    let dir = crate::files::downloads_dir().ok_or("there is no Downloads folder")?;
    let (saved, _) = crate::files::save_with(&dir, true, &name, false, &Default::default(), |f| {
        // both hold private server data: readable by the owner only
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        c.download_admin(&path, DOWNLOAD_MAX, &mut UntilStopped { to: f, stopped }).map(|_| ()).map_err(|e| std::io::Error::other(e.to_string()))
    })
    .map_err(|e| e.to_string())?; // the server's own words: "no permission" and "no licence" are both 403
    Ok(Ans::Saved(saved.display().to_string()))
}

/// The server's version (major, minor). Asked for where an older server would silently do something else.
fn version(c: &Client) -> Result<(u32, u32), String> {
    let v = c.get_value("/config/client?format=old").map_err(|e| format!("The server's version could not be read: {e}"))?;
    let mut n = v["Version"].as_str().unwrap_or("").split('.').map(|n| n.parse().ok());
    n.next().flatten().zip(n.next().flatten()).ok_or_else(|| "The server did not say which version it is, so it is unknown whether it can search. Nothing was sent.".into())
}

/// Runs on a worker thread.
/// `stopped` says the session ended: a download then keeps nothing.
pub fn fetch(c: &Client, req: Req, stopped: &dyn Fn() -> bool) -> Result<Ans, String> {
    let err = |e: Box<dyn std::error::Error>| friendly(&e.to_string(), FORBIDDEN);
    match req {
        Req::Logs(page) => lines(&c.large(&format!("/logs?page={page}&logs_per_page={PER_PAGE}"), None, PAGE_MAX).map_err(err)?),
        Req::Search(level, term) => {
            let filter = json!({"log_levels": level.names(), "search": term});
            let old = !term.is_empty() && version(c)? < (12, 2);
            matches(&c.large(&format!("/logs/query?page=0&logs_per_page={MATCHES_MAX}"), Some(filter), PAGE_MAX).map_err(err)?, &term, old)
        }
        Req::Plugins => extras(&c.get_value("/plugins").map_err(err)?),
        Req::Download(file) => save(c, file, stopped),
        // a refusal here (no licence, not an administrator) is shown in the server's words
        Req::Export(range, q) if !q.term.is_empty() && version(c)?.0 < 12 => Ok(Ans::SearchIgnored(range, users::Query { term: String::new(), ..q })),
        Req::Export(range, q) => c.post_value(&format!("/reports/users/export?{}", export(range, &q).0), json!({})).map(|_| Ans::Exporting).map_err(|e| e.to_string()),
    }
}

#[derive(Default)]
pub struct State {
    count: u64,
    page: u32,
    logs: Slot<Logs>,
    level: Level,
    /// What is in the search box, and the words last searched for.
    typed: String,
    term: String,
    /// The line clicked, shown whole.
    picked: Option<LogLine>,
    file: Slot<String>,
    range: Range,
    /// Started, or what could be exported instead (`Ans::SearchIgnored`).
    export: Slot<Option<(Range, users::Query)>>,
    /// The question, and what it would export.
    confirm: Option<(Confirm, Range, users::Query)>,
    /// The choices for the support packet are open: with the server's logs or not.
    packet: Option<bool>,
    extras: Slot<Vec<Extra>>,
}

impl State {
    /// The console closed. A download or export still running is kept, so that its result is shown and it is not started twice.
    pub fn reset(&mut self) {
        let old = std::mem::take(self);
        self.count = old.count;
        if old.file.seq != 0 && old.file.data.is_none() {
            self.file = old.file;
        }
        if old.export.seq != 0 && old.export.data.is_none() {
            self.export = old.export;
        }
    }

    pub fn apply(&mut self, seq: u64, r: Result<Ans, String>) {
        let mut r = Some(r);
        self.logs.take(seq, &mut r, |a| if let Ans::Logs(l) = a { Some(l) } else { None });
        self.extras.take(seq, &mut r, |a| if let Ans::Plugins(p) = a { Some(p) } else { None });
        self.file.take(seq, &mut r, |a| if let Ans::Saved(p) = a { Some(p) } else { None });
        self.export.take(seq, &mut r, |a| match a {
            Ans::Exporting => Some(None),
            Ans::SearchIgnored(range, q) => Some(Some((range, q))),
            _ => None,
        });
    }

    fn searching(&self) -> bool {
        self.level != Level::All || !self.term.is_empty()
    }

    fn ask_logs(&mut self) -> (u64, Req) {
        self.picked = None;
        let req = if self.searching() { Req::Search(self.level, self.term.clone()) } else { Req::Logs(self.page) };
        self.logs.ask(&mut self.count, req)
    }

    /// Fixture lines for the screenshot harness.
    #[cfg(any(test, feature = "demo"))]
    pub fn demo(&mut self) {
        self.packet = Some(true);
        for (seq, req) in [self.ask_logs(), self.extras.ask(&mut self.count, Req::Plugins)] {
            self.apply(seq, demo_answer(&req));
        }
    }

    /// Close the line shown whole. False: none was.
    pub fn close_line(&mut self) -> bool {
        self.picked.take().is_some()
    }

    pub fn confirm_open(&self) -> bool {
        self.confirm.is_some()
    }

    /// Asks before the export; `dropped`: the search words were taken out of it.
    fn ask_export(&mut self, server: &str, range: Range, q: users::Query, dropped: bool) {
        let mut words = export(range, &q).1;
        if dropped {
            words.push("Search: left out. ALL users who fit the lines above are exported.".into());
        }
        let effect = "The server makes a CSV of the users that match and sends it to you as a direct message from the system bot.";
        self.confirm = Some((Confirm::new(server, "Export", "the user report", effect).button("Export").details(words), range, q));
    }

    /// The export button and its outcome, above the Users list.
    pub fn export_bar(&mut self, ui: &mut egui::Ui, server: &str, filter: &users::Query) {
        let busy = self.export.seq != 0 && self.export.data.is_none();
        ui.horizontal_wrapped(|ui| {
            combo(ui, "admin_export_range", "Period of the user report", &mut self.range, &Range::ITEMS);
            if ui.add_enabled(!busy, egui::Button::new("Export user report…")).clicked() {
                self.ask_export(server, self.range, filter.clone(), false);
            }
        });
        match &self.export.data {
            Some(Ok(Some((range, q)))) => {
                let (range, q) = (*range, q.clone());
                ui.add(egui::Label::new(RichText::new(IGNORED).color(pal().warn_text)).wrap());
                if ui.button("Export without the search…").clicked() {
                    self.ask_export(server, range, q, true);
                }
            }
            Some(Ok(None)) => {
                ui.label("The export was started. The server sends you the file as a direct message when it is ready.");
            }
            Some(Err(e)) => {
                ui.colored_label(pal().danger, e);
            }
            None if busy => {
                ui.label(RichText::new("Asking the server…").color(pal().muted));
            }
            None => {}
        }
        ui.add_space(6.0);
    }

    /// The export's confirmation; `may` is whether I am still a system administrator with the console open.
    pub fn show_confirm(&mut self, ui: &mut egui::Ui, may: bool) -> Option<(u64, Req)> {
        let (mut c, range, q) = self.confirm.take()?;
        if !may {
            return None;
        }
        match c.show(ui) {
            Answer::Pending => {
                self.confirm = Some((c, range, q));
                None
            }
            Answer::Confirmed => Some(self.export.ask(&mut self.count, Req::Export(range, q))),
            Answer::Cancelled => None,
        }
    }
}

/// The line above the log lines.
fn status(l: &Logs, searching: bool) -> String {
    let shown = l.lines.len();
    if !searching {
        return if shown == 0 { "No lines on this page." } else { "Click a line to read it whole." }.into();
    }
    let mut s = match shown {
        0 => "No lines match. Only lines the server writes as JSON can be searched.".to_string(),
        n => format!("{n} found. Click a line to read it whole."),
    };
    if l.unsearched {
        s += &format!(" This server cannot search its log for words (Mattermost 12.2 can): only its newest {MATCHES_MAX} lines of the chosen level were looked at.");
    } else if l.more {
        s += &format!(" These are the newest {MATCHES_MAX} matches: narrow the search, or download the log file for older ones.");
    }
    if l.cut {
        s += " The search was cut short: the server stopped at its limit, so older lines were not looked at.";
    }
    s
}

/// The choices for the support packet, when open. Returns the file to download once the button is pressed.
fn packet(ui: &mut egui::Ui, st: &mut State, busy: bool) -> Option<File> {
    let logs = st.packet.as_mut()?;
    let mut go = false;
    egui::Frame::new().fill(pal().panel).inner_margin(12.0).corner_radius(8).show(ui, |ui| {
        ui.add(egui::Label::new(RichText::new("The packet describes the server for Mattermost's support: version, settings without secrets, counts, plugins. Look through it before you pass it on.").color(pal().muted)).wrap());
        ui.checkbox(logs, "Include the server's logs");
        match &mut st.extras.data {
            Some(Ok(plugins)) => {
                for (_, name, on) in plugins {
                    ui.checkbox(on, format!("Include data of the plugin {name}"));
                }
            }
            Some(Err(e)) => drop(ui.colored_label(pal().danger, format!("The plugins that can add data could not be read: {e}"))),
            None => drop(ui.label(RichText::new("Asking which plugins can add data…").color(pal().muted))),
        }
        go = ui.add_enabled(!busy, egui::Button::new("Download support packet")).clicked();
    });
    let plugins = st.extras.data.iter().flatten().flatten().filter(|p| p.2).map(|p| p.0.clone()).collect();
    go.then_some(File::SupportPacket { logs: *logs, plugins })
}

/// The page. Returns the request to send, if one is due.
pub fn view(ui: &mut egui::Ui, st: &mut State, is_admin: bool) -> Option<(u64, Req)> {
    ui.heading("Server Logs");
    ui.label(RichText::new("Read-only. Newest lines first (on a cluster, node by node). Logs can hold private data: take care where you keep them.").color(pal().muted));
    ui.add_space(6.0);
    let mut out = (st.logs.seq == 0).then(|| st.ask_logs());
    let busy = st.file.seq != 0 && st.file.data.is_none();
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(st.logs.data.is_some(), egui::Button::new("Reload")).clicked() {
            st.page = 0;
            out = Some(st.ask_logs());
        }
        if ui.add_enabled(!busy, egui::Button::new("Download log file")).clicked() {
            out = Some(st.file.ask(&mut st.count, Req::Download(File::Log)));
        }
        // the server gives the support packet to system administrators only, on licensed servers
        if is_admin && ui.add_enabled(!busy, egui::Button::new("Support packet…").selected(st.packet.is_some())).clicked() {
            st.packet = if st.packet.is_some() { None } else { Some(true) };
            if st.packet.is_some() {
                out = Some(st.extras.ask(&mut st.count, Req::Plugins));
            }
        }
    });
    if is_admin && let Some(file) = packet(ui, st, busy) {
        out = Some(st.file.ask(&mut st.count, Req::Download(file)));
    }
    match &st.file.data {
        Some(Ok(path)) => {
            ui.add(egui::Label::new(format!("Saved to {path}")).wrap());
        }
        Some(Err(e)) => {
            ui.colored_label(pal().danger, e);
        }
        None if busy => {
            ui.label(RichText::new("Downloading… the server can take a while to build the file.").color(pal().muted));
        }
        None => {}
    }
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut st.typed).hint_text("Search the whole log").char_limit(TERM_MAX).desired_width(220.0_f32.min(ui.available_width())));
        crate::a11y::name(&r, "Search the whole log");
        let search = (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.button("Search").clicked();
        if search {
            st.term = st.typed.trim().to_string();
        }
        if combo(ui, "admin_log_level", "Level", &mut st.level, &Level::ITEMS) || search {
            st.page = 0;
            out = Some(st.ask_logs());
        }
    });
    // no `?` here: a request already due (`out`) must still be sent while the lines load
    let Some(logs @ Logs { lines: rows, more, .. }) = list::loaded(ui, &st.logs.data) else { return out };
    let (searching, more) = (st.searching(), *more);
    ui.add(egui::Label::new(RichText::new(status(logs, searching)).color(pal().muted)).wrap());
    let row = |l: &LogLine| Line { cells: vec![l.time.get(5..19).unwrap_or(&l.time).to_string(), l.level.clone(), l.message.clone(), l.caller.clone()], dim: false, hover: l.message.clone(), label: format!("{} {} {}", l.time, l.level, l.message) };
    // the picked line is shown whole right under its row; picking it again closes it
    let at = st.picked.as_ref().and_then(|p| rows.iter().position(|l| l == p));
    let whole = |ui: &mut egui::Ui| {
        let Some(p) = &st.picked else { return };
        let text = format!("{} {} {}\n{}", p.time, p.level, p.caller, p.message);
        egui::Frame::new().fill(pal().panel).inner_margin(8.0).corner_radius(6).show(ui, |ui| {
            ui.set_width((ui.available_width() - 16.0).max(0.0));
            ui.add(egui::Label::new(RichText::new(&text).monospace()).wrap());
            if ui.button("Copy line").clicked() {
                ui.ctx().copy_text(text);
            }
        });
    };
    let cols = [col("Time", 120.0, 0.0, 2), col("Level", 56.0, 0.0, 3), col("Message", 220.0, 4.0, 0), col("Caller", 180.0, 1.0, 4)];
    if let Some(i) = table(ui, "admin_log_rows", &cols, rows, row, at.map(|at| (at, &whole as &dyn Fn(&mut egui::Ui)))) {
        st.picked = if at == Some(i) { None } else { Some(rows[i].clone()) };
    }
    if searching {
        return out;
    }
    let mut to = None;
    list::sticky(ui, |ui| {
        if ui.add_enabled(st.page > 0, egui::Button::new("‹ Newer")).clicked() {
            to = Some(st.page - 1);
        }
        ui.label(format!("Page {}", st.page + 1));
        if ui.add_enabled(more, egui::Button::new("Older ›")).clicked() {
            to = Some(st.page + 1);
        }
    });
    if let Some(page) = to {
        st.page = page;
        out = Some(st.ask_logs());
    }
    out
}

/// What demo mode (which sends no requests and writes no files) answers.
pub fn demo_answer(req: &Req) -> Result<Ans, String> {
    match req {
        Req::Logs(_) => lines(&json!([
            r#"{"timestamp":"2026-12-24 09:00:01.000 Z","level":"info","msg":"Server is listening","caller":"app/server.go:900"}"#,
            r#"{"timestamp":"2026-12-24 09:02:10.000 Z","level":"warn","msg":"SiteURL is not reachable","caller":"app/server.go:412"}"#,
            r#"{"timestamp":"2026-12-24 09:05:42.000 Z","level":"error","msg":"Failed to send email","caller":"app/email.go:77"}"#,
        ])),
        Req::Search(level, term) => {
            let line = |level: &str, msg: &str| json!({"timestamp": "2026-12-24 09:05:42.000 Z", "level": level, "msg": msg, "caller": "app/email.go:77"});
            let all = [line("info", "Server is listening"), line("warn", "SiteURL is not reachable"), line("error", "Failed to send email")];
            let found: Vec<&Value> = all.iter().filter(|l| (*level == Level::All || level.names().iter().any(|n| l["level"] == *n)) && text(&l["msg"]).to_lowercase().contains(&term.to_lowercase())).collect();
            matches(&json!({"default": found}), term, false)
        }
        Req::Plugins => extras(&json!({"active": [{"id": "com.example.board", "name": "Board", "props": {"support_packet": "Board data"}}]})),
        Req::Download(_) => Err("Demo mode: nothing was downloaded.".into()),
        Req::Export(..) => Err("Demo mode: nothing was sent.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_newest_first_cleaned_and_capped() {
        let long = format!(r#"{{"level":"ERROR","msg":"a\u202eb\n{}"}}"#, "x".repeat(5000));
        let Ok(Ans::Logs(Logs { lines: l, more, .. })) = lines(&json!(["plain text", 7, "", long])) else { panic!() };
        assert_eq!((l.len(), more), (2, false));
        assert_eq!(l[0].level, "error");
        assert!(l[0].message.starts_with("ab x") && l[0].message.chars().count() <= MSG_MAX + 1);
        assert_eq!(l[1].message, "plain text");
        assert!(lines(&Value::Null).is_err());
        let many: Vec<String> = (0..PER_PAGE + 5).map(|i| i.to_string()).collect();
        let Ok(Ans::Logs(Logs { lines: l, more: true, .. })) = lines(&json!(many)) else { panic!() };
        assert_eq!((l.len(), l[0].message.as_str()), (PER_PAGE + 5, "204"));
    }

    #[test]
    fn the_other_fields_of_a_line_are_kept() {
        let l = line(r#"{"level":"error","msg":"failed","error":"refused\u202e","status":500,"timestamp":"t"}"#);
        assert_eq!(l.message, "failed error=refused status=500");
    }

    #[test]
    fn every_node_of_a_cluster_is_shown_newest_first() {
        let rule = "-".repeat(107);
        let head = |n: &str| [rule.clone(), rule.clone(), n.to_string(), rule.clone(), rule.clone()];
        let mut v: Vec<String> = head("a").into();
        v.extend((0..PER_PAGE).map(|i| format!("a{i}")));
        v.extend(["".into(), "".into()]);
        v.extend(head("b"));
        v.extend(["b0".into(), "b1".into()]);
        let Ok(Ans::Logs(Logs { lines: l, more, .. })) = lines(&json!(v)) else { panic!() };
        assert_eq!((l.len(), more), (PER_PAGE + 2, true));
        assert_eq!((l[0].message.as_str(), l[PER_PAGE].message.as_str(), l[PER_PAGE + 1].message.as_str()), ("[a] a199", "[b] b1", "[b] b0"));
    }

    #[test]
    fn the_first_frame_sends_the_request_while_nothing_is_loaded() {
        let ctx = egui::Context::default();
        let mut s = State::default();
        let mut asked = None;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| asked = view(ui, &mut s, true));
        out.textures_delta.clear();
        assert!(matches!(asked, Some((_, Req::Logs(0)))));
    }

    #[test]
    fn a_download_stops_when_the_session_ends() {
        use std::io::Write;
        let stop = std::cell::Cell::new(false);
        let stopped = || stop.get();
        let mut w = UntilStopped { to: Vec::new(), stopped: &stopped };
        assert!(w.write_all(b"one").is_ok());
        stop.set(true);
        assert!(w.write_all(b"two").is_err());
        assert_eq!(w.to, b"one");
    }

    #[test]
    fn a_search_is_the_servers_and_an_old_server_is_known_by_its_version() {
        const LINES: &str = r#"{"default":[{"level":"error","msg":"old"},{"level":"error","msg":"x","error":"SMTP refused"}, 7, {"level":"warn","msg":"Log scan stopped at its limit","scan_limited":true}]}"#;
        let (c, asked) = super::super::crud::serve(vec![
            (200, r#"{"Version":"12.1.9"}"#),
            (200, LINES),
            (200, r#"{"Version":"12.2.0"}"#),
            (200, LINES),
            (200, r#"{"b":[{"msg":"b"}],"a":[{"msg":"a1"},{"msg":"a2"}]}"#),
            (200, "{}"),
        ]);
        let go = |level, term: &str| match fetch(&c, Req::Search(level, term.into()), &|| false) {
            Ok(Ans::Logs(l)) => (l.lines.iter().map(|l| l.message.clone()).collect::<Vec<_>>().join("|"), l.unsearched, l.cut, status(&l, true)),
            _ => panic!(),
        };
        let (lines, unsearched, cut, said) = go(Level::Error, "smtp");
        assert_eq!((lines.as_str(), unsearched, cut), ("x error=SMTP refused", true, true));
        assert!(said.starts_with("1 found.") && said.contains("cannot search") && said.contains("cut short"), "{said}");
        // a server that searches is believed, also about a line that does not seem to match here
        let (lines, unsearched, _, said) = go(Level::Error, "smtp");
        assert_eq!((lines.as_str(), unsearched), ("x error=SMTP refused|old", false));
        assert!(said.starts_with("2 found.") && !said.contains("cannot"), "{said}");
        // a level alone works everywhere: no version is asked for
        assert_eq!(go(Level::All, "").0, "[a] a2|[a] a1|[b] b");
        assert!(fetch(&c, Req::Search(Level::All, "x".into()), &|| false).is_err(), "an unknown version is not guessed");
        assert_eq!(asked.lock().unwrap()[1], format!(r#"POST /logs/query?page=0&logs_per_page={MATCHES_MAX} {{"log_levels":["error","fatal","panic","critical"],"search":"smtp"}}"#));
        assert!(matches(&Value::Null, "", false).is_err());
        assert!(status(&Logs { more: true, ..Default::default() }, true).contains("newest 1000"));
    }

    #[test]
    fn a_searched_export_is_refused_where_the_server_ignores_the_words() {
        let q = users::Query { term: "ann".into(), role: "system_admin", ..Default::default() };
        let (c, asked) = super::super::crud::serve(vec![(200, r#"{"Version":"11.7.18"}"#), (200, "{}"), (200, r#"{"Version":"12.0.0"}"#), (200, "{}"), (200, "{}")]);
        let go = |q: &users::Query| fetch(&c, Req::Export(Range::All, q.clone()), &|| false);
        let refused = go(&q);
        assert!(matches!(&refused, Ok(Ans::SearchIgnored(Range::All, rest)) if rest.term.is_empty() && rest.role == q.role));
        assert!(go(&q).is_err(), "an unknown version is not guessed");
        assert!(matches!(go(&q), Ok(Ans::Exporting)) && matches!(go(&users::Query { term: String::new(), ..q.clone() }), Ok(Ans::Exporting)));
        let sent: Vec<String> = asked.lock().unwrap().iter().filter(|a| a.starts_with("POST")).cloned().collect();
        assert_eq!(sent, ["POST /reports/users/export?date_range=all_time&role_filter=system_admin&search_term=ann {}", "POST /reports/users/export?date_range=all_time&role_filter=system_admin {}"]);
        // the page says why, and the question about the rest says that it is everyone
        let mut st = State::default();
        let (seq, _) = st.export.ask(&mut st.count, Req::Export(Range::All, q));
        st.apply(seq, refused);
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| st.export_bar(ui, "s", &Default::default()));
        out.textures_delta.clear();
        assert!(out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == IGNORED)));
        let Some(Ok(Some((range, rest)))) = st.export.data.take() else { panic!() };
        st.ask_export("s", range, rest, true);
        assert!(st.confirm.is_some_and(|c| c.0.details.iter().any(|d| d.contains("ALL users"))));
    }

    #[test]
    fn the_support_packet_asks_only_for_checked_plugins() {
        let v = json!({"active": [{"id": "com.a", "name": "A\u{202e}", "props": {"support_packet": "x"}}, {"id": "com.b", "name": "B"}, {"id": "a&b=c", "props": {"support_packet": "x"}}], "inactive": [{"id": "com.c", "props": {"support_packet": "x"}}]});
        let Ok(Ans::Plugins(p)) = extras(&v) else { panic!() };
        assert_eq!(p, [("com.a".to_string(), "A".to_string(), false)]);
        assert!(extras(&Value::Null).is_err());
    }

    #[test]
    fn the_export_carries_the_filters_and_says_them() {
        let q = users::Query { term: "a&hide_active=true é".into(), role: "system_admin", status: users::Status::Active, page: 3 };
        let (query, words) = export(Range::Month, &q);
        assert_eq!(query, "date_range=last_30_days&role_filter=system_admin&hide_inactive=true&search_term=a%26hide_active%3Dtrue+%C3%A9");
        assert_eq!((words.len(), words[1].as_str(), words[2].as_str()), (4, "Role: System admin", "Status: Active"));
        assert_eq!(export(Range::All, &users::Query::default()), ("date_range=all_time".to_string(), vec!["Activity dates: All time".to_string()]));
        assert_eq!(export(Range::All, &users::Query { status: users::Status::Deactivated, ..Default::default() }).0, "date_range=all_time&hide_active=true");
    }

    #[test]
    fn answers_go_to_their_slot_and_a_running_download_survives_closing() {
        let mut s = State::default();
        let (old, _) = s.ask_logs();
        let (dl, _) = s.file.ask(&mut s.count, Req::Download(File::Log));
        s.reset();
        s.apply(old, Err("late".into()));
        assert!(s.logs.data.is_none() && s.file.seq == dl);
        s.apply(dl, Ok(Ans::Saved("/tmp/x".into())));
        assert_eq!(s.file.data, Some(Ok("/tmp/x".into())));
        s.reset();
        assert_eq!(s.file.seq, 0);
        let (new, _) = s.ask_logs();
        assert!(new > dl, "numbers are never reused");
    }
}
