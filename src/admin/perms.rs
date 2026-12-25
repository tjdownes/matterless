// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! What the signed-in user may see and change in the Admin console, from the server's roles and permissions.
//! This only decides what is drawn; the server decides what is allowed (a 403 is still possible).
//! The permission names are kept in memory only. Server data is hostile: everything is capped and unexpected shapes are skipped.
use super::pages::{self, Page};
use serde_json::Value;
use std::collections::HashSet;

/// Most roles taken from `GET /users/me`, and most permission names kept (the server has fewer than 300 in all).
const ROLES_MAX: usize = 20;
const PERMS_MAX: usize = 1000;

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Access {
    /// The system administrator: every page, read and write.
    all: bool,
    /// Only `sysconsole_*` names and those in `CREATE` and `OTHER` are kept; nothing else is needed here.
    perms: HashSet<String>,
    /// The roles asked about included my team roles (otherwise a missing channel permission proves nothing).
    team_roles: bool,
}

const CREATE: [&str; 2] = ["create_public_channel", "create_private_channel"];
const OTHER: [&str; 10] = ["manage_team", "edit_other_users", "manage_roles", "add_user_to_team", "remove_user_from_team", "manage_team_roles", "create_emojis", "delete_emojis", "delete_others_emojis", "edit_brand"];

fn clean_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 100 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// The role names in the `roles` string of a user ("system_user system_admin"), checked and capped.
pub fn role_names(roles: &str) -> Vec<String> {
    roles.split_whitespace().filter(|r| clean_name(r)).take(ROLES_MAX).map(str::to_string).collect()
}

impl Access {
    /// From the role names and the answer of `POST /roles/names` (a list of `{name, permissions: [..]}`).
    pub fn from_roles(roles: &[String], answer: &Value) -> Access {
        let mut a = Access { all: roles.iter().any(|r| r == "system_admin"), perms: HashSet::new(), team_roles: false };
        for role in answer.as_array().into_iter().flatten().take(ROLES_MAX) {
            for p in role["permissions"].as_array().into_iter().flatten() {
                if a.perms.len() >= PERMS_MAX {
                    break;
                }
                if let Some(p) = p.as_str().filter(|p| (p.starts_with("sysconsole_") || CREATE.contains(p) || OTHER.contains(p)) && clean_name(p)) {
                    a.perms.insert(p.to_string());
                }
            }
        }
        a
    }

    /// I am a system administrator.
    pub fn is_admin(&self) -> bool {
        self.all
    }

    /// I may give users roles and take them away.
    pub fn may_give_roles(&self) -> bool {
        self.may("manage_roles") && pages::find("users").is_some_and(|p| self.can_write(p))
    }

    /// I hold this permission (one of `OTHER`).
    pub fn may(&self, permission: &str) -> bool {
        self.all || self.perms.contains(permission)
    }

    /// The answer covered my team roles too.
    pub fn with_team_roles(mut self) -> Access {
        self.team_roles = true;
        self
    }

    /// I may create a public or private channel. Unknown (team roles not read) counts as yes: the server refuses if not.
    /// shortcut: the roles of all my teams are pooled, so a team where I may not create may still show the option; the server refuses there.
    pub fn can_create_channel(&self, private: bool) -> bool {
        self.all || !self.team_roles || self.perms.contains(CREATE[private as usize])
    }

    /// I may restore archived channels. Unknown counts as yes, like `can_create_channel` (and with the same pooling of teams).
    pub fn can_restore_channel(&self) -> bool {
        self.all || !self.team_roles || self.perms.contains("manage_team")
    }

    /// The page may be shown: the user may read it (or write it, which includes reading).
    pub fn can_read(&self, p: &Page) -> bool {
        self.all || self.perms.contains(&format!("sysconsole_read_{}", p.area)) || self.can_write(p)
    }

    /// The page's change and action controls may be drawn.
    pub fn can_write(&self, p: &Page) -> bool {
        self.all || self.perms.contains(&format!("sysconsole_write_{}", p.area))
    }

    /// The pages in menu order that the user may open.
    pub fn visible(&self) -> Vec<&'static Page> {
        pages::all().filter(|p| self.can_read(p)).collect()
    }

    /// Whether the "Admin console" entry is shown at all.
    pub fn any(&self) -> bool {
        pages::all().any(|p| self.can_read(p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn roles(names: &[&str], perms: &[&str]) -> Access {
        let names: Vec<String> = names.iter().map(|s| s.to_string()).collect();
        Access::from_roles(&names, &json!([{"name": "x", "permissions": perms}]))
    }

    #[test]
    fn an_ordinary_user_sees_nothing() {
        let a = roles(&["system_user"], &["create_post", "read_channel"]);
        assert!(!a.any());
        assert!(a.visible().is_empty());
    }

    #[test]
    fn system_admin_gets_every_page_with_write() {
        let a = roles(&["system_user", "system_admin"], &[]);
        assert_eq!(a.visible().len(), pages::all().count());
        assert!(pages::all().all(|p| a.can_write(p)));
    }

    #[test]
    fn read_permission_shows_a_page_read_only() {
        let a = roles(&["system_read_only_admin"], &["sysconsole_read_user_management_users", "sysconsole_read_reporting_site_statistics"]);
        let users = pages::find("users").unwrap();
        assert!(a.can_read(users) && !a.can_write(users));
        let ids: Vec<_> = a.visible().iter().map(|p| p.id).collect();
        assert_eq!(ids, ["site_stats", "workspace", "users"]); // menu order; the pages sharing an area share the permission
        assert!(!a.can_read(pages::find("smtp").unwrap()));
    }

    #[test]
    fn write_permission_alone_also_shows_the_page() {
        let a = roles(&["x"], &["sysconsole_write_site_emoji"]);
        let emoji = pages::find("emoji").unwrap();
        assert!(a.can_read(emoji) && a.can_write(emoji));
        assert_eq!(a.visible().len(), 1);
    }

    #[test]
    fn read_of_one_area_never_opens_another() {
        let a = roles(&["x"], &["sysconsole_read_site_posts"]);
        assert!(pages::all().filter(|p| a.can_read(p)).all(|p| p.area == "site_posts"));
    }

    #[test]
    fn every_page_is_gated_by_its_own_area() {
        for p in pages::all() {
            let r = roles(&["x"], &[&format!("sysconsole_read_{}", p.area)]);
            assert!(r.can_read(p) && !r.can_write(p), "{}", p.id);
            let w = roles(&["x"], &[&format!("sysconsole_write_{}", p.area)]);
            assert!(w.can_read(p) && w.can_write(p), "{}", p.id);
        }
    }

    #[test]
    fn hostile_answers_are_skipped_and_capped() {
        let a = Access::from_roles(&["x".into()], &json!("not a list"));
        assert!(!a.any());
        let a = Access::from_roles(&["x".into()], &json!([{"permissions": 5}, "str", {"permissions": [1, null, "sysconsole_read_Bad Name", "sysconsole_read_about_edition_and_license"]}]));
        assert_eq!(a.perms.len(), 1);
        let many: Vec<String> = (0..5000).map(|i| format!("sysconsole_read_p{i}")).collect();
        let a = Access::from_roles(&["x".into()], &json!([{"permissions": many}]));
        assert_eq!(a.perms.len(), PERMS_MAX);
        assert_eq!(role_names("system_user  system_admin Bad-Name ../x").len(), 2);
        assert_eq!(role_names(&"a ".repeat(100)).len(), ROLES_MAX);
        // a role name that merely contains "system_admin" is not the administrator
        assert!(!Access::from_roles(&role_names("not_system_admin_really"), &json!([])).any());
    }

    #[test]
    fn channel_creation_is_hidden_only_when_my_team_roles_were_read_and_lack_it() {
        let a = roles(&["system_user"], &["create_public_channel"]);
        assert!(a.can_create_channel(true) && a.can_create_channel(false), "team roles unknown: shown, the server decides");
        let a = a.with_team_roles();
        assert!(a.can_create_channel(false) && !a.can_create_channel(true));
        assert!(roles(&["system_admin"], &[]).with_team_roles().can_create_channel(true), "an administrator may");
        assert!(!roles(&["system_user"], &["sysconsole_read_about"]).with_team_roles().can_create_channel(false));
        assert!(!roles(&["system_user"], &[]).with_team_roles().can_restore_channel());
        assert!(roles(&["team_admin"], &["manage_team"]).with_team_roles().can_restore_channel());
    }
}
