// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Permissions page of the Admin console (spec 060), read-only: what each role may do in the system scheme and in the team override
//! schemes (`POST /roles/names`, `GET /schemes`), and a channel's moderation (`GET /channels/{id}/moderations`, licensed servers only).
//! Server data is hostile: names are checked and capped. Nothing here changes anything on the server.
//! shortcut: the first 60 team schemes and 50 channel search results; `sysconsole_*` permissions are left out (the System Roles page's job).
use super::channels;
use super::list::{self, Line, cl, friendly, table, title, col, Col};
use super::perms::role_names;
use super::stats::Slot;
use crate::api::{Client, safe_id};
use crate::settings::pal;
use eframe::egui::{self, RichText};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const FORBIDDEN: &str = "You do not have permission to see this. Ask a system administrator for the Permissions read permission.";
const SCHEMES_MAX: usize = 60;
const PERMS_MAX: usize = 1000;

const HEADS: [&str; 6] = ["Permission", "Guest", "Member", "Channel", "Team", "System"];
/// The same columns in full, for hover text and screen readers.
const WHO: [&str; 5] = ["guests", "members", "channel admins", "team admins", "system admins"];

/// One scheme: its roles by column (guests, members, channel admins, team admins, system admins).
#[derive(Clone, Debug, PartialEq)]
pub struct Scheme {
    pub id: String,
    pub title: String,
    roles: [Vec<String>; 5],
}

fn system_scheme() -> Scheme {
    let r = |names: &[&str]| names.iter().map(|s| s.to_string()).collect();
    Scheme { id: String::new(), title: "System scheme".into(), roles: [r(&["system_guest", "team_guest", "channel_guest"]), r(&["system_user", "team_user", "channel_user"]), r(&["channel_admin"]), r(&["team_admin"]), r(&["system_admin"])] }
}

fn scheme(v: &Value) -> Option<Scheme> {
    let id = safe_id(v["id"].as_str()?).ok()?.to_string();
    let r = |keys: &[&str]| keys.iter().flat_map(|k| role_names(v[*k].as_str().unwrap_or("")).into_iter().take(1)).collect();
    let roles = [r(&["default_team_guest_role", "default_channel_guest_role"]), r(&["default_team_user_role", "default_channel_user_role"]), r(&["default_channel_admin_role"]), r(&["default_team_admin_role"]), Vec::new()];
    Some(Scheme { id, title: title(&cl(&v["display_name"], 64), &cl(&v["name"], 64)).to_string(), roles })
}

/// A permission as words, and which columns have it.
#[derive(Clone, Debug, PartialEq)]
pub struct Perm {
    name: String,
    has: [bool; 5],
}

/// "create_public_channel" as "Create public channel".
fn words(name: &str) -> String {
    let s = name.replace('_', " ");
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// The table of a scheme from the answer of `POST /roles/names`.
fn matrix(s: &Scheme, answer: &Value) -> Result<Vec<Perm>, String> {
    let roles = answer.as_array().ok_or("unexpected answer")?;
    let mut all: BTreeMap<String, [bool; 5]> = BTreeMap::new();
    for role in roles.iter().take(20) {
        let Some(name) = role["name"].as_str() else { continue };
        let columns: Vec<usize> = (0..5).filter(|&i| s.roles[i].iter().any(|r| r == name)).collect();
        for p in role["permissions"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            let ok = !p.is_empty() && p.len() <= 100 && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
            if ok && !p.starts_with("sysconsole_") && (all.len() < PERMS_MAX || all.contains_key(p)) {
                let has = all.entry(p.to_string()).or_default();
                columns.iter().for_each(|&i| has[i] = true);
            }
        }
    }
    Ok(all.into_iter().map(|(name, has)| Perm { name: words(&name), has }).collect())
}

/// One moderated permission of a channel: "Yes", "No", "-" (not offered), "(locked)" when the scheme does not let it be changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Moderation {
    name: String,
    members: String,
    guests: String,
}

fn moderations(v: &Value) -> Result<Vec<Moderation>, String> {
    let cell = |r: &Value| match (r["value"].as_bool(), r["enabled"].as_bool()) {
        (Some(v), e) => format!("{}{}", if v { "Yes" } else { "No" }, if e == Some(false) { " (locked)" } else { "" }),
        _ => "-".into(),
    };
    let rows = v.as_array().ok_or("unexpected answer")?;
    Ok(rows.iter().take(20).map(|m| Moderation { name: words(&cl(&m["name"], 64)), members: cell(&m["roles"]["members"]), guests: cell(&m["roles"]["guests"]) }).collect())
}

pub enum Req {
    Schemes,
    /// The roles of one scheme, and the names of the teams that use it (none for the system scheme).
    Roles(Box<Scheme>),
    Channels(String),
    Moderations(String),
}

pub enum Ans {
    Schemes(Vec<Scheme>),
    /// The table, and the teams using the scheme ("" for the system scheme).
    Roles(Vec<Perm>, String),
    Channels(Vec<channels::Row>),
    Moderations(Vec<Moderation>),
}

/// Runs on a worker thread.
pub fn fetch(c: &Client, req: Req) -> Result<Ans, String> {
    let err = |e: Box<dyn std::error::Error>| friendly(&e.to_string(), FORBIDDEN);
    Ok(match req {
        Req::Schemes => {
            let v = c.get_value(&format!("/schemes?scope=team&page=0&per_page={SCHEMES_MAX}")).map_err(err)?;
            Ans::Schemes(v.as_array().ok_or("unexpected answer")?.iter().filter_map(scheme).take(SCHEMES_MAX).collect())
        }
        Req::Roles(s) => {
            let names: Vec<&String> = s.roles.iter().flatten().collect();
            let table = matrix(&s, &c.post_value("/roles/names", json!(names)).map_err(err)?)?;
            let mut teams = String::new();
            if !s.id.is_empty() {
                // best effort: it needs the Teams read permission
                let id = safe_id(&s.id).map_err(|e| e.to_string())?;
                teams = match c.get_value(&format!("/schemes/{id}/teams?page=0&per_page=50")) {
                    Ok(v) => v.as_array().into_iter().flatten().take(50).map(|t| cl(&t["display_name"], 64)).collect::<Vec<_>>().join(", "),
                    Err(e) => format!("not available ({})", list::reason(&e.to_string())),
                };
                if teams.is_empty() {
                    teams = "none".into();
                }
            }
            Ans::Roles(table, teams)
        }
        Req::Channels(term) => {
            let q = channels::Query { term, ..Default::default() };
            let v = c.post_value("/channels/search", channels::search_body(&q)).map_err(err)?;
            Ans::Channels(list::page_of(&v, "channels", 0, list::PER_PAGE, channels::row).0)
        }
        Req::Moderations(id) => {
            let id = safe_id(&id).map_err(|e| e.to_string())?;
            // without a licence the server refuses with 403: its own words say so
            let v = c.get_value(&format!("/channels/{id}/moderations")).map_err(|e| e.to_string())?;
            Ans::Moderations(moderations(&v)?)
        }
    })
}

#[derive(Default)]
pub struct State {
    count: u64,
    schemes: Slot<Vec<Scheme>>,
    /// The id of the shown scheme ("" is the system scheme).
    pick: String,
    roles: Slot<(Vec<Perm>, String)>,
    filter: String,
    term: String,
    found: Slot<Vec<channels::Row>>,
    /// The name of the channel whose moderation is shown.
    channel: String,
    moderation: Slot<Vec<Moderation>>,
}

impl State {
    /// Forgets everything but the count, so that an answer still on its way is ignored.
    pub fn reset(&mut self) {
        *self = State { count: self.count, ..Default::default() };
    }

    pub fn apply(&mut self, seq: u64, r: Result<Ans, String>) {
        macro_rules! take {
            ($slot:ident, $p:pat => $v:expr) => {
                if seq == self.$slot.seq {
                    self.$slot.data = Some(r.and_then(|a| match a {
                        $p => Ok($v),
                        _ => Err("unexpected answer".into()),
                    }));
                    return;
                }
            };
        }
        take!(schemes, Ans::Schemes(s) => s);
        take!(roles, Ans::Roles(t, teams) => (t, teams));
        take!(found, Ans::Channels(c) => c);
        take!(moderation, Ans::Moderations(m) => m);
    }
}

/// The page. `channels_too`: I may read channels, so their moderation is offered. Returns the request to send, if one is due.
pub fn view(ui: &mut egui::Ui, st: &mut State, channels_too: bool) -> Option<(u64, Req)> {
    ui.heading("Permissions");
    ui.label(RichText::new("Read-only: which roles may do what.").color(pal().muted));
    ui.add_space(6.0);
    // one request a frame: the list first, then the shown scheme
    if st.schemes.seq == 0 {
        return Some(st.schemes.ask(&mut st.count, Req::Schemes));
    }
    let overrides: &[Scheme] = match &st.schemes.data {
        Some(Ok(s)) => s,
        _ => &[],
    };
    let system = system_scheme();
    let shown = overrides.iter().find(|s| s.id == st.pick).unwrap_or(&system);
    let mut pick = shown.id.clone();
    egui::ComboBox::from_id_salt("admin_scheme").selected_text(&shown.title).width(260.0).show_ui(ui, |ui| {
        for s in std::iter::once(&system).chain(overrides) {
            ui.selectable_value(&mut pick, s.id.clone(), &s.title);
        }
    });
    match &st.schemes.data {
        Some(Ok(s)) if s.is_empty() => {
            ui.label(RichText::new("No team override schemes (creating them needs a licence).").color(pal().muted));
        }
        Some(Err(e)) => {
            ui.colored_label(pal().danger, format!("Team override schemes: {e}"));
        }
        None => {
            ui.label(RichText::new("Loading team override schemes…").color(pal().muted));
        }
        _ => {}
    }
    if (matches!(st.schemes.data, Some(Err(_))) || matches!(st.roles.data, Some(Err(_)))) && ui.button("Try again").clicked() {
        st.roles = Slot::default(); // asked again on the next frame
        ui.ctx().request_repaint();
        return Some(st.schemes.ask(&mut st.count, Req::Schemes));
    }
    if pick != st.pick {
        st.pick = pick;
        st.roles = Slot::default();
    }
    let mut out = None;
    if st.roles.seq == 0 {
        let s = overrides.iter().find(|s| s.id == st.pick).unwrap_or(&system).clone();
        out = Some(st.roles.ask(&mut st.count, Req::Roles(Box::new(s))));
    }
    if let Some((perms, teams)) = list::loaded(ui, &st.roles.data) {
        if !st.pick.is_empty() {
            ui.add(egui::Label::new(format!("Teams using it: {teams}")).wrap());
        }
        ui.add(egui::TextEdit::singleline(&mut st.filter).hint_text("Filter permissions").char_limit(60).desired_width(220.0));
        let want = st.filter.trim().to_lowercase();
        let rows: Vec<&Perm> = perms.iter().filter(|p| want.is_empty() || p.name.to_lowercase().contains(&want)).collect();
        let columns = if st.pick.is_empty() { 5 } else { 4 };
        let row = |p: &&Perm| {
            let who: Vec<&str> = (0..columns).filter(|&i| p.has[i]).map(|i| WHO[i]).collect();
            let marks = p.has[..columns].iter().map(|&h| if h { "Yes".to_string() } else { "-".into() });
            let label = format!("{}: {}", p.name, if who.is_empty() { "nobody".into() } else { who.join(", ") });
            Line { cells: std::iter::once(p.name.clone()).chain(marks).collect(), dim: false, hover: label.clone(), label }
        };
        ui.label(RichText::new("Channel, Team and System are those administrators.").color(pal().muted));
        let cols: Vec<Col> = HEADS[..=columns].iter().enumerate().map(|(i, h)| if i == 0 { col(h, 220.0, 1.0, 0) } else { col(h, 70.0, 0.0, 0) }).collect();
        table(ui, "admin_perm_rows", &cols, &rows, row, None);
    }
    if channels_too {
        let asked = moderation_section(ui, st);
        out = out.or(asked);
    }
    out
}

fn moderation_section(ui: &mut egui::Ui, st: &mut State) -> Option<(u64, Req)> {
    ui.add_space(12.0);
    ui.label(RichText::new("Channel moderation").strong());
    ui.label(RichText::new("What members and guests may do in one channel. Needs a licensed server.").color(pal().muted));
    let mut out = None;
    ui.horizontal_wrapped(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut st.term).hint_text("Find a channel").char_limit(100).desired_width(220.0));
        if (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.button("Find").clicked() {
            (st.channel, st.moderation) = (String::new(), Slot::default());
            out = Some(st.found.ask(&mut st.count, Req::Channels(st.term.trim().to_string())));
        }
    });
    let mut picked = None;
    if st.found.seq != 0
        && st.channel.is_empty()
        && let Some(found) = list::loaded(ui, &st.found.data)
    {
        if found.is_empty() {
            ui.label("No channels match.");
        }
        egui::ScrollArea::vertical().id_salt("admin_mod_channels").max_height(160.0).show(ui, |ui| {
            for c in found {
                let name = format!("{} ({}, {})", title(&c.display_name, &c.name), c.team, c.kind.to_lowercase());
                if ui.selectable_label(false, &name).clicked() {
                    picked = Some((c.id.clone(), name));
                }
            }
        });
    }
    if let Some((id, name)) = picked {
        st.channel = name;
        out = Some(st.moderation.ask(&mut st.count, Req::Moderations(id)));
    }
    if !st.channel.is_empty() {
        ui.label(&st.channel);
        if let Some(rows) = list::loaded(ui, &st.moderation.data) {
            let row = |m: &Moderation| Line { cells: vec![m.name.clone(), m.members.clone(), m.guests.clone()], dim: false, hover: m.name.clone(), label: format!("{}: members {}, guests {}", m.name, m.members, m.guests) };
            table(ui, "admin_mod_rows", &[col("Permission", 220.0, 2.0, 0), col("Members", 90.0, 1.0, 0), col("Guests", 90.0, 1.0, 0)], rows, row, None);
        }
    }
    out
}

const DEMO_PERMS: [&str; 5] = ["create_post", "add_reaction", "create_public_channel", "manage_team", "manage_system"];

/// What demo mode (which sends no requests) answers.
pub fn demo_answer(req: &Req) -> Ans {
    match req {
        Req::Schemes => Ans::Schemes(scheme(&json!({"id": "s1", "display_name": "Restricted teams", "default_team_user_role": "team_user", "default_channel_user_role": "channel_user", "default_team_admin_role": "team_admin"})).into_iter().collect()),
        Req::Roles(s) => {
            let answer: Vec<Value> = s.roles.iter().enumerate().flat_map(|(i, names)| names.iter().map(move |n| json!({"name": n, "permissions": &DEMO_PERMS[..=i]}))).collect();
            Ans::Roles(matrix(s, &json!(answer)).unwrap_or_default(), if s.id.is_empty() { String::new() } else { "Design".into() })
        }
        Req::Channels(_) => Ans::Channels(channels::row(&json!({"id": "c1", "display_name": "Town Square", "type": "O", "team_display_name": "Engineering"})).into_iter().collect()),
        Req::Moderations(_) => Ans::Moderations(moderations(&json!([{"name": "create_post", "roles": {"members": {"value": true, "enabled": true}, "guests": {"value": false, "enabled": false}}}])).unwrap_or_default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_matrix_puts_each_role_in_its_column() {
        let s = system_scheme();
        let t = matrix(&s, &json!([
            {"name": "team_user", "permissions": ["create_post", "sysconsole_read_about", "Bad Name", 3]},
            {"name": "channel_admin", "permissions": ["create_post", "manage_channel_roles"]},
            {"name": "stranger", "permissions": ["delete_post"]},
        ]))
        .unwrap();
        let names: Vec<&str> = t.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Create post", "Delete post", "Manage channel roles"]);
        assert_eq!(t[0].has, [false, true, true, false, false]);
        assert_eq!(t[1].has, [false; 5]);
        assert!(matrix(&s, &Value::Null).is_err());
    }

    #[test]
    fn team_schemes_are_read_with_checked_ids_and_role_names() {
        assert!(scheme(&json!({"id": "../x"})).is_none() && scheme(&json!({})).is_none());
        let s = scheme(&json!({"id": "abc", "name": "n", "default_team_user_role": "r1 r2", "default_channel_user_role": "Bad-Name", "default_channel_admin_role": "r3"})).unwrap();
        assert_eq!((s.title.as_str(), s.roles[1].clone(), s.roles[2].clone(), s.roles[4].len()), ("n", vec!["r1".to_string()], vec!["r3".to_string()], 0));
    }

    #[test]
    fn moderations_say_what_is_locked_and_what_is_not_offered() {
        let m = moderations(&json!([{"name": "manage_members", "roles": {"members": {"value": false, "enabled": false}}}])).unwrap();
        assert_eq!((m[0].name.as_str(), m[0].members.as_str(), m[0].guests.as_str()), ("Manage members", "No (locked)", "-"));
        assert!(moderations(&json!({})).is_err());
    }

    #[test]
    fn the_page_asks_once_for_each_thing() {
        let ctx = egui::Context::default();
        let mut s = State::default();
        let run = |s: &mut State| {
            let mut asked = None;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| asked = view(ui, s, true));
            out.textures_delta.clear();
            asked
        };
        for _ in 0..2 {
            let (n, req) = run(&mut s).expect("a request");
            s.apply(n, Ok(demo_answer(&req)));
        }
        assert!(run(&mut s).is_none());
        s.pick = "s1".into();
        s.roles = Slot::default();
        assert!(matches!(run(&mut s), Some((_, Req::Roles(x))) if x.id == "s1"));
        assert!(run(&mut s).is_none());
    }
}
