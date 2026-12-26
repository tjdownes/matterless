// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Editing on the Permissions page (spec 060, beads mtl-b37.14, .32 and .34): what a role of a scheme may do (`PUT /roles/{id}/patch`) and a channel's
//! moderation (`PUT /channels/{id}/moderations/patch`). Endpoints, licence checks and body shapes were read in the server source
//! (`api4/role.go`, `api4/channel.go`, `app/channel.go`, `model/permission.go`).
//! A role patch replaces the whole permission list, so it is always the list the server gave, with only the ticked differences; the roles
//! are read again right before writing and nothing is sent if they changed. The System Administrator role is never written, so a system
//! administrator can always undo a change.
//! shortcut: a change made by someone else between that read and the write is overwritten (the server has no conditional write); so is one
//! that the read missed because the server answered from a database replica that lags behind.
use super::list;
use super::schemes::{Moderation, PERMS_MAX, Scheme, change, moderations, words};
use crate::api::{Client, safe_id};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

/// Most changes in one save: the confirmation lists every one.
pub const CHANGES_MAX: usize = super::confirm::DETAILS_MAX;
/// The columns that can be edited (the System Administrator's cannot).
pub const COLUMNS: [&str; 5] = ["Guests", "Members", "Channel admins", "Team admins", "Playbook and run admins"];

pub const SYSTEM: usize = 0;
pub const TEAM: usize = 1;
pub const CHANNEL: usize = 2;
pub const PLAYBOOK: usize = 3;
pub const RUN: usize = 4;
/// How many levels there are.
pub const LEVELS: usize = 5;

/// What may be ticked, and at which level the server checks it (`PermissionScope*`). Anything else a role holds is sent back untouched.
/// `manage_system`, `manage_roles` and the System Console permissions are left out on purpose.
pub const EDITABLE: &[(&str, usize)] = &[
    ("create_team", SYSTEM), ("create_direct_channel", SYSTEM), ("create_group_channel", SYSTEM), ("list_public_teams", SYSTEM), ("join_public_teams", SYSTEM),
    ("list_private_teams", SYSTEM), ("join_private_teams", SYSTEM), ("promote_guest", SYSTEM), ("demote_to_guest", SYSTEM), ("manage_oauth", SYSTEM),
    ("create_bot", SYSTEM), ("manage_bots", SYSTEM), ("manage_others_bots", SYSTEM), ("create_user_access_token", SYSTEM), ("create_custom_group", SYSTEM),
    // group-scoped on the server, which also looks for them in the system roles (`SessionHasPermissionToGroup`), where the web console puts them
    ("manage_custom_group_members", SYSTEM), ("edit_custom_group", SYSTEM), ("delete_custom_group", SYSTEM), ("restore_custom_group", SYSTEM),
    ("manage_own_agent", SYSTEM), ("manage_others_agent", SYSTEM), ("manage_shared_channels", SYSTEM), ("manage_secure_connections", SYSTEM),
    ("view_team", TEAM), ("invite_user", TEAM), ("add_user_to_team", TEAM), ("invite_guest", TEAM), ("remove_user_from_team", TEAM), ("manage_team", TEAM),
    ("manage_team_roles", TEAM), ("create_public_channel", TEAM), ("create_private_channel", TEAM), ("join_public_channels", TEAM), ("read_public_channel", TEAM),
    ("manage_slash_commands", TEAM), ("manage_own_slash_commands", TEAM), ("manage_incoming_webhooks", TEAM), ("manage_own_incoming_webhooks", TEAM),
    ("manage_others_incoming_webhooks", TEAM), ("manage_outgoing_webhooks", TEAM), ("manage_own_outgoing_webhooks", TEAM), ("create_emojis", TEAM),
    ("manage_others_slash_commands", TEAM), ("manage_others_outgoing_webhooks", TEAM), ("bypass_incoming_webhook_channel_lock", TEAM),
    ("delete_emojis", TEAM), ("delete_others_emojis", TEAM), ("playbook_public_create", TEAM), ("playbook_private_create", TEAM),
    ("create_post", CHANNEL), ("create_post_public", CHANNEL), ("edit_post", CHANNEL), ("delete_post", CHANNEL), ("edit_others_posts", CHANNEL),
    ("delete_others_posts", CHANNEL), ("upload_file", CHANNEL), ("edit_file_attachment", CHANNEL), ("add_reaction", CHANNEL), ("remove_reaction", CHANNEL), ("use_channel_mentions", CHANNEL),
    ("use_group_mentions", CHANNEL), ("manage_channel_roles", CHANNEL), ("manage_public_channel_members", CHANNEL), ("manage_public_channel_properties", CHANNEL),
    ("manage_public_channel_banner", CHANNEL), ("delete_public_channel", CHANNEL), ("convert_public_channel_to_private", CHANNEL),
    ("manage_private_channel_members", CHANNEL), ("manage_private_channel_properties", CHANNEL), ("manage_private_channel_banner", CHANNEL),
    ("delete_private_channel", CHANNEL), ("convert_private_channel_to_public", CHANNEL),
    ("add_bookmark_public_channel", CHANNEL), ("edit_bookmark_public_channel", CHANNEL), ("delete_bookmark_public_channel", CHANNEL), ("order_bookmark_public_channel", CHANNEL),
    ("add_bookmark_private_channel", CHANNEL), ("edit_bookmark_private_channel", CHANNEL), ("delete_bookmark_private_channel", CHANNEL), ("order_bookmark_private_channel", CHANNEL),
    ("playbook_public_view", PLAYBOOK), ("playbook_public_manage_properties", PLAYBOOK), ("playbook_public_manage_members", PLAYBOOK),
    ("playbook_public_manage_roles", PLAYBOOK), ("playbook_public_make_private", PLAYBOOK),
    ("playbook_private_view", PLAYBOOK), ("playbook_private_manage_properties", PLAYBOOK), ("playbook_private_manage_members", PLAYBOOK),
    ("playbook_private_manage_roles", PLAYBOOK), ("playbook_private_make_public", PLAYBOOK),
    ("run_create", PLAYBOOK), ("run_view", RUN), ("run_manage_properties", RUN), ("run_manage_members", RUN),
];

/// The only permissions that can be given to guests here: the web console's guest tree (`GUEST_INCLUDED_PERMISSIONS`). Anything listed
/// above that a guest already has can still be taken away.
const GUEST_GRANTS: [&str; 10] = ["create_private_channel", "create_post", "edit_post", "delete_post", "upload_file", "edit_file_attachment", "add_reaction", "remove_reaction", "use_channel_mentions", "use_group_mentions"];

/// Giving members one of these lets them manage other people's roles: the confirmation asks for a typed word.
pub const ROLE_GRANTS: [&str; 7] = ["manage_team", "manage_team_roles", "manage_channel_roles", "promote_guest", "demote_to_guest", "playbook_public_manage_roles", "playbook_private_manage_roles"];

/// Giving members one of these reaches outside the server or into other people's agents: it asks for the same word.
pub const REACH_GRANTS: [(&str, &str); 3] = [
    ("manage_secure_connections", "connect to outside servers"),
    ("manage_shared_channels", "share channels with outside servers"),
    ("manage_others_agent", "change others' agents"),
];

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
/// channel ones, playbook and run admins those of the playbook or run; a team override scheme has no system-level role. The Playbooks
/// plugin looks for playbook rights in the playbook's roles, then in the team's roles, so team admins hold them (and the run ones) there;
/// guests cannot be given any, only lose what they have.
pub fn holder(s: &Scheme, column: usize, level: usize) -> Option<&str> {
    let level = match (column, level) {
        (0, PLAYBOOK | RUN) => TEAM,
        (0 | 1, l) => l,
        (2, CHANNEL) => CHANNEL,
        (3, TEAM | CHANNEL | PLAYBOOK | RUN) => TEAM,
        (4, l @ (PLAYBOOK | RUN)) => l,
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

/// The server knows the permission: one of the roles read has it. The System Administrator's, which is always read too, holds every
/// permission of its server version. One unknown name makes the server refuse the whole role, so such a one is neither offered nor reset.
pub fn known(have: &[Role], perm: &str) -> bool {
    have.iter().any(|r| r.perms.iter().any(|p| p == perm))
}

/// The administration rights a column's roles hold. No default has any and the editor neither lists nor changes them, so they are named.
pub fn admin_rights(s: &Scheme, have: &[Role], column: usize) -> Vec<String> {
    let admin = |p: &&String| p.starts_with("sysconsole_") || ["manage_system", "manage_roles"].contains(&p.as_str());
    let mut names: Vec<String> = have.iter().filter(|r| s.roles[column].contains(&r.name)).flat_map(|r| r.perms.iter().filter(admin).map(|p| words(&list::cl(&json!(p), 100)))).collect();
    names.sort();
    names.dedup();
    names
}

/// (column, permission) to "it should have it".
pub type Changes = BTreeMap<(usize, &'static str), bool>;

/// What the roles of a new server have, by column and level, of the permissions in `EDITABLE` (bookmarks: see `is_default`). Facts read in
/// the server source of 12.2.1: `MakeDefaultRoles` (`model/role.go`, Apache-2.0) and what the permission migrations add to it on the first
/// start (`app/permissions_migrations.go`, `app/migrations.go`); no code was copied. The web console has its own list, which differs a little.
const DEFAULTS: [[&[&str]; LEVELS]; COLUMNS.len()] = [
    [
        &["create_direct_channel", "create_group_channel"],
        &["view_team"],
        &["create_post", "edit_post", "upload_file", "edit_file_attachment", "add_reaction", "remove_reaction", "use_channel_mentions"],
        &[],
        &[],
    ],
    [
        &[
            "create_team", "list_public_teams", "join_public_teams", "create_direct_channel", "create_group_channel", "create_emojis", "delete_emojis",
            "create_custom_group", "manage_custom_group_members", "edit_custom_group", "delete_custom_group", "restore_custom_group",
            "manage_own_agent",
        ],
        &["view_team", "invite_user", "add_user_to_team", "join_public_channels", "read_public_channel", "create_public_channel", "create_private_channel", "playbook_public_create", "playbook_private_create"],
        &[
            "create_post", "edit_post", "delete_post", "upload_file", "edit_file_attachment", "add_reaction", "remove_reaction", "use_channel_mentions", "use_group_mentions",
            "manage_public_channel_members", "manage_public_channel_properties", "delete_public_channel",
            "manage_private_channel_members", "manage_private_channel_properties", "delete_private_channel",
        ],
        &[
            "playbook_public_view", "playbook_public_manage_members", "playbook_public_manage_properties",
            "playbook_private_view", "playbook_private_manage_members", "playbook_private_manage_properties", "run_create",
        ],
        &["run_view"],
    ],
    [
        &[],
        &[],
        &[
            "manage_channel_roles", "create_post", "upload_file", "add_reaction", "remove_reaction", "use_channel_mentions", "use_group_mentions",
            "manage_public_channel_members", "manage_private_channel_members", "manage_public_channel_banner", "manage_private_channel_banner",
        ],
        &[],
        &[],
    ],
    [
        &[],
        &[
            "remove_user_from_team", "manage_team", "manage_team_roles", "manage_channel_roles", "manage_own_slash_commands", "manage_own_incoming_webhooks",
            "manage_others_incoming_webhooks", "manage_own_outgoing_webhooks", "create_post", "delete_post", "delete_others_posts", "upload_file",
            "add_reaction", "remove_reaction", "use_channel_mentions", "use_group_mentions", "manage_public_channel_members", "manage_private_channel_members",
            "manage_public_channel_banner", "manage_private_channel_banner", "convert_public_channel_to_private", "convert_private_channel_to_public",
            "manage_others_slash_commands", "manage_others_outgoing_webhooks", "bypass_incoming_webhook_channel_lock",
            "playbook_public_manage_roles", "playbook_private_manage_roles",
        ],
        &[],
        &[],
        &[],
    ],
    [
        &[],
        &[],
        &[],
        &[
            "playbook_public_manage_members", "playbook_public_manage_roles", "playbook_public_manage_properties", "playbook_public_make_private",
            "playbook_private_manage_members", "playbook_private_manage_roles", "playbook_private_manage_properties",
        ],
        &["run_manage_members", "run_manage_properties"],
    ],
];

/// Replaced by the `manage_own_*` permissions: only an older server still uses them, so a reset leaves them alone.
const LEGACY: [&str; 3] = ["manage_slash_commands", "manage_incoming_webhooks", "manage_outgoing_webhooks"];

fn is_default(column: usize, level: usize, perm: &str) -> bool {
    if perm.contains("_bookmark_") { matches!((column, level), (1 | 2, CHANNEL) | (3, TEAM)) } else { DEFAULTS[column][level].contains(&perm) }
}

/// The ticks that bring a column to the defaults of the roles the scheme has there, and the defaults that may not be given here (guests).
/// They go through `plan` and the confirmation like any other tick; a permission that is not in `EDITABLE` is not touched. One whose
/// server does not know is left out; one whose
/// default is in the server-wide role is skipped for an override scheme, which has no such role: members have it (or not) from there.
pub fn reset(s: &Scheme, have: &[Role], column: usize) -> (Changes, Vec<&'static str>) {
    let (mut changes, mut withheld) = (Changes::new(), Vec::new());
    for &(perm, _) in EDITABLE.iter().filter(|e| !LEGACY.contains(&e.0) && known(have, e.0) && holder(s, column, e.1).is_some()) {
        let on = (0..LEVELS).any(|l| !s.roles[column][l].is_empty() && is_default(column, l, perm));
        let elsewhere = s.roles[column][SYSTEM].is_empty() && is_default(column, SYSTEM, perm);
        if elsewhere || !loaded(s, have, column) || on == has(s, have, column, perm) {
            continue;
        }
        if on && !may_grant(column, perm) {
            withheld.push(perm);
        } else {
            changes.insert((column, perm), on);
        }
    }
    (changes, withheld)
}

/// One role to write.
#[derive(Clone, Debug, PartialEq)]
pub struct RoleWrite {
    name: String,
    /// "Members (channel)": an override scheme's role names mean nothing to people.
    label: String,
    id: String,
    before: Vec<String>,
    after: Vec<String>,
}

fn label(s: &Scheme, role: &str) -> String {
    let at = (0..COLUMNS.len()).flat_map(|c| (0..LEVELS).map(move |l| (c, l))).find(|&(c, l)| s.roles[c][l] == role);
    at.map_or_else(String::new, |(c, l)| format!("{} ({})", COLUMNS[c], ["server", "team", "channel", "playbook", "run"][l]))
}

/// The roles that the changes alter. Turning a permission off takes it from every role of the column; turning it on adds it to one.
pub fn plan(s: &Scheme, have: &[Role], changes: &Changes) -> Vec<RoleWrite> {
    let mut after: Vec<Vec<String>> = have.iter().map(|r| r.perms.clone()).collect();
    for (&(column, perm), &on) in changes {
        let Some(&(_, level)) = EDITABLE.iter().find(|e| e.0 == perm) else { continue };
        let Some(target) = holder(s, column, level).filter(|_| loaded(s, have, column)) else { continue };
        if on == has(s, have, column, perm) || (on && !(may_grant(column, perm) && known(have, perm))) {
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
    let mut out: Vec<RoleWrite> = have.iter().zip(after).filter(|(r, a)| &r.perms != a).map(|(r, after)| RoleWrite { name: r.name.clone(), label: label(s, &r.name), id: r.id.clone(), before: r.perms.clone(), after }).collect();
    // the writes most likely to be refused go first, so that a refusal seldom leaves something half saved (`partial` says what was): guest roles (they need a licence;
    // override scheme role names are random, so found by column), then `system_user` (needs a system administrator)
    out.sort_by_key(|w| if s.roles[0].contains(&w.name) { 0 } else if w.name == "system_user" { 1 } else { 2 });
    out
}

/// The roles are still what was shown.
fn unchanged(writes: &[RoleWrite], now: &[Role]) -> bool {
    let set = |l: &[String]| l.iter().cloned().collect::<HashSet<_>>();
    writes.iter().all(|w| now.iter().any(|r| r.name == w.name && r.id == w.id && set(&r.perms) == set(&w.before)))
}

pub(super) const STALE: &str = "This changed on the server after it was shown. Nothing was changed: check what is shown now and try again.";

/// How a save of several roles ended when the request for role `at` failed with `e`: which are saved, which is in doubt, which were not sent.
fn partial(writes: &[RoleWrite], at: usize, e: String) -> String {
    if writes.len() == 1 {
        return e;
    }
    let names = |w: &[RoleWrite]| if w.is_empty() { "none".into() } else { w.iter().map(|w| w.label.as_str()).collect::<Vec<_>>().join(", ") };
    format!("Saved: {}. Failed: {}. Not sent: {}. {e}", names(&writes[..at]), writes[at].label, names(&writes[at + 1..]))
}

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
            let e = e.to_string();
            // a refusal of the first one leaves its number in front: it means my permissions may have changed
            if done == 0 && crate::api::status(&e) == Some(403) { format!("{e} Nothing was saved.") } else { partial(writes, done, list::uncertain(e)) }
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
    rows.flat_map(|m| m["roles"].as_object().into_iter().flatten().map(move |(who, v)| format!("{}: {who} {}", words(m["name"].as_str().unwrap_or("")), change(v == &json!(true))))).collect()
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

    /// The System Administrator's role of a server that knows every permission listed but `without`.
    fn admin(without: &[&str]) -> Role {
        Role { name: "system_admin".into(), id: "z".into(), perms: EDITABLE.iter().map(|e| e.0.to_string()).filter(|p| !without.contains(&p.as_str())).collect() }
    }

    fn have() -> Vec<Role> {
        let mut have = roles(&json!([
            {"id": "a", "name": "system_user", "permissions": ["create_direct_channel", "create_post", "sysconsole_read_about", "Some Future Thing"]},
            {"id": "b", "name": "team_user", "permissions": ["view_team"]},
            {"id": "c", "name": "channel_user", "permissions": ["create_post", "add_reaction"]},
            {"id": "p", "name": "playbook_member", "permissions": []},
            {"id": "r", "name": "run_member", "permissions": []},
        ]));
        have.push(admin(&[]));
        have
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
        assert!(plan(&s, &have(), &Changes::from([((5, "manage_team"), false), ((4, "create_post"), false), ((1, "manage_system"), true)])).is_empty());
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
        let mut offered: Vec<_> = EDITABLE.iter().map(|e| e.0).filter(|p| may_grant(0, p)).collect();
        offered.sort();
        assert_eq!(offered, [
            "add_reaction", "create_post", "create_private_channel", "delete_post", "edit_file_attachment", "edit_post", "remove_reaction", "upload_file",
            "use_channel_mentions", "use_group_mentions",
        ]);
        assert!(plan(&s, &have, &Changes::from([((0, "edit_others_posts"), true), ((0, "promote_guest"), true)])).is_empty());
        let p = plan(&s, &have, &Changes::from([((0, "manage_team"), false), ((0, "create_post"), true), ((1, "create_post"), false)]));
        assert_eq!(p.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["system_guest", "channel_guest", "system_user", "channel_user"]);
    }

    /// A scheme's roles with exactly the default permissions.
    fn fresh(s: &Scheme) -> Vec<Role> {
        let roles = (0..COLUMNS.len()).flat_map(|c| (0..LEVELS).map(move |l| (c, l))).filter(|&(c, l)| !s.roles[c][l].is_empty());
        roles.map(|(c, l)| Role { name: s.roles[c][l].clone(), id: "x".into(), perms: EDITABLE.iter().filter(|e| is_default(c, l, e.0)).map(|e| e.0.to_string()).collect() }).chain([admin(&[])]).collect()
    }

    #[test]
    fn every_default_can_be_edited_and_a_new_server_needs_no_reset() {
        assert!(DEFAULTS.iter().flatten().copied().flatten().all(|p| EDITABLE.iter().any(|e| &e.0 == p)));
        let mut names: Vec<_> = EDITABLE.iter().map(|e| e.0).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), EDITABLE.len(), "none is listed twice");
        let s = system_scheme();
        for c in 0..COLUMNS.len() {
            assert_eq!(reset(&s, &fresh(&s), c), (Changes::new(), Vec::new()));
        }
        assert!(["add_bookmark_public_channel", "order_bookmark_private_channel"].iter().all(|p| (1..4).all(|c| has(&s, &fresh(&s), c, p)) && !has(&s, &fresh(&s), 0, p)));
    }

    #[test]
    fn the_defaults_give_guests_this_list_and_members_no_power_over_others() {
        let of = |c: usize| EDITABLE.iter().map(|e| e.0).filter(|p| (0..LEVELS).any(|l| is_default(c, l, p))).collect::<Vec<_>>();
        let mut guests = of(0);
        guests.sort();
        assert_eq!(guests, ["add_reaction", "create_direct_channel", "create_group_channel", "create_post", "edit_file_attachment", "edit_post", "remove_reaction", "upload_file", "use_channel_mentions", "view_team"]);
        let mut admins: Vec<_> = of(3).into_iter().filter(|p| !p.contains("_bookmark_")).collect();
        admins.sort();
        assert_eq!(admins, [
            "add_reaction", "bypass_incoming_webhook_channel_lock", "convert_private_channel_to_public", "convert_public_channel_to_private", "create_post",
            "delete_others_posts", "delete_post", "manage_channel_roles", "manage_others_incoming_webhooks", "manage_others_outgoing_webhooks",
            "manage_others_slash_commands", "manage_own_incoming_webhooks", "manage_own_outgoing_webhooks", "manage_own_slash_commands",
            "manage_private_channel_banner", "manage_private_channel_members", "manage_public_channel_banner", "manage_public_channel_members", "manage_team",
            "manage_team_roles", "playbook_private_manage_roles", "playbook_public_manage_roles", "remove_reaction", "remove_user_from_team", "upload_file",
            "use_channel_mentions", "use_group_mentions",
        ]);
        let members = of(1);
        assert!(members.contains(&"create_post"));
        for p in ROLE_GRANTS.iter().chain(REACH_GRANTS.iter().map(|g| &g.0)).chain(&["manage_others_slash_commands", "manage_others_incoming_webhooks", "manage_others_outgoing_webhooks", "bypass_incoming_webhook_channel_lock", "playbook_public_make_private", "playbook_private_make_public", "run_manage_members", "invite_guest", "manage_oauth", "edit_others_posts", "delete_others_posts", "remove_user_from_team"]) {
            assert!(!members.contains(p), "{p}");
        }
    }

    #[test]
    fn administration_rights_outside_the_list_are_named() {
        let s = system_scheme();
        let mut have = fresh(&s);
        assert!(admin_rights(&s, &have, 1).is_empty());
        have.iter_mut().find(|r| r.name == "system_user").unwrap().perms.extend(["manage_system", "sysconsole_read_about", "read_channel"].map(String::from));
        assert_eq!(admin_rights(&s, &have, 1), ["Manage system", "Sysconsole read about"]);
        assert!(admin_rights(&s, &have, 0).is_empty() && reset(&s, &have, 1).0.is_empty());
    }

    #[test]
    fn roles_that_changed_meanwhile_are_not_written() {
        let s = system_scheme();
        let have = roles(&json!([{"id": "c", "name": "channel_user", "permissions": ["create_post"]}, {"id": "a", "name": "system_user", "permissions": []}, {"id": "b", "name": "team_user", "permissions": []}, {"id": "p", "name": "playbook_member", "permissions": []}, {"id": "r", "name": "run_member", "permissions": []}]));
        let writes = plan(&s, &have, &Changes::from([((1, "create_post"), false)]));
        for (now, puts) in [("create_post", 1), ("edit_post", 0)] {
            let answer = json!([{"id": "c", "name": "channel_user", "permissions": [now]}]);
            let (c, seen) = super::super::schemes_team::fake::client(move |_| answer.clone());
            let r = save_roles(&c, &writes);
            assert_eq!((r.is_ok(), seen.lock().unwrap().iter().filter(|l| l.starts_with("PUT")).count()), (puts == 1, puts));
        }
    }

    #[test]
    fn a_reset_ticks_the_differences_and_leaves_the_rest() {
        let s = system_scheme();
        let mut have = fresh(&s);
        let role = |have: &mut Vec<Role>, n: &str| have.iter().position(|r| r.name == n).unwrap();
        let (sys, chan) = (role(&mut have, "system_user"), role(&mut have, "channel_user"));
        have[sys].perms.retain(|p| p != "restore_custom_group");
        have[sys].perms.extend(["manage_oauth", "manage_slash_commands", "sysconsole_read_about"].map(String::from));
        have[chan].perms.retain(|p| p != "create_post");
        let (changes, withheld) = reset(&s, &have, 1);
        assert_eq!(changes, Changes::from([((1, "create_post"), true), ((1, "manage_oauth"), false), ((1, "restore_custom_group"), true)]));
        assert!(withheld.is_empty());
        let p = plan(&s, &have, &changes);
        assert_eq!(p.iter().map(|w| w.label.as_str()).collect::<Vec<_>>(), ["Members (server)", "Members (channel)"]);
        assert!(["sysconsole_read_about", "manage_slash_commands", "restore_custom_group"].iter().all(|x| p[0].after.iter().any(|a| a == x)));
        assert!(!p[0].after.iter().any(|a| a == "manage_oauth"));
        // a role that was not read: nothing is known, nothing is ticked
        assert!(reset(&s, &have[..1], 1).0.is_empty());
    }

    #[test]
    fn an_older_server_is_not_sent_what_it_does_not_know() {
        let old = |without: &[&str]| {
            let s = system_scheme();
            let mut have = fresh(&s);
            have.iter_mut().for_each(|r| r.perms.retain(|p| !without.contains(&p.as_str())));
            (s, have)
        };
        for without in [&["edit_file_attachment"][..], &["edit_file_attachment", "manage_own_agent", "manage_others_agent", "bypass_incoming_webhook_channel_lock"]] {
            let (s, mut have) = old(without); // 11.7 and 10.11 at their defaults
            for c in 0..COLUMNS.len() {
                assert_eq!(reset(&s, &have, c), (Changes::new(), Vec::new()));
            }
            assert!(plan(&s, &have, &without.iter().map(|&p| ((1, p), true)).collect()).is_empty());
            // what is missing and known is still given back
            have.iter_mut().find(|r| r.name == "channel_user").unwrap().perms.retain(|p| p != "create_post");
            assert_eq!(reset(&s, &have, 1).0, Changes::from([((1, "create_post"), true)]));
        }
    }

    #[test]
    fn a_reset_gives_guests_only_what_the_guard_allows() {
        let s = system_scheme();
        let mut have = fresh(&s);
        for r in have.iter_mut().filter(|r| s.roles[0].contains(&r.name)) {
            r.perms = vec!["manage_team".into(), "add_bookmark_public_channel".into()];
        }
        let (changes, withheld) = reset(&s, &have, 0);
        assert!(changes.iter().all(|(&(c, p), &on)| c == 0 && (!on || GUEST_GRANTS.contains(&p))));
        assert_eq!((changes[&(0, "manage_team")], changes[&(0, "add_bookmark_public_channel")], changes[&(0, "create_post")]), (false, false, true));
        assert_eq!(withheld, ["create_direct_channel", "create_group_channel", "view_team"]);
        assert!(!may_grant(0, "add_bookmark_public_channel") && !may_grant(0, "edit_custom_group"));
    }

    #[test]
    fn a_reset_of_an_override_scheme_knows_it_has_no_server_wide_role() {
        let mut s = system_scheme();
        s.id = "s1".into();
        for c in &mut s.roles {
            c[SYSTEM].clear();
        }
        let have = fresh(&s);
        assert!(reset(&s, &have, 1).0.is_empty(), "emoji rights are in the system role: not added here");
        let mut with = have.clone();
        with.iter_mut().find(|r| r.name == "team_user").unwrap().perms.extend(["create_emojis", "delete_emojis", "delete_others_emojis"].map(String::from));
        assert_eq!(reset(&s, &with, 1).0, Changes::from([((1, "delete_others_emojis"), false)]), "nor taken away: only what is no default anywhere goes");
        assert!(holder(&s, 1, SYSTEM).is_none());
    }

    #[test]
    fn a_partial_save_names_what_was_and_was_not_saved() {
        let s = system_scheme();
        let have = fresh(&s);
        let w = plan(&s, &have, &Changes::from([((0, "create_post"), false), ((1, "create_team"), false), ((1, "create_post"), false)]));
        assert_eq!(partial(&w, 1, "403 no".into()), "Saved: Guests (channel). Failed: Members (server). Not sent: Members (channel). 403 no");
        assert_eq!(partial(&w[..1], 0, "403 no".into()), "403 no");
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

    #[test]
    fn playbook_and_run_rights_go_to_their_member_roles_and_only_away_from_guests() {
        let s = system_scheme();
        let mut have = fresh(&s);
        have.iter_mut().find(|r| r.name == "team_guest").unwrap().perms.push("run_view".into());
        let on = [((0, "playbook_public_view"), true), ((1, "playbook_public_make_private"), true), ((1, "run_manage_members"), true), ((3, "run_create"), true)];
        let off = [((0, "run_view"), false), ((1, "playbook_public_create"), false), ((1, "manage_own_agent"), false)];
        let writes = plan(&s, &have, &on.into_iter().chain(off).collect());
        let labels: Vec<_> = writes.iter().map(|w| (w.name.as_str(), w.label.as_str())).collect();
        assert_eq!(labels, [
            ("team_guest", "Guests (team)"), ("system_user", "Members (server)"), ("team_user", "Members (team)"), ("playbook_member", "Members (playbook)"),
            ("run_member", "Members (run)"), ("team_admin", "Team admins (team)"),
        ]);
        assert_eq!(writes[0].after, ["view_team"]);
        assert_eq!(writes[4].after, ["run_view", "run_manage_members"]);
        assert!(holder(&s, 2, PLAYBOOK).is_none());
        // the administrators' own column
        let admins = Changes::from([((4, "run_create"), true), ((4, "run_manage_members"), false), ((4, "create_post"), true), ((4, "manage_team"), true)]);
        let writes = plan(&s, &have, &admins);
        assert_eq!(writes.iter().map(|w| (w.name.as_str(), w.label.as_str())).collect::<Vec<_>>(), [("playbook_admin", "Playbook and run admins (playbook)"), ("run_admin", "Playbook and run admins (run)")]);
        assert!(writes[0].after.iter().any(|p| p == "run_create") && writes[1].after == ["run_manage_properties"]);
        // the whole list goes out, with what the editor does not know
        let kept = roles(&json!([{"id": "r", "name": "run_member", "permissions": ["run_view", "future_thing"]}]));
        let change = Changes::from([((1, "run_manage_members"), true)]);
        have.retain(|r| r.name != "run_member");
        assert!(plan(&s, &have, &change).is_empty(), "the run role was not read");
        have.extend(kept);
        let now = r#"[{"id":"r","name":"run_member","permissions":["run_view","future_thing"]}]"#;
        let (c, asked) = super::super::crud::serve(vec![(200, now), (200, "{}")]);
        assert_eq!(save_roles(&c, &plan(&s, &have, &change)), Ok(()));
        assert_eq!(*asked.lock().unwrap(), [r#"POST /roles/names ["run_member"]"#, r#"PUT /roles/r/patch {"permissions":["run_view","future_thing","run_manage_members"]}"#]);
    }
}
