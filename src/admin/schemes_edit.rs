// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Editing on the Permissions page (spec 060, bead mtl-b37.14): what a role of a scheme may do (`PUT /roles/{id}/patch`) and a channel's
//! moderation (`PUT /channels/{id}/moderations/patch`). Endpoints, licence checks and body shapes were read in the server source
//! (`api4/role.go`, `api4/channel.go`, `app/channel.go`, `model/permission.go`).
//! A role patch replaces the whole permission list, so it is always the list the server gave, with only the ticked differences; the roles
//! are read again right before writing and nothing is sent if they changed. The System Administrator role is never written, so a system
//! administrator can always undo a change.
//! shortcut: a change made by someone else between that read and the write is overwritten (the server has no conditional write).
use super::list;
use super::schemes::{Moderation, Scheme, moderations, words};
use crate::api::{Client, safe_id};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

const PERMS_MAX: usize = 2000;
/// Most changes in one save: the confirmation lists every one.
pub const CHANGES_MAX: usize = 40;
/// The columns that can be edited (the System Administrator's cannot).
pub const COLUMNS: [&str; 4] = ["Guests", "Members", "Channel admins", "Team admins"];

pub const SYSTEM: usize = 0;
pub const TEAM: usize = 1;
pub const CHANNEL: usize = 2;

/// What may be ticked, and at which level the server checks it (`PermissionScope*`). Anything else a role holds is sent back untouched.
/// `manage_system`, `manage_roles` and the System Console permissions are left out on purpose.
pub const EDITABLE: &[(&str, usize)] = &[
    ("create_team", SYSTEM), ("create_direct_channel", SYSTEM), ("create_group_channel", SYSTEM), ("list_public_teams", SYSTEM), ("join_public_teams", SYSTEM),
    ("list_private_teams", SYSTEM), ("join_private_teams", SYSTEM), ("promote_guest", SYSTEM), ("demote_to_guest", SYSTEM), ("manage_oauth", SYSTEM),
    ("create_bot", SYSTEM), ("manage_bots", SYSTEM), ("manage_others_bots", SYSTEM), ("create_user_access_token", SYSTEM), ("create_custom_group", SYSTEM),
    ("view_team", TEAM), ("invite_user", TEAM), ("add_user_to_team", TEAM), ("invite_guest", TEAM), ("remove_user_from_team", TEAM), ("manage_team", TEAM),
    ("manage_team_roles", TEAM), ("create_public_channel", TEAM), ("create_private_channel", TEAM), ("join_public_channels", TEAM), ("read_public_channel", TEAM),
    ("manage_slash_commands", TEAM), ("manage_own_slash_commands", TEAM), ("manage_incoming_webhooks", TEAM), ("manage_own_incoming_webhooks", TEAM),
    ("manage_others_incoming_webhooks", TEAM), ("manage_outgoing_webhooks", TEAM), ("manage_own_outgoing_webhooks", TEAM), ("create_emojis", TEAM),
    ("delete_emojis", TEAM), ("delete_others_emojis", TEAM),
    ("create_post", CHANNEL), ("create_post_public", CHANNEL), ("edit_post", CHANNEL), ("delete_post", CHANNEL), ("edit_others_posts", CHANNEL),
    ("delete_others_posts", CHANNEL), ("upload_file", CHANNEL), ("add_reaction", CHANNEL), ("remove_reaction", CHANNEL), ("use_channel_mentions", CHANNEL),
    ("use_group_mentions", CHANNEL), ("manage_channel_roles", CHANNEL), ("manage_public_channel_members", CHANNEL), ("manage_public_channel_properties", CHANNEL),
    ("manage_public_channel_banner", CHANNEL), ("delete_public_channel", CHANNEL), ("convert_public_channel_to_private", CHANNEL),
    ("manage_private_channel_members", CHANNEL), ("manage_private_channel_properties", CHANNEL), ("manage_private_channel_banner", CHANNEL),
    ("delete_private_channel", CHANNEL), ("convert_private_channel_to_public", CHANNEL),
];

/// The only permissions that can be given to guests here: the web console's guest tree (`GUEST_INCLUDED_PERMISSIONS`). Anything listed
/// above that a guest already has can still be taken away.
const GUEST_GRANTS: [&str; 9] = ["create_private_channel", "create_post", "edit_post", "delete_post", "upload_file", "add_reaction", "remove_reaction", "use_channel_mentions", "use_group_mentions"];

/// Giving members one of these lets them manage other people's roles: the confirmation asks for a typed word.
pub const ROLE_GRANTS: [&str; 5] = ["manage_team", "manage_team_roles", "manage_channel_roles", "promote_guest", "demote_to_guest"];

pub fn may_grant(column: usize, perm: &str) -> bool {
    column != 0 || GUEST_GRANTS.contains(&perm)
}

/// A role as the server gave it: every permission, unfiltered, because a save sends them all back.
#[derive(Clone, Debug, PartialEq)]
pub struct Role {
    pub name: String,
    id: String,
    perms: Vec<String>,
}

/// The roles of a `POST /roles/names` answer that can safely be written back; an odd or oversized one is left out, never shortened.
pub fn roles(answer: &Value) -> Vec<Role> {
    let one = |r: &Value| {
        let list = r["permissions"].as_array().filter(|l| l.len() <= PERMS_MAX)?;
        let perms = list.iter().map(|p| p.as_str().filter(|p| p.len() <= 128).map(str::to_string)).collect::<Option<Vec<_>>>()?;
        Some(Role { name: r["name"].as_str()?.to_string(), id: safe_id(r["id"].as_str()?).ok()?.to_string(), perms })
    };
    answer.as_array().into_iter().flatten().take(20).filter_map(one).collect()
}

/// The role of a column that a permission of this level is added to. Channel admins only get channel permissions, team admins team and
/// channel ones; a team override scheme has no system-level role.
pub fn holder(s: &Scheme, column: usize, level: usize) -> Option<&str> {
    let level = match (column, level) {
        (0 | 1, l) => l,
        (2, CHANNEL) => CHANNEL,
        (3, TEAM | CHANNEL) => TEAM,
        _ => return None,
    };
    Some(s.roles[column][level].as_str()).filter(|n| !n.is_empty())
}

/// Every role of the column was read: without that, neither its ticks nor a change to it can be trusted.
pub fn loaded(s: &Scheme, have: &[Role], column: usize) -> bool {
    s.roles[column].iter().filter(|n| !n.is_empty()).all(|n| have.iter().any(|r| &r.name == n))
}

/// Some role of the column has the permission.
pub fn has(s: &Scheme, have: &[Role], column: usize, perm: &str) -> bool {
    have.iter().any(|r| s.roles[column].contains(&r.name) && r.perms.iter().any(|p| p == perm))
}

/// (column, permission) to "it should have it".
pub type Changes = BTreeMap<(usize, &'static str), bool>;

/// One role to write.
#[derive(Clone, Debug, PartialEq)]
pub struct RoleWrite {
    name: String,
    id: String,
    before: Vec<String>,
    after: Vec<String>,
}

/// The roles that the changes alter. Turning a permission off takes it from every role of the column; turning it on adds it to one.
pub fn plan(s: &Scheme, have: &[Role], changes: &Changes) -> Vec<RoleWrite> {
    let mut after: Vec<Vec<String>> = have.iter().map(|r| r.perms.clone()).collect();
    for (&(column, perm), &on) in changes {
        let Some(&(_, level)) = EDITABLE.iter().find(|e| e.0 == perm) else { continue };
        let Some(target) = holder(s, column, level).filter(|_| loaded(s, have, column)) else { continue };
        if on == has(s, have, column, perm) || (on && !may_grant(column, perm)) {
            continue;
        }
        for (r, list) in have.iter().zip(&mut after) {
            if on && r.name == target {
                list.push(perm.to_string());
            } else if !on && s.roles[column].contains(&r.name) {
                list.retain(|p| p != perm);
            }
        }
    }
    let mut out: Vec<RoleWrite> = have.iter().zip(after).filter(|(r, a)| &r.perms != a).map(|(r, after)| RoleWrite { name: r.name.clone(), id: r.id.clone(), before: r.perms.clone(), after }).collect();
    // the writes most likely to be refused go first, so that a refusal leaves nothing half saved: guest roles (they need a licence;
    // override scheme role names are random, so found by column), then `system_user` (needs a system administrator)
    out.sort_by_key(|w| if s.roles[0].contains(&w.name) { 0 } else if w.name == "system_user" { 1 } else { 2 });
    out
}

/// The roles are still what was shown.
fn unchanged(writes: &[RoleWrite], now: &[Role]) -> bool {
    let set = |l: &[String]| l.iter().cloned().collect::<HashSet<_>>();
    writes.iter().all(|w| now.iter().any(|r| r.name == w.name && r.id == w.id && set(&r.perms) == set(&w.before)))
}

const STALE: &str = "This changed on the server after it was shown. Nothing was changed: check what is shown now and try again.";

/// Runs on a worker thread. One request per role; stops at the first failure and says what was already saved.
pub fn save_roles(c: &Client, writes: &[RoleWrite]) -> Result<(), String> {
    let names: Vec<&String> = writes.iter().map(|w| &w.name).collect();
    let now = roles(&c.post_value("/roles/names", json!(names)).map_err(|e| e.to_string())?);
    if !unchanged(writes, &now) {
        return Err(STALE.into());
    }
    for (done, w) in writes.iter().enumerate() {
        let id = safe_id(&w.id).map_err(|e| e.to_string())?;
        c.raw("PUT", &format!("/roles/{id}/patch"), Some(json!({"permissions": w.after}))).map_err(|e| {
            let e = list::uncertain(e.to_string());
            if done == 0 { e } else { format!("Only {done} of {} roles were saved, then: {e}", writes.len()) }
        })?;
    }
    Ok(())
}

/// (moderated permission, is it the guests' tick) to the new value.
pub type ModChanges = BTreeMap<(String, bool), bool>;

/// The body of a moderation patch: only the changed ticks of permissions and roles that were shown as changeable.
pub fn moderation_patch(shown: &[Moderation], changes: &ModChanges) -> Value {
    let rows = shown.iter().filter_map(|m| {
        let mut who = serde_json::Map::new();
        for (guests, key) in [(false, "members"), (true, "guests")] {
            if let (Some(&new), Some(old)) = (changes.get(&(m.key.clone(), guests)), m.cell(guests).changeable())
                && new != old
            {
                who.insert(key.into(), json!(new));
            }
        }
        (!who.is_empty()).then(|| json!({"name": m.key, "roles": who}))
    });
    Value::Array(rows.collect())
}

/// The lines of the confirmation for a moderation change.
pub fn moderation_lines(patch: &Value) -> Vec<String> {
    let rows = patch.as_array().into_iter().flatten();
    rows.flat_map(|m| m["roles"].as_object().into_iter().flatten().map(move |(who, v)| format!("{}: {who} {}", words(m["name"].as_str().unwrap_or("")), if v == &json!(true) { "No -> Yes" } else { "Yes -> No" }))).collect()
}

/// Runs on a worker thread.
pub fn save_moderations(c: &Client, channel: &str, shown: &[Moderation], patch: Value) -> Result<(), String> {
    let id = safe_id(channel).map_err(|e| e.to_string())?;
    let now = moderations(&c.get_value(&format!("/channels/{id}/moderations")).map_err(|e| e.to_string())?)?;
    if now != shown {
        return Err(STALE.into());
    }
    c.raw("PUT", &format!("/channels/{id}/moderations/patch"), Some(patch)).map_err(|e| list::uncertain(e.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::schemes::system_scheme;
    use super::*;

    fn have() -> Vec<Role> {
        roles(&json!([
            {"id": "a", "name": "system_user", "permissions": ["create_direct_channel", "create_post", "sysconsole_read_about", "Some Future Thing"]},
            {"id": "b", "name": "team_user", "permissions": ["view_team"]},
            {"id": "c", "name": "channel_user", "permissions": ["create_post", "add_reaction"]},
        ]))
    }

    #[test]
    fn a_plan_keeps_everything_it_was_not_asked_to_change() {
        let s = system_scheme();
        let changes: Changes = [((1, "create_post"), false), ((1, "upload_file"), true), ((1, "add_reaction"), true)].into();
        let p = plan(&s, &have(), &changes);
        assert_eq!(p.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["system_user", "channel_user"]);
        // taken from both roles that had it; unknown and System Console permissions stay
        assert_eq!(p[0].after, ["create_direct_channel", "sysconsole_read_about", "Some Future Thing"]);
        // added at its own level only; what was already there is not added twice
        assert_eq!(p[1].after, ["add_reaction", "upload_file"]);
        assert!(plan(&s, &have(), &Changes::from([((1, "create_post"), true)])).is_empty());
    }

    #[test]
    fn a_column_that_was_not_fully_read_and_the_system_administrator_are_never_written() {
        let s = system_scheme();
        let short = &have()[..2];
        assert!(!loaded(&s, short, 1));
        assert!(plan(&s, short, &Changes::from([((1, "create_post"), false)])).is_empty());
        assert!(plan(&s, &have(), &Changes::from([((4, "create_post"), false), ((1, "manage_system"), true)])).is_empty());
        assert!(EDITABLE.iter().all(|e| !e.0.starts_with("sysconsole_") && e.0 != "manage_system" && e.0 != "manage_roles"));
        assert_eq!((holder(&s, 2, TEAM), holder(&s, 3, CHANNEL), holder(&s, 1, SYSTEM)), (None, Some("team_admin"), Some("system_user")));
    }

    #[test]
    fn a_role_that_cannot_be_written_back_whole_is_left_out() {
        let many: Vec<&str> = vec!["x"; PERMS_MAX + 1];
        assert!(roles(&json!([{"id": "a", "name": "r", "permissions": ["x", 3]}, {"id": "../x", "name": "r", "permissions": []}, {"id": "a", "name": "r", "permissions": many}, {"name": "r", "permissions": []}])).is_empty());
    }

    #[test]
    fn guests_can_only_be_given_what_the_web_console_offers_them() {
        let s = system_scheme();
        let mut have = have();
        have.extend(roles(&json!([{"id": "g", "name": "system_guest", "permissions": ["manage_team"]}, {"id": "h", "name": "team_guest", "permissions": []}, {"id": "i", "name": "channel_guest", "permissions": []}])));
        for p in ["promote_guest", "manage_team_roles", "demote_to_guest", "remove_user_from_team", "manage_team", "edit_others_posts"] {
            assert!(!may_grant(0, p));
        }
        assert!(plan(&s, &have, &Changes::from([((0, "edit_others_posts"), true), ((0, "promote_guest"), true)])).is_empty());
        let p = plan(&s, &have, &Changes::from([((0, "manage_team"), false), ((0, "create_post"), true), ((1, "create_post"), false)]));
        assert_eq!(p.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["system_guest", "channel_guest", "system_user", "channel_user"]);
    }

    #[test]
    fn a_stale_role_is_noticed() {
        let p = plan(&system_scheme(), &have(), &Changes::from([((1, "create_post"), false)]));
        assert!(unchanged(&p, &have()));
        let mut now = have();
        now[2].perms.push("edit_post".into());
        assert!(!unchanged(&p, &now));
    }

    #[test]
    fn a_moderation_patch_holds_only_changed_changeable_ticks() {
        let shown = moderations(&json!([
            {"name": "create_post", "roles": {"members": {"value": true, "enabled": true}, "guests": {"value": false, "enabled": false}}},
            {"name": "create_reactions", "roles": {"members": {"value": true, "enabled": true}}},
        ]))
        .unwrap();
        let changes: ModChanges = [(("create_post".into(), false), false), (("create_post".into(), true), true), (("create_reactions".into(), false), true), (("create_reactions".into(), true), true), (("nope".into(), false), true)].into();
        let patch = moderation_patch(&shown, &changes);
        assert_eq!(patch, json!([{"name": "create_post", "roles": {"members": false}}]));
        assert_eq!(moderation_lines(&patch), ["Create post: members Yes -> No"]);
    }
}
