// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The team memberships and sessions of the open user, with their buttons. It only picks the change: `actions.rs` asks and sends it.
use super::actions::{Act, Actions, Kind};
use super::list;
use super::users::{Detail, Team};
use crate::settings::pal;
use eframe::egui::{self, RichText};

pub fn section(ui: &mut egui::Ui, st: &mut Actions, kinds: &[Kind], d: &Detail, on: bool) -> Option<Act> {
    let has = |k: Kind| kinds.contains(&k);
    let mut act = None;
    let button = |ui: &mut egui::Ui, label: &str| crate::kit::secondary(ui, label, on);
    if let Ok(teams) = &d.teams
        && (has(Kind::AddTeam) || has(Kind::TeamRole) || has(Kind::LeaveTeam))
    {
        ui.add_space(8.0);
        ui.label(RichText::new("Teams").strong());
        for t in teams {
            ui.push_id(&t.id, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("{}{}", t.name, if t.admin == Some(true) { " (team admin)" } else { "" }));
                    if st.refused(&d.row.id, &t.id) {
                        return;
                    }
                    crate::kit::in_row(ui, &t.name, |ui| {
                        if let Some(admin) = t.admin.filter(|_| has(Kind::TeamRole))
                            && button(ui, if admin { "Make member…" } else { "Make team admin…" })
                        {
                            act = Some(Act::TeamAdmin(t.clone(), !admin));
                        }
                        if has(Kind::LeaveTeam) && button(ui, "Remove from team…") {
                            act = Some(Act::LeaveTeam(t.clone()));
                        }
                    });
                });
            });
        }
        let free: Vec<(usize, &str)> = d.all_teams.iter().enumerate().filter(|(_, a)| !teams.iter().any(|t| t.id == a.0) && !st.refused(&d.row.id, &a.0)).map(|(i, a)| (i, a.1.as_str())).collect();
        if has(Kind::AddTeam) && !free.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label("Add to");
                let mut at = free.iter().find(|f| d.all_teams[f.0].0 == st.add_team).unwrap_or(&free[0]).0;
                if list::combo(ui, "admin_user_team", "Team to add to", &mut at, &free) {
                    st.add_team.clone_from(&d.all_teams[at].0);
                }
                if button(ui, "Add to team…") {
                    let (id, name) = d.all_teams[at].clone();
                    act = Some(Act::AddTeam(Team { id, name, admin: None }));
                }
            });
        }
    }
    if has(Kind::Revoke) {
        ui.add_space(8.0);
        ui.label(RichText::new("Sessions").strong());
        match &d.sessions {
            Err(why) => drop(ui.label(RichText::new(format!("Not available ({why})")).color(pal().muted))),
            Ok(s) if s.is_empty() => drop(ui.label(RichText::new("None.").color(pal().muted))),
            Ok(sessions) => {
                for s in sessions {
                    ui.push_id(&s.id, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let last = list::day(s.active);
                            ui.label(format!("{}, last active {last}", s.label));
                            // signing out an access token's session does not stop the token
                            crate::kit::in_row(ui, &format!("{}, last active {last}", s.label), |ui| {
                                if !s.token && button(ui, "Revoke…") {
                                    act = Some(Act::RevokeSession(s.id.clone(), format!("{}, last active {last}", s.label)));
                                }
                            });
                        });
                    });
                }
            }
        }
    }
    act
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_teams_and_sessions_and_asks_nothing_without_a_click() {
        let mut d = super::super::users::detail(&serde_json::json!({"id": "u1"}), Ok(&serde_json::json!([{"id": "a", "display_name": "Alpha"}]))).unwrap();
        d.all_teams = vec![("a".into(), "Alpha".into()), ("b".into(), "Beta".into())];
        d.sessions = Ok(crate::security::sessions(&serde_json::json!([{"id": "s1", "props": {"os": "Linux"}}])));
        let kinds = [Kind::AddTeam, Kind::TeamRole, Kind::LeaveTeam, Kind::Revoke];
        let ctx = egui::Context::default();
        let mut st = Actions::default();
        let mut asked = false;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| asked = section(ui, &mut st, &kinds, &d, true).is_some());
        out.textures_delta.clear();
        let text = out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect::<Vec<_>>().join("\n");
        assert!(!asked && ["Alpha", "Add to team…", "Beta", "Linux", "Revoke…"].iter().all(|w| text.contains(w)), "{text}");
    }
}
