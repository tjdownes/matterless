// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Team override schemes on the Permissions page (spec 060, bead mtl-b37.31): create, rename and describe, delete, and which teams use one.
//! Endpoints, licence checks and body shapes were read in the server source (`api4/scheme.go`, `api4/team.go`, `model/scheme.go`).
//! Every change is one request, sent after reading again that the scheme and its teams are still what was shown: the server also accepts
//! a deleted scheme for a team, which would leave its members without rights.
//! shortcut: a change made by someone else between that read and the write is not noticed (the server has no conditional write), nor one
//! that the read missed because the server answered from a database replica that lags behind.
use super::confirm::Confirm;
use super::list::{self, ms, title};
use super::schemes::Scheme;
use super::schemes_edit::STALE;
use super::stats::Slot;
use super::teams::{self, Row};
use crate::api::{Client, safe_id};
use crate::settings::pal;
use eframe::egui::{self, RichText};
use serde_json::{Value, json};

/// Most teams of a scheme that are read (the server's largest page).
pub const TEAMS_MAX: usize = 200;
/// Teams named in the question before a deletion.
const NAMED: usize = 50;
/// (the server's name, label, the server's longest in bytes).
const FIELDS: [(&str, &str, usize); 2] = [("display_name", "Name", 128), ("description", "Description", 1024)];

#[derive(Clone, Debug, PartialEq)]
pub enum Write {
    /// Name and description.
    Create([String; 2]),
    /// Only the changed fields.
    Edit { id: String, stamp: i64, fields: Vec<(&'static str, String)> },
    /// `teams`: the ids of the teams shown as using it.
    Delete { id: String, stamp: i64, teams: Vec<String> },
    /// Moves a team from one scheme to another ("" is the system scheme); `stamp` is that of `to`.
    Assign { team: String, from: String, to: String, stamp: i64 },
}

/// The teams that use a scheme.
pub fn teams_of(c: &Client, scheme: &str) -> Result<Vec<Row>, String> {
    let id = safe_id(scheme).map_err(|e| e.to_string())?;
    let v = c.get_value(&format!("/schemes/{id}/teams?page=0&per_page={TEAMS_MAX}")).map_err(|e| e.to_string())?;
    Ok(v.as_array().ok_or("unexpected answer")?.iter().filter_map(teams::row).take(TEAMS_MAX).collect())
}

/// The answer of `GET /schemes/{id}` is the scheme that was shown, and not deleted (the server also answers with deleted ones).
fn same(v: &Value, id: &str, stamp: i64) -> bool {
    v["id"].as_str() == Some(id) && ms(&v["delete_at"]) == 0 && ms(&v["update_at"]) == stamp
}

fn check(c: &Client, w: &Write) -> Result<(), String> {
    let get = |path: String| c.get_value(&path).map_err(|e| e.to_string());
    let scheme = |id: &str, stamp: i64| Ok::<_, String>(same(&get(format!("/schemes/{}", safe_id(id).map_err(|e| e.to_string())?))?, id, stamp));
    let ok = match w {
        Write::Create(_) => true,
        Write::Edit { id, stamp, .. } => scheme(id, *stamp)?,
        Write::Delete { id, stamp, teams } => {
            let sorted = |mut l: Vec<String>| { l.sort(); l };
            scheme(id, *stamp)? && sorted(teams_of(c, id)?.into_iter().map(|t| t.id).collect()) == sorted(teams.clone())
        }
        Write::Assign { team, from, to, stamp } => {
            let now = get(format!("/teams/{}", safe_id(team).map_err(|e| e.to_string())?))?;
            teams::row(&now).is_some_and(|t| &t.id == team && &t.scheme == from) && (to.is_empty() || scheme(to, *stamp)?)
        }
    };
    if ok { Ok(()) } else { Err(STALE.into()) }
}

/// Method, path and body.
fn request(w: &Write) -> Result<(&'static str, String, Option<Value>), String> {
    let id = |id: &str| safe_id(id).map(str::to_string).map_err(|e| e.to_string());
    Ok(match w {
        Write::Create([name, about]) => ("POST", "/schemes".into(), Some(json!({"display_name": name, "description": about, "scope": "team"}))),
        Write::Edit { id: s, fields, .. } => ("PUT", format!("/schemes/{}/patch", id(s)?), Some(fields.iter().map(|(k, v)| (k.to_string(), json!(v))).collect())),
        Write::Delete { id: s, .. } => ("DELETE", format!("/schemes/{}", id(s)?), None),
        Write::Assign { team, to, .. } => ("PUT", format!("/teams/{}/scheme", id(team)?), Some(json!({"scheme_id": if to.is_empty() { String::new() } else { id(to)? }}))),
    })
}

/// A failed write in words. Without a licence that includes schemes the server answers 501 before it changes anything.
fn failure(w: &Write, e: String) -> String {
    if e.starts_with("501") {
        return format!("Nothing was changed. This server cannot do it: team override schemes need a Mattermost licence that includes them (Professional or higher). The server said: {e}");
    }
    let maybe = list::uncertain(e.clone());
    // the server moves the teams first and deletes the scheme last, not as one step
    if matches!(w, Write::Delete { .. }) && maybe != e { format!("{maybe} Its teams may already use the System scheme while the scheme is still there.") } else { maybe }
}

/// Runs on a worker thread. Answers with the id of the scheme to show next ("" is the system scheme).
pub fn write(c: &Client, w: Write) -> Result<String, String> {
    check(c, &w)?;
    let (method, path, body) = request(&w)?;
    let v = c.raw(method, &path, body).map_err(|e| failure(&w, e.to_string()))?;
    Ok(match w {
        Write::Create(_) => v["id"].as_str().and_then(|i| safe_id(i).ok()).unwrap_or_default().to_string(),
        Write::Edit { id, .. } => id,
        Write::Delete { .. } => String::new(),
        Write::Assign { from, to, .. } => if to.is_empty() { from } else { to },
    })
}

/// The name and description being typed.
struct Form {
    /// Of the shown scheme (else a new one).
    edit: bool,
    was: [String; 2],
    values: [String; 2],
}

impl Form {
    fn new(edit: bool, was: [String; 2]) -> Form {
        Form { edit, values: was.clone(), was }
    }

    /// Why it cannot be sent.
    fn problem(&self) -> Option<String> {
        let long = FIELDS.iter().zip(&self.values).find(|(f, v)| v.trim().len() > f.2);
        long.map(|(f, _)| format!("The {} is too long for the server.", f.1.to_lowercase()))
    }

    /// The change to ask about, if there is one. The difference is to `shown`, the scheme as last read.
    fn write(&self, shown: &Scheme) -> Option<Write> {
        let values = self.values.each_ref().map(|v| v.trim().to_string());
        if values[0].is_empty() || self.problem().is_some() {
            return None;
        }
        if !self.edit {
            return Some(Write::Create(values));
        }
        let fields: Vec<_> = FIELDS.iter().zip(values).zip(&shown.text).filter(|((_, new), old)| new != old.trim()).map(|((f, new), _)| (f.0, new)).collect();
        (!fields.is_empty()).then(|| Write::Edit { id: shown.id.clone(), stamp: shown.stamp, fields })
    }
}

#[derive(Default)]
pub struct State {
    form: Option<Form>,
    term: String,
    pub found: Slot<Vec<Row>>,
}

impl State {
    /// Something typed and not sent.
    pub fn unsaved(&self) -> bool {
        self.form.as_ref().is_some_and(|f| f.values != f.was)
    }
}

/// What a click asks for.
pub enum Act {
    Find(String),
    Ask(Box<Confirm>, Write),
}

fn name_of(t: &Row) -> String {
    format!("{}{}", title(&t.display_name, &t.name), if t.archived { " (archived)" } else { "" })
}

/// Which teams go back to the system scheme when theirs is deleted.
fn fall_back(teams: &[Row]) -> Vec<String> {
    if teams.is_empty() {
        return vec!["No team uses it.".into()];
    }
    let least = if teams.len() >= TEAMS_MAX { "At least " } else { "" };
    let mut lines = vec![format!("{least}{} going back to the System scheme:", if teams.len() == 1 { "1 team".into() } else { format!("{} teams", teams.len()) })];
    lines.extend(teams.iter().take(NAMED).map(name_of));
    if teams.len() > NAMED {
        lines.push(format!("and {} more", teams.len() - NAMED));
    }
    lines
}

fn delete_question(server: &str, s: &Scheme, teams: &[Row]) -> Act {
    let c = Confirm::new(server, "Delete", &format!("team override scheme {}", s.title), "Its permissions are lost: this cannot be undone.").button("Delete scheme").details(fall_back(teams));
    let c = if teams.is_empty() { c } else { c.risk("Everyone in these teams gets the rights of the System scheme at once.") };
    Act::Ask(Box::new(c.typed(&s.title)), Write::Delete { id: s.id.clone(), stamp: s.stamp, teams: teams.iter().map(|t| t.id.clone()).collect() })
}

fn form_question(server: &str, s: &Scheme, w: Write) -> Act {
    let c = if let Write::Create([name, about]) = &w {
        let about = if about.is_empty() { Vec::new() } else { vec![format!("Description: {about}")] };
        Confirm::new(server, "Create", &format!("team override scheme {name}"), "It starts with the permissions the System scheme has now. No team uses it until you add one.").button("Create scheme").details(about)
    } else {
        let new = |key| if let Write::Edit { fields, .. } = &w { fields.iter().find(|f| f.0 == key).map(|f| f.1.as_str()) } else { None };
        let lines = FIELDS.iter().zip(&s.text).filter_map(|(f, old)| Some([format!("{} now: {}", f.1, list::dash(old)), format!("{} after: {}", f.1, list::dash(new(f.0)?))])).flatten().collect();
        Confirm::new(server, "Change", &format!("the text of team override scheme {}", s.title), "Its permissions and its teams stay as they are.").button("Change scheme").details(lines)
    };
    Act::Ask(Box::new(c), w)
}

/// Moving a team into scheme `s`, or (`out`) from it back to the system scheme. `all`: the known schemes, to name the present one.
fn move_question(server: &str, all: &[Scheme], s: &Scheme, t: &Row, out: bool) -> Act {
    let named = |id: &str| if id.is_empty() { "System scheme" } else { all.iter().find(|s| s.id == id).map_or("another override scheme", |s| s.title.as_str()) }.to_string();
    let (verb, to, stamp) = if out { ("Remove", "", 0) } else { ("Add", s.id.as_str(), s.stamp) };
    let object = format!("team {} {} scheme {}", name_of(t), if out { "from" } else { "to" }, s.title);
    let c = Confirm::new(server, verb, &object, "Everyone in the team, guests and team admins included, gets the rights of the new scheme at once.")
        .button(if out { "Remove team" } else { "Add team" })
        .details(vec![format!("Scheme of the team: {} -> {}", named(&t.scheme), named(to))])
        .risk("People can lose or gain rights. You can move the team back.");
    Act::Ask(Box::new(c), Write::Assign { team: t.id.clone(), from: t.scheme.clone(), to: to.into(), stamp })
}

/// The buttons, the form and the teams of the shown scheme (`shown.id` is "" for the system scheme, which can only be a new one's start).
pub fn view(ui: &mut egui::Ui, st: &mut State, all: &[Scheme], shown: &Scheme, teams: &Result<Vec<Row>, String>, server: &str) -> Option<Act> {
    let (over, mut act) = (!shown.id.is_empty(), None);
    ui.horizontal_wrapped(|ui| {
        if ui.button("New team override scheme…").clicked() {
            st.form = Some(Form::new(false, Default::default()));
        }
        if over && ui.button("Edit name and description…").clicked() {
            st.form = Some(Form::new(true, shown.text.clone()));
        }
        // without the list nobody could be told which teams are affected
        if over && ui.add_enabled(teams.is_ok(), egui::Button::new("Delete scheme…")).on_disabled_hover_text("The teams that use it could not be read.").clicked() {
            act = teams.as_ref().ok().map(|t| delete_question(server, shown, t));
        }
    });
    if over && !shown.text[1].is_empty() {
        ui.add(egui::Label::new(RichText::new(&shown.text[1]).color(pal().muted)).wrap());
    }
    if let Some(form) = &mut st.form {
        let problem = form.problem().unwrap_or_default();
        ui.scope(|ui| {
            ui.set_max_width(ui.available_width().min(list::FORM_W));
            for ((_, label, max), v) in FIELDS.iter().zip(&mut form.values) {
                crate::kit::Field::new(label, v).max(*max).show(ui);
            }
        });
        if !problem.is_empty() {
            ui.colored_label(pal().danger, problem);
        }
        let write = form.write(shown);
        let cancel = ui.horizontal(|ui| {
            if ui.add_enabled(write.is_some(), egui::Button::new(if form.edit { "Review changes…" } else { "Create…" })).clicked() {
                act = write.map(|w| form_question(server, shown, w));
            }
            ui.button("Cancel").clicked()
        });
        if cancel.inner {
            st.form = None;
        }
        return act;
    }
    if !over {
        return act;
    }
    match teams {
        Ok(teams) => act = act.or(teams_list(ui, st, all, shown, teams, server)),
        Err(e) => drop(ui.label(teams_line(&Err(e.clone())))),
    }
    act
}

/// The teams that use a scheme, in one line.
pub fn teams_line(teams: &Result<Vec<Row>, String>) -> String {
    match teams {
        Ok(t) if t.is_empty() => "Teams using it: none".into(),
        Ok(t) => format!("Teams using it: {}{}", t.iter().take(NAMED).map(name_of).collect::<Vec<_>>().join(", "), if t.len() > NAMED { ", …" } else { "" }),
        Err(e) => format!("Teams using it: not available ({})", list::reason(e)),
    }
}

/// The teams of an override scheme, each with a Remove button, and the search that adds one.
fn teams_list(ui: &mut egui::Ui, st: &mut State, all: &[Scheme], shown: &Scheme, teams: &[Row], server: &str) -> Option<Act> {
    let mut act = None;
    ui.label(if teams.is_empty() { "No team uses this scheme." } else { "Teams using it:" });
    if teams.len() >= TEAMS_MAX {
        ui.label(RichText::new(format!("Only the first {TEAMS_MAX} teams are shown.")).color(pal().muted));
    }
    egui::ScrollArea::vertical().id_salt("admin_scheme_teams").max_height(160.0).show(ui, |ui| {
        for t in teams {
            ui.horizontal_wrapped(|ui| {
                let name = name_of(t);
                ui.label(&name);
                let r = ui.small_button("Remove…");
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Remove, {name}")));
                if r.clicked() {
                    act = Some(move_question(server, all, shown, t, true));
                }
            });
        }
    });
    ui.horizontal_wrapped(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut st.term).hint_text("Find a team to add").char_limit(100).desired_width(220.0));
        if (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.button("Find team").clicked() {
            act = Some(Act::Find(st.term.trim().to_string()));
        }
    });
    if st.found.seq != 0
        && let Some(found) = list::loaded(ui, &st.found.data)
    {
        let others: Vec<&Row> = found.iter().filter(|t| t.scheme != shown.id).collect();
        ui.label(RichText::new(if found.is_empty() { "No team matches." } else if others.is_empty() { "The first 50 matches at most already use this scheme. Type more of the name to find others." } else { "Pick a team to add (from the first 50 matches):" }).color(pal().muted));
        egui::ScrollArea::vertical().id_salt("admin_scheme_found").max_height(160.0).show(ui, |ui| {
            for t in others {
                let name = format!("{}{}", name_of(t), if t.scheme.is_empty() { "" } else { " (uses another override scheme)" });
                if ui.selectable_label(false, name).clicked() {
                    act = Some(move_question(server, all, shown, t, false));
                }
            }
        });
    }
    act
}

/// A server on this computer for tests: answers every request with `reply` of its first line ("GET /api/v4/schemes/s1") and keeps those lines.
#[cfg(test)]
pub(super) mod fake {
    use super::{Client, Value};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::sync::{Arc, Mutex};

    pub fn client(reply: impl Fn(&str) -> Value + Send + 'static) -> (Client, Arc<Mutex<Vec<String>>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for c in l.incoming().map_while(Result::ok) {
                let mut r = BufReader::new(c);
                let (mut first, mut len) = (String::new(), 0);
                r.read_line(&mut first).unwrap();
                loop {
                    let mut h = String::new();
                    if r.read_line(&mut h).unwrap() <= 2 {
                        break;
                    }
                    if let Some(n) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = n.trim().parse().unwrap();
                    }
                }
                r.read_exact(&mut vec![0; len]).unwrap(); // unread, it would reset the connection on Windows
                let line = first.trim().trim_end_matches(" HTTP/1.1").to_string();
                let body = reply(&line).to_string();
                log.lock().unwrap().push(line);
                write!(r.get_mut(), "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        (Client::from_token(&url, "t").unwrap(), seen)
    }
}

#[cfg(test)]
mod tests {
    use super::super::schemes::system_scheme;
    use super::*;

    fn team(id: &str, scheme: &str) -> Row {
        teams::row(&json!({"id": id, "display_name": id.to_uppercase(), "name": id, "scheme_id": scheme})).unwrap()
    }

    fn over() -> Scheme {
        Scheme { id: "s1".into(), title: "Strict".into(), text: ["Strict".into(), "old".into()], stamp: 7, ..system_scheme() }
    }

    fn asked(a: Act) -> (Confirm, Write) {
        match a {
            Act::Ask(c, w) => (*c, w),
            Act::Find(_) => panic!("a search"),
        }
    }

    #[test]
    fn requests_have_the_servers_shape_and_checked_ids() {
        let (method, path, body) = request(&Write::Create(["A".into(), "b".into()])).unwrap();
        assert_eq!((method, path.as_str(), body), ("POST", "/schemes", Some(json!({"display_name": "A", "description": "b", "scope": "team"}))));
        let (method, path, body) = request(&Write::Edit { id: "s1".into(), stamp: 7, fields: vec![("description", String::new())] }).unwrap();
        assert_eq!((method, path.as_str(), body), ("PUT", "/schemes/s1/patch", Some(json!({"description": ""}))));
        assert_eq!(request(&Write::Delete { id: "s1".into(), stamp: 7, teams: vec![] }).unwrap(), ("DELETE", "/schemes/s1".into(), None));
        let assign = |team: &str, to: &str| request(&Write::Assign { team: team.into(), from: String::new(), to: to.into(), stamp: 7 });
        assert_eq!(assign("t1", "s1").unwrap(), ("PUT", "/teams/t1/scheme".into(), Some(json!({"scheme_id": "s1"}))));
        assert_eq!(assign("t1", "").unwrap().2, Some(json!({"scheme_id": ""})));
        assert!(assign("../x", "s1").is_err() && assign("t1", "a/b").is_err() && request(&Write::Delete { id: String::new(), stamp: 0, teams: vec![] }).is_err());
    }

    #[test]
    fn a_deleted_changed_or_other_scheme_is_not_the_one_shown() {
        assert!(same(&json!({"id": "s1", "update_at": 7, "delete_at": 0}), "s1", 7));
        for v in [json!({"id": "s1", "update_at": 7, "delete_at": 9}), json!({"id": "s1", "update_at": 8}), json!({"id": "s2", "update_at": 7}), Value::Null] {
            assert!(!same(&v, "s1", 7));
        }
    }

    #[test]
    fn nothing_is_written_when_the_scheme_or_its_teams_are_no_longer_as_shown() {
        let run = |w: Write, deleted: i64, users: Value| {
            let (c, seen) = fake::client(move |line| match line {
                "GET /api/v4/schemes/s1" => json!({"id": "s1", "update_at": 7, "delete_at": deleted}),
                "GET /api/v4/teams/ops" => json!({"id": "ops", "scheme_id": ""}),
                l if l.starts_with("GET /api/v4/schemes/s1/teams") => users.clone(),
                _ => json!({"status": "OK"}),
            });
            let r = write(&c, w);
            let sent: Vec<String> = seen.lock().unwrap().iter().filter(|l| !l.starts_with("GET")).cloned().collect();
            (r, sent)
        };
        let stale = |(r, sent): (Result<String, String>, Vec<String>)| r == Err(STALE.into()) && sent.is_empty();
        let assign = |from: &str| Write::Assign { team: "ops".into(), from: from.into(), to: "s1".into(), stamp: 7 };
        let edit = || Write::Edit { id: "s1".into(), stamp: 7, fields: vec![("description", "x".into())] };
        let delete = || Write::Delete { id: "s1".into(), stamp: 7, teams: vec!["ops".into()] };
        let using = || json!([{"id": "ops"}]);
        // the server would accept a deleted scheme
        assert!(stale(run(assign(""), 9, using())) && stale(run(edit(), 9, using())) && stale(run(delete(), 9, using())));
        assert!(stale(run(assign("s2"), 0, using())), "the team moved");
        assert!(stale(run(delete(), 0, json!([{"id": "ops"}, {"id": "hr"}]))), "another team would fall back unannounced");
        assert_eq!(run(assign(""), 0, using()), (Ok("s1".into()), vec!["PUT /api/v4/teams/ops/scheme".into()]));
        assert_eq!(run(edit(), 0, using()), (Ok("s1".into()), vec!["PUT /api/v4/schemes/s1/patch".into()]));
        assert_eq!(run(delete(), 0, using()), (Ok(String::new()), vec!["DELETE /api/v4/schemes/s1".into()]));
    }

    #[test]
    fn the_question_shows_old_and_new_text_whole() {
        let (old, new) = ("a".repeat(1024), format!("{}b", "a".repeat(1023)));
        let s = Scheme { text: ["Strict".into(), old.clone()], ..over() };
        let (c, _) = asked(form_question("srv", &s, Write::Edit { id: "s1".into(), stamp: 7, fields: vec![("description", new.clone())] }));
        assert_eq!(c.details, [format!("Description now: {old}"), format!("Description after: {new}")]);
    }

    #[test]
    fn failures_say_what_happened() {
        let create = Write::Create(Default::default());
        let delete = Write::Delete { id: "s1".into(), stamp: 7, teams: vec![] };
        let e = failure(&create, "501 Not Implemented: no licence".into());
        assert!(e.starts_with("Nothing was changed") && e.contains("licence that includes them") && e.contains("no licence"));
        assert_eq!(failure(&delete, "403 Forbidden: no".into()), "403 Forbidden: no");
        assert!(failure(&create, "500 oops".into()).starts_with("The change may have been made"));
        assert!(failure(&delete, "500 oops".into()).contains("may already use the System scheme"));
    }

    #[test]
    fn the_form_sends_only_what_changed_and_fits() {
        let mut f = Form::new(true, over().text);
        assert_eq!(f.write(&over()), None);
        f.values[1] = " new ".into();
        assert_eq!(f.write(&over()), Some(Write::Edit { id: "s1".into(), stamp: 7, fields: vec![("description", "new".into())] }));
        f.values[0] = "  ".into();
        assert_eq!(f.write(&over()), None, "a name is needed");
        f.values[0] = "é".repeat(65);
        assert!(f.write(&over()).is_none() && f.problem().is_some(), "the server counts bytes");
        let mut f = Form::new(false, Default::default());
        f.values[0] = "New".into();
        assert_eq!(f.write(&system_scheme()), Some(Write::Create(["New".into(), String::new()])));
    }

    #[test]
    fn a_deletion_names_its_teams_and_needs_the_name_typed() {
        let (c, w) = asked(delete_question("srv", &over(), &[team("ops", "s1"), team("hr", "s1")]));
        assert_eq!(c.details, ["2 teams going back to the System scheme:", "OPS", "HR"]);
        assert!(!c.ready() && c.prompt().unwrap().contains("Strict"));
        assert_eq!(w, Write::Delete { id: "s1".into(), stamp: 7, teams: vec!["ops".into(), "hr".into()] });
        assert_eq!(fall_back(&[]), ["No team uses it."]);
        let many = fall_back(&(0..TEAMS_MAX).map(|i| team(&format!("t{i}"), "s1")).collect::<Vec<_>>());
        assert!(many[0].starts_with("At least 200 teams") && many.last().unwrap() == "and 150 more" && many.len() <= 60);
    }

    #[test]
    fn moving_a_team_says_from_which_scheme_to_which() {
        let all = [over(), Scheme { id: "s2".into(), title: "Loose".into(), ..over() }];
        let (c, w) = asked(move_question("srv", &all, &all[0], &team("ops", "s2"), false));
        assert_eq!(c.details, ["Scheme of the team: Loose -> Strict"]);
        assert_eq!(w, Write::Assign { team: "ops".into(), from: "s2".into(), to: "s1".into(), stamp: 7 });
        let (c, w) = asked(move_question("srv", &all, &all[0], &team("ops", "s1"), true));
        assert_eq!(c.details, ["Scheme of the team: Strict -> System scheme"]);
        assert_eq!(w, Write::Assign { team: "ops".into(), from: "s1".into(), to: String::new(), stamp: 0 });
    }

    #[test]
    fn the_section_draws_its_form_and_its_teams_without_asking_for_anything() {
        let ctx = egui::Context::default();
        let (all, teams) = ([over()], Ok(vec![team("ops", "s1")]));
        let run = |st: &mut State, shown: &Scheme, teams: &Result<Vec<Row>, String>| {
            let mut act = None;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| act = view(ui, st, &all, shown, teams, "s"));
            out.textures_delta.clear();
            assert!(act.is_none());
        };
        let mut st = State::default();
        st.found.seq = 1;
        st.found.data = Some(Ok(vec![team("hr", "s2"), team("ops", "s1")]));
        run(&mut st, &all[0], &teams);
        run(&mut st, &all[0], &Err("403 no".into()));
        run(&mut st, &system_scheme(), &Ok(Vec::new()));
        st.form = Some(Form::new(true, all[0].text.clone()));
        run(&mut st, &all[0], &teams);
        assert!(!st.unsaved());
        st.form.as_mut().unwrap().values[0].push('x');
        assert!(st.unsaved());
        assert_eq!(teams_line(&teams), "Teams using it: OPS");
        assert_eq!(teams_line(&Err("403 no".into())), "Teams using it: not available (no permission)");
    }
}
