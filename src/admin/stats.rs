// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The read-only report pages of the Admin console (spec 060): Edition and License, Site Statistics, Team Statistics and Workspace Optimization
//! (whose checks are in `checks.rs`).
//! Every answer is a list of label and value lines. Server data is hostile: text is cleaned and capped, numbers that are missing, negative
//! or not numbers show as "Not available", and only the named fields are read (the license's customer email and id are not).
//! Nothing here changes anything on the server. The advanced counts are asked for only on request (FR-012).
//! shortcut: the team picker holds the first 200 teams; add a search box if a server has more.
use super::charts::{self, Chart};
use super::checks::{self, Check};
use super::list::{self, cl, friendly, page_of, reason, title};
use super::teams;
use crate::api::{Client, safe_id};
use crate::media::human_size;
use crate::settings::pal;
use eframe::egui::{self, RichText};
use serde_json::Value;

pub(super) const FORBIDDEN: &str = "The server does not let you see this. Ask a system administrator for permission.";
const TEAMS_MAX: usize = 200;
/// Names in each of the team's two user lists.
const USERS_MAX: usize = 5;
const NA: &str = "Not available";

pub type Lines = Vec<(&'static str, String)>;

pub enum Req {
    Edition,
    Site,
    Advanced,
    Teams,
    Team(String),
    /// The daily charts of a team, or of the whole server (empty).
    Charts(String),
    Checks,
}

pub enum Ans {
    Lines(Lines),
    /// (id, title) of the teams to pick from, and whether there are more.
    Teams(Vec<(String, String)>, bool),
    Charts(Vec<Chart>),
    Checks(Vec<Check>),
}

/// A number of an analytics answer (`[{name, value}]`); the server sends -1 for what it did not count.
pub(super) fn number(rows: &Value, name: &str) -> Option<u64> {
    let v = rows.as_array()?.iter().take(50).find(|r| r["name"] == name)?["value"].as_f64()?;
    (v >= 0.0 && v.is_finite()).then_some(v as u64)
}

fn counts(rows: &Value, names: &[(&'static str, &str)]) -> Lines {
    names.iter().map(|&(label, name)| (label, number(rows, name).map_or(NA.into(), |n| n.to_string()))).collect()
}

fn site_lines(rows: &Value) -> Lines {
    counts(rows, &[
        ("Activated users", "unique_user_count"),
        ("Deactivated users", "inactive_user_count"),
        ("Teams", "team_count"),
        ("Public channels", "channel_open_count"),
        ("Private channels", "channel_private_count"),
        ("Posts", "post_count"),
        ("Daily active users", "daily_active_users"),
        ("Monthly active users", "monthly_active_users"),
        ("WebSocket connections", "total_websocket_connections"),
        ("Master database connections", "total_master_db_connections"),
        ("Replica database connections", "total_read_db_connections"),
    ])
}

fn advanced_lines(rows: &Value) -> Lines {
    let mut l = counts(rows, &[("Sessions", "session_count"), ("Commands", "command_count"), ("Incoming webhooks", "incoming_webhook_count"), ("Outgoing webhooks", "outgoing_webhook_count"), ("Files", "total_file_count")]);
    let size = number(rows, "total_file_size").map_or(NA.into(), |n| human_size(i64::try_from(n).unwrap_or(i64::MAX)));
    l.push(("Total file size", size));
    l
}

/// A team's own counts: only these four of `standard` are per team (the others stay server-wide), plus the member counts.
fn team_lines(rows: &Value, stats: Result<&Value, String>) -> Lines {
    let mut l = counts(rows, &[("Activated users", "unique_user_count"), ("Public channels", "channel_open_count"), ("Private channels", "channel_private_count"), ("Posts", "post_count")]);
    let members = match stats {
        Ok(s) => match (s["total_member_count"].as_u64(), s["active_member_count"].as_u64()) {
            (Some(all), Some(active)) => format!("{all} ({active} active)"),
            _ => NA.into(),
        },
        Err(why) => format!("{NA} ({why})"),
    };
    l.push(("Members", members));
    l
}

/// The usernames of one `GET /users` answer, cleaned, on one line.
fn names(users: Result<Value, String>) -> String {
    match users {
        Ok(v) => match v.as_array() {
            Some(a) => {
                let n: Vec<String> = a.iter().take(USERS_MAX).map(|u| cl(&u["username"], 64)).filter(|s| !s.is_empty()).collect();
                if n.is_empty() { "-".into() } else { n.join(", ") }
            }
            None => NA.into(),
        },
        Err(why) => format!("{NA} ({why})"),
    }
}

/// The edition and license as the server tells them. `license` is the flat string map of `/license/client`; `server` the client config
/// (version) and `ping` the health answer, both best effort.
fn edition_lines(license: &Value, server: Result<&Value, String>, ping: Result<&Value, String>) -> Lines {
    let text = |v: &Value| Some(cl(v, 100)).filter(|s| !s.is_empty());
    let licensed = license["IsLicensed"] == "true";
    let edition = match (licensed, server.as_ref().ok().and_then(|s| s["BuildEnterpriseReady"].as_str())) {
        (true, _) => text(&license["SkuName"]).or_else(|| text(&license["SkuShortName"])).unwrap_or_else(|| "Licensed".into()),
        (false, Some("true")) => "Unlicensed (Enterprise build)".into(),
        (false, Some("false")) => "Team Edition".into(),
        _ => "Unlicensed".into(),
    };
    let mut l: Lines = vec![("Edition", edition)];
    let version = |s: &Value| text(&s["Version"]).unwrap_or_else(|| NA.into());
    match &server {
        Ok(s) => l.push(("Server version", version(s))),
        Err(why) => l.push(("Server version", format!("{NA} ({why})"))),
    }
    if let Ok(s) = &server {
        l.extend([("Build number", "BuildNumber"), ("Build date", "BuildDate"), ("Build hash", "BuildHash")].into_iter().filter_map(|(label, k)| Some((label, text(&s[k])?))));
    }
    l.push(("Server health", match ping {
        Ok(p) => text(&p["status"]).unwrap_or_else(|| NA.into()),
        // the server answers 500 when it finds itself unhealthy
        Err(why) if crate::api::status(&why) == Some(500) => "Unhealthy".into(),
        Err(why) => format!("{NA} ({why})"),
    }));
    if licensed {
        let date = |k: &str| license[k].as_str().and_then(|s| s.parse::<i64>().ok()).filter(|n| *n > 0).map(list::day);
        l.extend([("Licensed to", text(&license["Name"])), ("Company", text(&license["Company"])), ("Licensed users", text(&license["Users"])), ("Starts", date("StartsAt")), ("Expires", date("ExpiresAt"))].into_iter().filter_map(|(label, v)| Some((label, v?))));
        if license["IsTrial"] == "true" {
            l.push(("Trial", "Yes".into()));
        }
    }
    l
}

/// A 2xx answer that is not JSON (cut off, a proxy's page) arrives as null: an error, not "unlicensed".
fn licensed_answer(v: Value) -> Result<Value, String> {
    if v["IsLicensed"].is_string() { Ok(v) } else { Err("unexpected answer".into()) }
}

/// The team picker's list; an answer without a list is an error, not "no teams".
fn team_choices(v: &Value) -> Result<Ans, String> {
    if !v.is_array() && !v["teams"].is_array() {
        return Err("unexpected answer".into());
    }
    let (rows, more) = page_of(v, "teams", 0, TEAMS_MAX, teams::row);
    let teams = rows.into_iter().map(|r| {
        let name = title(&r.display_name, &r.name).to_string();
        (r.id, if r.archived { format!("{name} (archived)") } else { name })
    });
    Ok(Ans::Teams(teams.collect(), more))
}

/// Runs on a worker thread.
pub fn fetch(c: &Client, req: Req) -> Result<Ans, String> {
    let get = |path: &str| c.get_value(path).map_err(|e| friendly(&e.to_string(), FORBIDDEN));
    let best = |path: &str| c.get_value(path).map_err(|e| reason(&e.to_string()));
    Ok(Ans::Lines(match req {
        Req::Edition => {
            let license = licensed_answer(get("/license/client?format=old")?)?;
            let (server, ping) = (best("/config/client?format=old"), best("/system/ping"));
            edition_lines(&license, server.as_ref().map_err(Clone::clone), ping.as_ref().map_err(Clone::clone))
        }
        Req::Site => site_lines(&get("/analytics/old?name=standard")?),
        Req::Advanced => advanced_lines(&get("/analytics/old?name=extra_counts")?),
        Req::Teams => return team_choices(&get(&format!("/teams?page=0&per_page={TEAMS_MAX}&include_total_count=true"))?),
        Req::Team(id) => {
            let id = safe_id(&id).map_err(|e| e.to_string())?;
            let rows = get(&format!("/analytics/old?name=standard&team_id={id}"))?;
            let stats = best(&format!("/teams/{id}/stats"));
            let mut lines = team_lines(&rows, stats.as_ref().map_err(Clone::clone));
            for (label, sort) in [("Recently active", "last_activity_at"), ("Newest users", "create_at")] {
                lines.push((label, names(best(&format!("/users?in_team={id}&sort={sort}&page=0&per_page={USERS_MAX}")))));
            }
            lines
        }
        Req::Checks => return checks::fetch(c).map(Ans::Checks),
        Req::Charts(id) => {
            let team = if id.is_empty() { String::new() } else { format!("&team_id={}", safe_id(&id).map_err(|e| e.to_string())?) };
            return Ok(Ans::Charts(charts::KINDS.iter().map(|(title, name)| Chart::new(title, best(&format!("/analytics/old?name={name}{team}")))).collect()));
        }
    }))
}

/// One request's answer: only the answer to the newest request is kept.
pub(super) struct Slot<T> {
    /// The number of the request waited for (0: none was sent).
    pub seq: u64,
    pub data: Option<Result<T, String>>,
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Slot { seq: 0, data: None }
    }
}

impl<T> Slot<T> {
    pub fn ask<Q>(&mut self, count: &mut u64, req: Q) -> (u64, Q) {
        *count += 1;
        (self.seq, self.data) = (*count, None);
        (*count, req)
    }

    /// Takes the answer to request `seq` if this slot waits for it: `get` picks its kind of answer.
    pub fn take<A>(&mut self, seq: u64, r: &mut Option<Result<A, String>>, get: impl FnOnce(A) -> Option<T>) {
        if seq == self.seq && let Some(r) = r.take() {
            self.data = Some(r.and_then(|a| get(a).ok_or_else(|| "unexpected answer".into())));
        }
    }
}

#[derive(Default)]
pub struct StatsState {
    count: u64,
    edition: Slot<Lines>,
    site: Slot<Lines>,
    advanced: Slot<Lines>,
    teams: Slot<(Vec<(String, String)>, bool)>,
    /// The picked team's id.
    pick: String,
    team: Slot<Lines>,
    /// Of the whole server, and of the picked team.
    charts: [Slot<Vec<Chart>>; 2],
    checks: Slot<Vec<Check>>,
}

impl StatsState {
    /// Forgets everything but the count, so that an answer still on its way is ignored.
    pub fn reset(&mut self) {
        *self = StatsState { count: self.count, ..Default::default() };
    }

    pub fn apply(&mut self, seq: u64, r: Result<Ans, String>) {
        let mut r = Some(r);
        self.teams.take(seq, &mut r, |a| if let Ans::Teams(t, more) = a { Some((t, more)) } else { None });
        for slot in [&mut self.edition, &mut self.site, &mut self.advanced, &mut self.team] {
            slot.take(seq, &mut r, |a| if let Ans::Lines(l) = a { Some(l) } else { None });
        }
        self.checks.take(seq, &mut r, |a| if let Ans::Checks(c) = a { Some(c) } else { None });
        for slot in &mut self.charts {
            slot.take(seq, &mut r, |a| if let Ans::Charts(c) = a { Some(c) } else { None });
        }
    }

    /// Fixture charts for the screenshot harness: they wait for a button, all else is asked for and answered over the first frames.
    #[cfg(any(test, feature = "demo"))]
    pub fn demo(&mut self) {
        self.pick = "t0".into(); // (choosing a team drops its charts)
        self.charts = [(); 2].map(|()| Slot { seq: u64::MAX, data: Some(Ok(charts::demo())) });
    }
}

/// What demo mode (which sends no requests) answers to a request.
pub fn demo_answer(req: &Req) -> Ans {
    let n = |v: &[(&str, u64)]| Value::Array(v.iter().map(|(k, v)| serde_json::json!({"name": k, "value": v})).collect());
    let rows = n(&[("unique_user_count", 42), ("inactive_user_count", 3), ("team_count", 4), ("channel_open_count", 31), ("channel_private_count", 12), ("post_count", 18_204), ("daily_active_users", 27), ("monthly_active_users", 40), ("total_websocket_connections", 51), ("total_master_db_connections", 9), ("total_read_db_connections", 0)]);
    Ans::Lines(match req {
        Req::Edition => {
            let license = serde_json::json!({"IsLicensed": "true", "SkuName": "Mattermost Entry", "Company": "Demo Company", "Users": "250"});
            let server = serde_json::json!({"Version": "11.0.0", "BuildNumber": "11.0.0", "BuildEnterpriseReady": "true"});
            edition_lines(&license, Ok(&server), Ok(&serde_json::json!({"status": "OK"})))
        }
        Req::Site => site_lines(&rows),
        Req::Advanced => advanced_lines(&n(&[("session_count", 63), ("command_count", 5), ("incoming_webhook_count", 3), ("outgoing_webhook_count", 1), ("total_file_count", 812), ("total_file_size", 734_003_200)])),
        Req::Teams => return Ans::Teams(vec![("t0".into(), "Engineering".into()), ("t1".into(), "Design".into())], false),
        Req::Checks => return Ans::Checks(checks::demo()),
        Req::Charts(_) => return Ans::Charts(charts::demo()),
        Req::Team(_) => team_lines(&rows, Ok(&serde_json::json!({"total_member_count": 19, "active_member_count": 17}))),
    })
}

fn head(ui: &mut egui::Ui, title: &str) {
    ui.heading(title);
    ui.label(RichText::new("Read-only: these are the server's figures.").color(pal().muted));
    ui.add_space(6.0);
}

/// One request's answer, asked for when the page is first drawn and again on `refresh`.
fn report<T>(ui: &mut egui::Ui, refresh: &str, slot: &mut Slot<T>, count: &mut u64, req: impl FnOnce() -> Req, draw: impl FnOnce(&mut egui::Ui, &T)) -> Option<(u64, Req)> {
    let again = slot.seq == 0 || (slot.data.is_some() && ui.button(refresh).clicked());
    let out = again.then(|| slot.ask(count, req()));
    if let Some(data) = list::loaded(ui, &slot.data) {
        draw(ui, data);
    }
    out
}

/// The same, but asked for only when "Load `what`" is pressed: the server counts more for these (FR-012).
fn on_request<T>(ui: &mut egui::Ui, what: &str, slot: &mut Slot<T>, count: &mut u64, req: impl FnOnce() -> Req, draw: impl FnOnce(&mut egui::Ui, &T)) -> Option<(u64, Req)> {
    ui.add_space(10.0);
    if slot.seq == 0 && !ui.button(format!("Load {what}")).clicked() {
        return None;
    }
    report(ui, &format!("Refresh {what}"), slot, count, req, draw)
}

fn draw_charts(ui: &mut egui::Ui, charts: &[Chart]) {
    charts.iter().for_each(|c| c.show(ui));
}

const TILE_W: f32 = 160.0;

/// Figures as tiles that wrap to the page's width.
fn tiles(ui: &mut egui::Ui, lines: &Lines) {
    // (a frame does not wrap by itself: the rows are cut here) a tile is its text's width plus margins and border
    let per_row = ((ui.available_width() + 8.0) / (TILE_W + 26.0 + 8.0)).floor().max(1.0) as usize;
    for row in lines.chunks(per_row) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for (name, value) in row {
                egui::Frame::new().fill(pal().panel).stroke(egui::Stroke::new(1.0, pal().border)).corner_radius(8).inner_margin(12.0).show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(TILE_W);
                        ui.add(egui::Label::new(RichText::new(*name).size(12.0).color(pal().muted)).truncate());
                        ui.add(egui::Label::new(RichText::new(value).size(20.0).strong().color(pal().text)).truncate());
                    });
                });
            }
        });
        ui.add_space(4.0);
    }
}

pub fn edition(ui: &mut egui::Ui, st: &mut StatsState) -> Option<(u64, Req)> {
    head(ui, "Edition and License");
    report(ui, "Refresh", &mut st.edition, &mut st.count, || Req::Edition, |ui, lines| list::grid(ui, "admin_edition", lines.iter().map(|(k, v)| (*k, v.clone()))))
}

pub fn site(ui: &mut egui::Ui, st: &mut StatsState) -> Option<(u64, Req)> {
    head(ui, "Site Statistics");
    let out = report(ui, "Refresh", &mut st.site, &mut st.count, || Req::Site, tiles);
    let more = on_request(ui, "advanced statistics", &mut st.advanced, &mut st.count, || Req::Advanced, tiles);
    let charts = on_request(ui, "charts", &mut st.charts[0], &mut st.count, || Req::Charts(String::new()), |ui, c| draw_charts(ui, c));
    out.or(more).or(charts)
}

pub fn workspace(ui: &mut egui::Ui, st: &mut StatsState) -> Option<(u64, Req)> {
    head(ui, "Workspace Optimization");
    report(ui, "Refresh", &mut st.checks, &mut st.count, || Req::Checks, |ui, c| checks::draw(ui, c))
}

pub fn team(ui: &mut egui::Ui, st: &mut StatsState) -> Option<(u64, Req)> {
    head(ui, "Team Statistics");
    if st.teams.seq == 0 {
        return Some(st.teams.ask(&mut st.count, Req::Teams));
    }
    if let Some(Err(_)) = &st.teams.data
        && ui.button("Try again").clicked()
    {
        return Some(st.teams.ask(&mut st.count, Req::Teams));
    }
    let (teams, more) = list::loaded(ui, &st.teams.data)?;
    let Some(first) = teams.first() else {
        ui.label("No teams.");
        return None;
    };
    let mut pick = if st.pick.is_empty() { first.0.clone() } else { st.pick.clone() };
    let shown = teams.iter().find(|t| t.0 == pick).map_or("", |t| &t.1);
    let r = egui::ComboBox::from_id_salt("admin_stats_team").selected_text(shown).width(260.0).show_ui(ui, |ui| {
        for (id, name) in teams {
            ui.selectable_value(&mut pick, id.clone(), name);
        }
    });
    crate::a11y::name(&r.response, "Team");
    if *more {
        ui.label(RichText::new(format!("Only the first {TEAMS_MAX} teams are listed.")).color(pal().muted));
    }
    ui.add_space(6.0);
    if pick != st.pick {
        st.pick = pick;
        (st.team, st.charts[1]) = Default::default(); // the old team's figures are not shown under the new name
    }
    let out = report(ui, "Refresh", &mut st.team, &mut st.count, || Req::Team(st.pick.clone()), tiles);
    let charts = on_request(ui, "charts", &mut st.charts[1], &mut st.count, || Req::Charts(st.pick.clone()), |ui, c| draw_charts(ui, c));
    out.or(charts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn get<'a>(l: &'a Lines, k: &str) -> Option<&'a str> {
        l.iter().find(|(a, _)| *a == k).map(|(_, v)| v.as_str())
    }

    #[test]
    fn missing_negative_and_hostile_numbers_are_not_available() {
        let rows = json!([{"name": "post_count", "value": 12.0}, {"name": "team_count", "value": -1}, {"name": "unique_user_count", "value": "9"}]);
        let l = site_lines(&rows);
        assert_eq!((get(&l, "Posts"), get(&l, "Teams"), get(&l, "Activated users"), get(&l, "Public channels")), (Some("12"), Some(NA), Some(NA), Some(NA)));
        assert!(site_lines(&json!({"name": "post_count"})).iter().all(|(_, v)| v == NA));
        assert_eq!(get(&advanced_lines(&json!([{"name": "total_file_size", "value": 2048}])), "Total file size"), Some(human_size(2048).as_str()));
    }

    #[test]
    fn team_lines_leave_out_server_wide_figures() {
        let l = team_lines(&json!([{"name": "team_count", "value": 4}]), Err("no permission".into()));
        assert_eq!(get(&l, "Teams"), None);
        assert_eq!(get(&l, "Members"), Some("Not available (no permission)"));
        assert_eq!(get(&team_lines(&json!([]), Ok(&json!({"total_member_count": 7, "active_member_count": 5}))), "Members"), Some("7 (5 active)"));
    }

    #[test]
    fn user_lists_are_cleaned_capped_and_honest() {
        let many: Vec<Value> = (0..9).map(|i| json!({"username": format!("u{i}\u{202e}"), "email": "a@b.c"})).collect();
        assert_eq!(names(Ok(json!(many))), "u0, u1, u2, u3, u4");
        assert_eq!(names(Ok(json!([]))), "-");
        assert_eq!(names(Ok(Value::Null)), NA);
        assert_eq!(names(Err("no permission".into())), "Not available (no permission)");
    }

    #[test]
    fn the_edition_is_honest_and_the_email_is_never_shown() {
        let server = json!({"Version": "11.0.0\u{202e}", "BuildEnterpriseReady": "true"});
        let l = edition_lines(&json!({"IsLicensed": "false"}), Ok(&server), Err("500".into()));
        assert_eq!((get(&l, "Edition"), get(&l, "Server version"), get(&l, "Licensed to")), (Some("Unlicensed (Enterprise build)"), Some("11.0.0"), None));
        assert_eq!(get(&l, "Server health"), Some("Unhealthy"));
        assert_eq!(get(&edition_lines(&json!({}), Ok(&json!({"BuildEnterpriseReady": "false"})), Ok(&json!({}))), "Edition"), Some("Team Edition"));
        assert_eq!(get(&edition_lines(&json!({}), Err("x".into()), Err("x".into())), "Edition"), Some("Unlicensed"));
        // a sanitised license (no right to read it) has no name, SKU name or dates: the short SKU name is used
        let l = edition_lines(&json!({"IsLicensed": "true", "SkuShortName": "entry", "Email": "a@b.c", "Id": "secretid", "ExpiresAt": "junk"}), Err("x".into()), Err("x".into()));
        assert_eq!((get(&l, "Edition"), get(&l, "Expires")), (Some("entry"), None));
        assert!(!format!("{l:?}").contains("a@b.c") && !format!("{l:?}").contains("secretid"));
    }

    #[test]
    fn a_null_answer_is_an_error_and_a_missing_version_is_said() {
        assert!(licensed_answer(Value::Null).is_err() && licensed_answer(json!({"IsLicensed": "false"})).is_ok());
        assert!(team_choices(&Value::Null).is_err() && team_choices(&json!({"teams": []})).is_ok());
        assert_eq!(get(&edition_lines(&json!({"IsLicensed": "false"}), Ok(&Value::Null), Err("x".into())), "Server version"), Some(NA));
    }

    #[test]
    fn answers_go_to_their_own_slot_and_old_ones_are_dropped() {
        let mut s = StatsState::default();
        let (old, _) = s.site.ask(&mut s.count, Req::Site);
        s.reset();
        let (new, _) = s.site.ask(&mut s.count, Req::Site);
        let (adv, _) = s.advanced.ask(&mut s.count, Req::Advanced);
        s.apply(old, Err("late".into()));
        assert!(s.site.data.is_none());
        s.apply(adv, Ok(Ans::Lines(vec![("a", "1".into())])));
        assert!(s.site.data.is_none() && s.advanced.data.is_some());
        s.apply(new, Err("boom".into()));
        assert_eq!(s.site.data, Some(Err("boom".into())));
    }

    #[test]
    fn pages_ask_once_and_a_new_team_is_asked_for() {
        let ctx = egui::Context::default();
        let mut s = StatsState::default();
        let run = |s: &mut StatsState, page: fn(&mut egui::Ui, &mut StatsState) -> Option<(u64, Req)>| {
            let mut asked = None;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| asked = page(ui, s));
            out.textures_delta.clear();
            asked
        };
        for page in [edition, site, workspace] {
            assert!(run(&mut s, page).is_some());
            assert!(run(&mut s, page).is_none());
        }
        let (n, _) = run(&mut s, team).expect("the team list");
        assert!(run(&mut s, team).is_none());
        s.apply(n, Ok(Ans::Teams(vec![("a1".into(), "A".into())], true)));
        assert!(matches!(run(&mut s, team), Some((_, Req::Team(id))) if id == "a1"));
        assert!(run(&mut s, team).is_none());
        // charts wait for their button; a new team drops the old one's
        let (seq, _) = s.charts[1].ask(&mut s.count, Req::Charts("a1".into()));
        s.apply(seq, Ok(Ans::Charts(charts::demo())));
        assert!(matches!(&s.charts[1].data, Some(Ok(c)) if c.len() == 3) && s.charts[0].data.is_none());
        s.demo();
        for page in [edition, site, team, workspace] {
            assert!(run(&mut s, page).is_none());
        }
    }

    #[test]
    fn the_screenshot_scenes_show_figures_and_charts() {
        let ctx = egui::Context::default();
        for scene in ["adminedition", "adminstats", "adminteamstats", "adminworkspace"] {
            let mut app = crate::demo::app(&ctx, scene);
            for _ in 0..16 {
                crate::demo::frame(&mut app, vec![]);
                app.demo_tick(&ctx);
            }
            let s = &app.admin.stats;
            let full = match scene {
                "adminedition" => matches!(s.edition.data, Some(Ok(_))),
                "adminstats" => matches!((&s.site.data, &s.charts[0].data), (Some(Ok(_)), Some(Ok(_)))),
                "adminteamstats" => matches!((&s.team.data, &s.charts[1].data), (Some(Ok(_)), Some(Ok(_)))),
                _ => matches!(s.checks.data, Some(Ok(_))),
            };
            assert!(full, "{scene}");
        }
    }
}
