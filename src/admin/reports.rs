// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Server Logs page of the Admin console (spec 060), the two downloads on it (the log file and the support packet) and the user report
//! export on the Users page. Downloads are saved to the Downloads folder, owner-only and marked as downloaded, and never opened.
//! Log lines are hostile and may hold private data: cleaned, capped, kept in memory for the open console only, never logged.
//! The export is the server's own (`POST /reports/users/export`): it sends the CSV to the administrator as a direct message and needs a
//! Professional or higher licence; the server's refusal is shown as it comes.
//! shortcut: the level filter works on the loaded page only, not the whole log (`POST /logs/query` could, on newer servers).
use super::confirm::{Answer, Confirm};
use super::list::{self, Line, cl, combo, friendly, table};
use super::stats::Slot;
use crate::api::Client;
use crate::settings::pal;
use eframe::egui::{self, RichText};
use serde_json::Value;

const FORBIDDEN: &str = "The server does not let you see this. Ask a system administrator for permission.";
const PER_PAGE: usize = 200;
const MSG_MAX: usize = 2000;
/// The most a download may be; a longer one is an error and nothing is kept.
const DOWNLOAD_MAX: u64 = 1 << 30;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LogLine {
    time: String,
    level: String,
    message: String,
    caller: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum File {
    Log,
    SupportPacket,
}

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

    fn shows(self, level: &str) -> bool {
        match self {
            Level::All => true,
            Level::Error => matches!(level, "error" | "fatal" | "panic" | "critical"),
            Level::Warn => level == "warn",
            Level::Info => level == "info",
            Level::Debug => matches!(level, "debug" | "trace"),
        }
    }
}

pub enum Req {
    /// Page 0 is the newest lines.
    Logs(u32),
    Download(File),
    Export(Range),
}

pub enum Ans {
    /// Newest first, and whether there are older lines.
    Logs(Vec<LogLine>, bool),
    /// Where the file was saved.
    Saved(String),
    Exporting,
}

/// One log line: the server's JSON format, or plain text kept whole. The other JSON fields (the error, the path) follow the message.
fn line(raw: &str) -> LogLine {
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::Object(o)) => {
            let get = |k: &str, max| o.get(k).map_or(String::new(), |v| cl(v, max));
            let mut message = get("msg", MSG_MAX);
            for (k, v) in o.iter().filter(|(k, _)| !["timestamp", "level", "msg", "caller"].contains(&k.as_str())).take(20) {
                let v = v.as_str().map_or_else(|| v.to_string(), str::to_string);
                message.push_str(&format!(" {k}={v}"));
            }
            LogLine { time: get("timestamp", 40), level: get("level", 10).to_ascii_lowercase(), message: cl(&Value::from(message), MSG_MAX), caller: get("caller", 120) }
        }
        _ => LogLine { message: cl(&Value::from(raw), MSG_MAX), ..Default::default() },
    }
}

/// `GET /logs` answers a list of strings, oldest first.
fn lines(v: &Value) -> Result<Ans, String> {
    let all = v.as_array().ok_or("unexpected answer")?;
    let shown = all.iter().rev().take(PER_PAGE).filter_map(Value::as_str).filter(|s| !s.trim().is_empty()).map(line).collect();
    Ok(Ans::Logs(shown, all.len() >= PER_PAGE))
}

fn save(c: &Client, file: File) -> Result<Ans, String> {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let (path, name) = match file {
        File::Log => ("/logs/download", format!("mattermost-logs-{stamp}.log")),
        File::SupportPacket => ("/system/support_packet", format!("mattermost-support-packet-{stamp}.zip")),
    };
    let dir = crate::files::downloads_dir().ok_or("there is no Downloads folder")?;
    let (saved, _) = crate::files::save_with(&dir, true, &name, false, |f| {
        // both hold private server data: readable by the owner only
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        c.download_admin(path, DOWNLOAD_MAX, f).map(|_| ()).map_err(|e| std::io::Error::other(e.to_string()))
    })
    .map_err(|e| e.to_string())?; // the server's own words: "no permission" and "no licence" are both 403
    Ok(Ans::Saved(saved.display().to_string()))
}

/// Runs on a worker thread.
pub fn fetch(c: &Client, req: Req) -> Result<Ans, String> {
    let err = |e: Box<dyn std::error::Error>| friendly(&e.to_string(), FORBIDDEN);
    match req {
        Req::Logs(page) => lines(&c.get_value(&format!("/logs?page={page}&logs_per_page={PER_PAGE}")).map_err(err)?),
        Req::Download(file) => save(c, file),
        // a refusal here (no licence, not an administrator) is shown in the server's words
        Req::Export(range) => c.post_value(&format!("/reports/users/export?date_range={}", range.value()), serde_json::json!({})).map(|_| Ans::Exporting).map_err(|e| e.to_string()),
    }
}

#[derive(Default)]
pub struct State {
    count: u64,
    page: u32,
    logs: Slot<(Vec<LogLine>, bool)>,
    level: Level,
    /// The line clicked, shown whole.
    picked: Option<LogLine>,
    file: Slot<String>,
    range: Range,
    export: Slot<()>,
    confirm: Option<Confirm>,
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
        let wrong = || "unexpected answer".to_string();
        if seq == self.logs.seq {
            self.logs.data = Some(r.and_then(|a| match a {
                Ans::Logs(l, more) => Ok((l, more)),
                _ => Err(wrong()),
            }));
        } else if seq == self.file.seq {
            self.file.data = Some(r.and_then(|a| match a {
                Ans::Saved(p) => Ok(p),
                _ => Err(wrong()),
            }));
        } else if seq == self.export.seq {
            self.export.data = Some(r.and_then(|a| match a {
                Ans::Exporting => Ok(()),
                _ => Err(wrong()),
            }));
        }
    }

    fn ask_logs(&mut self) -> (u64, Req) {
        self.picked = None;
        self.logs.ask(&mut self.count, Req::Logs(self.page))
    }

    /// Fixture lines for the screenshot harness.
    pub fn demo(&mut self) {
        let (seq, req) = self.ask_logs();
        self.apply(seq, demo_answer(&req));
    }

    pub fn confirm_open(&self) -> bool {
        self.confirm.is_some()
    }

    /// The export button and its outcome, above the Users list.
    pub fn export_bar(&mut self, ui: &mut egui::Ui, server: &str) {
        let busy = self.export.seq != 0 && self.export.data.is_none();
        ui.horizontal_wrapped(|ui| {
            combo(ui, "admin_export_range", &mut self.range, &Range::ITEMS);
            if ui.add_enabled(!busy, egui::Button::new("Export user report…")).clicked() {
                let dates = Range::ITEMS.iter().find(|(r, _)| *r == self.range).map_or("", |(_, l)| l);
                let effect = "The server makes a CSV of all users and sends it to you as a direct message from the system bot.";
                self.confirm = Some(Confirm::new(server, "Export", "the user report", effect).button("Export").details(vec![format!("Activity dates: {dates}")]));
            }
        });
        match &self.export.data {
            Some(Ok(())) => {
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
        let mut c = self.confirm.take()?;
        if !may {
            return None;
        }
        match c.show(ui) {
            Answer::Pending => {
                self.confirm = Some(c);
                None
            }
            Answer::Confirmed => Some(self.export.ask(&mut self.count, Req::Export(self.range))),
            Answer::Cancelled => None,
        }
    }
}

/// The page. Returns the request to send, if one is due.
pub fn view(ui: &mut egui::Ui, st: &mut State, is_admin: bool) -> Option<(u64, Req)> {
    ui.heading("Server Logs");
    ui.label(RichText::new("Read-only. Newest lines first. Logs can hold private data: take care where you keep them.").color(pal().muted));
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
        if is_admin && ui.add_enabled(!busy, egui::Button::new("Download support packet")).clicked() {
            out = Some(st.file.ask(&mut st.count, Req::Download(File::SupportPacket)));
        }
    });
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
    combo(ui, "admin_log_level", &mut st.level, &Level::ITEMS);
    let (rows, more) = list::loaded(ui, &st.logs.data).map(|(l, more)| (l.iter().filter(|l| st.level.shows(&l.level)).collect::<Vec<_>>(), *more))?;
    ui.label(RichText::new(if rows.is_empty() { "No lines on this page match." } else { "Click a line to read it whole." }).color(pal().muted));
    let row = |l: &&LogLine| Line { cells: vec![l.time.get(5..19).unwrap_or(&l.time).to_string(), l.level.clone(), l.message.clone(), l.caller.clone()], dim: false, hover: l.message.clone(), label: format!("{} {} {}", l.time, l.level, l.message) };
    if let Some(i) = table(ui, "admin_log_rows", &["Time", "Level", "Message", "Caller"], &[0.26, 0.11, 0.47, 0.16], &rows, row) {
        st.picked = Some(rows[i].clone());
    }
    let mut to = None;
    ui.horizontal(|ui| {
        if ui.add_enabled(st.page > 0, egui::Button::new("‹ Newer")).clicked() {
            to = Some(st.page - 1);
        }
        ui.label(format!("Page {}", st.page + 1));
        if ui.add_enabled(more, egui::Button::new("Older ›")).clicked() {
            to = Some(st.page + 1);
        }
    });
    if let Some(p) = &st.picked {
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(format!("{} {} {}\n{}", p.time, p.level, p.caller, p.message)).monospace()).wrap());
    }
    if let Some(page) = to {
        st.page = page;
        out = Some(st.ask_logs());
    }
    out
}

/// What demo mode (which sends no requests and writes no files) answers.
pub fn demo_answer(req: &Req) -> Result<Ans, String> {
    match req {
        Req::Logs(_) => lines(&serde_json::json!([
            r#"{"timestamp":"2026-12-24 09:00:01.000 Z","level":"info","msg":"Server is listening","caller":"app/server.go:900"}"#,
            r#"{"timestamp":"2026-12-24 09:02:10.000 Z","level":"warn","msg":"SiteURL is not reachable","caller":"app/server.go:412"}"#,
            r#"{"timestamp":"2026-12-24 09:05:42.000 Z","level":"error","msg":"Failed to send email","caller":"app/email.go:77"}"#,
        ])),
        Req::Download(_) => Err("Demo mode: nothing was downloaded.".into()),
        Req::Export(_) => Err("Demo mode: nothing was sent.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lines_are_newest_first_cleaned_and_capped() {
        let long = format!(r#"{{"level":"ERROR","msg":"a\u202eb\n{}"}}"#, "x".repeat(5000));
        let Ok(Ans::Logs(l, more)) = lines(&json!(["plain text", 7, "", long])) else { panic!() };
        assert_eq!((l.len(), more), (2, false));
        assert_eq!(l[0].level, "error");
        assert!(l[0].message.starts_with("ab x") && l[0].message.chars().count() <= MSG_MAX + 1);
        assert_eq!(l[1].message, "plain text");
        assert!(lines(&Value::Null).is_err());
        let many: Vec<String> = (0..PER_PAGE + 5).map(|i| i.to_string()).collect();
        let Ok(Ans::Logs(l, true)) = lines(&json!(many)) else { panic!() };
        assert_eq!((l.len(), l[0].message.as_str()), (PER_PAGE, "204"));
    }

    #[test]
    fn the_other_fields_of_a_line_are_kept() {
        let l = line(r#"{"level":"error","msg":"failed","error":"refused\u202e","status":500,"timestamp":"t"}"#);
        assert_eq!(l.message, "failed error=refused status=500");
    }

    #[test]
    fn the_level_filter_groups_the_server_levels() {
        assert!(Level::All.shows("") && Level::Error.shows("fatal") && Level::Debug.shows("trace"));
        assert!(!Level::Error.shows("warn") && !Level::Warn.shows("") && !Level::Info.shows("error"));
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
