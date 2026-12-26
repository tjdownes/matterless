// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The System Roles page (spec 060): who holds each administrator role, and what the role allows. Read-only: roles are given and taken away
//! on the user's own page (`actions.rs`). Requests go with those of the Users page, told apart by `MINE` in their number.
//! Endpoints and the licence rule were read in the server source (`channels/api4/user.go`, `role.go`, `license.go`). Server data is hostile.
use super::list::{self, Ask, PER_PAGE, Pager, combo, reason};
use super::perms::{Access, role_names};
use super::schemes::words;
use super::users::{ADMIN_ROLES, Ans, Query, Req, Row, list_path, row, users_table};
use crate::api::Client;
use crate::settings::pal;
use eframe::egui::{self, RichText};
use serde_json::{Value, json};

/// Set in the number of this page's requests, so that an answer (or an error) does not reach the Users page.
pub const MINE: u64 = 1 << 63;

/// What is read with the first page of holders.
pub struct Facts {
    /// The server's licence covers the delegated roles; `None`: could not be read.
    licensed: Option<bool>,
    /// Lines of (what kind of right, the rights); `Err`: why they could not be read.
    rights: Result<Vec<(&'static str, String)>, String>,
}

#[derive(Default)]
pub struct State {
    pub list: Pager<Query, Row, ()>,
    facts: Option<Facts>,
}

/// What the page asks for.
pub enum Out {
    Fetch(u64, Req),
    /// Show this user on the Users page.
    Open(Row),
}

/// The rights of the role in the answer of `POST /roles/names`.
fn rights(role: &str, answer: &Value) -> Result<Vec<(&'static str, String)>, String> {
    let found = answer.as_array().into_iter().flatten().find(|r| r["name"] == role).ok_or("this server does not have the role")?;
    if role == ADMIN_ROLES[0].0 {
        return Ok(vec![("May do", "Everything".into())]);
    }
    // (joined, because `role_names` checks, cleans and caps a list in one string)
    let all = found["permissions"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>();
    let mut kinds = [Vec::new(), Vec::new(), Vec::new()];
    for p in all.iter().take(400).flat_map(|p| role_names(p)) {
        let (kind, name) = match (p.strip_prefix("sysconsole_write_"), p.strip_prefix("sysconsole_read_")) {
            (Some(n), _) => (0, n),
            (_, Some(n)) if all.contains(&format!("sysconsole_write_{n}").as_str()) => continue,
            (_, Some(n)) => (1, n),
            _ => (2, p.as_str()),
        };
        kinds[kind].push(words(name));
    }
    kinds.iter_mut().for_each(|k| k.sort());
    Ok(["May change", "May only view", "Other rights"].into_iter().zip(kinds).filter(|k| !k.1.is_empty()).map(|(h, k)| (h, k.join(", "))).collect())
}

/// Runs on a worker thread: one page of holders; with the first, the licence and the role's rights (best effort).
pub fn fetch(c: &Client, q: &Query) -> Result<Ans, String> {
    let v = c.get_value(&list_path(q)).map_err(|e| list::friendly(&e.to_string(), "You do not have permission to see who holds this role."))?;
    let (rows, more) = list::page_of(&v, "users", q.page, PER_PAGE, row);
    let facts = (q.page == 0).then(|| {
        let licence = c.get_value("/license/client?format=old").unwrap_or_default();
        // the server refuses the delegated roles by this feature, not by the edition
        let licensed = licence["IsLicensed"].as_str().map(|on| on == "true" && licence["CustomPermissionsSchemes"] == "true");
        let rights = c.post_value("/roles/names", json!([q.role])).map_err(|e| reason(&e.to_string())).and_then(|v| rights(q.role, &v));
        Box::new(Facts { licensed, rights })
    });
    Ok(Ans::Holders { rows, more, facts })
}

pub fn demo_answer(q: &Query) -> Ans {
    let people = if q.role == ADMIN_ROLES[0].0 { json!([{"id": "u0", "username": "tj", "first_name": "TJ", "last_name": "Downes", "email": "tj@example.com", "roles": "system_user system_admin"}]) } else { json!([]) };
    let role = json!([{"name": q.role, "permissions": ["sysconsole_read_user_management_users", "sysconsole_write_user_management_users", "sysconsole_read_environment_smtp", "edit_other_users"]}]);
    Ans::Holders { rows: list::page_of(&people, "", 0, PER_PAGE, row).0, more: false, facts: Some(Box::new(Facts { licensed: Some(false), rights: rights(q.role, &role) })) }
}

impl State {
    pub fn reset(&mut self) {
        self.list.reset();
        self.facts = None;
    }

    pub fn apply(&mut self, seq: u64, r: Result<Ans, String>) {
        match r {
            Ok(Ans::Holders { rows, more, facts }) => {
                if facts.is_some() && seq == self.list.list_seq {
                    self.facts = facts.map(|f| *f);
                }
                self.list.listed(seq, rows, more, false);
            }
            Ok(_) => {}
            Err(e) => self.list.failed(seq, e),
        }
    }
}

/// The page; `open`: the holders may be opened on the Users page.
pub fn view(ui: &mut egui::Ui, st: &mut State, access: &Access, open: bool) -> Option<Out> {
    let texts = list::Texts { title: "System Roles", what: "people with this role", hint: "" };
    let muted = |ui: &mut egui::Ui, t: &str| drop(ui.add(egui::Label::new(RichText::new(t).color(pal().muted)).wrap()));
    ui.heading(texts.title);
    muted(ui, if open && access.may_give_roles() { "Who holds each administrator role. Open someone to give them roles or take roles away." } else { "Who holds each administrator role." });
    match st.facts.as_ref().map(|f| f.licensed) {
        Some(Some(false)) => muted(ui, "This server's licence does not cover delegated administration, so it gives only System admin and Custom group manager, and refuses any change that leaves someone with one of the other administrator roles."),
        Some(None) => muted(ui, "Whether this server's licence covers delegated administration could not be read."),
        _ => {}
    }
    ui.add_space(6.0);
    if st.list.q.role.is_empty() {
        st.list.q.role = ADMIN_ROLES[0].0;
    }
    let changed = combo(ui, "admin_system_role", "Administrator role", &mut st.list.q.role, &ADMIN_ROLES);
    if changed {
        st.facts = None;
    }
    if let Some(f) = &st.facts {
        egui::CollapsingHeader::new("What this role allows").show(ui, |ui| match &f.rights {
            Ok(lines) => list::grid(ui, "admin_role_rights", lines.iter().map(|(k, v)| (*k, v.clone()))),
            Err(why) => muted(ui, &format!("Not available ({why})")),
        });
    }
    let line = |l: &mut Pager<Query, Row, ()>| l.rows.is_empty().then(|| "Nobody has this role.".to_string());
    let (seq, ask) = list::list(ui, &mut st.list, &texts, |_, _| changed, line, users_table)?;
    match ask {
        Ask::List(q) => Some(Out::Fetch(seq | MINE, Req::Holders(q))),
        Ask::Detail(_) => st.list.open.take().filter(|_| open).map(Out::Open),
    }
}

#[cfg(test)]
mod tests {
    use super::super::crud;
    use super::*;

    fn q(role: &'static str, page: u32) -> Query {
        Query { role, page, ..Default::default() }
    }

    #[test]
    fn rights_are_sorted_into_change_view_and_other() {
        let role = json!([{"name": "other", "permissions": ["x"]}, {"name": "system_manager", "permissions": ["sysconsole_read_a_b", "sysconsole_write_a_b", "sysconsole_read_c", "edit_x", "bad name", "<b>", 5]}]);
        let r = rights("system_manager", &role).unwrap();
        assert_eq!(r[..2], [("May change", "A b".to_string()), ("May only view", "C".to_string())]);
        assert!(r[2].1.contains("Edit x") && !r[2].1.contains('<'), "{}", r[2].1);
        assert!(rights("system_user_manager", &role).is_err());
        assert_eq!(rights("system_admin", &json!([{"name": "system_admin"}])).unwrap()[0].1, "Everything");
    }

    #[test]
    fn the_first_page_also_reads_the_licence_and_the_role() {
        const HOLDERS: &str = r#"[{"id":"u1","username":"ivy","roles":"system_user system_manager"},{"id":"../x"}]"#;
        let get = |licence: &'static str| {
            let (c, asked) = crud::serve(vec![(200, HOLDERS), (200, licence), (403, "{}")]);
            let Ok(Ans::Holders { rows, more: false, facts: Some(f) }) = fetch(&c, &q("system_manager", 0)) else { panic!("no answer") };
            assert_eq!((rows.len(), f.rights), (1, Err("no permission".into())));
            assert_eq!(*asked.lock().unwrap(), ["GET /users?page=0&per_page=50&role=system_manager", "GET /license/client?format=old", r#"POST /roles/names ["system_manager"]"#]);
            f.licensed
        };
        assert_eq!(get(r#"{"IsLicensed":"false"}"#), Some(false));
        assert_eq!(get(r#"{"IsLicensed":"true","CustomPermissionsSchemes":"false"}"#), Some(false));
        assert_eq!(get(r#"{"IsLicensed":"true","CustomPermissionsSchemes":"true"}"#), Some(true));
        assert_eq!(get("[]"), None);
        let (c, asked) = crud::serve(vec![(200, "[]")]);
        assert!(matches!(fetch(&c, &q("system_admin", 1)), Ok(Ans::Holders { facts: None, .. })) && asked.lock().unwrap().len() == 1);
    }

    #[test]
    fn an_answer_about_another_role_is_ignored() {
        let mut st = State::default();
        let (old, _) = st.list.ask_list();
        let (new, _) = st.list.ask_list();
        st.apply(old, Ok(demo_answer(&q("system_admin", 0))));
        assert!(st.facts.is_none() && st.list.rows.is_empty());
        st.apply(new, Ok(demo_answer(&q("system_admin", 0))));
        assert!(st.facts.is_some() && st.list.rows.len() == 1);
    }
}
